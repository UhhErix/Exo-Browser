//! Ctrl+K searches local tabs, spaces, bookmarks, history and commands.
//! The web is contacted only when the user chooses a destination.

use crate::keys::{COMMANDS, Shortcut};
use crate::model::{MenuKind, State};
use crate::urls;
use exo_kit::{ExoScrollBar, FG, IconBtn, PRIMARY_FG, SPACE_8, SPACE_16};
use rune::{El, Key, KeyEvent, ScrollFade, ScrollSpec, TextEdit, Tx, col, edit_access, el, row, text, text_input};
use std::cmp::Reverse;
use std::rc::Rc;

const INPUT: &str = "browser-search";
const MAX_RESULTS: usize = 32;

#[derive(Default)]
pub struct Palette {
    edit: TextEdit,
    scope: Scope,
    origin: Option<u64>,
    searched: Option<String>,
    dirty: bool,
    rows: Rc<[Choice]>,
    selected: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Tab(u64, String),
    Space(u64),
    Command(Shortcut),
    SwapSplit,
    EndSplit,
    SplitNext,
    Open(String, Source),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source { Address, Search, History, Bookmark }

#[derive(Clone, Debug, PartialEq)]
struct Choice {
    title: String,
    detail: String,
    action: Action,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Scope { #[default] All, Tabs, Spaces, Commands }

const SCOPES: [(&str, &str, Scope); 4] = [
    ("scope-all", "All", Scope::All), ("scope-tabs", "@  Tabs", Scope::Tabs),
    ("scope-spaces", "#  Spaces", Scope::Spaces), ("scope-commands", ">  Commands", Scope::Commands),
];

fn step_scope(current: Scope, reverse: bool) -> Scope {
    let i = SCOPES.iter().position(|s| s.2 == current).unwrap_or_default();
    let delta = if reverse { SCOPES.len() - 1 } else { 1 };
    SCOPES[(i + delta) % SCOPES.len()].2
}

fn parse(mode: Scope, input: &str) -> (Scope, &str) {
    let input = input.trim();
    if mode != Scope::All { return (mode, input) }
    match input.as_bytes().first() {
        Some(b'@') => (Scope::Tabs, input[1..].trim_start()),
        Some(b'#') => (Scope::Spaces, input[1..].trim_start()),
        Some(b'>') => (Scope::Commands, input[1..].trim_start()),
        _ => (Scope::All, input),
    }
}

/// Prefer exact names, then prefixes, then all-words anywhere, then word-initial acronyms
/// (e.g. "dt" -> "Developer tools", "nt" -> "New tab").
fn score(query: &str, title: &str, detail: &str) -> Option<u8> {
    if query.is_empty() { return Some(0) }
    let title = title.to_lowercase();
    if title == query { return Some(0) }
    if title.starts_with(query) { return Some(1) }
    let detail = detail.to_lowercase();
    if query.split_whitespace().all(|w| title.contains(w) || detail.contains(w)) { return Some(2) }
    // Single-word shorthand: match across word initials of the title (e.g. "dt" -> "developer tools").
    if !query.contains(char::is_whitespace) && query.chars().count() >= 2 {
        let mut q = query.chars().peekable();
        for word in title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
            let mut chars = word.chars();
            while let (Some(&want), Some(have)) = (q.peek(), chars.next()) {
                if want == have { q.next(); } else { break }
            }
            if q.peek().is_none() { return Some(3) }
        }
    }
    None
}

pub fn available(s: &State, action: Shortcut) -> bool {
    use Shortcut::*;
    let tab = s.active_tab();
    let page = s.panel.is_none() && tab.is_some_and(|t| !t.is_blank() && t.page.is_some());
    match action {
        SwitchTab | Commands | Nth(_) => false,
        Back => page && tab.is_some_and(|t| t.can_back),
        Forward => page && tab.is_some_and(|t| t.can_forward),
        TogglePin | Bookmark => page && tab.is_some_and(|t| !t.private),
        HideElement => page && s.can_pick_element(),
        Find | Reader | FloatVideo | Print | DevTools | Duplicate | Reload |
        ZoomIn | ZoomOut | ZoomReset => page,
        ReopenClosed => !s.closed.is_empty(),
        RecentTab | ReverseRecent | NextTab | PrevTab => s.space().tabs.len() > 1,
        StopAgents => !s.agents.runs.is_empty(),
        _ => true,
    }
}

fn command_matches(s: &State, q: &str) -> Vec<Choice> {
    let mut matches = Vec::new();
    for &(action, name, _) in COMMANDS {
        if !available(s, action) { continue }
        let hint = s.settings.shortcuts.hint(action);
        if let Some(rank) = score(q, name, &hint) {
            matches.push((rank, Choice { title: name.into(), detail: hint.into(), action: Action::Command(action) }));
        }
    }
    if s.split_tab().is_some() {
        for (name, action) in [("Swap split panes", Action::SwapSplit), ("End split view", Action::EndSplit)] {
            if let Some(rank) = score(q, name, "split") {
                matches.push((rank, Choice { title: name.into(), detail: String::new(), action }));
            }
        }
    } else if s.panel.is_none() && s.space().tabs.len() > 1
        && let Some(rank) = score(q, "Split with next tab", "split side by side")
    {
        matches.push((rank, Choice { title: "Split with next tab".into(), detail: String::new(), action: Action::SplitNext }));
    }
    let private_first = q.is_empty() && s.active_tab().is_some_and(|t| t.private);
    matches.sort_by_key(|(rank, row)| (*rank, private_first && row.action != Action::Command(Shortcut::NewPrivateTab)));
    matches.into_iter().map(|(_, item)| item).collect()
}

fn choices(s: &State, input: &str) -> Vec<Choice> {
    let (scope, query) = parse(s.palette.scope, input);
    let cleaned = urls::safe_input(query);
    let query = cleaned.as_ref();
    let q = query.to_lowercase();
    if scope == Scope::Commands { return command_matches(s, &q) }

    let active = s.active_tab();
    let private = active.is_some_and(|t| t.private);
    let mut tabs = Vec::new();
    let mut spaces = Vec::new();
    for (si, sp) in s.spaces.iter().enumerate() {
        if scope != Scope::Tabs && si != s.current
            && (sp.tabs.iter().any(|t| t.private == private) || (!private && sp.tabs.is_empty()))
            && let Some(rank) = score(&q, &sp.name, "")
        {
            spaces.push((rank, Choice { title: sp.name.clone(), detail: "Space".into(), action: Action::Space(sp.id) }));
        }
        if scope == Scope::Spaces { continue }
        for t in &sp.tabs {
            if t.private != private || t.is_blank() || active.is_some_and(|a| a.key == t.key) { continue }
            // Match the path too, but show only the site and space on the row.
            let address = urls::public_url(&t.url);
            let title = t.label();
            if let Some(rank) = score(&q, &title, &address) {
                tabs.push((rank, Reverse(t.chosen), si != s.current, t, title, &sp.name));
            }
        }
    }
    tabs.sort_by_key(|t| (t.0, t.1, t.2));
    spaces.sort_by_key(|(rank, _)| *rank);
    let tab_limit = if scope == Scope::Tabs { MAX_RESULTS } else if q.is_empty() { 6 } else { 5 };
    let mut rows = Vec::new();
    let mut shown = std::collections::HashSet::new();
    for (_, _, _, t, title, space) in tabs.into_iter().take(tab_limit) {
        let host = urls::host_label(&t.url);
        let detail = if host == title { space.clone() } else { format!("{host}  ·  {space}") };
        rows.push(Choice { title, detail, action: Action::Tab(t.key, urls::public_url(&t.url)) });
        if !query.is_empty() { shown.insert(t.url.as_str()); }
    }
    if scope == Scope::Tabs { return rows }
    let space_limit = if scope == Scope::Spaces { MAX_RESULTS } else { 3 };
    rows.extend(spaces.into_iter().take(space_limit).map(|(_, item)| item));
    if scope == Scope::Spaces { return rows }

    if !query.is_empty() {
        let url = urls::resolve_with(query, s.settings.search);
        let engine = urls::bang_site(&url).or_else(|| url.starts_with(&s.settings.search.query_url("")).then(|| s.settings.search.name()));
        if !shown.contains(url.as_str()) {
            if let Some(name) = engine && !query.eq_ignore_ascii_case(&url) {
                rows.push(Choice {
                    title: query.into(), detail: format!("Search {name}"), action: Action::Open(url, Source::Search),
                });
            } else {
                rows.insert(0, Choice {
                    title: urls::public_url(&url), detail: "Open address".into(), action: Action::Open(url.clone(), Source::Address),
                });
                shown.insert(&url);
            }
        }
        if !private && let Some(store) = &s.store {
            for p in store.suggest(query, 10) {
                if shown.contains(p.url.as_str()) { continue }
                let display = urls::public_url(&p.url);
                let mark = p.kind == exo_store::SuggestionKind::Bookmark;
                let title = if p.title.trim().is_empty() { display.clone() } else { p.title };
                let source = if mark { Source::Bookmark } else { Source::History };
                rows.push(Choice { title, detail: display, action: Action::Open(p.url, source) });
            }
        }
    }

    // An ordinary search must never close a tab, change settings or start an
    // action just because it happens to be the name of a command.
    let commands = command_matches(s, &q);
    rows.extend(commands.into_iter().take(if q.is_empty() { 4 } else { 6 }));
    rows
}

impl State {
    pub fn invalidate_palette(&mut self) { self.palette.dirty = true; }

