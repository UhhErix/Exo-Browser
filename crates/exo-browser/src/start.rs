use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use exo_kit::{
    Btn, ExoScrollBar, FG, IconBtn, MOTION_FAST, PRIMARY_FG, RADIUS_PILL, SPACE_4, SPACE_8,
    SPACE_12, SPACE_16, SPACE_24, SPACE_32, SelectableRow, TRANSPARENT, fg_secondary, fg_tertiary,
    hairline, type_body, type_caption, type_detail,
};
use rune::{
    Align, Color, Cursor, El, Key, KeyEvent, ScrollSpec, TextEdit, TextStyle, Tx, col, el, oklch,
    row, text, text_input,
};

use crate::icons::origin as web_site;
use crate::model::{Panel, Pick, State, Tab};
use crate::settings::StartBookmarks;

/// Bookmarks read for the Start page at once (fast SQLite read, capped for huge imports).
const BOOKMARKS_CAP: usize = 240;
/// Initial bookmarks shown before expanding "Show all".
const INITIAL_CARDS: usize = 16;
const INITIAL_TILES: usize = 24;
/// Site icons & accents cached in memory for the Start page.
const ART_KEPT: usize = BOOKMARKS_CAP;

const SEARCH_MAX_W: f32 = 600.0;
const GRID_MAX_W: f32 = 780.0;
const GRID_GAP: f32 = 10.0;
const CARD_H: f32 = 64.0;
const TILE_H: f32 = 108.0;

#[derive(Clone)]
struct ArtEntry {
    icon: Option<rune::Pixels>,
    color: Color,
}

#[derive(Clone)]
struct Mark {
    id: i64,
    url: Arc<str>,
    site: Arc<str>,
    title: String,
    host: String,
    folder_top: Option<String>,
}

/// Start page state: bookmarks, folder filter, off-thread favicon/color cache, minimal search bar,
/// and inline quick-add state.
#[derive(Default)]
pub struct Start {
    marks: Vec<Mark>,
    folders: Vec<String>,
    has_root_marks: bool,
    /// Active top-level folder filter: None = All, Some("") = Unsorted/root, Some(name) = folder.
    folder: Option<String>,
    expanded: bool,
    /// Something exists in history or bookmarks: an active browser skips the first-run import offer.
    used: bool,
    /// Decoded favicon + dominant accent colour per web origin.
    art: HashMap<String, ArtEntry>,
    art_revision: u64,
    asked: HashSet<Arc<str>>,
    done: Arc<Mutex<Vec<(String, ArtEntry)>>>,
    /// Changes whenever bookmarks are reloaded or cleared.
    revision: u64,
    widths: [(u64, f32); 2],
    search_owner: Option<u64>,
    /// Center Start-page search field + live suggestions.
    pub search: TextEdit,
    pub search_focused: bool,
    pub picks: Vec<Pick>,
    pub pick: Option<usize>,
    pub picked_for: String,
    /// Inline quick-add bookmark state.
    adding: Option<u64>,
    add_url: TextEdit,
    add_title: TextEdit,
    /// Bookmark card currently hovered (reveals subtle remove button).
    hovered_bookmark: Option<(u64, i64)>,
}

impl Start {
    fn geometry(&self, key: u64) -> (f32, f32) {
        let width = self.widths.iter().find(|&&(k, _)| k == key)
            .map_or(1020.0, |&(_, width)| width);
        let inset = (width * 0.06).clamp(8.0, SPACE_32);
        ((width - 2.0 * inset).floor().max(1.0), inset)
    }

    fn resize(&mut self, key: u64, width: f32) {
        if let Some((_, current)) = self.widths.iter_mut().find(|(k, _)| *k == key) {
            if (*current - width).abs() > 0.5 { *current = width; }
        } else {
            self.widths.rotate_left(1);
            self.widths[1] = (key, width);
        }
    }

    fn bind_search(&mut self, key: u64) -> &mut TextEdit {
        if self.search_owner != Some(key) {
            self.clear_search();
            self.search_owner = Some(key);
        }
        &mut self.search
    }

    /// Reads bookmarks from SQLite and queues off-thread favicon + accent colour reads.
    pub fn fill(&mut self, store: &exo_store::Store) {
        self.revision = self.revision.wrapping_add(1);
        let rows = store.first_bookmarks(BOOKMARKS_CAP);
        self.used = !rows.is_empty() || !store.history("", 1, None).is_empty();
        self.marks.clear();
        self.folders.clear();
        self.has_root_marks = false;
        if self.asked.len() > ART_KEPT {
            self.art.clear();
            self.asked.clear();
            self.done = Arc::default();
        }
        let mut seen_folders = HashSet::new();
        let mut want = Vec::new();
        for b in rows {
            let Some(site) = web_site(&b.url) else { continue };
            let site = if let Some(shared) = self.asked.get(site.as_ref()) {
                shared.clone()
            } else {
                let shared: Arc<str> = Arc::from(site.as_ref());
                self.asked.insert(shared.clone());
                want.push(site.into_owned());
                shared
            };
            let folder_top = b.folder.into_iter().next().filter(|f| !f.trim().is_empty());
            match &folder_top {
                Some(name) => {
                    if seen_folders.insert(name.clone()) {
                        self.folders.push(name.clone());
                    }
                }
                None => self.has_root_marks = true,
            }
            let authority = site.split_once("://").map_or(site.as_ref(), |(_, h)| h);
            let host = authority.strip_prefix("www.").unwrap_or(authority).to_owned();
            let title = if b.title.trim().is_empty() { host.clone() } else { b.title };
            self.marks.push(Mark {
                id: b.id,
                site,
                url: Arc::from(b.url.as_str()),
                title,
                host,
                folder_top,
            });
        }
        // Reset stale folder selection if that folder was removed.
        if let Some(sel) = &self.folder {
            let still_valid = if sel.is_empty() {
                self.has_root_marks && !self.folders.is_empty()
            } else {
                self.folders.contains(sel)
            };
            if !still_valid {
                self.folder = None;
            }
        }
        self.ask_art(want);
    }

    fn ask_art(&self, want: Vec<String>) {
        if want.is_empty() { return }
        let done = Arc::downgrade(&self.done);
        let wake = crate::waker();
        crate::icons::read_batch(move || {
            let mut got = Vec::with_capacity(want.len());
            for site in want {
                if done.strong_count() == 0 { return }
                let icon = crate::icons::recall(&site);
                let host = exo_shield::site_of(&site).unwrap_or_default();
                let color = site_color(icon.as_ref(), &host);
                got.push((site, ArtEntry { icon, color }));
            }
            let Some(done) = done.upgrade() else { return };
            done.lock().unwrap_or_else(|e| e.into_inner()).extend(got);
            if let Some(w) = wake { w(); }
        });
    }

    /// Takes icons and accent colours decoded off the UI thread; true when any arrived.
    pub fn take_art(&mut self) -> bool {
        let got: Vec<(String, ArtEntry)> =
            std::mem::take(&mut *self.done.lock().unwrap_or_else(|e| e.into_inner()));
        if got.is_empty() { return false }
        self.art.extend(got);
        self.art_revision = self.art_revision.wrapping_add(1);
        true
    }

    /// Re-reads a site's icon after a fresh favicon arrives while a Start tab is cached.
    pub fn refresh_site(&self, url: &str) {
        if let Some(site) = web_site(url) && self.asked.contains(site.as_ref()) {
            self.ask_art(vec![site.into_owned()]);
        }
    }

    /// Browsing data was cleared: drop cached favicons/accents and transient search state.
    pub fn forget(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.art.clear();
        self.asked.clear();
        self.done = Arc::default();
        self.cancel_add();
        self.search_owner = None;
        self.search_focused = false;
        self.clear_search();
    }

    pub fn clear_search(&mut self) {
        self.search = TextEdit::default();
        self.picks.clear();
        self.pick = None;
        self.picked_for.clear();
    }

