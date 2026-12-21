use super::*;

fn columns(mut s: State, height: f32) -> rune::Runtime<State> {
    s.focus_address = false;
    let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| {
        if s.folded { folded(s) } else { sidebar(s, 1280.0) }
    }, (SIDEBAR_W, height), 1.0);
    exo_kit::proof::settle(&mut rt);
    rt
}

fn center(rt: &rune::Runtime<State>, key: &str) -> (f32, f32) {
    let ([x, y, w, h], _) = rt.presented(key).unwrap_or_else(|| panic!("missing {key}"));
    assert!(w > 0.0 && h > 0.0, "{key}: {w} × {h}");
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn long_unloaded_names_keep_their_sites_visible_even_with_the_close_button() {
    let mut s = State::from_session(None, Default::default());
    for host in ["alpha.test", "another.test"] {
        s.open_tab(&format!("https://{host}/account-security-and-privacy-settings"), true);
    }
    s.open_tab_with("https://hidden.test/account-security-and-privacy-settings", true, true);
    let mut rt = columns(s, 720.0);
    for (i, tick) in [(1, 0.2), (2, 0.3)] {
        let tab = rt.state.space().tabs.iter().filter(|t| !t.private).nth(i).unwrap();
        let key = tab.key;
        let target = format!("tab-{key}");
        let (x, y) = center(&rt, &target);
        rt.pointer_move(x, y);
        rt.frame(tick);
        assert_eq!(rt.state.hovered_tab, Some(key));
        let ([left, _, width, _], _) = rt.presented(&format!("tab-site-{key}")).expect("independent site label");
        assert!(left >= 80.0 && width >= 52.0 && left + width <= SIDEBAR_W - 30.0,
            "site and close button must both fit: {left} + {width}");
    }
    let hidden = rt.state.space().tabs.iter().find(|t| t.private).unwrap().key;
    assert!(rt.presented(&format!("tab-site-{hidden}")).is_none());
    let tree = rt.accessibility_tree();
    let names: Vec<_> = tree.nodes.iter().filter_map(|(_, node)| node.label()).collect();
    assert!(names.contains(&"Account security and privacy settings · alpha.test"));
    assert!(names.contains(&"Account security and privacy settings · another.test"));
    assert!(!names.iter().any(|s| s.contains("hidden.test")));
}

fn press_at(rt: &mut rune::Runtime<State>, target: &str) {
    let (x, y) = center(rt, target);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    exo_kit::proof::settle(rt);
}

#[test]
fn selecting_an_unloaded_row_pin_or_folded_tab_sends_keys_to_its_page() {
    for (folded, pin) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = State::from_session(None, Default::default());
        s.open_tab("https://docs.test/learn", true);
        let key = s.space().tabs[1].key;
        let blank = s.active_tab().unwrap().key;
        if pin { s.toggle_pin(1); }
        s.folded = folded;
        let mut rt = columns(s, 720.0);
        let prefix = if pin && !folded { "pin" } else { "tab" };
        press_at(&mut rt, &format!("{prefix}-{key}"));
        assert_eq!(rt.state.active_tab().unwrap().key, key);
        assert_eq!(rt.state.focus_when_made, Some(key), "folded={folded} pin={pin}");
        assert!(!rt.state.focus_address);
        press_at(&mut rt, &format!("tab-{blank}"));
        assert_eq!(rt.state.active_tab().unwrap().key, blank);
        assert!(rt.state.focus_address);
        assert_eq!(rt.state.focus_when_made, None);
    }
}

#[test]
fn keyboard_activation_works_and_dragging_back_is_not_a_click() {
    let mut s = State::from_session(None, Default::default());
    s.open_tab("https://docs.test/learn", true);
    s.open_tab("https://docs.test/install", true);
    let key = s.space().tabs[1].key;
    let label = format!("tab-{key}");
    let mut rt = columns(s, 720.0);
    let (x, y) = center(&rt, &label);
    assert_eq!(rt.state.space().active, 0, "starts with the blank");
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + ROW_STEP);
    rt.frame(0.2);
    assert_eq!(rt.state.space().tabs[2].key, key);
    assert_eq!(rt.state.space().active, 0, "after movement");
    rt.pointer_move(x, y);
    rt.pointer_up(x, y);
    exo_kit::proof::settle(&mut rt);
    assert_eq!(rt.state.space().tabs[1].key, key);
    assert_eq!(rt.state.space().active, 0, "releasing a drag");
    assert_eq!(rt.state.focus_when_made, None);
    assert!(rt.state.dragging.is_none());
    rt.update(|_, tx| tx.focus(label, true));
    exo_kit::proof::settle(&mut rt);
    rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: Default::default() });
    exo_kit::proof::settle(&mut rt);
    assert_eq!(rt.state.active_tab().unwrap().key, key);
    assert_eq!(rt.state.focus_when_made, Some(key));
}

#[test]
fn closing_an_active_tab_sends_keys_to_the_next_page_and_background_close_does_not() {
    let mut s = State::from_session(None, Default::default());
    s.open_tab("https://docs.test/learn", true);
    s.open_tab("https://docs.test/install", true);
    let keys: Vec<_> = s.space().tabs.iter().map(|t| t.key).collect();
    let mut rt = columns(s, 720.0);
    let (x, y) = center(&rt, &format!("tab-{}", keys[2]));
    rt.pointer_move(x, y);
    exo_kit::proof::settle(&mut rt);
    press_at(&mut rt, &format!("tab-{}/close", keys[2]));
    assert_eq!(rt.state.space().tabs.len(), 2);
    assert!(!rt.state.focus_address);
    assert_eq!(rt.state.focus_when_made, None);
    press_at(&mut rt, &format!("tab-{}/close", keys[0]));
    assert_eq!(rt.state.space().tabs.len(), 1);
    assert_eq!(rt.state.active_tab().unwrap().key, keys[1]);
    assert_eq!(rt.state.focus_when_made, Some(keys[1]));
}