    pub fn palette_open(&self) -> bool { self.menu.as_ref().is_some_and(|m| m.kind == MenuKind::Palette) }

    pub fn open_palette(&mut self, commands: bool) {
        let mode = if commands { Scope::Commands } else { Scope::All };
        if self.palette_open() {
            self.set_scope(mode);
            return;
        }
        self.close_menu();
        self.cancel_editing();
        self.leave_address();
        self.end_peek();
        self.renaming = None;
        self.focus_when_made = None;
        self.palette.origin = self.active_tab().map(|t| t.key);
        self.open_menu(MenuKind::Palette, None);
        // Input must be ready on the first frame, even while a page is still
        // producing its picture. Only the backdrop depends on that picture.
        self.pages_covered = true;
        self.set_scope(mode);
    }

    fn set_scope(&mut self, mode: Scope) {
        let query = parse(self.palette.scope, &self.palette.edit.text).1.to_owned();
        self.palette.scope = mode;
        let len = query.len();
        self.palette.edit = TextEdit::new(query);
        self.palette.edit.set_selection(len, len);
        self.palette.searched = None;
        self.focus_key = Some(INPUT);
    }

    pub fn refresh_palette(&mut self, tx: &mut Tx) -> bool {
        if !self.palette_open() { return false }
        // An external launch or a page opening another tab invalidates the
        // whole context, including its privacy boundary.
        if self.palette.origin != self.active_tab().map(|t| t.key) {
            self.close_menu();
            return true;
        }
        if !self.refresh_choices() { return false }
        if let Some(i) = self.palette.selected { tx.scroll_into_view(format!("result-{i}")); }
        true
    }

