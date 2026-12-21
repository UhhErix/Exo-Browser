use super::*;
use rune::{Runtime, TextEdit};
use std::time::Instant;

fn library(count: usize) -> State {
    let mut s = State::from_session(None, Default::default());
    s.go("https://docs.test/");
    let mut store = exo_store::Store::open_in_memory();
    let marks: Vec<_> = (0..count).map(|i| exo_import::Bookmark {
        title: format!("Article {i:04}"),
        url: format!("https://docs.test/guide/{i}"),
        folder: vec![format!("Shelf {:03}", i / 32)],
        added_unix: Some(1_750_000_000 + i as i64),
    }).collect();
    assert_eq!(store.import_bookmarks("Guides", &marks), count);
    let visits: Vec<_> = (0..300).map(|i| exo_import::Visit {
        title: format!("Visit {i:03}"),
        url: format!("https://history.test/visit/{i}"),
        visits: 1,
        last_visit_unix: 1_750_000_000 - i * 1800,
    }).collect();
    assert_eq!(store.import_history(&visits), visits.len());
    s.store = Some(store);
    s
}

fn panel_runtime(mut s: State, kind: Panel) -> Runtime<State> {
    s.open_panel(kind);
    assert!(s.refresh_panel());
    let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| {
        row().w_full().h_full().children(s.panel.map(|kind| panel(s, kind)))
    }, (1440.0, 960.0), 1.0);
    exo_kit::proof::settle(&mut rt);
    rt
}

fn position(rt: &Runtime<State>, key: &str) -> (f32, f32) {
    let ([x, y, w, h], _) = rt.presented(key).unwrap_or_else(|| panic!("missing {key}"));
    assert!(w > 0.0 && h > 0.0 && (0.0..960.0).contains(&(y + h / 2.0)), "{key}: {y}, {h}");
    (x + w / 2.0, y + h / 2.0)
}

/// Exercise the real store, Rune layout and hover handlers. Report the
/// steady interaction separately from fixture creation and initial layout.
#[test]
#[ignore = "Strobe comparison; run the optimized test binary with --ignored --nocapture"]
fn large_page_lists() {
    for (kind, name, first, second) in [
        (Panel::Bookmarks, "bookmarks", "b-1", "b-2"),
        (Panel::History, "history", "h-https://history.test/visit/0", "h-https://history.test/visit/1"),
    ] {
        let mut rt = panel_runtime(library(2048), kind);
        let points = [position(&rt, first), position(&rt, second)];
        let mut elapsed = std::time::Duration::ZERO;
        for i in 0..14 {
            let (x, y) = points[i % 2];
            let start = Instant::now();
            rt.pointer_move(x, y);
            rt.frame((i + 5) as f64 / 60.0);
            if i >= 2 { elapsed += start.elapsed(); }
            assert_eq!(rt.state.hovered_row.as_deref(), Some([first, second][i % 2]));
        }
        println!("strobe:metric {name}_frame_ms={:.4}", elapsed.as_secs_f64() * 1e3 / 12.0);
        if kind == Panel::Bookmarks {
            let start = Instant::now();
            for query in ["sh", "shelf 01", "article 019", "0192", "docs.test", ""] {
                rt.state.find = TextEdit::new(query);
                assert!(rt.state.refresh_panel());
            }
            println!("strobe:metric filter_ms={:.4}", start.elapsed().as_secs_f64() * 1e3 / 6.0);
        }
        // Both panels must still resolve the same result after filtering
        // out hundreds of rows above and below it.
        let (query, key, url) = match kind {
            Panel::Bookmarks => ("0192", "b-193", "https://docs.test/guide/192"),
            _ => ("192", "h-https://history.test/visit/192", "https://history.test/visit/192"),
        };
        rt.update(|s, _| {
            s.find = TextEdit::new(query);
            assert!(s.refresh_panel());
        });
        rt.frame(1.0);
        rt.settle_all();
        rt.frame(1.1);
        let (x, y) = position(&rt, key);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.2);
        assert!(rt.state.panel.is_none());
        assert_eq!(rt.state.active_tab().unwrap().url, url);
    }
}

fn focus(rt: &Runtime<State>) -> Option<String> {
    rt.elements().into_iter().find(|e| e.focused && !e.exiting).and_then(|e| e.key)
}

fn press(rt: &mut Runtime<State>, time: &mut f64, key: rune::Key) {
    rt.key(rune::KeyEvent { key, mods: Default::default() });
    for _ in 0..5 {
        *time += 1.0 / 60.0;
        rt.frame(*time);
        rt.settle_all();
    }
}

#[test]
fn a_large_panel_builds_only_nearby_rows_without_losing_the_last_result() {
    let mut rt = panel_runtime(library(512), Panel::Bookmarks);
    let mounted = rt.elements().into_iter().filter(|e| e.role == "option").count();
    assert!((10..150).contains(&mounted), "mounted {mounted} rows");
    position(&rt, "b-1");
    rt.update(|_, tx| tx.scroll_into_view("b-512"));
    for i in 0..5 {
        rt.frame(1.0 + f64::from(i) / 60.0);
        rt.settle_all();
    }
    position(&rt, "b-512");
}

#[test]
fn arrows_from_search_reach_unmounted_results_and_skip_remove_buttons_and_headers() {
    use rune::Key;
    let mut rt = panel_runtime(library(192), Panel::Bookmarks);
    let mut time = 0.5;
    rt.update(|_, tx| tx.focus("panel-find", true));
    rt.frame(time);
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    for (key, target) in [(Key::Down, "b-1"), (Key::Down, "b-2"), (Key::End, "b-192"), (Key::Home, "b-1")] {
        press(&mut rt, &mut time, key);
        assert_eq!(focus(&rt).as_deref(), Some(target));
        position(&rt, target);
    }
    press(&mut rt, &mut time, Key::PageDown);
    assert_ne!(focus(&rt).as_deref(), Some("b-1"));
    rt.update(|_, tx| { tx.scroll_into_view("b-32"); tx.focus_when_shown("b-32", true); });
    rt.frame(time + 0.01);
    press(&mut rt, &mut time, Key::Down);
    assert_eq!(focus(&rt).as_deref(), Some("b-33"));
    press(&mut rt, &mut time, Key::Delete);
    assert!(!rt.state.store.as_ref().unwrap().is_bookmarked("https://docs.test/guide/32"));
    assert_eq!(focus(&rt).as_deref(), Some("b-34"));
    press(&mut rt, &mut time, Key::Enter);
    assert!(rt.state.panel.is_none());
    assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/guide/33");
}

#[test]
fn a_visible_row_from_a_previous_query_cannot_navigate_or_remove_a_different_page() {
    let mut rt = panel_runtime(library(32), Panel::Bookmarks);
    let (x, y) = position(&rt, "b-1");
    // The text input can change one frame before the next store refresh.
    rt.state.find = TextEdit::new("Article 0021");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert_eq!(rt.state.panel, Some(Panel::Bookmarks));
    assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/");
    assert_eq!(rt.state.store.as_ref().unwrap().bookmarks().len(), 32);
}

#[test]
fn a_second_key_before_layout_cannot_use_the_previous_collection() {
    use rune::{Key, KeyEvent};
    let mut rt = panel_runtime(library(20), Panel::Bookmarks);
    rt.update(|_, tx| tx.focus("b-2", true));
    rt.frame(1.0);
    assert_eq!(focus(&rt).as_deref(), Some("b-2"));
    // Rune can ask its last committed tree for type-ahead labels before
    // the view commits the shorter collection.
    rt.key(KeyEvent { key: Key::Delete, mods: Default::default() });
    rt.key(KeyEvent { key: Key::Text("z".into()), mods: Default::default() });
    rt.frame(1.1);
    assert_eq!(rt.state.store.as_ref().unwrap().bookmarks().len(), 19);
    assert_eq!(rt.state.panel, Some(Panel::Bookmarks));
}

#[test]
fn tab_visits_the_list_once_and_delete_returns_to_search_after_the_last_match() {
    use rune::Key;
    let mut rt = panel_runtime(library(80), Panel::Bookmarks);
    let mut time = 0.5;
    rt.update(|_, tx| tx.focus("panel-find", true));
    rt.frame(time);
    for next in ["panel-close", "b-1", "panel-find"] {
        press(&mut rt, &mut time, Key::Tab);
        assert_eq!(focus(&rt).as_deref(), Some(next));
    }
    press(&mut rt, &mut time, Key::Text("article 0067".into()));
    assert_eq!(rt.state.find.text, "article 0067");
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    rt.update(|s, tx| {
        assert!(s.refresh_panel());
        s.pages.align_search(tx);
    });
    rt.frame(time + 0.01);
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    press(&mut rt, &mut time, Key::Up);
    assert_eq!(focus(&rt).as_deref(), Some("b-68"));
    press(&mut rt, &mut time, Key::Delete);
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    assert!(!rt.state.store.as_ref().unwrap().is_bookmarked("https://docs.test/guide/67"));
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("No matches")));
}