#[test]
fn clicking_a_space_moves_focus_to_its_unloaded_page_only_when_a_page_is_visible() {
    for folded in [false, true] {
        let mut s = State::from_session(None, Default::default());
        s.new_space();
        s.open_tab("https://docs.test/learn", false);
        let dest = s.active_tab().unwrap().key;
        let id = s.space().id;
        s.switch_space(0);
        s.folded = folded;
        let mut rt = columns(s, 720.0);
        let home = rt.state.space().id;
        press_at(&mut rt, &format!("space-{id}"));
        assert_eq!(rt.state.focus_when_made, Some(dest));
        rt.update(|s, _| s.open_panel(crate::model::Panel::History));
        exo_kit::proof::settle(&mut rt);
        press_at(&mut rt, &format!("space-{home}"));
        assert_eq!(rt.state.space().id, home);
        assert!(!rt.state.focus_address);
        assert_eq!(rt.state.focus_when_made, None);
        assert_eq!(rt.state.panel, Some(crate::model::Panel::History));
    }
}

fn many_tabs(count: usize, pins: usize, folded: bool) -> State {
    let mut s = State::from_session(None, Default::default());
    s.folded = folded;
    s.space_mut().tabs.clear();
    for i in 0..count {
        let name = if i % 4 == 0 { "Getting started" } else { "" };
        let mut t = Tab::new(s.take_key(), &format!("https://docs-{}.test/guide/{i}/quick-start", i % 17), name);
        t.pinned = i < pins;
        s.space_mut().tabs.push(t);
    }
    s.select(pins.min(count - 1));
    s
}

fn row_key(rt: &rune::Runtime<State>, i: usize) -> String {
    let tab = &rt.state.space().tabs[i];
    let prefix = if tab.pinned && !rt.state.folded { "pin" } else { "tab" };
    format!("{prefix}-{}", tab.key)
}

fn visible(rt: &rune::Runtime<State>, i: usize) -> (f32, f32) {
    let key = row_key(rt, i);
    let (x, y) = center(rt, &key);
    let (w, h) = rt.viewport();
    let ([left, top, width, height], _) = rt.presented("tab-scroll").unwrap();
    assert!((left.max(0.0)..(left + width).min(w)).contains(&x)
        && (top.max(0.0)..(top + height).min(h)).contains(&y),
        "{key} center {x}, {y} outside {left}, {top}, {width} × {height} in {w} × {h}");
    (x, y)
}

fn jump_to(rt: &mut rune::Runtime<State>, i: usize, now: f64) {
    rt.update(|s, tx| {
        s.select(i);
        reveal_selected(s, tx);
    });
    for j in 0..3 {
        rt.frame(now + f64::from(j) / 60.0);
        rt.settle_all();
    }
}

/// Real Rune view, interaction and layout. The same destinations must be
/// visible at both ends of the column, with or without the labels.
#[test]
#[ignore = "Strobe comparison; run the optimized test binary with --ignored --nocapture"]
fn large_tab_column() {
    use std::time::{Duration, Instant};
    const COUNT: usize = 512;
    for (name, folded, pins) in [("tabs", false, 8), ("folded", true, 8), ("pins", false, 488)] {
        let mut rt = columns(many_tabs(COUNT, pins, folded), 960.0);
        if name == "tabs" {
            let points = [visible(&rt, pins + 1), visible(&rt, pins + 2)];
            let mut elapsed = Duration::ZERO;
            for i in 0..14 {
                let (x, y) = points[i % 2];
                let start = Instant::now();
                rt.pointer_move(x, y);
                rt.frame((i + 5) as f64 / 60.0);
                if i >= 2 { elapsed += start.elapsed(); }
                assert_eq!(rt.state.hovered_tab, Some(rt.state.space().tabs[pins + 1 + i % 2].key));
            }
            println!("strobe:metric tabs_frame_ms={:.4}", elapsed.as_secs_f64() * 1e3 / 12.0);
        }
        let mut elapsed = Duration::ZERO;
        for (n, i) in [COUNT - 1, 0, 157, 379, 0, COUNT - 1, 7, 304].into_iter().enumerate() {
            let start = Instant::now();
            jump_to(&mut rt, i, 1.0 + 0.1 * n as f64);
            if n >= 2 { elapsed += start.elapsed(); }
            assert_eq!(rt.state.space().active, i);
            assert_eq!(rt.state.active_tab().unwrap().url, format!("https://docs-{}.test/guide/{i}/quick-start", i % 17));
            visible(&rt, i);
        }
        println!("strobe:metric {name}_jump_ms={:.4}", elapsed.as_secs_f64() * 1e3 / 6.0);
    }
}

#[test]
fn closing_a_panel_hands_keys_to_the_replacement_page_or_its_blank_address() {
    use crate::model::Panel;
    for blank in [false, true] {
        let mut s = State::from_session(None, Default::default());
        s.open_tab("https://example.test/", false);
        if !blank { s.open_tab("https://docs.test/learn", true); }
        s.open_panel(Panel::Settings);
        s.focus_key = Some("panel-find");
        let mut rt = columns(s, 720.0);
        let old = rt.state.active_tab().unwrap().key;
        press_at(&mut rt, &format!("tab-{old}/close"));
        let dest = rt.state.active_tab().unwrap();
        let key = dest.key;
        assert_eq!(dest.is_blank(), blank);
        assert_eq!(rt.state.panel, Some(Panel::Settings));
        assert!(rt.state.focus_when_made.is_none() && !rt.state.focus_address);
        rt.state.close_panel();
        assert_eq!(rt.state.focus_when_made, (!blank).then_some(key));
        assert_eq!(rt.state.focus_address, blank);
        assert!(rt.state.focus_key.is_none());
    }
}