    fn selected_choice(&self) -> Option<&Choice> {
        self.palette.rows.get(self.palette.selected?)
    }

    fn refresh_choices(&mut self) -> bool {
        let query = &self.palette.edit.text;
        let same_query = self.palette.searched.as_ref() == Some(query);
        if same_query && !self.palette.dirty { return false }
        self.palette.dirty = false;
        let rows = choices(self, query);
        if same_query && rows.as_slice() == self.palette.rows.as_ref() { return false }
        // Only user edits reset the selection. A tab may move in the ranking
        // while its title changes; clicks still carry the exact row shown.
        self.palette.selected = if same_query {
            // If it vanished, Enter must not silently turn a local tab
            // lookup into a web search. Require an edit or explicit selection.
            self.selected_choice().and_then(|old| {
                rows.iter().position(|new| match (&old.action, &new.action) {
                    (Action::Tab(a, _), Action::Tab(b, _)) => a == b,
                    (a, b) => a == b,
                })
            })
        } else { (!rows.is_empty()).then_some(0) };
        self.palette.rows = rows.into();
        self.palette.searched = Some(query.clone());
        true
    }

    fn current_choice(&self, row: &Choice) -> bool {
        if !self.palette_open() || self.palette.origin != self.active_tab().map(|t| t.key)
            || self.palette.searched.as_ref() != Some(&self.palette.edit.text)
            || !self.palette.rows.contains(row) { return false }
        match &row.action {
            Action::Tab(key, address) => {
                let Some((si, i)) = self.locate(*key) else { return false };
                let tab = &self.spaces[si].tabs[i];
                self.active_tab().is_some_and(|a| a.private == tab.private)
                    && urls::public_url(&tab.url) == *address && tab.label() == row.title
                    && tab.page.is_none_or(|page| self.engine_for(tab.private)
                        .is_none_or(|e| e.document_id(page) == tab.document))
            }
            Action::Command(shortcut) => available(self, *shortcut),
            Action::SwapSplit | Action::EndSplit => self.split_tab().is_some(),
            Action::SplitNext => self.panel.is_none() && self.split_tab().is_none() && self.space().tabs.len() > 1,
            _ => true,
        }
    }