#[test]
fn the_close_button_removes_just_its_own_page_even_when_another_has_focus() {
    for (kind, one, two, url) in [
        (Panel::Bookmarks, "b-1", "b-2", "https://docs.test/guide/1"),
        (Panel::History, "h-https://history.test/visit/0", "h-https://history.test/visit/1", "https://history.test/visit/1"),
    ] {
        let mut rt = panel_runtime(library(64), kind);
        rt.update(|_, tx| tx.focus(one, true));
        rt.frame(1.0);
        let (x, y) = position(&rt, two);
        rt.pointer_move(x, y);
        rt.frame(1.1);
        rt.settle_all();
        rt.frame(1.2);
        let (x, y) = position(&rt, &format!("remove-{two}"));
        rt.pointer_move(x, y);
        rt.frame(1.3);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.4);
        rt.settle_all();
        rt.frame(1.5);
        assert_eq!(rt.state.panel, Some(kind));
        assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/");
        let store = rt.state.store.as_ref().unwrap();
        if kind == Panel::Bookmarks {
            assert_eq!(store.bookmarks().len(), 63);
            assert!(!store.is_bookmarked(url));
        } else {
            let visits = store.history("", 300, None);
            assert_eq!(visits.len(), 299);
            assert!(visits.iter().all(|v| v.url != url));
        }
        position(&rt, one);
    }
}

#[test]
fn the_list_announces_page_positions_without_counting_its_group_headings() {
    let mut rt = panel_runtime(library(128), Panel::Bookmarks);
    let check = |rt: &Runtime<State>, name: &str, pos, count| {
        let tree = rt.accessibility_tree();
        let item = &tree.nodes.iter().find(|(_, node)| node.label() == Some(name)).expect("page label").1;
        // Rune's accessibility tree is zero-based; the Windows adapter adds one.
        assert_eq!(item.position_in_set().map(|i| i + 1), Some(pos));
        let list = &tree.nodes.iter().find(|(_, node)| node.label() == Some("Bookmarks")).expect("list label").1;
        assert_eq!(list.size_of_set(), Some(count));
        assert!(tree.nodes.iter().all(|(_, node)| {
            !node.label().is_some_and(|l| l.contains("Guides / Shelf")) || node.position_in_set().is_none()
        }));
    };
    check(&rt, "Article 0000", 1, 128);
    check(&rt, "Article 0001", 2, 128);
    rt.update(|s, tx| {
        s.find = TextEdit::new("sHeLf 002");
        assert!(s.refresh_panel());
        s.pages.align_search(tx);
    });
    rt.frame(0.25);
    rt.settle_all();
    rt.frame(0.5);
    check(&rt, "Article 0064", 1, 32);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Guides / Shelf 002")));
    assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some("Guides / Shelf 001")));
}

#[test]
fn searching_from_far_down_starts_at_the_first_match_and_a_fast_enter_uses_the_typed_query() {
    use rune::Key;
    let mut rt = panel_runtime(library(3600), Panel::Bookmarks);
    let mut time = 1.0;
    rt.update(|_, tx| tx.focus("panel-find", true));
    rt.frame(time);
    press(&mut rt, &mut time, Key::Up);
    assert_eq!(focus(&rt).as_deref(), Some("b-3600"));
    position(&rt, "b-3600");
    rt.update(|_, tx| tx.focus("panel-find", true));
    rt.frame(time + 0.01);
    press(&mut rt, &mut time, Key::Text("article 0".into()));
    rt.update(|s, tx| {
        assert!(s.refresh_panel());
        s.pages.align_search(tx);
    });
    time += 0.1;
    rt.frame(time);
    rt.settle_all();
    rt.frame(time + 0.01);
    position(&rt, "b-1");
    rt.key(rune::KeyEvent { key: Key::Text("967".into()), mods: Default::default() });
    press(&mut rt, &mut time, Key::Enter);
    assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/guide/967");
    assert!(rt.state.panel.is_none());
}

#[test]
fn stale_remove_press_is_ignored_during_a_filter_change() {
    let mut rt = panel_runtime(library(32), Panel::Bookmarks);
    let (x, y) = position(&rt, "b-1");
    rt.pointer_move(x, y);
    rt.frame(0.2);
    let (x, y) = position(&rt, "remove-b-1");
    rt.state.find = TextEdit::new("article 0021");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.3);
    assert_eq!(rt.state.panel, Some(Panel::Bookmarks));
    assert_eq!(rt.state.store.as_ref().unwrap().bookmarks().len(), 32);
}

#[test]
fn clearing_the_search_leaves_it_ready_for_typing() {
    use rune::Key;
    for kind in [Panel::Bookmarks, Panel::History, Panel::Downloads, Panel::Settings] {
        let mut rt = panel_runtime(library(16), kind);
        let mut time = 0.5;
        rt.update(|_, tx| tx.focus("panel-find", false));
        rt.frame(time);
        press(&mut rt, &mut time, Key::Text("visit".into()));
        rt.update(|s, tx| {
            s.refresh_panel();
            s.pages.align_search(tx);
        });
        rt.frame(time + 0.01);
        rt.update(|_, tx| tx.focus("panel-close", true));
        time += 0.1;
        rt.frame(time);
        let (x, y) = position(&rt, "panel-find-clear");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        time += 0.2;
        rt.frame(time);
        assert!(rt.state.find.text.is_empty());
        rt.update(|s, tx| {
            s.refresh_panel();
            s.pages.align_search(tx);
        });
        rt.frame(time + 0.01);
        press(&mut rt, &mut time, Key::Text("rust".into()));
        assert_eq!(rt.state.find.text, "rust", "{kind:?}");
        assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    }
}

#[test]
fn scrolling_a_focused_row_out_of_the_list_returns_to_search() {
    for kind in [Panel::Bookmarks, Panel::History] {
        let mut rt = panel_runtime(library(512), kind);
        let mut time = 0.5;
        rt.update(|_, tx| tx.focus("panel-find", true));
        rt.frame(time);
        press(&mut rt, &mut time, rune::Key::Down);
        let first = if kind == Panel::Bookmarks { "b-1" } else { "h-https://history.test/visit/0" };
        assert_eq!(focus(&rt).as_deref(), Some(first));
        let body = format!("panel-body-{kind:?}");
        rt.update(|_, tx| tx.scroll_to_instant(&body, 0.0, 5800.0));
        for i in 1..=5 {
            rt.frame(time + f64::from(i) / 60.0);
            rt.settle_all();
        }
        assert!(rt.scroll_offset_f64(&body).unwrap().1 > 4500.0);
        assert_eq!(focus(&rt).as_deref(), Some("panel-find"), "{kind:?}");
    }
}

#[test]
fn results_open_in_the_current_privacy_mode_and_follow_new_regular_visits() {
    use exo_webview::{Event, TabId};
    for private in [false, true] {
        let mut s = library(64);
        if private { s.new_private_tab(); }
        let mut rt = panel_runtime(s, Panel::History);
        rt.update(|_, tx| tx.focus("panel-find", false));
        rt.frame(0.5);
        let mut time = 0.5;
        press(&mut rt, &mut time, rune::Key::Text("visit 192".into()));
        press(&mut rt, &mut time, rune::Key::Enter);
        let tab = rt.state.active_tab().unwrap();
        assert_eq!(tab.url, "https://history.test/visit/192");
        assert_eq!(tab.private, private);
        assert!(rt.state.panel.is_none());

        let id = TabId(5678);
        let space = rt.state.space_mut();
        space.tabs[space.active].page = Some(id);
        rt.state.open_panel(Panel::History);
        rt.state.find = TextEdit::new("late");
        assert!(rt.state.refresh_panel());
        assert!(!rt.state.refresh_panel());
        let url = "https://docs.test/late";
        rt.state.apply(Event::Url { tab: id, url: url.into() });
        rt.state.apply(Event::Navigated { tab: id, ok: true, url: url.into() });
        assert_eq!(rt.state.refresh_panel(), !private);
        rt.state.apply(Event::Title { tab: id, title: "Late title".to_owned() });
        assert_eq!(rt.state.refresh_panel(), !private);
        let matches = rt.state.store.as_ref().unwrap().history("late", 10, None);
        assert_eq!(matches.len(), usize::from(!private));
        if !private { assert_eq!(matches[0].title, "Late title"); }
    }
}

#[test]
fn opening_a_result_gives_the_destination_the_keys_when_its_controller_arrives() {
    for via_search in [false, true] {
        let mut rt = panel_runtime(library(64), Panel::Bookmarks);
        let mut time = 0.5;
        rt.update(|_, tx| tx.focus("panel-find", false));
        rt.frame(time);
        if via_search {
            press(&mut rt, &mut time, rune::Key::Text("article 0000".into()));
            press(&mut rt, &mut time, rune::Key::Enter);
        } else {
            let (x, y) = position(&rt, "b-1");
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0);
        }
        let tab = rt.state.active_tab().unwrap();
        assert_eq!(tab.url, "https://docs.test/guide/0");
        assert_eq!(rt.state.focus_when_made, Some(tab.key), "via search: {via_search}");
        assert!(focus(&rt).is_none());
    }
}

#[test]
fn enter_immediately_after_up_opens_the_requested_last_match() {
    use rune::{Key, KeyEvent};
    let mut rt = panel_runtime(library(256), Panel::Bookmarks);
    rt.update(|s, tx| {
        s.find = TextEdit::new("article 0");
        assert!(s.refresh_panel());
        tx.focus("panel-find", true);
    });
    rt.frame(0.5);
    rt.settle_all();
    rt.frame(0.6);
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    assert!(rt.presented("b-256").is_none());
    for key in [Key::Up, Key::Enter] { rt.key(KeyEvent { key, mods: Default::default() }); }
    for i in 0..6 { rt.frame(0.75 + i as f64 / 60.0); }
    assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/guide/255");
    assert!(rt.state.panel.is_none());
}