    fn cancel_add(&mut self) {
        self.adding = None;
        self.add_url = TextEdit::default();
        self.add_title = TextEdit::default();
    }

    fn filtered_marks(&self) -> impl Iterator<Item = &Mark> + Clone {
        let folder = self.folder.as_deref();
        self.marks.iter().filter(move |m| folder.is_none_or(|f| f == m.folder_top.as_deref().unwrap_or("")))
    }
}

impl State {
    fn visible_start(&self, key: u64) -> Option<&Tab> {
        self.active_tab().into_iter().chain(self.split_tab()).find(|t| t.key == key && t.is_blank())
    }

    pub fn refresh_start_picks(&mut self) -> bool {
        let closed = self.start.adding.is_some_and(|k| self.visible_start(k).is_none());
        if closed { self.start.cancel_add(); }
        let Some(key) = self.start.search_owner else { return closed };
        let Some(source) = self.visible_start(key) else {
            self.start.clear_search();
            self.start.search_owner = None;
            self.start.search_focused = false;
            return true;
        };
        if !self.start.search_focused {
            if self.start.picks.is_empty() { return closed }
            self.start.picks.clear();
            self.start.pick = None;
            return true;
        }
        if let Some(p) = self.start.pick.and_then(|i| self.start.picks.get(i))
            && self.start.search.text == start_pick_text(p)
        {
            return closed;
        }
        let typed = self.start.search.text.trim();
        if typed == self.start.picked_for { return closed }
        let picks = if typed.is_empty() { Vec::new() } else { self.matches_for_tab(typed, Some(source)).0 };
        self.start.picked_for.clear();
        self.start.picked_for.push_str(typed);
        self.start.picks = picks;
        self.start.pick = None;
        true
    }

    fn submit_start_search(&mut self, source_key: u64, tx: &mut Tx) {
        if self.start.search_owner != Some(source_key) || self.visible_start(source_key).is_none() { return }
        let Some(i) = self.space().index_of(source_key) else { return };
        if let Some(pick) = self.start.pick.and_then(|idx| self.start.picks.get(idx)).cloned() {
            self.start.clear_search();
            self.start.search_focused = false;
            tx.blur();
            self.select(i);
            self.take_pick(pick);
            return;
        }
        let input = self.start.search.text.trim().to_string();
        if input.is_empty() { return }
        self.start.clear_search();
        self.start.search_focused = false;
        tx.blur();
        self.select(i);
        self.go(&input);
    }

    fn start_search_key(&mut self, source_key: u64, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if self.start.search_owner != Some(source_key) || self.visible_start(source_key).is_none() { return false }
        let n = self.start.picks.len();
        match ev.key {
            Key::Down | Key::Up if n > 0 => {
                let idx = if ev.key == Key::Down {
                    self.start.pick.map_or(0, |i| (i + 1) % n)
                } else {
                    self.start.pick.map_or(n - 1, |i| (i + n - 1) % n)
                };
                self.start.pick = Some(idx);
                if let Some(p) = self.start.picks.get(idx) {
                    let t = start_pick_text(p);
                    let len = t.len();
                    self.start.search.text = t;
                    self.start.search.set_selection(len, len);
                }
                true
            }
            Key::Escape => {
                if !self.start.search.text.is_empty() {
                    self.start.clear_search();
                } else {
                    self.start.search_focused = false;
                    tx.blur();
                }
                true
            }
            Key::Enter => {
                if ev.mods.alt || ev.mods.ctrl {
                    let typed = self.start.search.text.trim().to_string();
                    if typed.is_empty() { return true }
                    let target = if ev.mods.ctrl && !typed.contains('.') && !typed.contains(char::is_whitespace) {
                        format!("https://www.{typed}.com")
                    } else {
                        typed
                    };
                    let picked = self.start.pick.and_then(|i| self.start.picks.get(i))
                        .filter(|_| ev.mods.alt)
                        .map(|p| p.url().to_string());
                    let private = self.visible_start(source_key).is_some_and(|t| t.private);
                    self.start.clear_search();
                    self.start.search_focused = false;
                    tx.blur();
                    if ev.mods.alt {
                        self.open_tab_with(
                            &picked.unwrap_or_else(|| crate::urls::resolve_with(&target, self.settings.search)),
                            false,
                            private,
                        );
                        self.focus_tab();
                    } else if let Some(i) = self.space().index_of(source_key) {
                        self.select(i);
                        self.go(&target);
                    }
                } else {
                    self.submit_start_search(source_key, tx);
                }
                true
            }
            _ => false,
        }
    }

    fn toggle_quick_bookmark(&mut self, key: u64, tx: &mut Tx) {
        if !self.visible_start(key).is_some_and(|tab| !tab.private) { return }
        let was_editing = self.start.adding == Some(key);
        self.start.cancel_add();
        if !was_editing {
            self.start.adding = Some(key);
            self.focus_address = false;
            tx.focus_when_shown("start-add-url", false);
        }
    }

    fn submit_quick_bookmark(&mut self) {
        if !self.start.adding.is_some_and(|k| self.visible_start(k).is_some_and(|t| !t.private)) { return }
        let url = self.start.add_url.text.clone();
        let title = self.start.add_title.text.clone();
        let folder: Vec<String> = match &self.start.folder {
            Some(name) if !name.is_empty() => vec![name.clone()],
            _ => Vec::new(),
        };
        if self.add_bookmark_direct(&url, &title, &folder) {
            self.start.cancel_add();
        }
    }
}

fn start_pick_text(p: &Pick) -> String {
    match p {
        Pick::Search { query, .. } => query.clone(),
        other => other.url().to_string(),
    }
}

/// Dominant chromatic colour of a favicon at uniform perceptual lightness, or crisp neutral white
/// for monochrome icons.
fn site_color(icon: Option<&rune::Pixels>, host: &str) -> Color {
    let Some((_, _, rgba)) = icon.and_then(|p| p.to_rgba()) else { return name_color(host) };
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let (mut a, mut b, mut weight, mut seen) = (0.0f32, 0.0f32, 0.0f32, 0u32);
    for &[r, g, bl, alpha] in rgba.as_chunks::<4>().0 {
        if alpha < 128 { continue }
        seen += 1;
        let [_, pa, pb, _] = Color { r: lin(r), g: lin(g), b: lin(bl), a: 1.0 }.to_oklab();
        let chroma = (pa * pa + pb * pb).sqrt();
        if chroma < 0.04 { continue }
        a += pa * chroma;
        b += pb * chroma;
        weight += chroma;
    }
    if seen == 0 { return name_color(host) }
    if weight < 0.02 * seen as f32 { return oklch(0.86, 0.0, 0.0) }
    let (a, b) = (a / weight, b / weight);
    let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
    let chroma = (a * a + b * b).sqrt().clamp(0.09, 0.16);
    oklch(0.74, chroma, hue)
}

/// Deterministic subtle hue from host name until an icon is cached.
fn name_color(host: &str) -> Color {
    let hash = host.bytes().fold(2_166_136_261u32, |h, c| (h ^ u32::from(c)).wrapping_mul(16_777_619));
    oklch(0.74, 0.10, (hash % 360) as f32)
}

/// Click target tied to a specific regular blank tab and bookmark snapshot.
#[derive(Clone, Copy)]
struct Source {
    key: u64,
    revision: u64,
}

impl Source {
    fn element(self, s: &State, stem: impl Into<String>) -> String {
        let stem = stem.into();
        if s.split_tab().is_some() { format!("{stem}-pane-{}", self.key) } else { stem }
    }

    fn index(self, s: &State) -> Option<usize> {
        if s.panel.is_some() || s.menu.is_some() || s.preview.is_some() || s.start_key == 0 || s.start.revision != self.revision {
            return None;
        }
        let tab = s.active_tab().into_iter().chain(s.split_tab()).find(|t| t.key == self.key)?;
        if tab.private || !tab.is_blank() { return None }
        s.space().index_of(self.key)
    }