#[test]
fn removing_a_background_space_does_not_reselect_the_current_tab_or_drop_an_edit() {
    for remove in [0, 2] {
        let mut s = State::from_session(None, Default::default());
        s.new_space();
        s.open_tab("https://docs.test/learn", false);
        s.add_space("Later");
        let here = s.space().id;
        let visit = s.active_tab().unwrap().chosen;
        s.renaming = Some((here, rune::TextEdit::new("In progress")));
        s.focus_key = Some("rename-space");
        let mut rt = columns(s, 720.0);
        rt.update(|s, tx| s.tab_action(tx, |s| s.delete_space(remove)));
        exo_kit::proof::settle(&mut rt);
        assert_eq!(rt.state.space().id, here);
        assert_eq!(rt.state.active_tab().unwrap().chosen, visit);
        assert_eq!(rt.state.renaming.as_ref().unwrap().1.text, "In progress");
        assert_eq!(rt.state.focus_key, Some("rename-space"));
        assert!(rt.state.focus_when_made.is_none());
    }
}

#[test]
fn ctrl_w_on_a_covered_tab_keeps_the_panel_search_focused_until_escape() {
    use crate::model::Panel;
    let mut s = many_tabs(3, 0, false);
    s.open_panel(Panel::History);
    let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| {
        row().w_full().h_full().children(s.panel.map(|p| crate::panels::panel(s, p)))
    }, (1200.0, 780.0), 1.0);
    exo_kit::proof::settle(&mut rt);
    rt.update(|_, tx| tx.focus("panel-find", true));
    exo_kit::proof::settle(&mut rt);
    rt.update(|s, tx| crate::run(s, Shortcut::CloseTab, tx));
    exo_kit::proof::settle(&mut rt);
    let active = rt.state.active_tab().unwrap().key;
    assert_eq!(rt.state.space().tabs.len(), 2);
    assert!(rt.elements().into_iter().any(|e| e.focused && e.key.as_deref() == Some("panel-find")));
    assert!(rt.state.focus_when_made.is_none());
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() });
    exo_kit::proof::settle(&mut rt);
    assert!(rt.state.panel.is_none());
    assert_eq!(rt.state.focus_when_made, Some(active));
}

#[test]
fn a_private_address_edit_ends_when_its_pane_closes_behind_a_panel() {
    use crate::model::Panel;
    let mut s = State::from_session(None, Default::default());
    s.open_tab("https://docs.test/", false);
    let regular = s.space().active;
    s.open_tab_with("https://private.test/", false, true);
    s.split_with(regular);
    s.open_panel(Panel::History);
    let mut rt = columns(s, 720.0);
    rt.update(|_, tx| tx.focus("address", true));
    exo_kit::proof::settle(&mut rt);
    assert!(rt.state.address_focused);
    rt.key(rune::KeyEvent { key: rune::Key::Text("private words".into()), mods: Default::default() });
    exo_kit::proof::settle(&mut rt);
    assert!(rt.state.editing_address && rt.state.address_focused);
    rt.update(|s, tx| {
        assert!(s.active_tab().unwrap().private);
        crate::run(s, Shortcut::CloseTab, tx);
        assert!(!s.active_tab().unwrap().private);
        assert!(!s.address_focused && !s.editing_address && !s.focus_address);
    });
    exo_kit::proof::settle(&mut rt);
    assert!(!rt.state.address_focused && !rt.state.editing_address && !rt.state.focus_address);
    assert!(!rt.elements().into_iter().any(|e| e.focused && e.key.as_deref() == Some("address")));
    for key in [rune::Key::Text("still private".into()), rune::Key::Enter] {
        rt.key(rune::KeyEvent { key, mods: Default::default() });
    }
    exo_kit::proof::settle(&mut rt);
    assert_eq!(rt.state.panel, Some(Panel::History));
    assert_eq!(rt.state.address.text, "https://docs.test/");
    assert_eq!(rt.state.active_tab().unwrap().url, "https://docs.test/");
}

#[test]
fn the_last_tab_can_close_under_a_panel_without_dismissing_the_panel() {
    use crate::model::Panel;
    for pin in [false, true] {
        let mut s = many_tabs(1, usize::from(pin), false);
        s.open_panel(Panel::History);
        let mut rt = columns(s, 720.0);
        rt.update(|s, tx| crate::run(s, Shortcut::CloseTab, tx));
        exo_kit::proof::settle(&mut rt);
        assert_eq!(rt.state.panel, Some(Panel::History));
        assert!(!rt.state.focus_address);
        assert!(rt.state.active_tab().unwrap().is_blank());
        assert_eq!(rt.state.space().pins(), usize::from(pin));
        rt.state.close_panel();
        assert!(rt.state.focus_address);
    }
}

fn settle_column(rt: &mut rune::Runtime<State>, now: &mut f64) {
    for _ in 0..5 {
        *now += 1.0 / 60.0;
        rt.frame(*now);
        rt.settle_all();
    }
}

fn focused_key(rt: &rune::Runtime<State>) -> Option<String> {
    rt.elements().into_iter().find(|e| e.focused && !e.exiting).and_then(|e| e.key)
}

fn mounted(rt: &rune::Runtime<State>) -> usize {
    rt.elements().iter().filter(|e| e.key.as_ref().is_some_and(|key| {
        key.strip_prefix("pin-").or_else(|| key.strip_prefix("tab-"))
            .is_some_and(|n| n.parse::<u64>().is_ok())
    })).count()
}