#[test]
fn a_background_title_event_in_the_same_poll_does_not_disable_history() {
    use exo_webview::{Event, TabId};
    let mut s = library(32);
    let tab = TabId(51);
    s.space_mut().tabs[0].page = Some(tab);
    let mut rt = panel_runtime(s, Panel::History);
    let (x, y) = position(&rt, "h-https://history.test/visit/0");
    rt.update(|s, tx| {
        s.inbox.borrow_mut().push_back(Event::Title { tab, title: "Background".into() });
        crate::poll(s, 0.0, tx);
        assert!(!s.panel_dirty, "the new frame needs the latest history");
    });
    rt.frame(0.7);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.8);
    assert_eq!(rt.state.active_tab().unwrap().url, "https://history.test/visit/0");
}

#[test]
fn replacing_an_empty_search_and_immediately_pressing_up_enter_opens_the_last_match() {
    use rune::{Key, KeyEvent};
    let mut rt = panel_runtime(library(256), Panel::Bookmarks);
    rt.update(|s, tx| {
        s.find = TextEdit::new("no such title");
        assert!(s.refresh_panel());
        s.pages.align_search(tx);
        tx.focus("panel-find", true);
    });
    rt.frame(0.5);
    rt.settle_all();
    rt.frame(0.6);
    assert!(rt.presented("b-256").is_none());
    rt.update(|s, _| s.find.set_selection(s.find.text.len(), 0));
    rt.frame(0.7);
    for key in [Key::Text("article 0".into()), Key::Up, Key::Enter] {
        rt.key(KeyEvent { key, mods: Default::default() });
    }
    for i in 0..6 { rt.frame(0.75 + i as f64 / 60.0); }
    assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/guide/255");
    assert!(rt.state.panel.is_none());
}

#[test]
fn a_stale_button_only_acts_if_its_bookmark_still_matches_the_same_query() {
    for removed in [false, true] {
        let mut rt = panel_runtime(library(48), Panel::Bookmarks);
        let (x, y) = position(&rt, "b-2");
        // A mutation changes the row at this offset in either case.
        rt.state.remove_bookmark(if removed { 2 } else { 1 });
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.45);
        if removed {
            assert_eq!(rt.state.panel, Some(Panel::Bookmarks));
            assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/");
        } else {
            assert!(rt.state.panel.is_none());
            assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/guide/1");
        }
    }
}

#[test]
fn a_folder_heading_stays_readable_and_blocks_the_scrolled_row_under_it() {
    let mut rt = panel_runtime(library(192), Panel::Bookmarks);
    let ([x, y, w, _], _) = rt.presented("panel-body-Bookmarks").unwrap();
    rt.update(|_, tx| tx.scroll_to_instant("panel-body-Bookmarks", 0.0, 2600.0));
    for i in 1..=5 {
        rt.frame(f64::from(i) / 60.0);
        rt.settle_all();
    }
    let ([_, top, _, height], _) = rt.presented("section-b-33").expect("current folder");
    assert!((top - y).abs() <= 1.0, "header at {top}, list starts at {y}");
    let (x, y) = (x + w / 2.0, top + height / 2.0);
    rt.pointer_move(x, y);
    rt.frame(0.4);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.5);
    assert_eq!(rt.state.panel, Some(Panel::Bookmarks));
    assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/");
    let before = rt.scroll_offset_f64("panel-body-Bookmarks").unwrap().1;
    rt.wheel(x, y, -300.0);
    for i in 1..=5 {
        rt.frame(0.5 + f64::from(i) / 60.0);
        rt.settle_all();
    }
    assert!((rt.scroll_offset_f64("panel-body-Bookmarks").unwrap().1 - before).abs() > 30.0);
}

#[test]
fn paging_up_and_down_keeps_the_focused_page_clear_of_the_section_heading() {
    use rune::Key;
    let mut rt = panel_runtime(library(320), Panel::Bookmarks);
    let mut time = 0.5;
    rt.update(|_, tx| tx.focus("panel-find", true));
    rt.frame(time);
    let ([_, top, _, height], _) = rt.presented("panel-body-Bookmarks").unwrap();
    for key in [Key::Up, Key::PageUp, Key::PageUp, Key::Up, Key::PageDown, Key::Home] {
        press(&mut rt, &mut time, key.clone());
        let current = focus(&rt).unwrap();
        assert!(current.starts_with("b-"), "{current}");
        let ([_, y, _, h], _) = rt.presented(&current).unwrap();
        let bottom = top + height;
        assert!(y >= top + 35.0 && y + h <= bottom + 1.0, "{key:?} put {current} at {y}..{}, viewport {top}..{bottom}", y+h);
    }
}

fn long_history(count: usize) -> State {
    let mut s = State::from_session(None, Default::default());
    s.go("https://docs.test/");
    let mut store = exo_store::Store::open_in_memory();
    let visits: Vec<_> = (0..count).rev().map(|i| exo_import::Visit {
        title: format!("{} chapter {i:04}", if i % 2 == 0 { "Even" } else { "Odd" }),
        url: format!("https://library.test/{i:04}"),
        visits: 1,
        // A whole page of results can have the same timestamp. Break the
        // ties in URL order regardless of insertion order.
        last_visit_unix: 1_750_000_000 - (i / 957) as i64 * 86400,
    }).collect();
    assert_eq!(store.import_history(&visits), count);
    s.store = Some(store);
    s
}

fn find_history(rt: &mut Runtime<State>, time: &mut f64, query: &str) {
    rt.update(|s, tx| {
        s.find = TextEdit::new(query);
        s.refresh_panel();
        s.pages.align_search(tx);
        tx.focus("panel-find", true);
    });
    *time += 0.1;
    rt.frame(*time);
    rt.settle_all();
    rt.frame(*time + 0.01);
}

#[test]
fn end_and_search_up_reach_the_oldest_matching_visit_and_announce_its_position() {
    use rune::Key;
    let mut rt = panel_runtime(long_history(1283), Panel::History);
    let mut time = 0.5;
    for (query, last, name, count) in [
        ("", "h-https://library.test/1282", "Even chapter 1282", 1283),
        ("odd chapter", "h-https://library.test/1281", "Odd chapter 1281", 641),
    ] {
        find_history(&mut rt, &mut time, query);
        if query.is_empty() {
            press(&mut rt, &mut time, Key::Down);
            press(&mut rt, &mut time, Key::End);
        } else {
            press(&mut rt, &mut time, Key::Up);
        }
        assert_eq!(focus(&rt).as_deref(), Some(last));
        position(&rt, last);
        let tree = rt.accessibility_tree();
        let item = &tree.nodes.iter().find(|(_, node)| node.label() == Some(name)).unwrap().1;
        assert_eq!(item.position_in_set().map(|i| i + 1), Some(count));
        let list = &tree.nodes.iter().find(|(_, node)| node.label() == Some("History")).unwrap().1;
        assert_eq!(list.size_of_set(), Some(count));
        assert!(rt.elements().iter().filter(|e| e.role == "option").count() < 150);
        press(&mut rt, &mut time, Key::Home);
        let first = if query.is_empty() { "h-https://library.test/0000" } else { "h-https://library.test/0001" };
        assert_eq!(focus(&rt).as_deref(), Some(first));
    }
}

#[test]
fn scrolling_history_crosses_tied_pages_and_keeps_delete_on_the_next_match() {
    use rune::Key;
    let mut rt = panel_runtime(long_history(1283), Panel::History);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "chapter");
    press(&mut rt, &mut time, Key::Down);
    for _ in 0..25 { press(&mut rt, &mut time, Key::PageDown); }
    let row: usize = focus(&rt).unwrap().strip_prefix("h-https://library.test/").unwrap().parse().unwrap();
    assert!((300..956).contains(&row), "stopped on {row}");
    let url = format!("https://library.test/{row:04}");
    press(&mut rt, &mut time, Key::Delete);
    assert!(rt.state.store.as_ref().unwrap().history(&url, 1, None).is_empty());
    let next = format!("h-https://library.test/{:04}", row + 1);
    assert_eq!(focus(&rt), Some(next.clone()));
    position(&rt, &next);
    press(&mut rt, &mut time, Key::End);
    assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/1282"));
    press(&mut rt, &mut time, Key::Delete);
    assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/1281"));
    press(&mut rt, &mut time, Key::Enter);
    assert_eq!(rt.state.active_tab().unwrap().url, "https://library.test/1281");
}

#[test]
fn history_keeps_the_focused_oldest_result_when_a_new_page_visits() {
    use rune::Key;
    let mut rt = panel_runtime(long_history(619), Panel::History);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "");
    press(&mut rt, &mut time, Key::Up);
    let oldest = "h-https://library.test/0618";
    assert_eq!(focus(&rt).as_deref(), Some(oldest));
    rt.update(|s, tx| {
        s.store.as_mut().unwrap().record_visit("https://new.test/", "New", 1_850_000_000);
        s.panel_dirty = true;
        assert!(s.refresh_panel());
        s.pages.align_search(tx);
    });
    for i in 1..=6 {
        rt.frame(time + f64::from(i) / 60.0);
        rt.settle_all();
    }
    assert_eq!(focus(&rt).as_deref(), Some(oldest));
    position(&rt, oldest);
    press(&mut rt, &mut time, Key::Enter);
    assert_eq!(rt.state.active_tab().unwrap().url, "https://library.test/0618");
}