    fn dismiss_palette(&mut self, tx: &mut Tx) {
        if !self.palette_open() { return }
        self.close_menu();
        tx.blur();
        match self.panel {
            Some(crate::model::Panel::Import | crate::model::Panel::Agent) => {}
            Some(_) => self.focus_key = Some("panel-find"),
            None => self.focus_tab(),
        }
    }

    pub fn palette_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if !self.palette_open() { return false }
        if event.key == Key::Escape { self.dismiss_palette(tx); return true }
        if event.mods.ctrl || event.mods.alt { return false }
        if event.key == Key::Tab {
            let scope = parse(self.palette.scope, &self.palette.edit.text).0;
            self.set_scope(step_scope(scope, event.mods.shift));
            return true;
        }
        if event.key == Key::Backspace && self.palette.scope != Scope::All && self.palette.edit.text.is_empty() {
            self.set_scope(Scope::All);
            return true;
        }
        let step: isize = match event.key {
            Key::Up => -1,
            Key::Down => 1,
            Key::PageDown => 5,
            Key::PageUp => -5,
            Key::Enter => {
                // An edit and Enter can arrive together. If only a background
                // event changed the list, validate the result actually shown.
                let shown = (self.palette.searched.as_ref() == Some(&self.palette.edit.text))
                    .then(|| self.selected_choice().cloned());
                self.refresh_palette(tx);
                if let Some(row) = shown.unwrap_or_else(|| self.selected_choice().cloned()) {
                    self.choose(row, tx);
                }
                return true;
            }
            _ => return false,
        };
        self.refresh_palette(tx);
        let n = self.palette.rows.len() as isize;
        if n > 0 {
            let index = if let Some(selected) = self.palette.selected {
                let i = selected as isize + step;
                if step.abs() == 1 { i.rem_euclid(n) } else { i.clamp(0, n - 1) }
            } else if step < 0 { n - 1 } else { 0 };
            self.palette.selected = Some(index as usize);
            tx.scroll_into_view(format!("result-{index}"));
        }
        true
    }