#[test]
fn large_columns_mount_nearby_tabs_and_reveal_distant_selections_in_each_layout() {
    for (folded, pins) in [(false, 5), (true, 162), (false, 474), (false, 512), (true, 0)] {
        let mut rt = columns(many_tabs(512, pins, folded), 600.0);
        let mut now = 1.0;
        for i in [511, 0, 222, pins.saturating_sub(1), pins.min(511), 496, 2] {
            jump_to(&mut rt, i, now);
            now += 0.15;
            visible(&rt, i);
            let count = mounted(&rt);
            assert!((1..166).contains(&count), "mounted {count} tabs, folded={folded}, pins={pins}, selected={i}");
        }
        assert!(rt.state.space().tabs.iter().all(|t| t.page.is_none()));
        assert!(rt.state.space().tabs.iter().filter(|t| t.wanted).count() <= 8);
    }
}

#[test]
fn the_column_keeps_the_same_geometry_when_the_list_is_long() {
    for (folded, small_pins, large_pins, count) in [(false, 4, 4, 9), (false, 9, 247, 9), (true, 4, 4, 9)] {
        let small = columns(many_tabs(12, small_pins, folded), 720.0);
        let mut s = many_tabs(300, large_pins, folded);
        s.select(0);
        let large = columns(s, 720.0);
        for i in 0..count {
            let a = small.presented(&row_key(&small, i)).unwrap().0;
            let b = large.presented(&row_key(&large, i)).unwrap().0;
            assert!(a.iter().zip(b).all(|(x,y)| (x - y).abs() < 0.5), "folded={folded} pins={large_pins} i={i}: {a:?} and {b:?}");
        }
    }
}

#[test]
fn tab_keys_follow_moves_and_type_ahead_can_reach_an_unmounted_page() {
    use rune::Key;
    for (folded, pins, first, last) in [(false, 3, 3, 251), (true, 3, 3, 251), (false, 236, 0, 235)] {
        let mut s = many_tabs(252, pins, folded);
        s.space_mut().tabs[last].title = "Zebra page".into();
        s.select(first);
        let mut rt = columns(s, 720.0);
        let mut now = 1.0;
        let top = row_key(&rt, first);
        let end = row_key(&rt, last);
        assert!(rt.presented(&end).is_none());
        rt.update(|_, tx| tx.focus(top.clone(), true));
        settle_column(&mut rt, &mut now);
        assert_eq!(focused_key(&rt).as_ref(), Some(&top));
        for (key, expected) in [(Key::End, &end), (Key::Home, &top), (Key::Text("z".into()), &end)] {
            rt.key(rune::KeyEvent { key, mods: Default::default() });
            settle_column(&mut rt, &mut now);
            assert_eq!(focused_key(&rt).as_ref(), Some(expected), "folded={folded} pins={pins}");
            assert_eq!(rt.state.space().active, first, "navigation alone cannot select the page");
        }
        visible(&rt, last);
        rt.key(rune::KeyEvent { key: Key::Enter, mods: Default::default() });
        settle_column(&mut rt, &mut now);
        assert_eq!(rt.state.space().active, last);
        assert_eq!(rt.state.focus_when_made, Some(rt.state.space().tabs[last].key));
        assert_eq!(focused_key(&rt), None);
        rt.update(|s, tx| {
            s.move_tab(last, first);
            reveal_selected(s, tx);
        });
        settle_column(&mut rt, &mut now);
        assert_eq!(row_key(&rt, first), end);
        visible(&rt, first);
        let next = row_key(&rt, first + 1);
        assert_eq!(next, top);
        press_at(&mut rt, &next);
        assert_eq!(rt.state.space().active, first + 1);
    }
}

#[test]
fn interleaved_saved_pins_restore_in_their_own_group_with_the_same_active_destination() {
    use crate::session::{Session, SavedSpace, SavedTab};
    for (active, selected) in [(0, 2), (1, 0), (2, 3), (3, 1)] {
        let tabs = (0..4).map(|i| SavedTab {
            url: format!("https://docs.test/{i}"), pinned: i % 2 == 1, ..Default::default()
        }).collect();
        let space = SavedSpace { active, tabs, ..Default::default() };
        let s = State::from_session(Some(Session { spaces: vec![space], ..Default::default() }), Default::default());
        assert_eq!(s.space().active, selected);
        assert_eq!(s.active_tab().unwrap().url, format!("https://docs.test/{active}"));
        assert_eq!(s.space().pins(), 2);
        assert!(s.space().tabs.iter().enumerate().all(|(i, t)| t.pinned == (i < 2)));
    }
}

#[test]
fn the_new_tab_button_follows_the_last_row_and_survives_crossing_the_window_threshold() {
    for pins in [0, 8, 55] {
        let mut rt = columns(many_tabs(pins + 32, pins, false), 680.0);
        let mut now = 1.0;
        for count in [32, 33, 32, 31] {
            let new_len = pins + count;
            rt.update(|s, tx| {
                if s.space().tabs.len() < new_len {
                    s.open_tab("https://more.test/guide", true);
                } else if s.space().tabs.len() > new_len {
                    s.close(new_len);
                }
                tx.scroll_into_view("new-tab");
            });
            settle_column(&mut rt, &mut now);
            let ([_, y, _, h], _) = rt.presented(&row_key(&rt, new_len - 1)).unwrap();
            let ([bx, by, bw, bh], _) = rt.presented("new-tab").unwrap();
            let ([_, top, _, height], _) = rt.presented("tab-scroll").unwrap();
            assert!((by - y - h - 2.0).abs() < 0.5, "last row ends at {}, new tab at {by}", y + h);
            assert!(bx >= 0.0 && bw > 0.0 && by >= top && by + bh <= top + height + 0.5);
        }
        let before = rt.state.space().tabs.len();
        press_at(&mut rt, "new-tab");
        assert_eq!(rt.state.space().tabs.len(), before + 1);
        assert!(rt.state.focus_address && rt.state.active_tab().unwrap().is_blank());
    }
}