#[test]
fn unvisited_history_is_never_reported_as_truncated_and_a_changed_query_cannot_extend_it() {
    let mut rt = panel_runtime(long_history(1275), Panel::History);
    let mut time = 0.5;
    let tree = rt.accessibility_tree();
    let list = &tree.nodes.iter().find(|(_, node)| node.label() == Some("History")).unwrap().1;
    assert!(list.size_of_set().is_none_or(|n| n == 1275));
    let body = "panel-body-History";
    rt.update(|_, tx| tx.scroll_to_instant(body, 0.0, 14_600.0));
    for _ in 0..5 {
        time += 1.0 / 60.0;
        rt.frame(time);
        rt.settle_all();
    }
    assert!(rt.scroll_offset_f64(body).unwrap().1 > 13_800.0);
    let headings = rt.elements().iter().filter(|e| !e.exiting && e.role == "heading").count();
    assert_eq!(headings, 1, "a batch boundary repeated the day heading");
    find_history(&mut rt, &mut time, "even chapter 1254");
    assert!(rt.scroll_offset_f64(body).unwrap().1 < 1.0);
    press(&mut rt, &mut time, rune::Key::Up);
    assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/1254"));
    press(&mut rt, &mut time, rune::Key::Delete);
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("No matches")));
    find_history(&mut rt, &mut time, "");
    press(&mut rt, &mut time, rune::Key::Down);
    assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/0000"));
}

/// The importer's full allowance, with many visits sharing a timestamp.
/// Time just the interaction. Verify the actual keys, query and destinations.
#[test]
#[ignore = "Strobe history workload; run the optimized test binary with --ignored --nocapture"]
fn imported_history_navigation() {
    use rune::Key;
    let mut rt = panel_runtime(long_history(20_000), Panel::History);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "");
    press(&mut rt, &mut time, Key::Down);
    assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/0000"));
    let start = Instant::now();
    press(&mut rt, &mut time, Key::End);
    let end = start.elapsed();
    let oldest = "h-https://library.test/19999";
    assert_eq!(focus(&rt).as_deref(), Some(oldest));
    position(&rt, oldest);
    let start = Instant::now();
    rt.update(|s, tx| {
        s.forget_page("https://library.test/0005");
        assert!(s.refresh_panel());
        s.pages.align_search(tx);
    });
    for _ in 0..5 {
        time += 1.0 / 60.0;
        rt.frame(time);
        rt.settle_all();
    }
    let change = start.elapsed();
    assert_eq!(focus(&rt).as_deref(), Some(oldest));
    let start = Instant::now();
    press(&mut rt, &mut time, Key::Home);
    let home = start.elapsed();
    assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/0000"));
    let start = Instant::now();
    find_history(&mut rt, &mut time, "Odd chapter 19999");
    let filter = start.elapsed();
    press(&mut rt, &mut time, Key::Enter);
    assert_eq!(rt.state.active_tab().unwrap().url, "https://library.test/19999");
    for (name, elapsed) in [("end", end), ("home", home), ("update", change), ("search", filter)] {
        println!("strobe:metric history_{name}_ms={:.4}", elapsed.as_secs_f64() * 1e3);
    }
}

#[test]
fn deleting_a_late_result_after_legacy_login_duplicates_keeps_the_next_visible_page() {
    use rune::Key;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("exo-history-logins-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    {
        let mut s = State::from_session(None, Default::default());
        s.go("https://docs.test/");
        let store = exo_store::Store::open(&dir).unwrap();
        // Older profiles could contain many credentials for one destination.
        // Leave one distinct result missing from the first 300. Filling
        // that slot must keep the rest of the second batch (including 425).
        let db = rusqlite::Connection::open(dir.join("exo.sqlite")).unwrap();
        db.execute_batch(
            "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<120)
             INSERT INTO history(url,url_lower,title,visit_count,last_visit)
             SELECT printf('https://old%03d:private@example.test/',i), '', 'Imported',1,100 FROM n;
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<900)
             INSERT INTO history(url,url_lower,title,visit_count,last_visit)
             SELECT printf('https://example.test/%04d',i), '', printf('Guide %04d',i),1,CASE WHEN i<=298 THEN 110 ELSE 90 END FROM n;",
        ).unwrap();
        drop(db);
        s.store = Some(store);
        let mut rt = panel_runtime(s, Panel::History);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, "");
        for offset in [8_200.0, 14_200.0] {
            rt.update(|_, tx| tx.scroll_to_instant("panel-body-History", 0.0, offset));
            for _ in 0..5 {
                time += 1.0 / 60.0;
                rt.frame(time);
                rt.settle_all();
            }
        }
        let at = 425;
        let key = "h-https://example.test/0425";
        rt.update(|_, tx| {
            tx.scroll_into_view(key);
            tx.focus_when_shown(key, true);
        });
        for _ in 0..5 {
            time += 1.0 / 60.0;
            rt.frame(time);
            rt.settle_all();
        }
        assert_eq!(focus(&rt).as_deref(), Some(key));
        for i in 1..=2 {
            press(&mut rt, &mut time, Key::Delete);
            assert_eq!(focus(&rt), Some(format!("h-https://example.test/{:04}", at + i)));
        }
        assert_eq!(rt.state.panel, Some(Panel::History));
        let store = rt.state.store.as_ref().unwrap();
        assert!(!store.history(&format!("/{:04}", at - 1), 1, None).is_empty());
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn scrolling_back_from_end_keeps_the_same_visible_visit_and_global_position() {
    use rune::Key;
    for (query, near, older_pos, total) in [("", 1001, 1002, 1283), ("odd", 721, 361, 641)] {
        let mut rt = panel_runtime(long_history(1283), Panel::History);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, query);
        press(&mut rt, &mut time, Key::Up);
        let key = format!("h-https://library.test/{near:04}");
        rt.update(|_, tx| {
            tx.scroll_into_view(&key);
            tx.focus_when_shown(&key, true);
        });
        for _ in 0..8 {
            time += 1.0 / 60.0;
            rt.frame(time);
            rt.settle_all();
        }
        assert_eq!(focus(&rt).as_deref(), Some(key.as_str()));
        position(&rt, &key);
        let tree = rt.accessibility_tree();
        let title = format!("Odd chapter {near:04}");
        let item = &tree.nodes.iter().find(|(_, n)| n.label() == Some(&title)).unwrap().1;
        assert_eq!(item.position_in_set().map(|i| i + 1), Some(older_pos));
        assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some("History") && n.size_of_set() == Some(total)));
        for _ in 0..2 { press(&mut rt, &mut time, Key::PageUp); }
        let at: usize = focus(&rt).unwrap().strip_prefix("h-https://library.test/").unwrap().parse().unwrap();
        assert!(at < if query.is_empty() { 983 } else { 683 }, "stopped at {at}");
        press(&mut rt, &mut time, Key::Delete);
        let next = at + if query.is_empty() { 1 } else { 2 };
        assert_eq!(focus(&rt), Some(format!("h-https://library.test/{next:04}")));
        press(&mut rt, &mut time, Key::Home);
        assert_eq!(focus(&rt).as_deref(), Some(if query.is_empty() { "h-https://library.test/0000" } else { "h-https://library.test/0001" }));
    }
}

#[test]
fn jumping_between_both_ends_never_activates_the_wrong_result() {
    use rune::{Key, KeyEvent};
    for end in [false, true] {
        let mut rt = panel_runtime(long_history(1501), Panel::History);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, "odd");
        press(&mut rt, &mut time, if end { Key::Down } else { Key::Up });
        for key in [if end { Key::End } else { Key::Home }, Key::Enter] {
            rt.key(KeyEvent { key, mods: Default::default() });
        }
        for i in 1..=6 { rt.frame(time + f64::from(i) / 60.0); }
        let expected = if end { "https://library.test/1499" } else { "https://library.test/0001" };
        assert_eq!(rt.state.active_tab().unwrap().url, expected);
        assert!(rt.state.panel.is_none());
    }
}

#[test]
fn a_filtered_history_jump_from_the_search_field_can_activate_immediately() {
    use rune::{Key, KeyEvent};
    let mut rt = panel_runtime(long_history(1501), Panel::History);
    rt.update(|_, tx| tx.focus("panel-find", true));
    rt.frame(0.5);
    for key in [Key::Text("odd".into()), Key::Up, Key::Enter] {
        rt.key(KeyEvent { key, mods: Default::default() });
    }
    for i in 1..=6 { rt.frame(0.5 + f64::from(i) / 60.0); }
    assert_eq!(rt.state.active_tab().unwrap().url, "https://library.test/1499");
    assert!(rt.state.panel.is_none());
}

#[test]
fn jumping_into_a_large_history_only_lays_out_the_requested_end() {
    use rune::Key;
    let mut rt = panel_runtime(long_history(4200), Panel::History);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "");
    press(&mut rt, &mut time, Key::Down);
    for _ in 0..2 {
        press(&mut rt, &mut time, Key::End);
        assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/4199"));
        let offset = rt.scroll_offset_f64("panel-body-History").unwrap().1;
        assert!((12_000.0..18_000.0).contains(&offset), "eagerly expanded to {offset}");
        press(&mut rt, &mut time, Key::Home);
        assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/0000"));
        assert!(rt.scroll_offset_f64("panel-body-History").unwrap().1 < 1.0);
    }
}