    fn open(self, s: &mut State, url: &str, background: bool) {
        let Some(i) = self.index(s) else { return };
        if background {
            s.open_at(url, false, Some(i));
        } else {
            s.select(i);
            s.go(url);
        }
    }
}

/// The Start page itself: centered minimal search bar + uniform bookmarks grid underneath.
pub fn page(s: &State, tab: &Tab) -> El {
    let key = tab.key;
    let (room, inset) = s.start.geometry(key);
    let source = Source { key, revision: s.start.revision };
    let short = s.win_h < 540.0;
    let compact = room < exo_kit::scaled(400.0);
    let tight = short || (compact && s.win_h < 600.0);
    let offer = if room < 140.0 || tab.private || s.start.used { None } else { offer(s, key, room, compact, tight) };
    let shows_bookmarks = room >= 140.0 && !tab.private && s.settings.start_bookmarks != StartBookmarks::Hidden && offer.is_none();

    let adding = s.start.adding == Some(key);
    let tight = offer.is_some() && tight;
    let top = if tight || (short && adding) {
        SPACE_12
    } else if tab.private || (!shows_bookmarks && offer.is_none()) {
        ((s.win_h - exo_kit::TOP_BAR_H - 220.0) * 0.42).clamp(SPACE_32, 220.0)
    } else if s.start.marks.is_empty() {
        ((s.win_h - exo_kit::TOP_BAR_H - 360.0) * 0.36).clamp(SPACE_32, 160.0)
    } else {
        ((s.win_h - exo_kit::TOP_BAR_H) * 0.13).clamp(SPACE_24, 116.0)
    };

    let mut content = col().w_full().items_center()
        .gap(if tight { SPACE_12 } else if short { SPACE_16 } else { SPACE_24 })
        .pt(top).pb(if tight { SPACE_12 } else { SPACE_32 }).px(inset);

    // Subtle brand header
    if tab.private && room >= 120.0 {
        content = content.child(
            col().key(source.element(s, "start-private")).max_w(room.min(460.0)).items_center().gap(SPACE_8)
                .child(el().size(44.0, 44.0).radius(14.0).continuous_corners().center()
                    .fill(FG.alpha(0.05)).border(1.0, FG.alpha(0.12))
                    .child(exo_kit::icon_lock(20.0, FG)))
                .child(text("Private").font(exo_kit::type_title()).color(FG))
                .child(text("History isn't saved and cookies clear when you quit.").font(type_detail()).color(fg_secondary()).wrap().align(Align::Center)),
        );
    } else if !tab.private && room >= 64.0 && !tight && (!short || !adding) {
        content = content.child(
            el().key(source.element(s, "start-brand")).center()
                .child(crate::intro::browser_mark(if short { 40.0 } else { 64.0 }, FG)),
        );
    }

    // Minimal centered search bar + live suggestions
    let search_w = room.min(SEARCH_MAX_W);
    content = content.child(search_section(s, key, tab.private, search_w));

    // First-run browser import offer (brand-new profile only)
    if let Some(offer) = offer {
        content = content.child(el().pt(if tight { 0.0 } else { SPACE_12 }).child(offer));
    }

    if shows_bookmarks {
        let grid_w = room.min(GRID_MAX_W);
        content = content.child(bookmarks_section(s, source, grid_w));
    }

    el().key(format!("start-{key}")).grow(1.0).h_full()
        .on_layout(move |s: &mut State, r: [f32; 4]| s.start.resize(key, r[2]))
        .scroll(ScrollSpec::default())
        .child(content)
        .exo_scroll_bar()
}

fn search_section(s: &State, key: u64, private: bool, width: f32) -> El {
    let owns_search = s.start.search_owner == Some(key);
    let focused = owns_search && s.start.search_focused;
    let edit = if owns_search { &s.start.search } else { &TextEdit::default() };
    let has_text = !edit.text.trim().is_empty();
    let engine = s.settings.search.name();
    let input_style = exo_kit::type_row_title();
    let prompt = if private {
        format!("Search privately with {engine}")
    } else {
        format!("Search {engine} or enter an address")
    };
    let narrow = width < 70.0 + rune::text::advance(&prompt, input_style);
    let placeholder = if narrow {
        if private && width > exo_kit::scaled(180.0) { "Private search" } else { "Search" }.into()
    } else { prompt };
    let input_key = format!("start-search-{key}");
    let focus_target = input_key.clone();
    let input = text_input(edit, input_style)
        .key(input_key)
        .label("Search or enter an address")
        .grow(1.0)
        .min_w(0.0)
        .single_line()
        .color(FG)
        .placeholder(placeholder, fg_tertiary())
        .on_edit(move |s: &mut State| s.start.bind_search(key))
        .on_input_key(move |s: &mut State, ev, tx| s.start_search_key(key, ev, tx))
        .on_focus_within_change(move |s: &mut State, on, _| {
            if on {
                s.start.bind_search(key);
                s.start.search_focused = true;
            } else if s.start.search_owner == Some(key) {
                s.start.search_focused = false;
                s.start.picked_for.clear();
                s.start.picks.clear();
                s.start.pick = None;
            }
        });

    let mut bar = row()
        .w(width)
        .h(exo_kit::scaled(48.0).max(46.0))
        .pl(if narrow { SPACE_12 } else { 20.0 })
        .pr(if has_text { SPACE_8 } else { SPACE_16 })
        .gap(if narrow { SPACE_8 } else { SPACE_12 })
        .center_y()
        .radius(RADIUS_PILL)
        .fill(exo_kit::BG)
        .hover(exo_kit::glass_hover_fill())
        .border(1.0, if focused { FG.alpha(0.55) } else { exo_kit::hairline_strong() })
        .motion(MOTION_FAST)
        .hit()
        .cursor(Cursor::Text)
        .on_background_press(move |_: &mut State, tx: &mut Tx| tx.focus(focus_target.clone(), false))
        .children((width >= 120.0 && (!has_text || !narrow)).then(|| exo_kit::icon_search(20.0, if focused { FG } else { fg_secondary() })))
        .child(input);

    if has_text && width >= 120.0 {
        bar = bar
            .children((width >= 174.0).then(||
                IconBtn::plain("start-search-clear", "Clear", exo_kit::icon_close(16.0, fg_secondary()))
                    .size_px(32.0)
                    .on_press_tx(move |s: &mut State, tx| {
                        if s.start.search_owner == Some(key) { s.start.clear_search(); }
                        tx.focus(format!("start-search-{key}"), false);
                    })
            ))
            .child(
                IconBtn::primary("start-search-go", "Go", exo_kit::icon_arrow_right(18.0, PRIMARY_FG))
                    .size_px(32.0)
                    .on_press_tx(move |s: &mut State, tx| s.submit_start_search(key, tx)),
            );
    }

    let mut stack = col().key(format!("start-search-box-{key}")).w(width).gap(SPACE_8).child(bar);

    if focused && !s.start.picks.is_empty() {
        let mut list = col()
            .key("start-picks")
            .w(width)
            .padding(6.0)
            .gap(2.0);
        for (i, pick) in s.start.picks.iter().enumerate() {
            let chosen = s.start.pick == Some(i);
            let ink = if chosen { PRIMARY_FG } else { fg_secondary() };
            let (title, detail, icon) = match pick {
                Pick::Tab { title, space, .. } => {
                    let where_ = s.spaces.get(*space).filter(|_| *space != s.current)
                        .map_or_else(String::new, |sp| format!(" · {}", sp.name));
                    (title.clone(), format!("Switch to tab{where_}"), exo_kit::icon_app_window(16.0, ink))
                }
                Pick::Page { title, url, bookmark } => (
                    if title.trim().is_empty() { crate::urls::display(url) } else { title.clone() },
                    crate::urls::display(url),
                    if *bookmark { exo_kit::icon_bookmark(16.0, ink) } else { exo_kit::icon_clock(16.0, ink) },
                ),
                Pick::Search { query, url } => (
                    query.clone(),
                    format!("Search {}", crate::urls::bang_site(url).unwrap_or(s.settings.search.name())),
                    exo_kit::icon_search(16.0, ink),
                ),
                Pick::Go { url } => (
                    crate::urls::display(url),
                    crate::urls::public_url(url),
                    exo_kit::icon_globe(16.0, ink),
                ),
            };
            let taken = pick.clone();
            list = list.child(
                SelectableRow::compact(format!("start-pick-{i}"), title)
                    .subtitle(detail)
                    .leading(icon)
                    .selected(chosen)
                    .build_with(move |e| {
                        e.press_on_down().on_press(move |s: &mut State, tx: &mut Tx| {
                            if s.start.search_owner != Some(key) || s.visible_start(key).is_none()
                                || s.start.picks.get(i) != Some(&taken) { return }
                            s.start.clear_search();
                            s.start.search_focused = false;
                            tx.blur();
                            if let Some(idx) = s.space().index_of(key) {
                                s.select(idx);
                            }
                            s.take_pick(taken.clone());
                        })
                    }),
            );
        }
        stack = stack.child(exo_kit::material(
            list,
            exo_kit::Material::Smoke.shaped(exo_kit::Shape::Radius(16.0)),
            exo_kit::Ground::Void,
        ));
    }

    stack
}