#[test]
fn a_private_page_is_hidden_from_accessibility_and_type_ahead_in_the_large_column() {
    use rune::Key;
    for folded in [false, true] {
        let mut s = many_tabs(170, 0, folded);
        s.space_mut().tabs[117].private = true;
        s.space_mut().tabs[117].title = "Zebra hidden".into();
        let mut rt = columns(s, 600.0);
        let mut now = 1.0;
        let first = row_key(&rt, 0);
        let private = row_key(&rt, 117);
        rt.update(|_, tx| tx.focus(first.clone(), true));
        settle_column(&mut rt, &mut now);
        rt.key(rune::KeyEvent { key: Key::Text("z".into()), mods: Default::default() });
        settle_column(&mut rt, &mut now);
        assert_eq!(focused_key(&rt).as_ref(), Some(&first));
        rt.update(|_, tx| tx.scroll_into_view(private.clone()));
        settle_column(&mut rt, &mut now);
        visible(&rt, 117);
        let tree = rt.accessibility_tree();
        assert!(!tree.nodes.iter().any(|(_, n)| n.label().is_some_and(|l| l.contains("Zebra"))));
        let item = &tree.nodes.iter().find(|(_, n)| n.label() == Some("Private tab")).unwrap().1;
        assert_eq!(item.position_in_set(), Some(117));
        let list = &tree.nodes.iter().find(|(_, n)| n.label() == Some("Tabs")).unwrap().1;
        assert_eq!(list.size_of_set(), Some(170));
        press_at(&mut rt, &private);
        assert!(rt.state.active_tab().unwrap().private);
        let tree = rt.accessibility_tree();
        assert!(tree.nodes.iter().any(|(_, n)| n.label().is_some_and(|l| l.starts_with("Zebra hidden"))));
    }
}

#[test]
fn dragging_a_scrolled_row_keeps_both_the_page_and_the_moved_tab_identity() {
    let mut rt = columns(many_tabs(200, 5, false), 720.0);
    jump_to(&mut rt, 156, 1.0);
    let (x, y) = visible(&rt, 153);
    let key = rt.state.space().tabs[153].key;
    let active = rt.state.active_tab().unwrap().key;
    rt.pointer_down(x, y);
    rt.frame(1.1);
    rt.pointer_move(x, y - 2.0 * ROW_STEP);
    rt.frame(1.2);
    rt.pointer_up(x, y - 2.0 * ROW_STEP);
    let mut now = 1.2;
    settle_column(&mut rt, &mut now);
    assert!(rt.state.dragging.is_none());
    assert_eq!(rt.state.space().tabs[151].key, key);
    assert_eq!(rt.state.active_tab().unwrap().key, active);
    visible(&rt, 151);
    let moved = row_key(&rt, 151);
    press_at(&mut rt, &moved);
    assert_eq!(rt.state.active_tab().unwrap().key, key);
}

#[test]
fn a_long_column_keeps_a_stationary_selection_visible_across_a_pin_and_space_change() {
    let mut rt = columns(many_tabs(208, 37, false), 660.0);
    let mut now = 1.0;
    jump_to(&mut rt, 204, now);
    now += 0.1;
    let key = rt.state.active_tab().unwrap().key;
    for _ in 0..2 {
        rt.update(|s, tx| {
            s.toggle_pin(s.space().active);
            reveal_selected(s, tx);
        });
        settle_column(&mut rt, &mut now);
        visible(&rt, rt.state.space().active);
        assert_eq!(rt.state.active_tab().unwrap().key, key);
    }
    rt.update(|s, tx| {
        s.new_space();
        reveal_selected(s, tx);
    });
    settle_column(&mut rt, &mut now);
    visible(&rt, 0);
    rt.update(|s, tx| {
        s.switch_space(0);
        reveal_selected(s, tx);
    });
    settle_column(&mut rt, &mut now);
    visible(&rt, rt.state.space().active);
    assert_eq!(rt.state.active_tab().unwrap().key, key);
}

#[test]
fn dragging_uses_the_actual_spacing_even_when_text_is_larger() {
    let _scale = exo_kit::TextScaleScope::enter(1.5);
    let mut rt = columns(many_tabs(180, 5, false), 790.0);
    jump_to(&mut rt, 150, 1.0);
    let (x, y) = visible(&rt, 148);
    let (_, target) = visible(&rt, 145);
    let moving = rt.state.space().tabs[148].key;
    rt.pointer_down(x, y);
    rt.pointer_move(x, target);
    rt.frame(1.1);
    rt.pointer_up(x, target);
    let mut now = 1.1;
    settle_column(&mut rt, &mut now);
    assert_eq!(rt.state.space().index_of(moving), Some(145));
    assert_eq!(rt.state.space().active, 150);
}

#[test]
fn losing_the_dragged_row_does_not_disable_later_selection_reveal() {
    for switch in [false, true] {
        let mut rt = columns(many_tabs(410, 2, false), 680.0);
        let (x, y) = visible(&rt, 6);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + ROW_STEP);
        rt.frame(1.0);
        assert!(rt.state.dragging.is_some());
        let mut now = 1.0;
        let last = row_key(&rt, 409);
        rt.update(|s, tx| {
            if switch { s.new_space(); }
            else { tx.scroll_into_view(last); }
        });
        settle_column(&mut rt, &mut now);
        rt.pointer_up(x, y + ROW_STEP);
        settle_column(&mut rt, &mut now);
        assert_eq!(rt.state.dragging, None, "switched spaces: {switch}");
        if switch { rt.update(|s, _| s.switch_space(0)); }
        jump_to(&mut rt, 187, now);
        visible(&rt, 187);
    }
}