#[test]
fn revisiting_the_focused_history_destination_keeps_keyboard_actions_on_it() {
    use rune::Key;
    for (query, action, in_flight) in [("", Key::Enter, false), ("odd", Key::Delete, false), ("odd", Key::Enter, true)] {
        let mut rt = panel_runtime(long_history(1500), Panel::History);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, query);
        press(&mut rt, &mut time, Key::Up);
        let oldest = "h-https://library.test/1499";
        let url = "https://library.test/1499";
        assert_eq!(focus(&rt).as_deref(), Some(oldest));
        rt.update(|s, tx| {
            let store = s.store.as_mut().unwrap();
            store.record_visit(url, "Odd chapter revisited", 1_850_000_000);
            s.panel_dirty = true;
            if !in_flight {
                assert!(s.refresh_panel());
                s.pages.align_search(tx);
            }
        });
        if !in_flight {
            for _ in 0..6 {
                time += 1.0 / 60.0;
                rt.frame(time);
                rt.settle_all();
            }
            assert_eq!(focus(&rt).as_deref(), Some(oldest));
            position(&rt, oldest);
        }
        let delete = action == Key::Delete;
        press(&mut rt, &mut time, action);
        if delete {
            assert_eq!(focus(&rt).as_deref(), Some("h-https://library.test/0001"));
            assert!(rt.state.store.as_ref().unwrap().history("1499", 1, None).is_empty());
        } else {
            assert!(rt.state.panel.is_none());
            assert_eq!(rt.state.active_tab().unwrap().url, url);
        }
    }
}

#[test]
fn deleting_a_revisited_middle_result_keeps_the_next_destination() {
    use rune::Key;
    let mut rt = panel_runtime(long_history(1500), Panel::History);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "");
    press(&mut rt, &mut time, Key::Up);
    let key = "h-https://library.test/1499";
    rt.update(|s, tx| {
        // Move from the oldest end into the middle, after row 956.
        s.store.as_mut().unwrap().record_visit("https://library.test/1499", "Moved", 1_750_000_000);
        s.panel_dirty = true;
        assert!(s.refresh_panel());
        s.pages.align_search(tx);
    });
    for _ in 0..6 {
        time += 1.0 / 60.0;
        rt.frame(time);
        rt.settle_all();
    }
    assert_eq!(focus(&rt).as_deref(), Some(key));
    position(&rt, key);
    for next in [957, 958] {
        press(&mut rt, &mut time, Key::Delete);
        assert_eq!(focus(&rt), Some(format!("h-https://library.test/{next:04}")));
    }
}

#[test]
fn repeated_reverse_scrolling_keeps_dates_and_positions_and_clears_old_rows() {
    use rune::Key;
    for (query, last, stride) in [("", 2921, 1), ("odd", 2921, 2)] {
        let mut rt = panel_runtime(long_history(2922), Panel::History);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, query);
        press(&mut rt, &mut time, Key::Up);
        for page in 1..=4 {
            let row = last - stride * (300 * page - 15);
            let key = format!("h-https://library.test/{row:04}");
            rt.update(|_, tx| {
                tx.scroll_into_view(&key);
                tx.focus_when_shown(&key, true);
            });
            for _ in 0..5 {
                time += 1.0 / 60.0;
                rt.frame(time);
                rt.settle_all();
            }
            assert_eq!(focus(&rt).as_deref(), Some(key.as_str()), "{query} page {page}");
            position(&rt, &key);
            let tree = rt.accessibility_tree();
            let title = format!("{} chapter {row:04}", if row % 2 == 0 { "Even" } else { "Odd" });
            let item = &tree.nodes.iter().find(|(_, n)| n.label() == Some(&title)).unwrap().1;
            assert_eq!(item.position_in_set(), Some(row / stride));
        }
        rt.update(|s, tx| {
            s.store.as_mut().unwrap().forget_all_history().unwrap();
            s.panel_dirty = true;
            s.refresh_panel();
            s.pages.align_search(tx);
        });
        for _ in 0..6 {
            time += 1.0 / 60.0;
            rt.frame(time);
            rt.settle_all();
        }
        assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
        assert!(!rt.elements().iter().any(|e| !e.exiting && e.role == "option"));
        press(&mut rt, &mut time, Key::Enter);
        assert_eq!(rt.state.panel, Some(Panel::History));
    }
}

#[test]
fn an_external_history_erase_invalidates_both_directions_and_pending_activation() {
    use rune::Key;
    for (from_end, scroll) in [(true, true), (false, true), (true, false)] {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("exo-history-stamp-{}-{stamp}", std::process::id()));
        {
            let mut s = State::from_session(None, Default::default());
            s.go("https://docs.test/");
            let mut store = exo_store::Store::open(&dir).unwrap();
            let rows: Vec<_> = (0..600).map(|n| exo_import::Visit {
                title: format!("Page {n:03}"), url: format!("https://history.test/{n:03}"),
                visits: 1, last_visit_unix: 42,
            }).collect();
            assert_eq!(store.import_history(&rows), 600);
            let mut writer = exo_store::Store::open(&dir).unwrap();
            s.store = Some(store);
            let mut rt = panel_runtime(s, Panel::History);
            let mut time = 0.5;
            find_history(&mut rt, &mut time, "");
            press(&mut rt, &mut time, if from_end { Key::Up } else { Key::Down });
            let removed = if from_end { "https://history.test/599" } else { "https://history.test/000" };
            assert_eq!(focus(&rt), Some(format!("h-{removed}")));
            writer.forget_url(removed).unwrap();
            if scroll {
                let before = if from_end { 312 } else { 287 };
                let key = format!("h-https://history.test/{before:03}");
                rt.update(|_, tx| {
                    tx.scroll_into_view(&key);
                    tx.focus_when_shown(&key, true);
                });
                for _ in 0..8 {
                    time += 1.0 / 60.0;
                    rt.frame(time);
                    rt.settle_all();
                }
                let tree = rt.accessibility_tree();
                let list = &tree.nodes.iter().find(|(_, n)| n.label() == Some("History")).unwrap().1;
                assert_eq!(list.size_of_set(), Some(599));
                assert_eq!(focus(&rt).as_deref(), Some(key.as_str()));
                press(&mut rt, &mut time, if from_end { Key::End } else { Key::Home });
                let expected = if from_end { "h-https://history.test/598" } else { "h-https://history.test/001" };
                assert_eq!(focus(&rt).as_deref(), Some(expected));
            } else {
                press(&mut rt, &mut time, Key::Enter);
                assert_eq!(rt.state.panel, Some(Panel::History));
                assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_fully_loaded_history_also_refreshes_on_scroll_after_a_clear() {
    let mut rt = panel_runtime(long_history(112), Panel::History);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "");
    rt.update(|s, tx| {
        // A writer outside the UI didn't set panel_dirty.
        s.store.as_mut().unwrap().forget_all_history().unwrap();
        tx.scroll_to_instant("panel-body-History", 0.0, 2400.0);
    });
    for _ in 0..6 {
        time += 1.0 / 60.0;
        rt.frame(time);
        rt.settle_all();
    }
    assert!(!rt.elements().iter().any(|e| !e.exiting && e.role == "option"));
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("No history yet")));
}

#[test]
fn a_fast_scroll_paints_all_visible_results_including_the_clipped_edges() {
    for kind in [Panel::History, Panel::Bookmarks] {
        // This history fits in one batch and shares a date. Bookmarks
        // have one folder every 32 rows, including at the scroll targets.
        let (s, rows, group) = if kind == Panel::History { (long_history(300), 300, 300) }
            else { (library(320), 320, 32) };
        let mut rt = panel_runtime(s, kind);
        let body = format!("panel-body-{kind:?}");
        let key = |i| if kind == Panel::History { format!("h-https://library.test/{i:04}") }
            else { format!("b-{}", i + 1) };
        let ([_, top, _, viewport], _) = rt.presented(&body).unwrap();
        let ([_, y, _, height], _) = rt.presented(&key(0)).unwrap();
        let dy = rt.presented(&key(1)).unwrap().0[1] - y;
        let header = y - top;
        assert!(dy > height && height > 0.0 && header > 0.0);
        let mut clipped = (false, false);
        let mut time = 0.5;
        for offset in [157.0, 1849.0, 13_830.0, 5017.0, 9314.0, 1175.0, 0.0] {
            rt.update(|_, tx| tx.scroll_to_instant(body.clone(), 0.0, offset));
            rt.frame(time);
            time += 1.0 / 60.0;
            let at = rt.scroll_offset_f64(&body).unwrap().1 as f32;
            assert!((at - offset).abs() < 0.5, "at {at} for {offset}");
            let mut checked = 0;
            for i in 0..rows {
                let expected = y + i as f32 * dy + (i / group) as f32 * header - at;
                // Include rows underneath the sticky heading as it moves.
                if expected + height <= top || expected >= top + viewport { continue }
                let row = key(i);
                let ([_, shown, _, h], _) = rt.presented(&row).unwrap_or_else(|| panic!("missing {row} at {at}"));
                assert!((shown - expected).abs() < 0.5 && (h - height).abs() < 0.5,
                    "{row} at {shown} instead of {expected}, height {h} instead of {height}");
                checked += 1;
                clipped.0 |= expected + height / 2.0 < top;
                clipped.1 |= expected + height / 2.0 >= top + viewport;
            }
            assert!(checked > 10);
        }
        assert_eq!(clipped, (true, true), "{kind:?}");
    }
}

