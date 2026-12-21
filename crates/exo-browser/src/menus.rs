//! The glass menus (Exo's own, as Exo Launcher draws them): the main menu, a tab's, a space's and
//! the history panel's "Clear…".

use std::rc::Rc;

use exo_kit::{Btn, ContextMenuSpec, FG, IconBtn, MENU_ROW_GAP, MENU_ROW_H, MENU_ROW_PAD_X, MenuAnchor, MenuEntry, MenuItem};
use rune::{Align, El, Side, Tx, el, row, text};

use crate::keys::Shortcut;
use crate::model::{HUE_NAMES, HUES, MenuKind, Panel, State};

const WIDTH: f32 = 280.0;

fn item(key: &str, label: impl Into<String>) -> MenuItem<State> { MenuItem::new(key, label) }

fn entry(i: MenuItem<State>) -> MenuEntry<State> { MenuEntry::item(i) }

/// The site of the active page, when it has one.
pub fn site(s: &State) -> Option<String> {
    let t = s.active_tab().filter(|t| !t.private && t.page_url == t.url
        && (t.url.starts_with("https://") || t.url.starts_with("http://")))?;
    let (page, id) = (t.page?, t.document?);
    if s.engine.as_ref().is_some_and(|e| e.interactive_document(page) != Some(id)) { return None }
    exo_shield::site_of(&t.url)
}

pub fn layers(s: &State, window: (f32, f32)) -> Vec<El> {
    let Some(menu) = &s.menu else { return Vec::new() };
    let (entries, anchor, width) = match menu.kind {
        MenuKind::Palette => return vec![crate::palette::layer(s, window)],
        MenuKind::Shortcut(edit) => return vec![crate::shortcuts::dialog(s, edit)],
        MenuKind::Main => (main_entries(s), MenuAnchor::Element { key: "main-menu".into(), side: Side::Bottom, align: Align::End, gap: 6.0 }, WIDTH),
        MenuKind::Tab(key) => (tab_entries(s, key), point(menu.at), 260.0),
        MenuKind::Space(id) => (space_entries(s, id), point(menu.at), 220.0),
        MenuKind::ClearHistory => (clear_entries(), MenuAnchor::Element { key: "clear-history".into(), side: Side::Bottom, align: Align::End, gap: 6.0 }, 220.0),
    };
    let entries = tidy(entries);
    if entries.is_empty() { return Vec::new() }
    // The open submenu is kept by its row's key: rows coming or going above it (an agent's Stop)
    // leave it on the same row.
    let keys: Rc<Vec<Option<String>>> = Rc::new(entries.iter().map(|e| match e { MenuEntry::Item(i) => Some(i.key.clone()), _ => None }).collect());
    let open = menu.submenu.as_ref().and_then(|k| keys.iter().position(|x| x.as_ref() == Some(k)));
    exo_kit::context_menu_layers(ContextMenuSpec {
        id: format!("menu-{:?}", menu.kind),
        anchor,
        width,
        open_submenu: open,
        return_focus: None,
        gamepad_focus: false,
        entries,
        on_dismiss: Rc::new(|s: &mut State, _: &mut Tx| s.close_menu()),
        on_submenu: Rc::new(move |s: &mut State, idx: Option<usize>, _: &mut Tx| if let Some(m) = &mut s.menu { m.submenu = idx.and_then(|i| keys.get(i).cloned().flatten()) }),
    })
}

/// Leaves out what can't be done here (on glass a greyed item reads as live), and the rules
/// that would then stand doubled or at an end.
fn tidy(entries: Vec<MenuEntry<State>>) -> Vec<MenuEntry<State>> {
    let mut out: Vec<MenuEntry<State>> = Vec::new();
    for e in entries {
        match e {
            MenuEntry::Item(i) if i.disabled => {}
            MenuEntry::Item(mut i) => {
                if let Some(sub) = i.submenu.take() { i.submenu = Some(tidy(sub)); }
                out.push(MenuEntry::Item(i));
            }
            MenuEntry::Separator if out.is_empty() || matches!(out.last(), Some(MenuEntry::Separator)) => {}
            other => out.push(other),
        }
    }
    while matches!(out.last(), Some(MenuEntry::Separator)) { out.pop(); }
    out
}

fn point(at: Option<(f32, f32)>) -> MenuAnchor {
    let (x, y) = at.unwrap_or((0.0, 0.0));
    MenuAnchor::Point(x, y)
}

/// Runs a shortcut from a menu, after the menu has gone.
fn act(s: &mut State, shortcut: Shortcut, tx: &mut Tx) {
    s.close_menu();
    crate::run(s, shortcut, tx);
}