#[test]
fn the_address_field_leads_to_one_keyboard_stop_for_each_tab_group() {
    use rune::Key;
    for pins in [9, 488] {
        let mut s = many_tabs(pins + 180, pins, false);
        s.select(0);
        let mut rt = columns(s, 740.0);
        let mut now = 1.0;
        rt.update(|_, tx| tx.focus("address", true));
        settle_column(&mut rt, &mut now);
        let mut order = Vec::new();
        for _ in 0..4 {
            rt.key(rune::KeyEvent { key: Key::Tab, mods: Default::default() });
            settle_column(&mut rt, &mut now);
            order.push(focused_key(&rt).unwrap_or_default());
        }
        assert_eq!(order, ["address-clear".to_string(), row_key(&rt, 0), row_key(&rt, pins), "new-tab".to_string()]);
    }
}

#[test]
fn the_compact_sidebar_keeps_four_pins_per_row_and_navigation_after_resize() {
    use exo_kit::proof::{Proof, settle};
    let mut proof = std::env::var_os("EXO_PROOF_DIR")
        .map(|_| (Proof::new(), exo_kit::proof::out_dir("pins")));
    for count in [8, 512] {
        let mut s = many_tabs(count + 2, count, false);
        s.select(0);
        s.settings.ui_scale = 1.25;
        s.focus_address = false;
        s.blocked = 1284;
        let mut rt = Proof::runtime(s, view, (1280.0, 600.0), 1.0);
        settle(&mut rt);
        for width in [1280, 640, 480, 720, 960] {
            rt.set_viewport((width as f32, 600.0), 1.0);
            settle(&mut rt);
            let side = rt.presented("sidebar").expect("sidebar").0;
            assert!(side[2] <= SIDEBAR_W && side[2] <= width as f32 * 0.41);
            let first = rt.presented(&row_key(&rt, 0)).unwrap().0;
            for i in 0..8 {
                let r = rt.presented(&row_key(&rt, i)).unwrap().0;
                assert!(r[2] >= 40.0 && r[3] >= 40.0 && r[0] >= side[0] && r[0] + r[2] <= side[0] + side[2] - 8.0, "{width} {count} pin {i}: {r:?} {side:?}");
                assert_eq!((first[1] - r[1]).abs() < 0.5, i < PIN_COLUMNS);
            }
            let key = row_key(&rt, 1);
            rt.update(|_, tx| tx.focus(key, true));
            settle(&mut rt);
            rt.key(rune::KeyEvent { key: rune::Key::Down, mods: Default::default() });
            settle(&mut rt);
            assert_eq!(focused_key(&rt), Some(row_key(&rt, 5)));
            for key in ["spaces", "new-space", "blocked-count"] {
                let r = rt.presented(key).unwrap_or_else(|| panic!("missing {key} at {width}")).0;
                assert!(r[0] >= side[0] - 0.5 && r[0] + r[2] <= side[0] + side[2] + 0.5, "{key} at {width}: {r:?} {side:?}");
            }
            if let Some((proof, dir)) = proof.as_mut() {
                proof.save(&mut rt, (width, 600), &dir.join(format!("pins-{count}-{width}.png")));
            }
        }
    }
}

#[test]
fn arrows_move_across_and_between_pin_rows_without_opening_pages() {
    use rune::Key;
    for pins in [7, 489] {
        let mut s = many_tabs(pins + 3, pins, false);
        s.select(0);
        let mut rt = columns(s, 660.0);
        let mut now = 1.0;
        let first = row_key(&rt, 0);
        rt.update(|_, tx| tx.focus(first, true));
        settle_column(&mut rt, &mut now);
        for (key, i) in [(Key::Right, 1), (Key::Down, 5), (Key::Left, 4), (Key::Up, 0),
            (Key::End, pins - 1), (Key::Up, pins - 5), (Key::Down, pins - 1)]
        {
            rt.key(rune::KeyEvent { key, mods: Default::default() });
            settle_column(&mut rt, &mut now);
            visible(&rt, i);
            assert_eq!(focused_key(&rt), Some(row_key(&rt, i)), "index={i}, pins={pins}");
            assert_eq!(rt.state.space().active, 0);
        }
        rt.key(rune::KeyEvent { key: Key::Enter, mods: Default::default() });
        settle_column(&mut rt, &mut now);
        assert_eq!(rt.state.space().active, pins - 1);
    }
}

#[test]
fn rapid_pin_navigation_never_opens_the_previously_focused_destination() {
    use rune::Key;
    for pins in [12, 250] {
        let mut s = many_tabs(pins, pins, false);
        s.select(0);
        let mut rt = columns(s, 690.0);
        let mut now = 1.0;
        let first = row_key(&rt, 0);
        rt.update(|_, tx| tx.focus(first, true));
        settle_column(&mut rt, &mut now);
        for key in [Key::Down, Key::Enter] {
            rt.key(rune::KeyEvent { key, mods: Default::default() });
        }
        settle_column(&mut rt, &mut now);
        assert_eq!(rt.state.space().active, 4);
    }
}

#[test]
fn a_keyboard_ring_stays_whole_against_the_sides_and_ends_of_the_scroll_area() {
    for (folded, pins, index) in [(false, 488, 0), (false, 488, 487), (true, 8, 511), (false, 8, 511), (false, 0, 0)] {
        let mut rt = columns(many_tabs(512, pins, folded), 720.0);
        jump_to(&mut rt, index, 1.0);
        let target = row_key(&rt, index);
        let mut now = 1.1;
        for key in [target.as_str(), "new-tab"] {
            if folded && key == "new-tab" { continue }
            rt.update(|_, tx| {
                tx.scroll_into_view(key);
                tx.focus_when_shown(key, true);
            });
            settle_column(&mut rt, &mut now);
            assert_eq!(focused_key(&rt).as_deref(), Some(key));
            let ([left, top, width, height], _) = rt.presented("tab-scroll").unwrap();
            let (x, y) = center(&rt, key);
            let outer = rt.instances.iter().find(|i| {
                i.border.iter().zip([169.0, 196.0, 255.0, 255.0]).all(|(v, expected)| (v * 255.0 - expected).abs() < 0.5)
                    && (i.rect[0] + i.rect[2] / 2.0 - x).abs() < 1.0 && (i.rect[1] + i.rect[3] / 2.0 - y).abs() < 1.0
            }).unwrap_or_else(|| panic!("missing keyboard focus on {key}"));
            let [l, t, w, h] = outer.rect;
            assert!(l >= left - 0.5 && t >= top - 0.5 && l + w <= left + width + 0.5 && t + h <= top + height + 0.5,
                "clipped keyboard focus on {key}: {:?} in {left}, {top}, {width}, {height}", outer.rect);
            assert!(rt.instances.iter().any(|i| {
                i.border[3] > 0.95 && i.border[0] < 0.05 && (i.rect[0] - l - exo_kit::FOCUS_RING_WIDTH).abs() < 0.5
                    && (i.rect[1] - t - exo_kit::FOCUS_RING_WIDTH).abs() < 0.5
            }), "focus on a white selected pill still needs its dark inner ring");
        }
    }
}