fn download_library(count: usize) -> State {
    let mut s = State::from_session(None, Default::default());
    s.go("https://docs.test/");
    let mut store = exo_store::Store::open_in_memory();
    let root = std::env::temp_dir().join(format!("exo-moved-files-{}", std::process::id()));
    assert!(!root.exists());
    for i in 1..=count {
        let name = format!("Report-{i:05}.txt");
        let id = store.record_download(&exo_store::DownloadEntry {
            id: 0, url: format!("https://files.test/guide/{i}/{name}"),
            path: root.join(&name).to_string_lossy().into_owned(), mime: "text/plain".into(),
            total_bytes: 8200, received_bytes: 8200, started_unix: 1_750_000_000 + (i / 6) as i64,
            state: exo_store::DownloadState::Completed,
        });
        assert_eq!(id, i as i64);
    }
    s.store = Some(store);
    s
}

fn visible_downloads_ready(rt: &Runtime<State>) -> bool {
    let ([_, top, _, viewport], _) = rt.presented("panel-body-Downloads").unwrap();
    let ([_, start, _, height], _) = rt.presented("d-2048").unwrap();
    let stride = rt.presented("d-2047").unwrap().0[1] - start;
    assert!(stride >= height && height > 0.0 && (start - top).abs() < 0.5);
    let elements = rt.elements();
    let mut checked = 0;
    for i in 0..200 {
        let y = start + i as f32 * stride;
        if y >= top + viewport { break }
        let id = 2048 - i;
        let key = format!("d-{id}");
        let ([_, shown, _, h], _) = rt.presented(&key).unwrap_or_else(|| panic!("missing {key}"));
        assert!((shown - y).abs() < 0.5 && (height - h).abs() < 0.5);
        let has = |text: &str| elements.iter().any(|e| {
            !e.exiting && e.text.as_deref() == Some(text) && (shown..shown + h).contains(&(e.rect[1] + e.rect[3] * 0.5))
        });
        assert!(has(&format!("Report-{id:05}.txt")), "wrong file for {key}");
        if !has("Moved or deleted") { return false }
        checked += 1;
    }
    assert!(checked > 10);
    true
}

/// Keep the real Downloads view, database, search and removal path in
/// the measurement. No downloaded file is created or launched.
#[test]
#[ignore = "Strobe downloads workload; run the optimized test binary with --ignored --nocapture"]
fn downloads_panel() {
    // Warm the runtime and text engine in a different panel. Time
    // switching to Downloads through its first frame, including the DB read.
    let mut rt = panel_runtime(download_library(2048), Panel::Bookmarks);
    let start = Instant::now();
    rt.update(|s, _| {
        s.open_panel(Panel::Downloads);
        assert!(s.refresh_panel());
    });
    rt.frame(0.1);
    let layout = start.elapsed();
    position(&rt, "d-2048");
    position(&rt, "d-2047");
    rt.settle_all();

    // File checks performed by rendering count in each frame. Only any
    // remaining wait and the status assertions are outside the timers.
    let mut time = 0.25;
    while !visible_downloads_ready(&rt) {
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "missing file status");
        std::thread::yield_now();
        rt.update(|s, _| { s.refresh_panel(); });
        rt.frame(time);
        time += 1.0 / 60.0;
    }
    let points = [position(&rt, "d-2048"), position(&rt, "d-2047")];
    let mut elapsed = std::time::Duration::ZERO;
    for i in 0..14 {
        let (x, y) = points[i % 2];
        let start = Instant::now();
        rt.pointer_move(x, y);
        time += 1.0 / 60.0;
        rt.frame(time);
        if i >= 2 { elapsed += start.elapsed(); }
        assert_eq!(position(&rt, ["d-2048", "d-2047"][i % 2]), (x, y));
    }
    let start = Instant::now();
    for query in ["files.test", "guide", "Report-0", "0004", "report-00042", ""] {
        rt.state.find = TextEdit::new(query);
        assert!(rt.state.refresh_panel());
    }
    let filter = start.elapsed();
    rt.update(|s, _| {
        s.find = TextEdit::new("REPORT-00042");
        assert!(s.refresh_panel());
    });
    rt.frame(time + 0.1);
    rt.settle_all();
    rt.frame(time + 0.2);
    let (x, y) = position(&rt, "d-42");
    rt.pointer_move(x, y);
    rt.frame(time + 0.3);
    let (x, y) = position(&rt, "forget-42");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(time + 0.4);
    let rows = rt.state.store.as_ref().unwrap().downloads(2048);
    assert_eq!(rows.len(), 2047);
    assert!(!rows.iter().any(|d| d.id == 42));
    println!("strobe:metric downloads_first_frame_ms={:.4}", layout.as_secs_f64() * 1e3);
    println!("strobe:metric downloads_frame_ms={:.4}", elapsed.as_secs_f64() * 1e3 / 12.0);
    println!("strobe:metric downloads_filter_ms={:.4}", filter.as_secs_f64() * 1e3 / 6.0);
}

#[test]
fn jumping_between_history_windows_paints_the_requested_edge_on_the_first_frame() {
    use rune::{Key, KeyEvent};
    for query in ["", "odd"] {
        let mut rt = panel_runtime(long_history(4200), Panel::History);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, query);
        press(&mut rt, &mut time, Key::Down);
        let newest = if query.is_empty() { "h-https://library.test/0000" } else { "h-https://library.test/0001" };
        let oldest = "h-https://library.test/4199";
        for (key, expected) in [(Key::End, oldest), (Key::Home, newest), (Key::End, oldest), (Key::Home, newest)] {
            rt.key(KeyEvent { key, mods: Default::default() });
            time += 1.0 / 60.0;
            rt.frame(time);
            let body = "panel-body-History";
            let ([_, top, _, clip], _) = rt.presented(body).unwrap();
            let ([_, y, _, h], _) = rt.presented(expected).unwrap_or_else(|| panic!("missing {expected} in {query:?}"));
            assert!(y >= top + pages::heading_height() - 1.0 && y + h <= top + clip + 1.0,
                "{expected} at {y}..{}, viewport {top}..{}", y + h, top + clip);
            if expected == newest { assert!(rt.scroll_offset_f64(body).unwrap().1 < 1.0); }
            rt.settle_all();
            assert_eq!(focus(&rt).as_deref(), Some(expected));
        }
    }
}

#[test]
fn revisiting_the_same_visible_history_row_refreshes_its_title_and_remove_button() {
    let mut rt = panel_runtime(library(7), Panel::History);
    let url = "https://history.test/visit/1";
    let key = format!("h-{url}");
    let remove = format!("remove-{key}");
    let (x, y) = position(&rt, &key);
    rt.pointer_move(x, y);
    rt.frame(0.5);
    let has_button = |rt: &Runtime<State>| rt.elements().iter().any(|e| {
        e.key.as_deref() == Some(remove.as_str()) && !e.exiting && e.role == "button"
    });
    assert!(has_button(&rt));
    rt.update(|s, _| {
        s.store.as_mut().unwrap().set_title(url, "Changed while reading");
        s.panel_dirty = true;
        assert!(s.refresh_panel());
    });
    rt.frame(0.6);
    rt.settle_all();
    let rows = rt.elements();
    let row = rows.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str())).unwrap();
    assert_eq!(row.label.as_deref(), Some("Changed while reading"));
    assert!(has_button(&rt));
    let (x, y) = position(&rt, &remove);
    rt.pointer_move(x, y);
    rt.frame(0.7);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.8);
    let remaining = rt.state.store.as_ref().unwrap().history("", 300, None);
    assert_eq!(remaining.len(), 299);
    assert!(!remaining.iter().any(|entry| entry.url == url));
}

#[test]
fn a_leftover_file_cannot_be_opened_from_a_cancelled_or_failed_download() {
    use exo_store::DownloadState::*;
    let mut s = download_library(0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert!(path.is_file());
    for state in [Cancelled, Interrupted, InProgress] {
        let id = s.store.as_mut().unwrap().record_download(&exo_store::DownloadEntry {
            id: 0, url: "https://files.test/book.txt".into(), path: path.to_string_lossy().into_owned(),
            mime: "text/plain".into(), total_bytes: 5000, received_bytes: 1500, started_unix: 1, state,
        });
        assert_ne!(id, 0);
    }
    let rt = panel_runtime(s, Panel::Downloads);
    for id in 1..=3 {
        assert!(rt.presented(&format!("reveal-{id}")).is_none(), "incomplete file {id} has file actions");
        // Removing the record must remain available.
        position(&rt, &format!("forget-{id}"));
    }
}

#[test]
fn a_download_remove_action_cannot_outlive_the_search_that_showed_it() {
    let mut rt = panel_runtime(download_library(6), Panel::Downloads);
    let (x, y) = position(&rt, "d-6");
    rt.pointer_move(x, y);
    rt.frame(0.4);
    let (x, y) = position(&rt, "forget-6");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.update(|s, _| s.find = TextEdit::new("00003"));
    rt.pointer_up(x, y);
    rt.frame(0.5);
    let rows = rt.state.store.as_ref().unwrap().downloads(6);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0].id, 6);
}