fn main_entries(s: &State) -> Vec<MenuEntry<State>> {
    let here = site(s);
    let page = s.active_tab().is_some_and(|t| t.page.is_some() && !t.is_blank());
    let (shield_on, allowed, hidden) = match (&s.shield, &here) {
        (Some(b), Some(host)) => {
            let b = b.borrow();
            (b.prefs().enabled, b.prefs().allowed_sites.contains(host), b.prefs().hidden.get(host).is_some_and(|v| !v.is_empty()))
        }
        (Some(b), None) => (b.borrow().prefs().enabled, false, false),
        _ => (false, false, false),
    };
    let i = |key: &str, label: &str, icon: El| item(key, label).icon(icon);
    // The page's own tools, one level down: the menu itself stays short.
    let mut tools = vec![
        entry(i("hide", "Hide something", exo_kit::icon_eye_off(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::HideElement)).disabled(!s.can_pick_element()).on_select(|s, tx| act(s, Shortcut::HideElement, tx))),
        entry(i("unhide", "Show what's hidden", exo_kit::icon_eye(16.0, FG)).disabled(!hidden).on_select(|s, _| {
            s.close_menu();
            if let Some(host) = site(s) { s.unhide_site(&host) }
        })),
    ];
    if here.is_some() {
        tools.push(entry(i("allow-ads", "Allow ads here", exo_kit::icon_shield(16.0, FG)).checked(allowed).disabled(!shield_on).on_select(|s, _| {
            s.close_menu();
            if let Some(host) = site(s) { s.toggle_allow(&host) }
        })));
    }
    tools.extend([
        MenuEntry::Separator,
        entry(i("print", "Print", exo_kit::icon_notes(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Print)).on_select(|s, _| {
            s.close_menu();
            s.with_page(|e, t| e.exec_script(t, "window.print()"));
        })),
        entry(i("devtools", "Developer tools", exo_kit::icon_wrench(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::DevTools)).on_select(|s, tx| act(s, Shortcut::DevTools, tx))),
    ]);
    let mut out = Vec::new();
    // An agent at work can be stopped from here too (the top bar is away in full screen).
    if let Some((who, _, runs)) = s.agent_run_label() {
        let label = if runs > 1 { "Stop all agents".to_string() } else { format!("Stop {who}") };
        out.push(entry(i("stop-agents", &label, exo_kit::icon_stop(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::StopAgents)).on_select(|s, _| { s.close_menu(); s.stop_agent_runs() })));
        out.push(MenuEntry::Separator);
    }
    if crate::update::waiting().is_some() {
        out.push(entry(i("update", "Restart to update", exo_kit::icon_refresh(16.0, FG)).on_select(|s, _| { s.close_menu(); crate::install_update_now(s) })));
        out.push(MenuEntry::Separator);
    }
    out.extend([
        entry(i("palette", "Search tabs and pages", exo_kit::icon_search(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::SwitchTab)).on_select(|s, tx| act(s, Shortcut::SwitchTab, tx))),
        entry(i("new-tab", "New tab", exo_kit::icon_plus(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::NewTab)).on_select(|s, tx| act(s, Shortcut::NewTab, tx))),
        entry(i("private", "New private tab", exo_kit::icon_lock(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::NewPrivateTab)).on_select(|s, tx| act(s, Shortcut::NewPrivateTab, tx))),
        entry(i("new-space", "New space", exo_kit::icon_grid(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::NewSpace)).on_select(|s, tx| act(s, Shortcut::NewSpace, tx))),
        MenuEntry::Separator,
        entry(i("history", "History", exo_kit::icon_clock(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::History)).on_select(|s, _| s.open_panel(Panel::History))),
        entry(i("bookmarks", "Bookmarks", exo_kit::icon_bookmark(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Bookmarks)).on_select(|s, _| s.open_panel(Panel::Bookmarks))),
        entry(i("downloads", "Downloads", exo_kit::icon_download(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Downloads)).on_select(|s, _| s.open_panel(Panel::Downloads))),
        MenuEntry::Separator,
    ]);
    if page { out.push(zoom_row(s)); }
    out.extend([
        entry(i("quiet", "Quiet", exo_kit::icon_app_window(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Quiet)).checked(s.quiet).on_select(|s, tx| act(s, Shortcut::Quiet, tx))),
        entry(i("full-screen", "Full screen", exo_kit::icon_win_maximize(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::FullScreen)).checked(s.full_screen).on_select(|s, tx| act(s, Shortcut::FullScreen, tx))),
        entry(i("reader", "Reading mode", exo_kit::icon_notes(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Reader)).disabled(!page).on_select(|s, tx| act(s, Shortcut::Reader, tx))),
        entry(i("pip", "Float the video", exo_kit::icon_overlay(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::FloatVideo)).disabled(!page).on_select(|s, tx| act(s, Shortcut::FloatVideo, tx))),
        entry(i("darken", "Darken light pages", exo_kit::icon_weather_moon(16.0, FG)).checked(s.settings.darken_pages).on_select(|s, _| {
            s.close_menu();
            let mut next = s.settings.clone();
            next.darken_pages = !next.darken_pages;
            s.set_settings(next);
        })),
        entry(i("page-tools", "This page", exo_kit::icon_wrench(16.0, FG)).disabled(!page).submenu(tools)),
        MenuEntry::Separator,
        entry(i("import", "Import from a browser", exo_kit::icon_folder_open(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Import)).on_select(|s, _| s.open_panel(Panel::Import))),
        entry(i("settings", "Settings", exo_kit::icon_settings(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Settings)).on_select(|s, _| s.open_panel(Panel::Settings))),
    ]);
    out
}