fn bookmarks_section(s: &State, source: Source, width: f32) -> El {
    let layout = s.settings.start_bookmarks;
    let filtered = s.start.filtered_marks();
    let total_shown_folder = if s.start.folder.is_none() { s.start.marks.len() } else { filtered.clone().count() };
    let mut section = col().key(format!("start-bookmarks-{}", source.key)).w(width).gap(SPACE_12).pt(SPACE_4);

    let compact = width < exo_kit::scaled(436.0);
    let add_active = s.start.adding == Some(source.key);
    let add = move |s: &mut State, tx: &mut Tx| s.toggle_quick_bookmark(source.key, tx);
    if s.start.marks.is_empty() && !add_active {
        let hint = s.settings.shortcuts.hint(crate::keys::Shortcut::Bookmark);
        let words = if hint.is_empty() { "Save a page to find it here.".to_string() }
            else { format!("Press {hint} to save a page here.") };
        let mut actions = row().gap(SPACE_12).center_y().justify_center().flex_wrap()
            .child(
                Btn::quiet(source.element(s, "start-empty-add"), "Add bookmark")
                    .icon_opt((width >= exo_kit::scaled(192.0)).then(|| exo_kit::icon_plus(16.0, FG)))
                    .compact()
                    .on_press_tx(add),
            );
        if !s.import.sources.is_empty() {
            actions = actions.child(
                Btn::quiet(source.element(s, "start-empty-import"), "Import…")
                    .icon(exo_kit::icon_folder_open(16.0, FG))
                    .compact()
                    .on_press(|s: &mut State| s.open_panel(Panel::Import)),
            );
        }
        return section.child(
            col().key(source.element(s, "start-bookmarks-empty")).w_full().gap(SPACE_8).items_center().py(SPACE_12)
                .child(text(words).font(type_detail()).color(fg_secondary()).w_full().align(Align::Center).wrap())
                .child(actions),
        );
    }
    let show_folders = s.settings.start_folders && !s.start.folders.is_empty();
    let left = if show_folders {
        let mut pills = row().key(source.element(s, "start-folders")).w_full().min_w(0.0).role("tablist").label("Bookmark folders")
            .focus_group().gap(SPACE_4).center_y().scroll_x();
        pills = pills.child(folder_pill(source.element(s, "folder-all"), "All", s.start.folder.is_none(), None));
        if s.start.has_root_marks {
            let active = s.start.folder.as_deref() == Some("");
            pills = pills.child(folder_pill(source.element(s, "folder-root"), "General", active, Some(String::new())));
        }
        for (idx, name) in s.start.folders.iter().enumerate() {
            let active = s.start.folder.as_deref() == Some(name.as_str());
            pills = pills.child(folder_pill(
                source.element(s, format!("folder-{idx}")),
                name,
                active,
                Some(name.clone()),
            ));
        }
        el().key(source.element(s, "start-folder-viewport")).grow(1.0).min_w(0.0).clip_rounded(0.0).child(pills.exo_scroll_bar_horizontal())
    } else {
        let title = if add_active { "Add bookmark" } else { "Bookmarks" };
        row().grow(1.0).min_w(0.0).gap(SPACE_8).center_y()
            .children((!compact).then(|| exo_kit::icon_bookmark(16.0, fg_secondary())))
            .child(text(title).font(exo_kit::type_label()).color(FG).truncate())
            .children((!compact && !s.start.marks.is_empty()).then(|| {
                text(s.start.marks.len().to_string()).font(type_caption()).color(fg_tertiary())
            }))
    };

    let manage = |s: &mut State| s.open_panel(Panel::Bookmarks);
    let add_ink = if add_active { FG } else { fg_secondary() };
    let add_label = if add_active { "Cancel" } else { "Add" };
    let add_help = if add_active { "Cancel adding bookmark" } else { "Add bookmark" };
    let add_icon = if add_active { exo_kit::icon_close(16.0, add_ink) } else { exo_kit::icon_plus(16.0, add_ink) };
    let manage_help = s.settings.shortcuts.help("Manage bookmarks", crate::keys::Shortcut::Bookmarks);
    let add_btn = if compact {
        IconBtn::quiet(source.element(s, "start-add-bookmark"), add_help, add_icon).size_px(32.0).on_press_tx(add)
    } else {
        Btn::quiet(source.element(s, "start-add-bookmark"), add_label).compact().pad_x(SPACE_12)
            .aria_label(add_help).icon(add_icon).on_press_tx(add)
    };
    let mut actions = row().gap(SPACE_4).center_y().child(add_btn);
    if !s.start.marks.is_empty() {
        actions = actions.child(if compact {
            IconBtn::quiet(source.element(s, "start-manage-bookmarks"), manage_help, exo_kit::icon_list(16.0, fg_secondary()))
                .size_px(32.0).on_press(manage)
        } else {
            Btn::quiet(source.element(s, "start-manage-bookmarks"), "Manage").compact().pad_x(SPACE_12).tip(manage_help)
                .icon(exo_kit::icon_list(16.0, fg_secondary())).on_press(manage)
        });
    }
    section = section.child(row().w_full().gap(SPACE_8).center_y().child(left).child(actions));
    if add_active {
        section = section.child(quick_add_bar(s, width));
        if s.start.marks.is_empty() { return section }
    }

    let initial_cap = match layout {
        StartBookmarks::Tiles => INITIAL_TILES,
        StartBookmarks::Cards | StartBookmarks::Hidden => INITIAL_CARDS,
    };
    let visible_count = if s.start.expanded { total_shown_folder } else { total_shown_folder.min(initial_cap) };
    let mut visible = filtered.take(visible_count);

    let (min_w, max_cols) = if layout == StartBookmarks::Tiles { (112.0, 6) } else { (168.0, 4) };
    let min_w = (min_w * exo_kit::text_scale().max(1.0)).round();
    let cols = (((width + GRID_GAP) / (min_w + GRID_GAP)).floor() as usize).clamp(1, max_cols);
    let cell_w = ((width - GRID_GAP * (cols - 1) as f32) / cols as f32).max(1.0);

    let mut grid = col().key(format!("start-grid-{}-{layout:?}-{}", source.key, s.start.revision)).w_full().gap(GRID_GAP);
    let tiles = layout == StartBookmarks::Tiles;
    for index in 0..visible_count.div_ceil(cols) {
        let mut line = row().key(format!("start-line-{}-{index}", source.key)).w_full().gap(GRID_GAP);
        for mark in visible.by_ref().take(cols) {
            let hovered = s.start.hovered_bookmark == Some((source.key, mark.id));
            let version = (source.key, source.revision, s.start.art_revision, cell_w.to_bits(), tiles, hovered,
                exo_kit::text_scale().to_bits(), exo_kit::motion_reduced());
            line = line.child(rune::memo(source.element(s, format!("bm-{}", mark.id)), version, || {
                bookmark(s, mark, source, cell_w, tiles, hovered)
            }));
        }
        grid = grid.child(line);
    }
    section = section.child(grid);

    if total_shown_folder > initial_cap {
        let expanded = s.start.expanded;
        let label = if expanded {
            "Show fewer".to_string()
        } else {
            format!("Show all {total_shown_folder}")
        };
        section = section.child(
            row().w_full().justify_center().pt(SPACE_4).child(
                el().key(source.element(s, "start-bookmarks-more"))
                    .role("button")
                    .label(label.clone())
                    .focusable(true)
                    .hit()
                    .cursor(Cursor::Pointer)
                    .h(32.0)
                    .px(SPACE_12)
                    .radius(RADIUS_PILL)
                    .center()
                    .motion(MOTION_FAST)
                    .fill(exo_kit::BG)
                    .hover(exo_kit::glass_hover_fill())
                    .press(exo_kit::control_pressed())
                    .border(1.0, hairline())
                    .child(text(label).font(type_caption()).color(fg_secondary()))
                    .on_press(|s: &mut State| s.start.expanded = !s.start.expanded),
            ),
        );
    }

    section
}