    fn choose(&mut self, row: Choice, tx: &mut Tx) {
        if !self.current_choice(&row) { return }
        let action = row.action;
        self.close_menu();
        tx.blur();
        let private = self.active_tab().is_some_and(|t| t.private);
        match action {
            Action::Tab(key, _) => {
                if let Some((si, i)) = self.locate(key) && self.spaces[si].tabs[i].private == private { self.show_tab(key); }
            }
            Action::Space(id) => {
                let Some(si) = self.spaces.iter().position(|sp| sp.id == id) else { return };
                let sp = &self.spaces[si];
                if let Some(t) = sp.tabs.iter().filter(|t| t.private == private).max_by_key(|t| (sp.tabs.get(sp.active).is_some_and(|a| a.key == t.key), t.chosen)) {
                    self.show_tab(t.key);
                } else if !private && sp.tabs.is_empty() {
                    self.switch_space(si);
                }
            }
            Action::Open(url, _) => {
                if self.active_tab().is_some_and(|t| t.is_blank()) { self.go(&url); }
                else { self.open_tab_with(&url, false, private); }
            }
            Action::Command(shortcut) => {
                if available(self, shortcut) { crate::run(self, shortcut, tx); }
                return;
            }
            Action::SwapSplit => self.swap_split(),
            Action::EndSplit => self.unsplit(),
            Action::SplitNext => {
                let len = self.space().tabs.len();
                if len > 1 {
                    let next = (self.space().active + 1) % len;
                    self.split_with(next);
                }
            }
        }
        self.focus_tab();
    }
}

fn command_icon(action: Shortcut, ink: rune::Color) -> El {
    use Shortcut::*;
    let icon = match action {
        NewTab => exo_kit::icon_plus,
        NewPrivateTab => exo_kit::icon_lock,
        ReopenClosed => exo_kit::icon_replay,
        NewSpace => exo_kit::icon_grid,
        SwitchTab | Find => exo_kit::icon_search,
        FocusAddress => exo_kit::icon_globe,
        History => exo_kit::icon_clock,
        Bookmark | Bookmarks => exo_kit::icon_bookmark,
        Downloads => exo_kit::icon_download,
        Settings => exo_kit::icon_settings,
        Shortcuts => exo_kit::icon_keyboard,
        Import => exo_kit::icon_inbox,
        Quiet => exo_kit::icon_app_window,
        FoldSidebar => exo_kit::icon_list,
        FullScreen => exo_kit::icon_fullscreen,
        Reader | Print => exo_kit::icon_notes,
        FloatVideo => exo_kit::icon_overlay,
        TogglePin => exo_kit::icon_pin,
        Duplicate => exo_kit::icon_copy,
        CloseTab => exo_kit::icon_close,
        RecentTab | NextTab => exo_kit::icon_arrow_down,
        ReverseRecent | PrevTab => exo_kit::icon_arrow_up,
        Back => exo_kit::icon_chevron_left,
        Forward => exo_kit::icon_chevron_right,
        Reload | ZoomReset => exo_kit::icon_refresh,
        ZoomIn => exo_kit::icon_zoom_in,
        ZoomOut => exo_kit::icon_zoom_out,
        HideElement => exo_kit::icon_eye_off,
        DevTools => exo_kit::icon_wrench,
        ClearData => exo_kit::icon_trash,
        StopAgents => exo_kit::icon_stop,
        Commands | Nth(_) => exo_kit::icon_keyboard,
    };
    icon(20.0, ink)
}

fn leading(s: &State, action: &Action, selected: bool) -> El {
    let ink = if selected { FG } else { exo_kit::fg_secondary() };
    match action {
        Action::Tab(key, _) => {
            if let Some((si, i)) = s.locate(*key) { return crate::view::favicon(&s.spaces[si].tabs[i], 20.0, false) }
            exo_kit::icon_app_window(20.0, ink)
        }
        Action::Space(id) => {
            let color = s.spaces.iter().find(|sp| sp.id == *id).map_or(ink, |sp| crate::view::space_ink(sp.hue));
            el().size(20.0, 20.0).center().child(el().size(10.0, 10.0).radius(5.0).fill(color))
        }
        Action::Command(action) => command_icon(*action, ink),
        Action::SwapSplit => exo_kit::icon_shuffle(20.0, ink),
        Action::EndSplit | Action::SplitNext => exo_kit::icon_app_window(20.0, ink),
        Action::Open(_, Source::Address) => exo_kit::icon_globe(20.0, ink),
        Action::Open(_, Source::Search) => exo_kit::icon_search(20.0, ink),
        Action::Open(_, Source::Bookmark) => exo_kit::icon_bookmark(20.0, ink),
        Action::Open(_, Source::History) => exo_kit::icon_clock(20.0, ink),
    }
}

pub fn layer(s: &State, (w, h): (f32, f32)) -> El {
    let p = &s.palette;
    let scope = parse(p.scope, &p.edit.text).0;
    let hint = match scope {
        Scope::All => if s.active_tab().is_some_and(|t| t.private) { "Search private tabs or the web" } else { "Search tabs, spaces and pages" },
        Scope::Tabs => "Find an open tab",
        Scope::Spaces => "Switch spaces",
        Scope::Commands => "Run a command",
    };
    let input = text_input(&p.edit, exo_kit::type_palette_query())
        .key(INPUT)
        .label("Search tabs, spaces, pages and commands")
        .grow(1.0)
        .min_w(0.0)
        .single_line()
        .color(FG)
        .placeholder(hint, exo_kit::fg_tertiary())
        .on_edit(edit_access(|s: &mut State| &mut s.palette.edit));
    let clear = (!p.edit.text.is_empty()).then(|| {
        IconBtn::plain("browser-search-clear", "Clear search", exo_kit::icon_close(16.0, exo_kit::fg_secondary()))
            .compact()
            .on_press_tx(|s: &mut State, tx: &mut Tx| {
                s.palette.edit = TextEdit::default();
                s.refresh_palette(tx);
                tx.focus(INPUT, false);
            })
    });
    let query = exo_kit::palette_query::<State>(INPUT, input, clear);
    let (width, height) = exo_kit::palette_sheet_size(w, h);
    let filter_h = if width >= exo_kit::scaled(444.0) {
        36.0
    } else {
        let needed: f32 = SCOPES.iter().map(|(_, label, _)| {
            20.0 + rune::text::measure(label, &[], exo_kit::type_label(), None).0.ceil()
        }).sum();
        if needed + 3.0 * 4.0 <= width - 2.0 * (exo_kit::MENU_PAD + SPACE_16) { 36.0 } else { 72.0 }
    };
    let avail = (exo_kit::palette_list_room(height) - filter_h - SPACE_8).max(0.0);
    let room = exo_kit::palette_results_height(avail, std::iter::repeat_n("", p.rows.len()));
    let mut rows = col().key("palette-rows").w_full().px(SPACE_8);
    for (i, item) in p.rows.iter().enumerate() {
        let selected = p.selected == Some(i);
        let choices = Rc::clone(&p.rows);
        let command = matches!(item.action, Action::Command(_));
        let label = if item.detail.is_empty() {
            item.title.clone()
        } else {
            format!("{}, {}", item.title, item.detail)
        };
        let tile = exo_kit::palette_tile(leading(s, &item.action, selected));
        let option = exo_kit::palette_result(
            format!("result-{i}"),
            tile,
            item.title.clone(),
            (!command && !item.detail.is_empty()).then(|| item.detail.clone()),
            None,
            command.then_some(item.detail.as_str()),
            selected,
        )
        .label(label)
        .focus_selected(selected)
        .on_press(move |s: &mut State, tx: &mut Tx| s.choose(choices[i].clone(), tx));
        rows = rows.child(option);
    }
    if p.rows.is_empty() {
        rows = rows.child(el().w_full().h(72.0_f32.min(room)).center()
            .child(text("No matches. Try another search.").font(exo_kit::type_detail()).color(exo_kit::fg_secondary())));
    }
    let list = col().key("results").w_full().min_h(0.0).max_h(room)
        .role("listbox").label("Search results")
        .scroll(ScrollSpec::default())
        .scroll_fade(ScrollFade::strength(8.0).with_end(ScrollFade::strength(10.0)))
        .child(rows).exo_scroll_bar();

    let mut filters = row().key("palette-filters").w_full().h(filter_h).px(SPACE_16).center_y().gap(4.0).flex_wrap();
    for (key, label, mode) in SCOPES {
        let on = scope == mode;
        filters = filters.child(exo_kit::inset_focus_rings(
            el().key(key).role("button").label(label).checked(on).focusable(true).h(32.0).px(10.0).radius(16.0)
                .motion(exo_kit::MOTION_FAST)
                .fill(if on { FG } else { exo_kit::TRANSPARENT }).center().hit().cursor(rune::Cursor::Pointer)
                .hover(if on { FG.alpha(0.92) } else { exo_kit::glass_hover_fill() })
                .press(if on { FG.alpha(0.80) } else { exo_kit::pressed_ink() })
                .child(text(label).font(exo_kit::type_label()).color(if on { PRIMARY_FG } else { exo_kit::fg_secondary() }))
                .on_press(move |s: &mut State| s.set_scope(mode)),
            16.0));
    }
    let body = col().w_full().gap(SPACE_8).child(filters).child(list);
    let card = exo_kit::palette_sheet_with_hint("palette", width, query, body, Some(("Tab", "filter")))
        .label("Browser search").continuous_corners().max_h(height)
        .modal_tx(true, |s: &mut State, tx| s.dismiss_palette(tx));
    col().key("palette-host").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .items_center().pt(exo_kit::TOP_BAR_H + exo_kit::PALETTE_TOP_GAP)
        .transition(exo_kit::glass_host_transition()).motion_intent(rune::MotionIntent::CUT)
        .child(exo_kit::scrim_layer("palette-dim", 0.0)).child(exo_kit::apply_sheet_motion(card))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        let mut s = State::from_session(None, Default::default());
        s.open_tab("https://first.test/", false);
        s.open_tab("https://two.test/", false);
        s.open_tab("https://alice:secret@three.test/page", true);
        s.open_tab_with("https://hidden.test/", true, true);
        s.add_space("Travel");
        let mut store = exo_store::Store::open_in_memory();
        store.record_visit("https://paper.test/", "Paper kite", crate::model::now_unix());
        store.add_bookmark("https://atlas.test/", "World atlas", &[]);
        s.store = Some(store);
        s
    }