/// Zoom in one row, as − 100% +: the menu stays open while it steps, and the percentage puts the
/// page back to its actual size.
fn zoom_row(s: &State) -> MenuEntry<State> {
    let zoom = s.active_tab().map_or(1.0, |t| t.zoom);
    let node = row().key("zoom-row").w_full().min_h(MENU_ROW_H).px(MENU_ROW_PAD_X).gap(MENU_ROW_GAP).center_y()
        .child(el().size(16.0, 16.0).center().child(exo_kit::icon_zoom_in(16.0, FG)))
        .child(text("Zoom").font(exo_kit::type_menu()).color(FG).grow(1.0))
        .child(IconBtn::quiet("zoom-out", "Zoom out (Ctrl+Minus)", exo_kit::icon_minus(16.0, FG)).compact()
            .on_press(|s: &mut State| s.zoom(Some(1.0 / 1.1))))
        .child(Btn::quiet("zoom-reset", format!("{:.0}%", zoom * 100.0)).compact().on_press(|s: &mut State| s.zoom(None)))
        .child(IconBtn::quiet("zoom-in", "Zoom in (Ctrl+Plus)", exo_kit::icon_plus(16.0, FG)).compact()
            .on_press(|s: &mut State| s.zoom(Some(1.1))));
    MenuEntry::Row(node, MENU_ROW_H)
}

fn tab_entries(s: &State, key: u64) -> Vec<MenuEntry<State>> {
    let sp = s.space();
    let Some(index) = sp.index_of(key) else { return Vec::new() };
    let tab = &sp.tabs[index];
    let in_pair = s.split_tab().is_some_and(|t| t.key == key) || (sp.split.is_some() && index == sp.active);
    let marked = !tab.private && s.store.as_ref().is_some_and(|st| !tab.is_blank() && st.is_bookmarked(&tab.url));
    // Every action finds the tab again by its key: the menu may outlive a move.
    let on = move |f: fn(&mut State, usize)| move |s: &mut State, tx: &mut Tx| {
        s.close_menu();
        if let Some(i) = s.space().index_of(key) { s.tab_action(tx, |s| f(s, i)) }
    };
    let mut spaces: Vec<MenuEntry<State>> = s.spaces.iter().enumerate().filter(|(i, _)| *i != s.current).map(|(_, other)| {
        let id = other.id;
        entry(item(&format!("move-{id}"), other.name.clone())
            .icon(el_dot(other.hue))
            .on_select(move |s, tx| {
                s.close_menu();
                if let (Some(i), Some(target)) = (s.space().index_of(key), s.spaces.iter().position(|sp| sp.id == id)) {
                    s.tab_action(tx, |s| s.move_to_space(i, target));
                }
            }))
    }).collect();
    if !spaces.is_empty() { spaces.push(MenuEntry::Separator); }
    spaces.push(entry(item("move-new", "New space").icon(exo_kit::icon_plus(16.0, FG)).on_select(move |s, tx| {
        s.close_menu();
        let n = s.spaces.len() + 1;
        s.add_space(&format!("Space {n}"));
        if let Some(i) = s.space().index_of(key) { s.tab_action(tx, |s| s.move_to_space(i, s.spaces.len() - 1)) }
    })));
    let url = exo_url::without_userinfo(&tab.url).into_owned();
    let mut out = vec![
        entry(item("reload", "Reload").icon(exo_kit::icon_refresh(16.0, FG)).disabled(tab.page.is_none()).on_select(on(|s, i| {
            let t = &s.space().tabs[i];
            if let (Some(e), Some(p)) = (s.engine_for(t.private), t.page) { e.reload(p); }
        }))),
        entry(item("duplicate", "Duplicate").icon(exo_kit::icon_copy(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::Duplicate)).disabled(tab.is_blank()).on_select(on(State::duplicate))),
        entry(item("pin", if tab.pinned { "Unpin" } else { "Pin" }).icon(if tab.pinned { exo_kit::icon_pin_filled(16.0, FG) } else { exo_kit::icon_pin(16.0, FG) })
            .hint(s.settings.shortcuts.hint(Shortcut::TogglePin)).disabled(tab.private).on_select(on(State::toggle_pin))),
    ];
    if tab.playing || tab.muted {
        out.push(entry(item("mute", if tab.muted { "Unmute" } else { "Mute" }).icon(if tab.muted { exo_kit::icon_volume(16.0, FG) } else { exo_kit::icon_volume_off(16.0, FG) }).on_select(on(State::toggle_mute))));
    }
    out.extend([
        entry(item("copy", "Copy link").icon(exo_kit::icon_link(16.0, FG)).disabled(tab.is_blank() || !s.may_name(tab.private)).on_select(move |s, tx| { s.close_menu(); tx.copy(url.clone()) })),
        entry(item("bookmark", if marked { "Remove bookmark" } else { "Bookmark" }).icon(if marked { exo_kit::icon_bookmark_filled(16.0, FG) } else { exo_kit::icon_bookmark(16.0, FG) })
            .disabled(tab.is_blank() || tab.private).on_select(on(|s, i| { if i != s.space().active { s.select(i); } s.toggle_bookmark() }))),
        MenuEntry::Separator,
        if in_pair {
            entry(item("swap-split", "Swap split panes").icon(exo_kit::icon_shuffle(16.0, FG)).on_select(|s, _| { s.close_menu(); s.swap_split() }))
        } else {
            entry(item("split", "Show beside the current tab").icon(exo_kit::icon_app_window(16.0, FG)).disabled(index == sp.active).on_select(on(State::split_with)))
        },
        if in_pair {
            entry(item("unsplit", "End split view").icon(exo_kit::icon_app_window(16.0, FG)).on_select(|s, _| { s.close_menu(); s.unsplit() }))
        } else {
            entry(item("unsplit-off", "End split view").disabled(true))
        },
        entry(item("move", "Move to space").icon(exo_kit::icon_arrow_right(16.0, FG)).submenu(spaces)),
        MenuEntry::Separator,
        entry(item("close", "Close").icon(exo_kit::icon_close(16.0, FG)).hint(s.settings.shortcuts.hint(Shortcut::CloseTab)).on_select(on(State::close))),
        entry(item("close-others", "Close other tabs").on_select(on(State::close_others))),
        entry(item("close-below", "Close tabs below").on_select(on(State::close_below))),
    ]);
    out
}