#[test]
fn type_ahead_never_opens_the_former_occupant_of_a_reordered_row() {
    use rune::Key;
    for folded in [false, true] {
        for (match_at, close) in [(6, false), (7, true), (174, false), (174, true)] {
            let mut s = many_tabs(220, 0, folded);
            s.space_mut().tabs[match_at].title = "Zebra page".into();
            let right = s.space().tabs[match_at].key;
            let start = s.space().tabs[0].key;
            let mut rt = columns(s, 680.0);
            let top = row_key(&rt, 0);
            let mut now = 1.0;
            rt.update(|_, tx| tx.focus(top, true));
            settle_column(&mut rt, &mut now);
            if close { rt.state.close(5); }
            else { rt.state.move_tab(match_at, match_at + 3); }
            // A key can arrive with the previous layout still committed.
            rt.key(rune::KeyEvent { key: Key::Text("z".into()), mods: Default::default() });
            let name = focused_key(&rt);
            assert!(name.is_none() || [row_key(&rt, 0), format!("tab-{right}")].contains(name.as_ref().unwrap()),
                "stale match on {name:?}, expected {right}, match at {match_at}");
            rt.key(rune::KeyEvent { key: Key::Enter, mods: Default::default() });
            settle_column(&mut rt, &mut now);
            let selected = rt.state.active_tab().unwrap().key;
            assert!([start, right].contains(&selected),
                "the stale match selected {selected} instead of {right}; close={close}, folded={folded}");
        }
    }
}

#[test]
fn cancellation_restores_the_source_order_even_when_the_active_space_changes() {
    for active in [3, 5, 8] {
        let mut s = many_tabs(180, 2, false);
        s.select(active);
        let order: Vec<u64> = s.space().tabs.iter().map(|t| t.key).collect();
        let mut rt = columns(s, 720.0);
        let (x, y) = visible(&rt, 5);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 4.0 * ROW_STEP);
        rt.frame(1.0);
        assert_eq!(rt.state.space().tabs[9].key, order[5]);
        rt.update(|s, _| s.new_space());
        let mut now = 1.0;
        settle_column(&mut rt, &mut now);
        rt.pointer_up(x, y + 4.0 * ROW_STEP);
        settle_column(&mut rt, &mut now);
        assert!(rt.state.dragging.is_none());
        assert_eq!(rt.state.current, 1);
        assert!(rt.state.active_tab().unwrap().is_blank());
        let sp = &rt.state.spaces[0];
        assert_eq!(sp.index_of(order[5]), Some(5));
        assert!(sp.tabs.iter().map(|t| t.key).eq(order));
        assert_eq!(sp.active, active);
    }
}

#[test]
fn old_sections_expire_after_a_same_length_replacement_and_a_pin_move() {
    let mut s = many_tabs(160, 40, false);
    let tab = |s: &State| TabSection::new(s.space(), s.space().pins(), false, false);
    let pin = |s: &State| TabSection::new(s.space(), 0, true, false);
    let old = tab(&s);
    let first = old.tab(&s, 0).unwrap().key;
    s.close(40);
    s.open_tab("https://new.test/", true);
    assert_eq!(s.space().tabs.len(), 160);
    assert!(old.tab(&s, 0).is_none());
    assert_ne!(tab(&s).tab(&s, 0).unwrap().key, first);
    let old = pin(&s);
    let moved = old.tab(&s, 2).unwrap().key;
    s.move_tab(2, 39);
    assert!(old.tab(&s, 2).is_none());
    assert_eq!(pin(&s).tab(&s, 39).unwrap().key, moved);
    let old = tab(&s);
    s.toggle_pin(41);
    assert!(old.tab(&s, 1).is_none());
    assert!(pin(&s).tab(&s, 40).is_some());
}

#[test]
fn a_cancelled_drag_respects_intervening_closes_and_explicit_moves() {
    let mut s = many_tabs(80, 4, false);
    let initial: Vec<_> = s.space().tabs.iter().map(|t| t.key).collect();
    let moved = initial[8];
    s.begin_tab_drag(moved);
    s.drag_tab_by(moved, 12);
    s.close(6);
    s.finish_tab_drag(moved, true);
    assert!(s.space().tabs.iter().map(|t| t.key).eq(initial.iter().copied().filter(|&k| k != initial[6])));
    s.add_space("Another");
    s.begin_tab_drag(moved);
    s.drag_tab_by(moved, 12);
    s.move_to_space(s.space().index_of(moved).unwrap(), 1);
    s.finish_tab_drag(moved, true);
    assert!(s.dragging.is_none());
    assert_eq!(s.locate(moved), Some((1, 0)));
}