    #[test]
    fn palette_fits_small_and_large_windows_and_preserves_filter_controls() {
        use exo_kit::proof::{Proof, settle};
        let mut proof = std::env::var_os("EXO_PROOF_DIR")
            .map(|_| (Proof::new(), exo_kit::proof::out_dir("palette")));
        for (w, h, zoom) in [(480, 400, 1.25), (640, 400, 1.0), (960, 720, 1.25), (1280, 800, 1.0), (1920, 1080, 1.0)] {
            let mut s = state();
            s.settings.ui_scale = zoom;
            s.open_palette(true);
            s.refresh_choices();
            let mut rt = Proof::runtime(s, crate::view::view, (w as f32, h as f32), 1.0);
            settle(&mut rt);
            let [x, y, width, height] = rt.presented("palette").expect("palette").0;
            assert!(x >= 0.0 && x + width <= w as f32 + 0.5);
            assert!(y >= exo_kit::TOP_BAR_H && y + height <= h as f32 - 15.5, "{w}x{h} {y} {height}");
            let rect = |key: &str| rt.presented(key).unwrap_or_else(|| panic!("{key} missing at {w}x{h}")).0;
            let [_, fy, _, fh] = rect("palette-foot");
            let [_, top, _, rh] = rect("results");
            assert!(fy + fh <= y + height + 0.5 && top + rh <= fy && rh > 0.0);
            for (key, _, _) in SCOPES {
                let [ix, iy, iw, ih] = rect(key);
                assert!(ix >= x && ix + iw <= x + width + 0.5 && iy + ih <= top + 0.5, "{key} at {w}x{h}: {ix} {iy} {iw} {ih} over {top}");
            }
            if let Some((p, dir)) = proof.as_mut() {
                p.save(&mut rt, (w, h), &dir.join(format!("commands-{w}x{h}.png")));
            }
            rt.click("scope-tabs");
            settle(&mut rt);
            assert_eq!(rt.state.palette.scope, Scope::Tabs);
        }
    }