fn el_dot(hue: f32) -> El {
    rune::el().size(16.0, 16.0).center().child(rune::el().size(10.0, 10.0).radius(5.0).fill(crate::view::space_ink(hue)))
}

fn space_entries(s: &State, id: u64) -> Vec<MenuEntry<State>> {
    let Some(sp) = s.spaces.iter().find(|sp| sp.id == id) else { return Vec::new() };
    let colours = HUES.iter().zip(HUE_NAMES).map(|(&hue, name)| {
        entry(item(&format!("hue-{name}"), name).icon(el_dot(hue)).checked((sp.hue - hue).abs() < 0.5).on_select(move |s, _| {
            s.close_menu();
            if let Some(sp) = s.spaces.iter_mut().find(|sp| sp.id == id) { sp.hue = hue; }
            s.touch();
        }))
    }).collect();
    vec![
        entry(item("rename", "Rename").icon(exo_kit::icon_edit(16.0, FG)).on_select(move |s, _| {
            s.close_menu();
            let Some(sp) = s.spaces.iter().find(|sp| sp.id == id) else { return };
            let name = sp.name.clone();
            let mut edit = rune::TextEdit::new(name.clone());
            edit.set_selection(0, name.len());
            s.renaming = Some((id, edit));
            s.focus_key = Some("rename-space");
        })),
        entry(item("colour", "Colour").icon(exo_kit::icon_sparkles(16.0, FG)).submenu(colours)),
        MenuEntry::Separator,
        entry(item("delete", "Delete space").icon(exo_kit::icon_trash(16.0, FG)).danger().disabled(s.spaces.len() < 2).on_select(move |s, tx| {
            s.close_menu();
            if let Some(i) = s.spaces.iter().position(|sp| sp.id == id) { s.tab_action(tx, |s| s.delete_space(i)) }
        })),
    ]
}

fn clear_entries() -> Vec<MenuEntry<State>> {
    let clear = |key: &str, label: &str, secs: Option<i64>| entry(item(key, label).on_select(move |s, _| {
        s.close_menu();
        s.clear_data(secs.map(|d| crate::model::now_unix() - d));
    }));
    vec![
        clear("hour", "The last hour", Some(3600)),
        clear("day", "The last day", Some(86_400)),
        clear("week", "The last week", Some(7 * 86_400)),
        MenuEntry::Separator,
        entry(item("all", "Everything").icon(exo_kit::icon_trash(16.0, FG)).danger().on_select(|s, _| { s.close_menu(); s.clear_data(None) })),
    ]
}