#[test]
fn a_replaced_download_record_cannot_be_removed_by_an_older_press() {
    let mut rt = panel_runtime(download_library(6), Panel::Downloads);
    let (x, y) = position(&rt, "d-6");
    rt.pointer_move(x, y);
    rt.frame(0.4);
    let (x, y) = position(&rt, "forget-6");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.update(|s, _| {
        let store = s.store.as_mut().unwrap();
        let mut entry = store.downloads(1).pop().unwrap();
        entry.path = "replacement.txt".into();
        assert_eq!(store.record_download(&entry), 6);
    });
    rt.pointer_up(x, y);
    rt.frame(0.5);
    let store = rt.state.store.as_ref().unwrap();
    assert_eq!(store.downloads(1)[0].path, "replacement.txt");
}

#[test]
fn a_download_action_from_a_stale_layout_cannot_remove_a_changed_row() {
    for change_query in [true, false] {
        let mut rt = panel_runtime(download_library(6), Panel::Downloads);
        let (x, y) = position(&rt, "d-6");
        rt.pointer_move(x, y);
        rt.frame(0.4);
        let (x, y) = position(&rt, "forget-6");
        rt.pointer_move(x, y);
        rt.update(|s, _| {
            if change_query {
                s.find = TextEdit::new("00003");
            } else {
                let store = s.store.as_mut().unwrap();
                let mut next = store.downloads(1).pop().unwrap();
                next.path = "replacement.txt".into();
                assert_eq!(store.record_download(&next), 6);
            }
        });
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.5);
        let remaining = rt.state.store.as_ref().unwrap().downloads(6);
        assert_eq!(remaining.len(), 6, "query changed: {change_query}");
        if !change_query {
            assert_eq!(remaining[0].path, "replacement.txt");
            assert!(rt.state.notice.as_ref().is_some_and(|(s, _)| s.contains("Couldn't remove")));
        }
    }
}

#[test]
fn a_cancelled_press_on_remove_leaves_the_download_alone() {
    let mut rt = panel_runtime(download_library(6), Panel::Downloads);
    let (x, y) = position(&rt, "d-6");
    rt.pointer_move(x, y);
    rt.frame(0.4);
    let (x, y) = position(&rt, "forget-6");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x - 150.0, y + 90.0);
    rt.pointer_up(x - 150.0, y + 90.0);
    rt.frame(0.5);
    assert_eq!(rt.state.store.as_ref().unwrap().downloads(6).len(), 6);
}

#[test]
fn replacing_a_download_under_held_remove_cannot_activate_the_new_button() {
    let mut rt = panel_runtime(download_library(6), Panel::Downloads);
    let (x, y) = position(&rt, "d-6");
    rt.pointer_move(x, y);
    rt.frame(0.4);
    let (x, y) = position(&rt, "forget-6");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.update(|s, _| {
        let store = s.store.as_mut().unwrap();
        let mut entry = store.downloads(1).pop().unwrap();
        entry.path = "replacement.txt".into();
        assert_eq!(store.record_download(&entry), 6);
        s.panel_dirty = true;
        assert!(s.refresh_panel());
    });
    rt.frame(0.5);
    rt.pointer_up(x, y);
    rt.frame(0.6);
    assert_eq!(rt.state.store.as_ref().unwrap().downloads(1)[0].path, "replacement.txt");
}

#[test]
fn downloads_jump_between_edges_and_delete_the_expected_result() {
    use rune::Key;
    let mut rt = panel_runtime(download_library(2051), Panel::Downloads);
    let mut time = 0.5;
    rt.update(|_, tx| tx.focus("panel-find", true));
    rt.frame(time);
    rt.settle_all();
    press(&mut rt, &mut time, Key::Down);
    assert_eq!(focus(&rt).as_deref(), Some("d-2051"));
    for (key, id) in [(Key::End, 1), (Key::Up, 2), (Key::Home, 2051), (Key::End, 1)] {
        press(&mut rt, &mut time, key);
        let wanted = format!("d-{id}");
        position(&rt, &wanted);
        assert_eq!(focus(&rt).as_deref(), Some(wanted.as_str()));
    }
    for id in [1, 2, 3] {
        press(&mut rt, &mut time, Key::Delete);
        let wanted = format!("d-{}", id + 1);
        position(&rt, &wanted);
        assert_eq!(focus(&rt).as_deref(), Some(wanted.as_str()));
        assert!(rt.state.store.as_ref().unwrap().download(id).unwrap().is_none());
    }
    find_history(&mut rt, &mut time, "REPORT-00042.TXT");
    press(&mut rt, &mut time, Key::Down);
    assert_eq!(focus(&rt).as_deref(), Some("d-42"));
    press(&mut rt, &mut time, Key::Delete);
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    let store = rt.state.store.as_ref().unwrap();
    assert!(store.download(42).unwrap().is_none());
    assert_eq!(store.downloads(3000).len(), 2047);
}

#[test]
fn downloads_search_reaches_beyond_ten_thousand_records_without_mounting_them() {
    use rune::Key;
    let mut rt = panel_runtime(download_library(10_051), Panel::Downloads);
    let mut time = 0.5;
    assert!(rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("d-"))).count() < 60);
    find_history(&mut rt, &mut time, "Report-0000");
    position(&rt, "d-9");
    press(&mut rt, &mut time, Key::Up);
    assert_eq!(focus(&rt).as_deref(), Some("d-1"));
    find_history(&mut rt, &mut time, "files.test");
    press(&mut rt, &mut time, Key::Up);
    assert_eq!(focus(&rt).as_deref(), Some("d-1"));
    press(&mut rt, &mut time, Key::Home);
    assert_eq!(focus(&rt).as_deref(), Some("d-10051"));
    press(&mut rt, &mut time, Key::End);
    assert_eq!(focus(&rt).as_deref(), Some("d-1"));
}

#[test]
fn downloads_prepend_and_append_without_moving_the_focused_result() {
    use rune::Key;
    for (query, from_end) in [("", false), ("report-", true)] {
        let mut rt = panel_runtime(download_library(1467), Panel::Downloads);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, query);
        press(&mut rt, &mut time, if from_end { Key::Up } else { Key::Down });
        for i in 1..=4 {
            let step = i * 256 - 9;
            let id = if from_end { step } else { 1468 - step };
            let key = format!("d-{id}");
            rt.update(|_, tx| { tx.scroll_into_view(&key); tx.focus_when_shown(&key, true); });
            for _ in 0..5 {
                time += 1.0 / 60.0;
                rt.frame(time);
                rt.settle_all();
            }
            assert_eq!(focus(&rt).as_deref(), Some(key.as_str()), "{from_end} page {i}");
            position(&rt, &key);
            let title = format!("Report-{id:05}.txt");
            let tree = rt.accessibility_tree();
            let item = &tree.nodes.iter().find(|(_, n)| n.label().is_some_and(|s| s.starts_with(&title))).unwrap().1;
            assert_eq!(item.position_in_set().map(|i| i + 1), Some(1468 - id));
            assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some("Downloads") && n.size_of_set() == Some(1467)));
        }
    }
}

#[test]
fn downloads_refresh_keeps_focus_across_an_insertion_and_loses_it_when_removed() {
    use rune::Key;
    let mut rt = panel_runtime(download_library(800), Panel::Downloads);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "");
    press(&mut rt, &mut time, Key::Up);
    press(&mut rt, &mut time, Key::Up);
    assert_eq!(focus(&rt).as_deref(), Some("d-2"));
    for insert in [true, false] {
        rt.update(|s, tx| {
            let store = s.store.as_mut().unwrap();
            if insert {
                let mut newer = store.downloads(1).pop().unwrap();
                newer.id = 0;
                newer.path = "current.txt".into();
                assert_eq!(store.record_download(&newer), 801);
            } else { store.forget_download(2); }
            s.panel_dirty = true;
            s.refresh_panel();
            s.saved_downloads.align_search(tx);
        });
        for _ in 0..5 {
            time += 1.0 / 60.0;
            rt.frame(time);
            rt.settle_all();
        }
        let expected = if insert { "d-2" } else { "panel-find" };
        assert_eq!(focus(&rt).as_deref(), Some(expected));
        position(&rt, expected);
    }
    press(&mut rt, &mut time, Key::Delete);
    assert!(rt.state.store.as_ref().unwrap().download(1).unwrap().is_some());
}

#[test]
fn downloads_paint_the_clipped_edges_and_reveal_the_status_of_real_files() {
    let mut s = download_library(520);
    let store = s.store.as_mut().unwrap();
    let mut item = store.downloads(1).pop().unwrap();
    item.path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").to_string_lossy().into_owned();
    assert_eq!(store.record_download(&item), 520);
    let mut rt = panel_runtime(s, Panel::Downloads);
    let mut t = 0.4;
    let start = Instant::now();
    while rt.presented("reveal-520").is_none() {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        rt.update(|s, _| { s.refresh_panel(); });
        rt.frame(t);
        t += 1.0 / 60.0;
    }
    assert!(rt.presented("reveal-519").is_none());
    let body = "panel-body-Downloads";
    let ([_, top, _, viewport], _) = rt.presented(body).unwrap();
    let ([_, y, _, height], _) = rt.presented("d-520").unwrap();
    let dy = rt.presented("d-519").unwrap().0[1] - y;
    let mut clipped = (false, false);
    for offset in [157.0, 1849.0, 10_362.0, 5017.0, 9314.0, 1175.0, 0.0] {
        rt.update(|_, tx| tx.scroll_to_instant(body, 0.0, offset));
        rt.frame(t);
        t += 1.0 / 60.0;
        let at = rt.scroll_offset_f64(body).unwrap().1 as f32;
        assert!((at - offset).abs() < 0.5);
        let mut checked = 0;
        for i in 0..256 {
            let expected = y + i as f32 * dy - at;
            if expected + height <= top || expected >= top + viewport { continue }
            let key = format!("d-{}", 520 - i);
            let ([_, shown, _, h], _) = rt.presented(&key).unwrap_or_else(|| panic!("no {key} at {at}"));
            assert!((shown - expected).abs() < 0.5 && (h - height).abs() < 0.5, "{key} at {shown} for {expected}");
            checked += 1;
            clipped.0 |= expected + height / 2.0 < top;
            clipped.1 |= expected + height / 2.0 >= top + viewport;
        }
        assert!(checked > 10);
    }
    assert_eq!(clipped, (true, true));
}