    #[test]
    fn changed_shortcuts_update_command_search_and_hints() {
        let mut s = state();
        s.settings.shortcuts = serde_json::from_str(r#"{"History":"F8"}"#).unwrap();
        let found = command_matches(&s, "f8");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].action, Action::Command(Shortcut::History));
        assert_eq!(found[0].detail, "F8");
        assert!(command_matches(&s, "ctrl+h").iter().all(|r| r.action != Action::Command(Shortcut::History)));
    }

    #[test]
    fn only_an_explicit_command_can_close_a_tab() {
        let mut s = state();
        let first = |s: &State, q| choices(s, q).remove(0).action;
        assert!(matches!(first(&s, "close tab"), Action::Open(_, Source::Search)));
        assert_eq!(first(&s, "> close tab"), Action::Command(Shortcut::CloseTab));
        assert!(choices(&s, "> qqnotfound").is_empty());
        assert_eq!(first(&s, "#trav"), Action::Space(s.spaces[1].id));
        assert_eq!(first(&s, "@first"), Action::Tab(s.spaces[0].tabs[1].key, "https://first.test/".into()));
        assert_eq!(first(&s, "https://new.test"), Action::Open("https://new.test".into(), Source::Address));
        s.open_palette(true);
        assert_eq!(first(&s, "history"), Action::Command(Shortcut::History));
        s.close_menu();
        assert!(!s.pages_covered && s.palette.edit.text.is_empty());
    }

    #[test]
    fn redirected_results_refresh_in_place_and_old_clicks_expire() {
        use exo_webview::{Event, TabId};
        let mut s = state();
        let page = TabId(10);
        s.spaces[0].tabs[1].page = Some(page);
        let target = s.spaces[0].tabs[1].key;
        s.open_palette(false);
        s.palette.edit = TextEdit::new("@");
        assert!(s.refresh_choices());
        let index = |s: &State| s.palette.rows.iter().position(|r| {
            matches!(r.action, Action::Tab(k, _) if k == target)
        }).unwrap();
        s.palette.selected = Some(index(&s));
        let old = s.selected_choice().unwrap().clone();
        assert!(s.current_choice(&old));
        s.apply(Event::Title { tab: page, title: "Before".into() });
        assert!(!s.current_choice(&old));
        assert!(s.refresh_choices());
        let same_title = s.selected_choice().unwrap().clone();
        assert_eq!(same_title.title, "Before");
        s.apply(Event::Url { tab: page, url: "https://first.test/redirect".into() });
        assert!(!s.current_choice(&same_title));
        s.open_tab("https://other.test/", true);
        assert!(s.refresh_choices());
        assert_eq!(s.palette.selected, Some(index(&s)));
        assert!(!s.current_choice(&same_title));
        assert!(s.current_choice(&s.palette.rows[index(&s)]));
        assert!(!s.refresh_choices());
    }

    #[test]
    fn a_disappearing_local_match_never_selects_a_web_search() {
        use exo_webview::{Event, TabId};
        let mut s = state();
        s.spaces[0].tabs[1].page = Some(TabId(8));
        s.spaces[0].tabs[1].title = "Personal notes".into();
        s.open_palette(false);
        s.palette.edit = TextEdit::new("personal notes");
        assert!(s.refresh_choices());
        assert!(matches!(s.selected_choice().unwrap().action, Action::Tab(..)));
        s.apply(Event::Title { tab: TabId(8), title: "Calendar".into() });
        assert!(s.refresh_choices());
        assert!(matches!(s.palette.rows[0].action, Action::Open(_, Source::Search)));
        assert!(s.selected_choice().is_none());
        s.invalidate_palette();
        s.refresh_choices();
        assert!(s.selected_choice().is_none());
        s.palette.edit = TextEdit::new("personal notes revised");
        assert!(s.refresh_choices());
        assert!(s.selected_choice().is_some());
    }

    #[test]
    fn find_is_ineligible_over_a_blank_tab_or_a_panel() {
        let mut s = state();
        s.new_tab();
        s.open_palette(false);
        assert!(!available(&s, Shortcut::Find));
        s.close_menu();
        s.select(1);
        s.spaces[0].tabs[1].page = Some(exo_webview::TabId(1));
        assert!(available(&s, Shortcut::Find));
        s.open_panel(crate::model::Panel::History);
        s.open_palette(false);
        assert!(!available(&s, Shortcut::Find));
    }

    #[test]
    fn filters_keep_the_query_and_commands_are_local() {
        let mut s = state();
        s.open_palette(false);
        s.palette.edit = TextEdit::new("@paper");
        s.set_scope(Scope::All);
        assert_eq!(s.palette.edit.text, "paper");
        assert_eq!(step_scope(Scope::All, true), Scope::Commands);
        assert_eq!(step_scope(Scope::Commands, false), Scope::All);
        s.set_scope(Scope::Commands);
        assert_eq!(s.palette.edit.text, "paper");
        assert!(choices(&s, "paper").is_empty());
        s.close_menu();
        s.new_private_tab();
        assert!(matches!(choices(&s, "")[0].action, Action::Tab(..)));
        assert_eq!(choices(&s, ">")[0].action, Action::Command(Shortcut::NewPrivateTab));
    }

    #[test]
    fn search_separates_modes_and_redacts_web_credentials() {
        let mut s = state();
        let matches = |s: &State, input: &str| choices(s, input).into_iter().map(|i| i.action).collect::<Vec<_>>();
        assert!(matches(&s, "@hidden").is_empty());
        let public = choices(&s, "@three").remove(0);
        assert!(!public.title.contains("secret") && !public.detail.contains("alice"));
        assert!(matches(&s, "@secret").is_empty());
        assert!(matches(&s, "atlas").iter().any(|a| matches!(a, Action::Open(_, Source::Bookmark))));
        assert!(matches(&s, "paper").iter().any(|a| matches!(a, Action::Open(_, Source::History))));
        s.new_private_tab();
        assert_eq!(matches(&s, "@hidden").len(), 1);
        assert!(matches(&s, "@first").is_empty());
        for q in ["atlas", "paper"] {
            assert!(!matches(&s, q).iter().any(|a| matches!(a, Action::Open(_, Source::History | Source::Bookmark))));
        }
    }

    #[test]
    fn shorthand_acronyms_match_commands_after_prefix_matches() {
        let mut s = state();
        s.spaces[0].tabs[1].page = Some(exo_webview::TabId(1));
        s.select(1);
        assert!(command_matches(&s, "dt").iter().any(|c| c.action == Action::Command(Shortcut::DevTools)));
        assert!(command_matches(&s, "nt").iter().any(|c| c.action == Action::Command(Shortcut::NewTab)));
        assert!(command_matches(&s, "zzzz").is_empty());
    }
}