fn folder_pill(key: String, label: &str, active: bool, target: Option<String>) -> El {
    exo_kit::inset_focus_rings(
        el().key(key)
            .role("tab")
            .label(label.to_string())
            .checked(active)
            .focus_selected(active)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .h(32.0)
            .px(SPACE_12)
            .radius(RADIUS_PILL)
            .center()
            .motion(MOTION_FAST)
            .fill(if active { exo_kit::segment_selected_on_glass() } else { TRANSPARENT })
            .hover(if active { exo_kit::segment_selected_on_glass() } else { exo_kit::glass_hover_fill() })
            .press(exo_kit::control_pressed())
            .child(
                text(label.to_string()).font(exo_kit::type_label())
                    .color(if active { FG } else { fg_secondary() })
                    .truncate().max_w(140.0).help_when_truncated(label.to_string()),
            )
            .on_press(move |s: &mut State| {
                s.start.folder = target.clone();
                s.start.expanded = false;
            }),
        RADIUS_PILL,
    )
}

fn quick_add_bar(s: &State, width: f32) -> El {
    let submit_key = |s: &mut State, ev: &KeyEvent, _tx: &mut Tx| match ev.key {
        Key::Enter => { s.submit_quick_bookmark(); true }
        Key::Escape => {
            s.start.cancel_add();
            true
        }
        _ => false,
    };
    let stacked = width < exo_kit::scaled(496.0);
    let address = exo_kit::TextField::new("start-add-url", &s.start.add_url, "Address")
        .placeholder("Address")
        .hint_while_focused()
        .height(exo_kit::scaled(36.0).max(36.0))
        .pill()
        .on_edit_with_key(|s: &mut State| &mut s.start.add_url, submit_key);
    let title = exo_kit::TextField::new("start-add-title", &s.start.add_title, "Title")
        .placeholder("Title (optional)")
        .hint_while_focused()
        .height(exo_kit::scaled(36.0).max(36.0))
        .pill()
        .on_edit_with_key(|s: &mut State| &mut s.start.add_title, submit_key);
    let save = Btn::primary("start-add-save", "Save")
        .disabled(s.start.add_url.text.trim().is_empty())
        .on_press(|s: &mut State| s.submit_quick_bookmark());
    let line = if stacked {
        col().child(address).child(title).child(save)
    } else {
        row().center_y()
            .child(el().grow(1.4).min_w(0.0).child(address))
            .child(el().grow(1.0).min_w(0.0).child(title))
            .child(save)
    };
    line.key("start-quick-add").w_full().gap(SPACE_8)
}

fn icon_well(s: &State, mark: &Mark, box_size: f32, glyph_size: f32, radius: f32) -> El {
    let art = s.start.art.get(mark.site.as_ref());
    let accent = art.map_or_else(|| name_color(&mark.host), |entry| entry.color);
    let inner = match art.and_then(|entry| entry.icon.as_ref()) {
        Some(px) => el().size(glyph_size, glyph_size).radius(glyph_size * 0.22).pixels(px),
        None => {
            let ch = mark.title.chars()
                .chain(mark.host.chars())
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "·".into());
            text(ch)
                .font(TextStyle { size: glyph_size * 0.78, weight: 620.0, ..type_body() })
                .color(FG.alpha(0.92))
        }
    };
    el().size(box_size, box_size)
        .radius(radius)
        .continuous_corners()
        .center()
        .fill(accent.alpha(0.13))
        .border(1.0, accent.alpha(0.24))
        .child(inner)
}

fn bookmark(s: &State, mark: &Mark, source: Source, width: f32, tile: bool, hovered: bool) -> El {
    let id = mark.id;
    let (url, bg_url) = (mark.url.clone(), mark.url.clone());
    let title = exo_kit::type_label();
    let host = type_caption();
    let labels = title.line_px() + host.line_px() + 2.0;
    let align = if tile { Align::Center } else { Align::Start };
    let text_block = if tile { col().w_full().items_center() } else { col().grow(1.0).min_w(0.0) }
        .gap(2.0)
        .child(text(mark.title.clone()).font(title).color(FG).align(align).truncate())
        .child(text(mark.host.clone()).font(host).color(fg_secondary()).align(align).truncate());
    let mut item = if tile {
        col().h(TILE_H.max(72.0 + labels)).px(SPACE_8).gap(SPACE_8).items_center().justify_center()
            .child(icon_well(s, mark, 40.0, 24.0, 12.0))
    } else {
        row().h(CARD_H.max(24.0 + labels)).px(SPACE_12).gap(SPACE_12).center_y()
            .child(icon_well(s, mark, 36.0, 20.0, 10.0))
    }
        .child(text_block)
        .w(width)
        .radius(16.0)
        .continuous_corners()
        .fill(exo_kit::BG)
        .hover(exo_kit::glass_hover_fill())
        .press(exo_kit::pressed_fill())
        .border(1.0, if hovered { exo_kit::hairline_strong() } else { hairline() })
        .motion(MOTION_FAST)
        .role("button")
        .label(format!("{} — {}", mark.title, mark.host))
        .focusable(true)
        .hit()
        .cursor(Cursor::Pointer)
        .help(format!("{}\nMiddle-click opens in background", crate::urls::public_url(&mark.url)))
        .on_hover_change(move |s: &mut State, on, _| {
            if on { s.start.hovered_bookmark = Some((source.key, id)); }
            else if s.start.hovered_bookmark == Some((source.key, id)) { s.start.hovered_bookmark = None; }
        })
        .on_press(move |s: &mut State| source.open(s, &url, false))
        .on_middle_press(move |s: &mut State| source.open(s, &bg_url, true));
    if !exo_kit::motion_reduced() {
        item = item.press_scale(0.985);
    }
    if hovered {
        let remove = IconBtn::quiet(source.element(s, format!("bm-rm-{id}")), format!("Remove {}", mark.title),
            exo_kit::icon_close(14.0, fg_secondary()))
            .size_px(28.0)
            .on_press(move |s: &mut State| {
                if source.index(s).is_some() { s.remove_bookmark(id); }
            });
        item = item.child(if tile {
            remove.pin(None, Some(4.0), Some(4.0), None)
        } else { remove });
    }
    exo_kit::inset_focus_rings(item, 16.0)
}