#[test]
fn a_rejected_download_delete_returns_to_search_before_a_repeated_key() {
    use rune::Key;
    for replaced in [true, false] {
        let mut rt = panel_runtime(download_library(30), Panel::Downloads);
        let mut time = 0.5;
        find_history(&mut rt, &mut time, "");
        press(&mut rt, &mut time, Key::Down);
        assert_eq!(focus(&rt).as_deref(), Some("d-30"));
        let store = rt.state.store.as_mut().unwrap();
        if replaced {
            let mut replacement = store.downloads(1).pop().unwrap();
            replacement.path = "A different file.txt".into();
            assert_eq!(store.record_download(&replacement), 30);
        } else {
            store.forget_download(30);
        }
        press(&mut rt, &mut time, Key::Delete);
        assert_eq!(focus(&rt).as_deref(), Some("panel-find"), "replacement: {replaced}");
        press(&mut rt, &mut time, Key::Delete);
        let store = rt.state.store.as_ref().unwrap();
        assert!(store.download(29).unwrap().is_some());
        if replaced { assert_eq!(store.download(30).unwrap().unwrap().entry.path, "A different file.txt"); }
    }
}

#[test]
fn an_idle_replacement_cannot_inherit_keyboard_delete_from_another_file() {
    use rune::Key;
    let mut rt = panel_runtime(download_library(30), Panel::Downloads);
    let mut time = 0.5;
    find_history(&mut rt, &mut time, "");
    press(&mut rt, &mut time, Key::Down);
    rt.update(|s, tx| {
        let store = s.store.as_mut().unwrap();
        let mut next = store.downloads(1).pop().unwrap();
        next.path = "replacement.txt".into();
        assert_eq!(store.record_download(&next), 30);
        s.panel_dirty = true;
        s.refresh_panel();
        s.saved_downloads.align_search(tx);
    });
    rt.frame(time + 0.01);
    rt.settle_all();
    assert_eq!(focus(&rt).as_deref(), Some("panel-find"));
    press(&mut rt, &mut time, Key::Delete);
    let store = rt.state.store.as_ref().unwrap();
    assert_eq!(store.download(30).unwrap().unwrap().entry.path, "replacement.txt");
}

#[test]
fn import_choices_wrap_with_room_for_the_scrollbar() {
    use exo_kit::proof::{Proof, settle};
    let mut proof = std::env::var_os("EXO_PROOF_DIR").map(|_| (Proof::new(), exo_kit::proof::out_dir("import")));
    for (w, h, zoom, held) in [(480, 400, 1.25, false), (640, 540, 1.25, true), (1280, 800, 1.0, false)] {
        let mut s = State::from_session(None, Default::default());
        s.settings.ui_scale = zoom;
        s.panel = Some(Panel::Import);
        s.import.sources = [exo_import::Browser::Chrome, exo_import::Browser::Firefox, exo_import::Browser::Arc]
            .into_iter().enumerate().map(|(i, browser)| exo_import::Source {
                browser, profile_name: "Default".into(), profile_dir: format!("C:/nowhere/Profile {i}").into(),
            }).collect();
        if held { s.import.held.push(s.import.sources[0].profile_dir.clone()); }
        let mut rt = Proof::runtime(s, crate::view::view, (w as f32, h as f32), 1.0);
        settle(&mut rt);
        if let Some((p, dir)) = proof.as_mut() {
            p.save(&mut rt, (w, h), &dir.join(format!("import-{w}x{h}.png")));
        }
        let rect = |key: &str| rt.presented(key).unwrap_or_else(|| panic!("{w}x{h} missing {key}")).0;
        let title = rect("panel-title");
        assert!(title[0] + title[2] <= rect("panel-close")[0] && title[2] > 32.0);
        let [sx, _, sw, _] = rect("panel-body-Import");
        for key in ["import-0", "import-1", "import-2"].into_iter().chain(held.then_some("import-held-0")) {
            let [x, _, width, height] = rect(key);
            assert!(x >= sx && x + width <= sx + sw - 23.5 && height >= 28.0, "{key} at {w}x{h}");
        }
    }
}

#[test]
fn settings_navigation_and_choices_fit_across_window_and_text_sizes() {
    use crate::model::SettingsSection;
    use exo_kit::proof::{Proof, settle};
    let mut proof = std::env::var_os("EXO_PROOF_DIR").map(|_| (Proof::new(), exo_kit::proof::out_dir("settings")));
    for (w, h, zoom) in [(640, 480, 1.0), (720, 540, 1.25), (840, 640, 1.0), (960, 720, 1.25), (1280, 800, 1.0), (1600, 960, 0.9)] {
        let mut s = library(4);
        s.settings.ui_scale = zoom;
        s.open_panel(Panel::Settings);
        let mut rt = Proof::runtime(s, crate::view::view, (w as f32, h as f32), 1.0);
        settle(&mut rt);
        if let Some((p, dir)) = proof.as_mut() {
            p.save(&mut rt, (w, h), &dir.join(format!("general-{w}x{h}.png")));
        }
        let rect = |key: &str| rt.presented(key).unwrap_or_else(|| panic!("{w}x{h} missing {key}")).0;
        let [sx, sy, sw, sh] = rect("browser-settings-sheet");
        assert!(sx >= -0.5 && sy >= TOP_BAR_H - 0.5 && sx + sw <= w as f32 + 0.5 && sy + sh <= h as f32 + 0.5);
        let [x, _, width, _] = rect("browser-settings-scroll");
        let compact = rt.presented("browser-settings-sidebar").is_none();
        assert_eq!(compact, sw < exo_kit::SETTINGS_SHEET_COMPACT_W * zoom);
        for sec in SettingsSection::ALL {
            let key = sec.key();
            let [ix, _, iw, _] = rect(&format!("{key}-icon"));
            let [left, _, rw, rh] = rect(&format!("{key}{}", if compact { "-compact" } else { "" }));
            assert!(ix >= left - 0.5 && ix + iw <= left + rw + 0.5 && left >= sx && left + rw <= sx + sw + 0.5 && rh >= 28.0, "{key} at {w}x{h}");
        }
        for index in 0..SearchEngine::ALL.len() {
            let [left, _, rw, _] = rect(&format!("engine-{index}"));
            assert!(left >= x && left + rw <= x + width - 23.5, "engine {index} at {w}x{h} has no clearance, {} vs {}", left + rw, x + width);
        }
        rt.click(if compact { "settings-nav-appearance-compact" } else { "settings-nav-appearance" });
        settle(&mut rt);
        assert_eq!(rt.state.settings_section, SettingsSection::Appearance);
        assert!(rt.presented("darken-switch").is_some());
        assert!(rt.presented("reduce-motion-switch").is_some());
        if let Some((p, dir)) = proof.as_mut() {
            p.save(&mut rt, (w, h), &dir.join(format!("appearance-{w}x{h}.png")));
        }
        rt.update(|s, _| s.settings.reduce_motion = true);
        settle(&mut rt);
        assert!(rt.presented("play-intro-switch").is_none());
        assert!(rt.state.settings.play_intro);
    }
}

#[test]
fn pending_extension_restart_remains_available_outside_extensions() {
    let mut s = library(4);
    s.restart_needed = true;
    let rt = panel_runtime(s, Panel::Settings);
    assert!(rt.presented("restart").is_some());
    assert!(rt.presented("agents-switch").is_none());
}

#[test]
fn settings_sections_switch_search_across_all_and_keep_controls_clear_of_scrollbar() {
    use crate::model::SettingsSection;
    let mut rt = panel_runtime(library(4), Panel::Settings);
    // General shows Reopen tabs toggle, well clear of the right scrollbar edge.
    let ([bx, _, bw, _], _) = rt.presented("browser-settings-scroll").expect("settings scroll body");
    let ([sx, _, sw, _], _) = rt.presented("restore-switch").expect("restore switch in General");
    assert!(bx + bw - (sx + sw) >= 24.0, "switch overlaps scrollbar gutter: body_right={}, switch_right={}", bx + bw, sx + sw);
    assert!(rt.presented("darken-switch").is_none(), "Appearance row should stay in its own section");

    // Switching sections reveals that section's controls.
    rt.update(|s, _| s.settings_section = SettingsSection::Appearance);
    rt.frame(0.2);
    rt.settle_all();
    assert!(rt.presented("darken-switch").is_some());
    assert!(rt.presented("restore-switch").is_none());

    // Searching finds matching rows across every section at once.
    rt.update(|s, _| s.find = TextEdit::new("agents"));
    rt.frame(0.3);
    rt.settle_all();
    assert!(rt.presented("agents-switch").is_some());
    assert!(rt.presented("restore-switch").is_none());
}