#[test]
fn cancelling_a_drag_skips_neighbours_that_have_become_pins() {
    for pin in [2, 4] {
        let mut s = many_tabs(6, 0, false);
        s.select(pin);
        let before: Vec<_> = s.space().tabs.iter().map(|t| t.key).collect();
        let moved = before[3];
        s.begin_tab_drag(moved);
        s.drag_tab_by(moved, 2);
        s.toggle_pin(s.space().active);
        s.new_space();
        s.finish_tab_drag(moved, true);
        let source = &s.spaces[0];
        assert_eq!(source.tabs[0].key, before[pin]);
        assert_eq!(source.active, 0);
        assert!(source.tabs[1..].iter().map(|t| t.key).eq(before.iter().copied().filter(|&k| k != before[pin])));
    }
}

#[test]
fn dragging_the_top_visible_row_keeps_it_under_the_pointer() {
    for (pins, source) in [(8, 8), (0, 0), (4, 160)] {
        let mut s = many_tabs(512, pins, false);
        s.select(0);
        let mut rt = columns(s, 720.0);
        let mut now = 1.0;
        let moving = row_key(&rt, source);
        if source != pins {
            rt.update(|_, tx| tx.scroll_key_to(moving.clone(), 0.0));
            settle_column(&mut rt, &mut now);
        }
        let (x, y) = visible(&rt, source);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        settle_column(&mut rt, &mut now);
        for step in 1..=4 {
            let target = y + ROW_STEP * step as f32;
            rt.pointer_move(x, target);
            settle_column(&mut rt, &mut now);
            assert_eq!(row_key(&rt, source + step), moving);
            let (_, actual) = center(&rt, &moving);
            assert!((target - actual).abs() < 1.0, "{pins} pins, source {source}, step {step}: moved to {actual} at pointer {target}");
        }
        rt.pointer_up(x, y + 4.0 * ROW_STEP);
        settle_column(&mut rt, &mut now);
        assert_eq!(row_key(&rt, source + 4), moving);
    }
}

#[test]
fn jumping_the_pin_scrollbar_paints_every_visible_tile_in_the_same_frame() {
    let count = 512;
    for height in [480.0, 960.0, 1440.0] {
        let mut s = many_tabs(count, count, false);
        s.select(0);
        let mut rt = columns(s, height);
        let ([_, top, _, clip], _) = rt.presented("tab-scroll").unwrap();
        let ([x, y, width, tile_height], _) = rt.presented(&row_key(&rt, 0)).unwrap();
        let dx = rt.presented(&row_key(&rt, 1)).unwrap().0[0] - x;
        let dy = rt.presented(&row_key(&rt, PIN_COLUMNS)).unwrap().0[1] - y;
        assert!(width > 0.0 && tile_height > 0.0 && dx > 0.0 && dy > 0.0);
        let mut clipped = (false, false);
        let mut now = 1.0;
        for target in [167.0, 1309.0, 3988.0, 2147.0, 5500.0, 650.0, 0.0] {
            rt.update(|_, tx| tx.scroll_to_instant("tab-scroll", 0.0, target));
            rt.frame(now);
            now += 1.0 / 60.0;
            let at = rt.scroll_offset_f64("tab-scroll").unwrap().1 as f32;
            // The tallest viewport reaches the bottom before 5500.
            if target == 5500.0 { assert!((4400.0..=5500.5).contains(&at)); }
            else { assert!((at - target).abs() < 0.5, "scroll stayed at {at} for {target}"); }
            let mut rows = 0;
            for row in 0..count / PIN_COLUMNS {
                let expected_y = y + row as f32 * dy - at;
                let bottom = expected_y + tile_height;
                if bottom <= top || expected_y >= top + clip { continue }
                // A sliver can be visible with its centre outside the scroll area.
                clipped.0 |= expected_y + tile_height / 2.0 < top;
                clipped.1 |= expected_y + tile_height / 2.0 >= top + clip;
                rows += 1;
                for col in 0..PIN_COLUMNS {
                    let key = row_key(&rt, row * PIN_COLUMNS + col);
                    let ([left, shown, w, h], _) = rt.presented(&key).unwrap_or_else(|| panic!("missing {key} at {at}"));
                    assert!((w - width).abs() < 0.5 && (h - tile_height).abs() < 0.5);
                    assert!((left - x - col as f32 * dx).abs() < 0.5);
                    assert!((shown - expected_y).abs() < 0.5, "row {row} at {shown}, expected {expected_y}");
                }
            }
            assert!(rows > 4);
        }
        assert_eq!(clipped, (true, true), "no clipped tile at one edge of {height}");
        assert_eq!(rt.state.space().active, 0);
        assert!(rt.state.space().tabs.iter().all(|tab| tab.page.is_none()));
    }
}

#[test]
fn a_key_after_the_rename_field_closes_never_reaches_a_missing_edit() {
    let mut s = State::from_session(None, Default::default());
    s.new_space();
    let here = s.space().id;
    s.renaming = Some((here, rune::TextEdit::new("Draft")));
    s.focus_key = Some("rename-space");
    let mut rt = columns(s, 720.0);
    exo_kit::proof::settle(&mut rt);
    // Escape ends the rename; text typed in the same batch must go nowhere.
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() });
    rt.key(rune::KeyEvent { key: rune::Key::Text("x".into()), mods: Default::default() });
    // Something else ends it while the field still has the keys.
    rt.update(|s, _| s.renaming = Some((here, rune::TextEdit::new("Again"))));
    exo_kit::proof::settle(&mut rt);
    rt.update(|s, _| s.renaming = None);
    rt.key(rune::KeyEvent { key: rune::Key::Text("y".into()), mods: Default::default() });
    rt.key(rune::KeyEvent { key: rune::Key::Backspace, mods: Default::default() });
    exo_kit::proof::settle(&mut rt);
    assert!(rt.state.renaming.is_none());
    assert!(rt.state.spaces.iter().all(|sp| !sp.name.contains('x') && !sp.name.contains('y')));
}