/// First-run browser import offer (hidden after Not now, after import, or once history/bookmarks exist).
fn offer(s: &State, key: u64, room: f32, compact: bool, short: bool) -> Option<El> {
    if !s.settings.offer_import || !s.import.reports.is_empty() { return None }
    let src = s.import.sources.first()?;
    let name = crate::importer::browser_name(&src.browser);
    let busy = s.import.busy.is_some();
    let width = room.min(600.0);
    let pad = if compact || short { SPACE_12 } else { SPACE_24 };
    let inner = width - 2.0 * pad;
    let profile = crate::importer::shown_label(src, &s.import.sources);
    let heading = format!("Import from {profile}");
    let title_font = if compact && short { exo_kit::type_row_title() } else { exo_kit::type_title() };
    let heading = if compact && rune::text::advance(&heading, title_font) > inner {
        format!("From {profile}")
    } else { heading };
    let bring = Btn::primary(format!("offer-bring-{key}"), if busy { "Importing…" } else { "Import" })
        .busy(busy)
        .disabled(busy)
        .on_press(|s: &mut State| s.bring_offer());
    let mut buttons = if compact {
        col().w(inner).gap(SPACE_4)
    } else {
        row().max_w(inner).gap(SPACE_8).flex_wrap().justify_center()
    }.child(bring);
    if !busy {
        let mut choices = row().max_w(inner).flex_wrap().justify_center().gap(SPACE_4)
            .child(Btn::quiet(format!("offer-later-{key}"), "Not now").pad_x(SPACE_12)
                .on_press(|s: &mut State| s.end_offer()));
        if s.import.sources.len() > 1 {
            let other = if inner < exo_kit::scaled(250.0) { "Choose…" } else { "Another browser" };
            choices = choices.child(
                Btn::quiet(format!("offer-other-{key}"), other).pad_x(SPACE_12)
                    .tip("Choose a browser or profile")
                    .on_press(|s: &mut State| s.open_panel(Panel::Import)),
            );
        }
        buttons = buttons.child(choices);
    }
    let line = |t: String, font: TextStyle, color: Color| {
        text(t).font(font).color(color).max_w(inner.min(540.0)).wrap().align(Align::Center)
    };
    Some(
        col()
            .key(format!("start-offer-{key}"))
            .items_center()
            .gap(if short { SPACE_8 } else { SPACE_12 })
            .w(width)
            .padding(pad)
            .radius(18.0)
            .continuous_corners()
            .fill(exo_kit::BG)
            .border(1.0, hairline())
            .child(line(heading, title_font, FG))
            .child(line(
                format!("{} Nothing in {name} changes.", crate::importer::brings(&src.browser)),
                type_detail(),
                fg_secondary(),
            ))
            .child(el().pt(if short { 0.0 } else { SPACE_8 }).child(buttons)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Benchmarks filling a bookmark-rich Start page from SQLite and constructing its Rune tree.
    #[test]
    #[ignore = "local performance workload; run in release mode with --ignored --nocapture"]
    fn busy_new_tab() {
        let mut store = exo_store::Store::open_in_memory();
        let mut s = State::from_session(None, Default::default());
        for i in 0..120 {
            let url = format!("https://site{}.example/doc/{i}", i % 20);
            let title = format!("Bookmark {i}");
            let folder = [format!("Folder {}", i % 4)];
            store.add_bookmark(&url, &title, &folder);
            s.start.asked.insert(Arc::from(web_site(&url).unwrap().as_ref()));
        }
        s.start.fill(&store);
        assert_eq!(s.start.marks.len(), 120);
        let started = std::time::Instant::now();
        for _ in 0..32 { s.start.fill(&store); }
        let read_us = started.elapsed().as_secs_f64() * 1e6 / 32.0;
        let started = std::time::Instant::now();
        for _ in 0..128 { std::hint::black_box(page(&s, s.active_tab().unwrap())); }
        let view_us = started.elapsed().as_secs_f64() * 1e6 / 128.0;
        println!("strobe:metric read_us={read_us:.3}");
        println!("strobe:metric view_us={view_us:.3}");
    }

    #[test]
    fn start_layout_keeps_search_bookmarks_and_add_controls_in_the_page() {
        use exo_kit::proof::{Proof, settle};
        let mut proof = std::env::var_os("EXO_PROOF_DIR")
            .map(|_| (Proof::new(), exo_kit::proof::out_dir("start")));
        for (w, h, zoom, layout, count, folded) in [
            (480, 400, 1.25, StartBookmarks::Cards, 0, false),
            (640, 400, 1.0, StartBookmarks::Cards, 8, false),
            (840, 600, 1.25, StartBookmarks::Tiles, 8, false),
            (960, 720, 1.0, StartBookmarks::Cards, 0, true),
            (1280, 800, 1.0, StartBookmarks::Cards, 12, false),
            (1440, 900, 1.25, StartBookmarks::Tiles, 16, true),
            (1920, 1080, 1.0, StartBookmarks::Hidden, 0, true),
        ] {
            let mut store = exo_store::Store::open_in_memory();
            let mut s = State::from_session(None, Default::default());
            s.folded = folded;
            s.settings.ui_scale = zoom;
            s.settings.start_bookmarks = layout;
            s.settings.start_folders = true;
            s.start.used = true;
            let key = s.active_tab().unwrap().key;
            s.start_key = key;
            for i in 0..count {
                let title = ["Studio", "Paper Plane", "Observatory", "Lessons", "Reading list", "Café", "News", "Time"][i % 8];
                let url = format!("https://{}.example/page/{i}", title.to_ascii_lowercase().replace(' ', "-"));
                let path = ["Work", "Learning", "Design", "Travel", "Reference"][i % 5];
                store.add_bookmark(&url, title, &[path.to_owned()]);
                s.start.asked.insert(Arc::from(web_site(&url).unwrap().as_ref()));
            }
            s.start.fill(&store);
            s.store = Some(store);
            let mut rt = Proof::runtime(s, crate::view::view, (w as f32, h as f32), 1.0);
            settle(&mut rt);
            if let Some((proof, dir)) = proof.as_mut() {
                proof.save(&mut rt, (w, h), &dir.join(format!("start-{w}x{h}.png")));
            }
            let page = rt.presented(&format!("start-{key}")).expect("start page").0;
            let check = |rt: &rune::Runtime<State>, field: &str| {
                let r = rt.presented(field).unwrap_or_else(|| panic!("{field} is missing at {w}")).0;
                assert!(r[0] >= page[0] - 0.5 && r[0] + r[2] <= page[0] + page[2] + 0.5,
                    "{field} {r:?} leaves page {page:?} at {w}");
            };
            check(&rt, &format!("start-search-box-{key}"));
            if layout == StartBookmarks::Hidden { continue }
            if count > 0 {
                check(&rt, "bm-1");
                let edge = rt.presented("start-add-bookmark").expect("add").0[0];
                for el in rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("folder-"))) {
                    assert!(el.visible[2] <= 0.0 || el.visible[0] + el.visible[2] <= edge,
                        "folder {:?} crossed Add at {edge} in {w}", el.visible);
                }
            }
            let add = if count > 0 { "start-add-bookmark" } else { "start-empty-add" };
            check(&rt, add);
            rt.click(add);
            settle(&mut rt);
            if let Some((proof, dir)) = proof.as_mut() {
                proof.save(&mut rt, (w, h), &dir.join(format!("add-{w}x{h}.png")));
            }
            check(&rt, "start-add-url");
            check(&rt, "start-add-title");
            check(&rt, "start-add-save");
            rt.update(|_, tx| assert_eq!(tx.focused(), Some("start-add-url")));
            rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
            settle(&mut rt);
            assert!(rt.state.start.adding.is_none());
            assert!(rt.presented("start-add-url").is_none());
        }
    }

    #[test]
    fn start_page_shows_minimal_search_and_uniform_bookmarks_with_no_clock_or_timeline() {
        let mut store = exo_store::Store::open_in_memory();
        store.add_bookmark("https://github.com/UhhErix", "GitHub", &["Dev".into()]);
        store.add_bookmark("https://rust-lang.org/", "Rust", &["Dev".into()]);
        store.add_bookmark("https://youtube.com/", "YouTube", &["Media".into()]);
        store.add_bookmark("https://linear.app/", "Linear", &[]);
        let mut s = State::from_session(None, Default::default());
        let key = s.active_tab().unwrap().key;
        s.start_key = key;
        s.start.fill(&store);
        s.store = Some(store);

        let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| page(s, s.active_tab().unwrap()), (1280.0, 800.0), 1.0);
        exo_kit::proof::settle(&mut rt);

        // No clock, no day timeline!
        assert!(rt.presented("start-clock").is_none());
        assert!(rt.presented(&format!("start-day-{key}")).is_none());
        // Minimal search bar is present.
        assert!(rt.presented(&format!("start-search-{key}")).is_some());
        // All 4 bookmark cards exist with exact identical width and height!
        let rects: Vec<[f32; 4]> = (1..=4).map(|id| rt.presented(&format!("bm-{id}")).unwrap().0).collect();
        for r in &rects[1..] {
            assert!((r[2] - rects[0][2]).abs() < 0.5, "mismatched card widths: {rects:?}");
            assert!((r[3] - rects[0][3]).abs() < 0.5, "mismatched card heights: {rects:?}");
        }
        // Folder filter narrows visible bookmarks cleanly.
        rt.update(|s, _| s.start.folder = Some("Media".into()));
        exo_kit::proof::settle(&mut rt);
        assert!(rt.presented("bm-3").is_some());
        assert!(rt.presented("bm-1").is_none());
    }

    #[test]
    fn start_page_search_bar_navigates_on_enter_and_shows_live_picks() {
        let mut store = exo_store::Store::open_in_memory();
        store.add_bookmark("https://github.com/anomalyco", "Anomaly", &[]);
        let mut s = State::from_session(None, Default::default());
        let key = s.active_tab().unwrap().key;
        s.start_key = key;
        s.start.fill(&store);
        s.store = Some(store);

        let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| page(s, s.active_tab().unwrap()), (1280.0, 800.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        rt.update(|s, tx| {
            tx.focus(format!("start-search-{key}"), true);
            s.start.search_focused = true;
            *s.start.bind_search(key) = TextEdit::new("git");
            s.refresh_start_picks();
        });
        exo_kit::proof::settle(&mut rt);
        assert!(rt.presented("start-picks").is_some());
        rt.key(KeyEvent { key: Key::Enter, mods: Default::default() });
        exo_kit::proof::settle(&mut rt);
        assert!(!rt.state.active_tab().unwrap().is_blank());
        assert!(rt.state.active_tab().unwrap().url.contains("git"));
    }

    #[test]
    fn first_run_keeps_search_and_import_choices_in_view_at_the_minimum_size() {
        use exo_kit::proof::{Proof, settle};
        let mut proof = std::env::var_os("EXO_PROOF_DIR")
            .map(|_| (Proof::new(), exo_kit::proof::out_dir("start")));
        for (w, h, zoom, browser) in [
            (480, 400, 1.0, exo_import::Browser::Helium),
            (480, 400, 1.25, exo_import::Browser::Chrome),
            (480, 400, 1.25, exo_import::Browser::LibreWolf),
            (480, 400, 1.25, exo_import::Browser::Arc),
            (480, 540, 1.25, exo_import::Browser::Firefox),
            (504, 412, 1.0, exo_import::Browser::Helium),
            (640, 400, 1.25, exo_import::Browser::Firefox),
            (800, 540, 1.0, exo_import::Browser::Edge),
            (1280, 800, 1.0, exo_import::Browser::Chrome),
        ] {
            let mut s = State::from_session(None, Default::default());
            s.settings.ui_scale = zoom;
            let name = crate::importer::browser_name(&browser);
            s.import.sources = [browser, exo_import::Browser::Brave].into_iter().map(|browser|
                exo_import::Source { browser, profile_name: "Default".into(), profile_dir: "C:/nowhere/Default".into() }).collect();
            let key = s.active_tab().unwrap().key;
            s.start_key = key;
            let mut rt = Proof::runtime(s, crate::view::view, (w as f32, h as f32), 1.0);
            settle(&mut rt);
            if let Some((proof, dir)) = proof.as_mut() {
                proof.save(&mut rt, (w, h), &dir.join(format!("welcome-{name}-{w}x{h}-{zoom}.png")));
            }
            let page = rt.presented(&format!("start-{key}")).expect("start page").0;
            let rect = |name: &str| {
                let r = rt.presented(&format!("{name}-{key}")).unwrap_or_else(|| panic!("{name} at {w}x{h}, {zoom}")).0;
                assert!(r[0] >= page[0] && r[1] >= page[1] && r[0] + r[2] <= page[0] + page[2] + 0.5
                    && r[1] + r[3] <= page[1] + page[3] + 0.5, "{name} {r:?} outside {page:?} at {w}x{h}, {zoom}");
                r
            };
            let search = rect("start-search-box");
            let card = rect("start-offer");
            assert!(search[1] + search[3] + SPACE_8 <= card[1]);
            for name in ["offer-bring", "offer-later", "offer-other"] {
                let r = rect(name);
                assert!(r[0] >= card[0] && r[0] + r[2] <= card[0] + card[2] + 0.5 && r[3] >= 32.0);
            }
        }
    }

    #[test]
    fn an_empty_page_offers_the_browser_used_last_until_not_now_or_an_import() {
        let found = |browser| exo_import::Source { browser, profile_name: "Default".into(), profile_dir: "C:/nowhere/Default".into() };
        let shown = |s: State| -> Vec<&'static str> {
            let key = s.active_tab().unwrap().key;
            let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| page(s, s.active_tab().unwrap()), (1440.0, 960.0), 1.0);
            exo_kit::proof::settle(&mut rt);
            ["start-offer", "offer-bring", "offer-later", "offer-other"].into_iter()
                .filter(|k| rt.presented(&format!("{k}-{key}")).is_some()).collect()
        };
        let fresh = |sources: Vec<exo_import::Source>| {
            let mut s = State::from_session(None, Default::default());
            s.import.sources = sources;
            s
        };
        let both = || vec![found(exo_import::Browser::Chrome), found(exo_import::Browser::Edge)];
        assert_eq!(shown(fresh(both())), ["start-offer", "offer-bring", "offer-later", "offer-other"]);
        assert_eq!(shown(fresh(vec![found(exo_import::Browser::Firefox)])), ["start-offer", "offer-bring", "offer-later"]);
        let mut busy = fresh(both());
        busy.import.busy = Some(0);
        assert_eq!(shown(busy), ["start-offer", "offer-bring"]);
        let none: [&str; 0] = [];
        assert_eq!(shown(fresh(Vec::new())), none);
        let mut later = fresh(both());
        later.settings.offer_import = false;
        assert_eq!(shown(later), none);
        let mut done = fresh(both());
        done.import.reports.push(("C:/nowhere/Default".into(), "Brought over 3 bookmarks.".into()));
        assert_eq!(shown(done), none);
        let mut used = fresh(both());
        used.start.used = true;
        assert_eq!(shown(used), none);
        let mut private = fresh(both());
        private.new_private_tab();
        assert!(shown(private).is_empty());
    }

    #[test]
    fn start_search_and_layout_follow_the_originating_pane_in_a_mixed_split() {
        let mut store = exo_store::Store::open_in_memory();
        store.add_bookmark("https://orbit.example/", "Orbit", &[]);
        let mut s = State::from_session(None, Default::default());
        s.store = Some(store);
        let normal = s.active_tab().unwrap().key;
        s.new_private_tab();
        let private = s.active_tab().unwrap().key;
        s.split_with(0);
        s.set_split_ratio(0.7);
        s.focus_address = false;
        s.refresh_panel();
        let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (1440.0, 820.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        for key in [normal, private] {
            let page = rt.presented(&format!("start-{key}")).unwrap().0;
            let field = rt.presented(&format!("start-search-box-{key}")).unwrap().0;
            assert!(field[0] >= page[0] && field[0] + field[2] <= page[0] + page[2]);
            assert!((field[0] + field[2] / 2.0 - page[0] - page[2] / 2.0).abs() < 1.0);
            rt.update(|s, _| {
                *s.start.bind_search(key) = TextEdit::new("orbit");
                s.start.search_focused = true;
                assert!(s.refresh_start_picks());
            });
            exo_kit::proof::settle(&mut rt);
            assert_eq!(rt.state.start.picks.iter().any(|p| matches!(p, Pick::Page { .. })), key == normal);
            let picks = rt.presented("start-picks").expect("matches").0;
            assert!(picks[0] >= page[0] && picks[0] + picks[2] <= page[0] + page[2]);
        }
        rt.state.start.bind_search(normal);
        assert!(rt.state.start.search.text.is_empty());
        assert!(rt.state.start.picks.is_empty());
    }

    #[test]
    fn opening_from_start_uses_the_source_tabs_privacy_and_ignores_stale_input() {
        for source_is_private in [true, false] {
            let mut s = State::from_session(None, Default::default());
            if source_is_private { s.new_private_tab(); }
            let source = s.active_tab().unwrap().key;
            let index = s.space().active;
            s.open_tab_with("", false, !source_is_private);
            s.split_with(index);
            let other = s.active_tab().unwrap().key;
            *s.start.bind_search(source) = TextEdit::new("https://orbit.example/");
            let event = KeyEvent { key: Key::Enter, mods: rune::Mods { alt: true, ..Default::default() } };
            assert!(!s.start_search_key(other, &event, &mut Tx::default()));
            assert!(s.start_search_key(source, &event, &mut Tx::default()));
            let opened = s.active_tab().unwrap();
            assert_eq!(opened.url, "https://orbit.example/");
            assert_eq!(opened.private, source_is_private);
            assert!(s.start.search.text.is_empty());
        }
    }

    #[test]
    fn a_split_has_independent_bookmark_targets_and_one_focused_form() {
        let mut store = exo_store::Store::open_in_memory();
        store.add_bookmark("https://orbit.example/", "Orbit", &[]);
        let mut s = State::from_session(None, Default::default());
        s.store = Some(store);
        let first = s.active_tab().unwrap().key;
        s.new_tab();
        let second = s.active_tab().unwrap().key;
        s.split_with(0);
        s.set_split_ratio(0.35);
        s.focus_address = false;
        s.refresh_panel();
        let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (1366.0, 768.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        for key in [first, second] {
            let page = rt.presented(&format!("start-{key}")).unwrap().0;
            let mark = rt.presented(&format!("bm-1-pane-{key}")).unwrap().0;
            assert!(mark[0] >= page[0] && mark[0] + mark[2] <= page[0] + page[2]);
            rt.click(&format!("start-add-bookmark-pane-{key}"));
            exo_kit::proof::settle(&mut rt);
            assert_eq!(rt.state.start.adding, Some(key));
            let field = rt.presented("start-add-url").unwrap().0;
            assert!(field[0] >= page[0] && field[0] + field[2] <= page[0] + page[2]);
            rt.update(|_, tx| assert_eq!(tx.focused(), Some("start-add-url")));
        }
    }

    #[test]
    fn several_middle_clicks_on_a_split_new_tab_stay_with_that_pane_in_order() {
        let mut s = State::from_session(None, Default::default());
        let key = s.active_tab().unwrap().key;
        s.start_key = key;
        let source = Source { key, revision: s.start.revision };
        s.open_tab_with("https://private.test/", false, true);
        let active = s.active_tab().unwrap().key;
        s.space_mut().split = Some(key);
        for path in ["guide", "install"] {
            source.open(&mut s, &format!("https://bookmarks.test/{path}"), true);
            assert_eq!(s.active_tab().unwrap().key, active);
            assert_eq!(s.space().split, Some(key));
        }
        assert_eq!(s.space().tabs[1].url, "https://bookmarks.test/guide");
        assert_eq!(s.space().tabs[2].url, "https://bookmarks.test/install");
        assert!(s.space().tabs[1..3].iter().all(|t| !t.private && !t.wanted));
    }

    #[test]
    fn a_site_opens_in_its_own_pane_or_in_the_background_and_never_on_a_stale_click() {
        let mut s = State::from_session(None, Default::default());
        let key = s.active_tab().unwrap().key;
        s.start_key = key;
        let source = Source { key, revision: s.start.revision };
        let url = "https://example.org/favourite";
        source.open(&mut s, url, true);
        assert_eq!(s.active_tab().unwrap().key, key);
        assert!(s.active_tab().unwrap().is_blank());
        assert_eq!(s.space().tabs.len(), 2);
        assert_eq!(s.space().tabs[1].url, url);

        s.new_private_tab();
        let private = s.active_tab().unwrap().key;
        source.open(&mut s, url, false);
        Source { key: private, ..source }.open(&mut s, url, true);
        assert_eq!(s.space().tabs.len(), 3);
        assert!(s.active_tab().unwrap().private && s.active_tab().unwrap().is_blank());

        s.space_mut().split = Some(key);
        source.open(&mut s, url, false);
        assert_eq!(s.active_tab().unwrap().url, url);
        assert!(s.split_tab().unwrap().private && s.split_tab().unwrap().is_blank());
        source.open(&mut s, "https://stale.example.org/", false);
        assert_eq!(s.active_tab().unwrap().url, url);

        s.new_tab();
        let source = Source { key: s.active_tab().unwrap().key, revision: s.start.revision };
        s.start.forget();
        source.open(&mut s, url, false);
        assert!(s.active_tab().unwrap().is_blank());
    }

    #[test]
    fn site_colours_do_not_cross_between_origins_sharing_a_host_label() {
        let mut start = Start::default();
        let source = "https://Example.TEST";
        let icon = rune::Pixels::from_rgba(1, 1, vec![20, 40, 60, 255]);
        let color = site_color(Some(&icon), "example.test");
        start.art.insert(web_site(source).unwrap().into_owned(), ArtEntry { icon: Some(icon), color });
        let mut store = exo_store::Store::open_in_memory();
        let urls = ["https://example.test/page", "https://example.test/#top", "http://example.test",
            "https://example.test:8443", "https://www.example.test"];
        for url in urls {
            store.add_bookmark(url, "Example", &[]);
            start.asked.insert(Arc::from(web_site(url).unwrap().as_ref()));
        }
        start.fill(&store);
        assert_eq!(start.marks.len(), urls.len());
        for mark in &start.marks {
            let expected = mark.url.starts_with("https://example.test/").then_some(color);
            assert_eq!(start.art.get(mark.site.as_ref()).map(|item| item.color), expected, "{}", mark.url);
        }
    }

    #[test]
    fn a_site_keeps_its_name_colour_and_greys_give_white() {
        assert_eq!(name_color("example.org"), name_color("example.org"));
        let grey = rune::Pixels::from_rgba(2, 1, vec![20, 20, 20, 255, 240, 240, 240, 255]);
        assert_eq!(site_color(Some(&grey), "x.test"), oklch(0.86, 0.0, 0.0));
        let red = rune::Pixels::from_rgba(1, 1, vec![230, 20, 20, 255]);
        let [_, a, b, _] = site_color(Some(&red), "x.test").to_oklab();
        assert!(a > 0.05 && b.abs() < a, "red stays red: {a} {b}");
    }
}
