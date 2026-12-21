//! The history and bookmarks panels share row layout and interaction.
//! Keep the data and its order until they change. Rune builds controls
//! only around the viewport, including after a keyboard jump.

use super::*;
use std::rc::Rc;

enum Item {
    Heading(Vec<String>),
    Bookmark(i64),
    Visit(String),
}

struct Line {
    key: String,
    title: String,
    url: String,
    item: Item,
    position: usize,
}

impl Line {
    fn heading(key: &str, title: String, folder: Vec<String>) -> Self {
        Self { key: format!("section-{key}"), title, url: String::new(), item: Item::Heading(folder), position: 0 }
    }

    fn page(key: String, title: String, url: String, item: Item) -> Self {
        let title = if title.trim().is_empty() { crate::urls::display(&url) } else { title };
        Self { key, title, url, item, position: 0 }
    }

    fn is_page(&self) -> bool { !matches!(self.item, Item::Heading(_)) }
}

struct Calendar {
    checked_at: std::time::Instant,
    minute: i64,
    day: i64,
    offset: i64,
    zone: Option<crate::clock::TimeZone>,
}

const HISTORY_BATCH: usize = 300;

#[derive(Clone, Copy, PartialEq)]
enum Start {
    Newest,
    Offset(usize),
    Oldest,
}

#[derive(Default)]
struct History {
    more: Option<exo_store::HistoryCursor>,
    buffered: std::collections::VecDeque<exo_store::HistoryEntry>,
    seen: std::collections::HashSet<String>,
    last_day: String,
    unique: bool,
    offset: usize,
    total: Option<usize>,
    selection: Option<exo_store::HistorySelection>,
    end: usize,
    first_visit: Option<i64>,
    snapshot: Option<exo_store::StoreSnapshot>,
}

impl History {
    fn current(&self, store: &exo_store::Store) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| snapshot.current(store))
    }

    fn has_more(&self) -> bool {
        self.selection.as_ref().is_some_and(|order| self.end < order.count())
            || !self.buffered.is_empty() || self.more.is_some()
    }

    fn select(&mut self, store: &exo_store::Store, order: exo_store::HistorySelection, limit: usize, start: Start)
        -> Option<Vec<exo_store::HistoryEntry>>
    {
        let total = order.count();
        let mut offset = match start {
            Start::Newest => 0,
            Start::Oldest => total.saturating_sub(limit),
            Start::Offset(at) => at.min(total.saturating_sub(limit)),
        };
        if let Some(at) = order.focus && !(offset..offset + limit).contains(&at) {
            offset = at.saturating_sub(limit / 2).min(total.saturating_sub(limit));
        }
        let visits = order.page(store, offset, limit)?;
        *self = Self {
            offset, end: offset + visits.len(), total: Some(total),
            snapshot: Some(order.snapshot().clone()), selection: Some(order), ..Self::default()
        };
        Some(visits)
    }

    fn newer(&mut self, store: &exo_store::Store, first: &str) -> Option<Vec<exo_store::HistoryEntry>> {
        let count = self.offset.min(HISTORY_BATCH);
        let visits = if let Some(order) = &self.selection {
            order.page(store, self.offset - count, count)?
        } else {
            let boundary = (self.first_visit?, first);
            self.snapshot.as_ref()?.read(store, || store.newer_history(Some(boundary), count))??
        };
        if visits.len() != count { return None }
        self.offset -= count;
        Some(visits)
    }

    fn take(&mut self, store: &exo_store::Store, query: &str, limit: usize) -> Vec<exo_store::HistoryEntry> {
        if self.unique {
            let (visits, more) = store.history_page(query, limit, self.more.take());
            self.more = more;
            return visits;
        }
        let mut results = Vec::new();
        loop {
            // Count distinct destinations. Retain surplus rows, so filling
            // one missing slot cannot cause a query per hidden duplicate.
            if self.buffered.is_empty() {
                let batch = (limit - results.len()).max(HISTORY_BATCH);
                let (visits, next) = store.history_page(query, batch, self.more.take());
                self.more = next;
                self.buffered = visits.into();
            }
            while results.len() < limit && let Some(h) = self.buffered.pop_front() {
                if self.seen.insert(h.url.clone()) { results.push(h); }
            }
            if !self.has_more() {
                self.seen = Default::default();
                break;
            }
            if results.len() == limit { break }
        }
        results
    }

    fn oldest(&mut self, store: &exo_store::Store, query: &str, limit: usize) -> Vec<exo_store::HistoryEntry> {
        if let Some(total) = self.total && let Some(visits) = store.newer_history(None, limit)
            && visits.len() == limit.min(total)
        {
            self.offset = total - visits.len();
            return visits;
        }
        // Recovery when a scratch table could not be created. Keep just
        // the requested tail and use the normal public-address merge.
        let mut tail = std::collections::VecDeque::new();
        loop {
            for h in self.take(store, query, HISTORY_BATCH) {
                if tail.len() == limit {
                    tail.pop_front();
                    self.offset += 1;
                }
                tail.push_back(h);
            }
            if !self.has_more() { break }
        }
        self.total = Some(self.offset + tail.len());
        tail.into()
    }
}

#[derive(Default)]
pub(crate) struct PageList {
    kind: Option<Panel>,
    lines: Vec<Line>,
    visible: Vec<usize>,
    headings: Rc<Vec<usize>>,
    history: History,
    count: usize,
    revision: u64,
    calendar: Option<Calendar>,
    focused: Option<String>,
    reset_scroll: bool,
    reveal: Option<String>,
}

impl PageList {
    pub fn clear(&mut self) {
        *self = Self { revision: self.revision.wrapping_add(1), ..Self::default() };
    }

    pub fn discard_if_closed(&mut self, panel: Option<Panel>) -> bool {
        if self.kind.is_none() || self.kind == panel { return false }
        self.clear();
        true
    }

    /// Windows can change the rules for past visits even if the current
    /// UTC offset stays the same. Check once per minute while History is open.
    pub fn history_changed(&mut self, store: &exo_store::Store) -> bool {
        let Some(c) = &mut self.calendar else { return false };
        // A different connection can erase the last visible rows while
        // the panel is idle. Avoid a database read on every frame.
        if c.checked_at.elapsed() >= std::time::Duration::from_secs(1) {
            c.checked_at = std::time::Instant::now();
            if !self.history.current(store) { return true }
        }
        let now = crate::model::now_unix();
        if c.minute == now.div_euclid(60) { return false }
        c.minute = now.div_euclid(60);
        let local = crate::clock::local_at(now);
        c.day != local.div_euclid(86_400) || c.offset != local - now || (cfg!(windows) && c.zone.is_none())
            || c.zone != crate::clock::time_zone()
    }

    fn load_history(&mut self, store: &exo_store::Store, query: &str, limit: usize, start: Start, focus: Option<&str>) {
        let now = crate::model::now_unix();
        let local = crate::clock::local_at(now);
        self.calendar = Some(Calendar {
            checked_at: std::time::Instant::now(),
            minute: now.div_euclid(60), day: local.div_euclid(86_400), offset: local - now, zone: crate::clock::time_zone(),
        });
        let snapshot = store.snapshot();
        let size = store.history_size();
        self.history = History {
            unique: size.is_some(), total: size.filter(|_| query.is_empty()), snapshot, ..History::default()
        };
        let anchor = focus.and_then(|key| key.strip_prefix("h-"));
        let needs_order = match start {
            Start::Newest => size.is_none() && store.history_needs_selection(),
            Start::Offset(_) => true,
            Start::Oldest => size.is_none() || !query.is_empty(),
        };
        let selection = if needs_order {
            store.history_selection(query, anchor).ok()
                .and_then(|order| self.history.select(store, order, limit, start))
        } else { None };
        let visits = if let Some(visits) = selection {
            visits
        } else {
            let visits = if start == Start::Oldest { self.history.oldest(store, query, limit) }
                else { self.history.take(store, query, limit) };
            // A background revisit may move a focused destination from the
            // oldest page to the newest, or into the middle of a large import.
            if let Some(url) = anchor && !visits.iter().any(|h| h.url == url)
                && let Ok(order) = store.history_selection(query, Some(url)) && order.focus.is_some()
                && let Some(found) = self.history.select(store, order, limit, start)
            { found } else { visits }
        };
        self.lines.clear();
        self.visit_lines(visits);
    }

    fn prepend_history(&mut self, store: &exo_store::Store) -> bool {
        let Some(first) = self.edge(false).map(|line| line.url.clone()) else { return false };
        let Some(visits) = self.history.newer(store, &first) else { return false };
        let old = std::mem::take(&mut self.lines);
        let last_day = std::mem::take(&mut self.history.last_day);
        self.visit_lines(visits);
        // Both batches include a date header even when the boundary falls
        // in the middle of a day. Keep just the earlier of the two headers.
        let merged = old.first().is_some_and(|h| h.title == self.history.last_day);
        self.lines.extend(old.into_iter().skip(usize::from(merged)));
        self.history.last_day = last_day;
        self.reindex("");
        true
    }

    fn visit_lines(&mut self, visits: Vec<exo_store::HistoryEntry>) {
        let Some(calendar) = &self.calendar else { return };
        let local = calendar.day * 86_400;
        if self.lines.is_empty() { self.history.first_visit = visits.first().map(|h| h.last_visit_unix); }
        // Imported destinations often share a timestamp. Convert the
        // exact instant once per run of ties. No conversion survives a
        // reload, a zone change or a move across a daylight-saving boundary.
        let mut visits = visits.into_iter().peekable();
        let mut tied = None;
        while let Some(h) = visits.next() {
            let key = format!("h-{}", h.url);
            let time = tied.take().unwrap_or_else(|| {
                let (day, time) = crate::clock::day_and_time(h.last_visit_unix, local);
                if self.history.last_day != day {
                    self.lines.push(Line::heading(&key, day.clone(), Vec::new()));
                    self.history.last_day = day;
                }
                time
            });
            if visits.peek().is_some_and(|next| next.last_visit_unix == h.last_visit_unix) {
                tied = Some(time.clone());
            }
            self.lines.push(Line::page(key, h.title, h.url, Item::Visit(time)));
        }
    }

    fn load_bookmarks(&mut self, store: &exo_store::Store) {
        self.calendar = None;
        self.history = History::default();
        self.lines.clear();
        let mut marks = store.bookmarks();
        // The stored folder key can differ from the public path. Stable
        // sorting keeps each folder's original order.
        marks.sort_by(|a, b| a.folder.cmp(&b.folder));
        let mut last = None;
        for b in marks {
            let key = format!("b-{}", b.id);
            if last.as_ref() != Some(&b.folder) {
                let name = if b.folder.is_empty() { "Bookmarks".into() } else { b.folder.join(" / ") };
                let words = b.folder.iter().map(|part| part.to_lowercase()).collect();
                self.lines.push(Line::heading(&key, name, words));
                last = Some(b.folder);
            }
            self.lines.push(Line::page(key, b.title, b.url, Item::Bookmark(b.id)));
        }
    }

    pub fn refresh(&mut self, kind: Panel, store: &exo_store::Store, query: &str, previous: &str, reload: bool) {
        let mut anchor = None;
        if kind == Panel::History {
            // Edits, new visits and midnight all invalidate the continuation.
            // Keep enough rows to retain the reader's place in the same query.
            let same = self.kind == Some(kind) && query == previous;
            let start = if !same || self.history.offset == 0 { Start::Newest }
                else if self.history.has_more() { Start::Offset(self.history.offset) }
                else { Start::Oldest };
            let keep = if !same { HISTORY_BATCH }
                else if start == Start::Newest && !self.history.has_more() { self.count.saturating_add(HISTORY_BATCH) }
                else { self.count.max(HISTORY_BATCH) };
            if same && let Some(key) = &self.focused
                && let Some(at) = self.visible.iter().position(|&i| self.lines[i].key == *key)
            { anchor = Some((key.clone(), at)); }
            self.load_history(store, query, keep, start, anchor.as_ref().map(|(k, _)| k.as_str()));
        } else if self.kind != Some(kind) || reload {
            self.load_bookmarks(store);
        }
        self.kind = Some(kind);
        self.reset_scroll |= query != previous;
        let q = if kind == Panel::Bookmarks { query.to_lowercase() } else { String::new() };
        self.reindex(&q);
        self.reveal = anchor.and_then(|(key, old)| {
            let at = self.visible.iter().position(|&i| self.lines[i].key == key)?;
            (old != at).then_some(key)
        });
    }

    fn reindex(&mut self, query: &str) {
        self.revision = self.revision.wrapping_add(1);
        self.count = 0;
        self.visible.clear();
        Rc::make_mut(&mut self.headings).clear();
        self.show_from(0, query);
    }

    fn show_from(&mut self, start: usize, q: &str) {
        let mut header = None;
        let mut folder_matches = false;
        let headings = Rc::make_mut(&mut self.headings);
        for (i, line) in self.lines.iter_mut().enumerate().skip(start) {
            if let Item::Heading(parts) = &line.item {
                header = Some(i);
                folder_matches = parts.iter().any(|part| part.contains(q));
                continue;
            }
            if !q.is_empty() && !folder_matches && !line.title.to_lowercase().contains(q) && !line.url.to_lowercase().contains(q) { continue }
            if let Some(h) = header.take() {
                headings.push(self.visible.len());
                self.visible.push(h);
            }
            self.count += 1;
            line.position = self.history.offset + self.count;
            self.visible.push(i);
        }
    }

    pub fn align_search(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.reset_scroll) && let Some(kind) = self.kind {
            tx.scroll_to_instant(format!("panel-body-{kind:?}"), 0.0, 0.0);
        }
        if let Some(key) = self.reveal.take() && self.focused.as_ref() == Some(&key) { focus_result(tx, &key); }
    }

    fn get(&self, i: usize) -> &Line { &self.lines[self.visible[i]] }

    fn edge(&self, end: bool) -> Option<&Line> {
        if end { self.pages().next_back() } else { self.pages().next() }
    }

    fn pages(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.visible.iter().map(|&i| &self.lines[i]).filter(|l| l.is_page())
    }
}

/// Continue only the collection that triggered the scroll. History grows
/// at the top after an End jump, and at the bottom after a normal open.
fn extend_history(s: &mut State, revision: u64, range: std::ops::Range<usize>) -> bool {
    if s.panel != Some(Panel::History) || s.pages.revision != revision || s.panel_dirty
        || s.panel_query != s.find.text.trim() || range.is_empty()
    { return false }
    let Some(store) = &s.store else { return false };
    // A complete list can still be stale, even when neither edge needs
    // another batch. Recheck before either early return below.
    if !s.pages.history.current(store) {
        s.panel_dirty = true;
        return s.refresh_panel();
    }
    if s.pages.history.offset > 0 && range.start < 48 {
        let history = &s.pages.history;
        if history.selection.is_none() && (!s.panel_query.is_empty() || !history.unique) {
            let limit = s.pages.count + HISTORY_BATCH;
            s.pages.load_history(store, &s.panel_query, limit, Start::Oldest, None);
            s.pages.reindex("");
        } else if !s.pages.prepend_history(store) {
            s.panel_dirty = true;
            s.refresh_panel();
        }
        return true;
    }
    if range.end + 48 < s.pages.visible.len() || !s.pages.history.has_more() { return false }
    let start = s.pages.lines.len();
    let history = &mut s.pages.history;
    let visits = if let Some(order) = &history.selection {
        order.page(store, history.end, HISTORY_BATCH).inspect(|visits| history.end += visits.len())
    } else {
        history.snapshot.clone().and_then(|snapshot| snapshot.read(store, || history.take(store, &s.panel_query, HISTORY_BATCH)))
    };
    let Some(visits) = visits else {
        s.panel_dirty = true;
        return s.refresh_panel();
    };
    s.pages.visit_lines(visits);
    s.pages.show_from(start, "");
    true
}

/// Home and End should not have to mount or format the intervening dates.
fn load_edge(s: &mut State, oldest: bool) -> bool {
    if s.panel != Some(Panel::History) || s.panel_dirty || s.find.text.trim() != s.panel_query { return false }
    let missing = if oldest { s.pages.history.has_more() } else { s.pages.history.offset > 0 };
    if !missing { return false }
    let Some(store) = &s.store else { return false };
    s.pages.reveal = None;
    let start = if oldest { Start::Oldest } else { Start::Newest };
    s.pages.load_history(store, &s.panel_query, HISTORY_BATCH, start, None);
    s.pages.reindex("");
    true
}

fn refresh_before_action(s: &mut State) {
    if s.panel == Some(Panel::History) && let Some(store) = &s.store && !s.pages.history.current(store) {
        s.panel_dirty = true;
    }
    if s.panel_dirty || s.find.text.trim() != s.panel_query { s.refresh_panel(); }
}

fn jump_edge(s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if !matches!(ev.key, Key::Home | Key::End) || ev.mods != Default::default() || s.panel != Some(Panel::History) { return false }
    refresh_before_action(s);
    let end = ev.key == Key::End;
    if !load_edge(s, end) { return false }
    if let Some(line) = s.pages.edge(end) { focus_result(tx, &line.key); }
    true
}

pub(super) fn focus_result(tx: &mut Tx, key: &str) {
    tx.scroll_into_view(key);
    tx.focus_when_shown(key, true);
}

pub(super) fn find_key(s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    use rune::Key;
    if ev.key == Key::Escape { s.close_panel(); return true }
    if s.panel == Some(Panel::Downloads) && ev.mods == Default::default() { return super::downloads::find_key(s, ev, tx) }
    if !matches!(s.panel, Some(Panel::History | Panel::Bookmarks)) || ev.mods != Default::default()
        || !matches!(ev.key, Key::Down | Key::Up | Key::Enter)
    { return false }
    refresh_before_action(s);
    if ev.key == Key::Enter && s.find.text.trim().is_empty() { return false }
    load_edge(s, ev.key == Key::Up);
    let Some(line) = s.pages.edge(ev.key == Key::Up) else { return false };
    if ev.key == Key::Enter {
        let url = line.url.clone();
        tx.blur();
        s.open_from_panel(&url);
    } else {
        focus_result(tx, &line.key);
        s.pages.reset_scroll = false;
    }
    true
}

/// A press may arrive after the search changed, or from a row that is
/// being unmounted. Resolve by stable key in the same result set only.
#[derive(Clone)]
struct Target { key: Rc<str>, revision: u64 }

impl Target {
    fn line<'a>(&self, s: &'a mut State) -> Option<&'a Line> {
        if s.panel != s.pages.kind || self.revision != s.pages.revision || s.panel_query != s.find.text.trim() { return None }
        // A background update is independent of typing. Recheck the same
        // key against fresh matches if the store changed since layout.
        refresh_before_action(s);
        if s.panel_dirty { return None }
        s.pages.pages().find(|line| line.key == *self.key)
    }

    fn open(&self, s: &mut State, tx: &mut Tx) {
        if let Some(line) = self.line(s) {
            let url = line.url.clone();
            tx.blur();
            s.open_from_panel(&url);
        }
    }

    fn remove(&self, s: &mut State, tx: &mut Tx, keyboard: bool) {
        let Some(line) = self.line(s) else { return };
        let position = line.position;
        match line.item {
            Item::Bookmark(id) => s.remove_bookmark(id),
            Item::Visit(_) => {
                let url = line.url.clone();
                s.forget_page(&url);
                if s.panel_dirty && s.pages.focused.as_deref() == Some(&self.key) { s.pages.focused = None; }
            }
            Item::Heading(_) => return,
        }
        s.refresh_panel();
        if keyboard {
            let next = position.min(s.pages.history.offset + s.pages.count);
            if let Some(line) = s.pages.pages().find(|l| l.position == next) {
                focus_result(tx, &line.key);
            } else {
                tx.focus("panel-find", true);
            }
        }
    }
}

fn mark(slot: &mut Option<String>, key: &str, on: bool) {
    if on { *slot = Some(key.to_owned()); }
    else if slot.as_deref() == Some(key) { *slot = None; }
}

pub(super) fn heading_height() -> f32 { SPACE_12 + exo_kit::scaled(17.0) + SPACE_8 }

fn build(s: &State, i: usize) -> El {
    let line = s.pages.get(i);
    // The revision covers all row text, item data and handler targets.
    // Scrolling can append rows without changing the existing prefix.
    let key = line.key.as_str();
    let shown = s.hovered_row.as_deref() == Some(key) || s.pages.focused.as_deref() == Some(key);
    let revision = s.pages.revision;
    rune::memo(key, (revision, shown, exo_kit::text_scale().to_bits()), || build_line(line, revision, shown))
}

fn build_line(line: &Line, revision: u64, shown: bool) -> El {
    let (leading, label) = match &line.item {
        // The section stays above the scrolling links and owns the hit area
        // too: a click on the date must never reach a page underneath it.
        Item::Heading(_) => return col().key(line.key.clone()).w_full().h(heading_height()).px(SPACE_12).pt(SPACE_12)
            .justify_between()
            .radius(exo_kit::RADIUS_SMALL)
            .fill(BG)
            .role("heading").level(2).label(line.title.clone())
            .on_hover(|s: &mut State| s.hovered_row = None).wheel_passes_below()
            .child(text(line.title.clone()).font(type_detail()).color(fg_secondary()).truncate_middle())
            .child(el().w_full().h(1.0).fill(exo_kit::hairline()).a11y_hidden()),
        Item::Bookmark(_) => (exo_kit::icon_bookmark(16.0, fg_secondary()), "Remove bookmark"),
        Item::Visit(time) => (el().w(44.0).child(text(time.clone()).font(type_caption()).color(fg_tertiary())), "Remove from history"),
    };
    let key = line.key.as_str();
    let target = Target { key: key.into(), revision };
    let trailing = if shown {
        let remove = target.clone();
        IconBtn::quiet(format!("remove-{key}"), label, exo_kit::icon_close(14.0, fg_secondary())).compact()
            .on_press_tx(move |s: &mut State, tx| remove.remove(s, tx, false))
            // One arrow step per page. Delete acts on the focused row.
            .focusable(false).no_focus_ring()
    } else {
        el().key(format!("remove-{key}")).size(exo_kit::CONTROL_H_COMPACT, exo_kit::CONTROL_H_COMPACT).a11y_hidden()
    };
    let (hover, focus, remove) = (target.key.clone(), target.key.clone(), target.clone());
    SelectableRow::compact(key, line.title.clone())
        .subtitle(crate::urls::display(&line.url))
        .leading(leading).trailing(trailing)
        .build_with(move |e| e
            // If a wheel or scrollbar unmounts the current row, avoid
            // falling back to the panel's Close button.
            .focus_return("panel-find")
            .on_hover_change(move |s: &mut State, on, _| mark(&mut s.hovered_row, &hover, on))
            .on_focus_within_change(move |s: &mut State, on, _| mark(&mut s.pages.focused, &focus, on))
            .on_key(move |s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
                if ev.key != rune::Key::Delete || ev.mods.ctrl || ev.mods.alt { return false }
                remove.remove(s, tx, true);
                true
            })
            .on_press(move |s: &mut State, tx: &mut Tx| target.open(s, tx)))
        .help(format!("{}\nDelete removes it", line.url))
}

pub(super) fn list(s: &State, kind: Panel) -> El {
    let pages = &s.pages;
    if pages.kind != Some(kind) || pages.visible.is_empty() {
        return if !s.find.text.trim().is_empty() { empty("No matches", "Try other words.") }
        else if kind == Panel::History { empty("No history yet", "The pages you visit show up here.") }
        else { empty("No bookmarks yet", &format!("{} keeps the page you're on, or bring them over from another browser.",
            s.settings.shortcuts.hint(crate::keys::Shortcut::Bookmark))) };
    }
    let height = exo_kit::scaled(exo_kit::ROW_COMPACT_H).max(exo_kit::ROW_COMPACT_H);
    let revision = pages.revision;
    let headings = pages.headings.clone();
    let offset = pages.history.offset;
    let total = if pages.history.has_more() { pages.history.total } else { Some(offset + pages.count) };
    col().key("page-list").w_full().gap(6.0).role("listbox").label(kind.title())
        .focus_group().focus_group_wrap(false)
        .growth(rune::GrowthSpec::default())
        .virtual_rows(pages.visible.len(), height, |s: &State, i| s.pages.get(i).key.as_str().into(), build)
        .virtual_rows_version(revision).virtual_rows_append_only()
        .virtual_row_set_pos(move |i| {
            // Exclude headings and include any newer pages above this window.
            headings.binary_search(&i).err().map(|before| (offset + i + 1 - before, total))
        })
        .on_visible_rows(move |s: &mut State, range| {
            kind == Panel::History && extend_history(s, revision, range)
        })
        .on_key_preview(jump_edge)
        .virtual_row_heights(move |s: &State, i| if s.pages.get(i).is_page() { height } else { heading_height() })
        .virtual_row_heights_version(revision)
        .virtual_sticky_headers(pages.headings.iter().copied())
        .virtual_row_labels(move |s: &State, i| {
            // Type-ahead can still refer to the previous committed tree.
            if s.pages.revision != revision { return "".into() }
            let line = s.pages.get(i);
            if line.is_page() { line.title.as_str().into() } else { "".into() }
        })
        .virtual_overscan(0.35, 0.16)
        .virtual_fill(rune::VirtualFill::Lazy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tied_visits_share_a_clock_reading_without_bleeding_into_the_next_minute_or_day() {
        // Exercise exact ties, the next second, a batch split in a tie,
        // an older year and times outside what Windows can represent.
        let now = 1_750_000_000;
        let local = crate::clock::local_at(now);
        let day = local.div_euclid(86_400);
        let minute = now - local.rem_euclid(60);
        let yesterday = minute - 86_400;
        let visits = [i64::MAX, i64::MAX, minute, minute, minute, minute - 1, yesterday,
            yesterday, yesterday, yesterday, now - 400 * 86_400, i64::MIN, i64::MIN];
        let mut pages = PageList {
            calendar: Some(Calendar {
                day, minute: now.div_euclid(60), offset: local - now,
                checked_at: std::time::Instant::now(), zone: crate::clock::time_zone(),
            }), ..Default::default()
        };
        let mut expected = Vec::new();
        let mut previous = String::new();
        for (batch, group) in visits.chunks(4).enumerate() {
            let mut rows = Vec::new();
            for (i, &stamp) in group.iter().enumerate() {
                let url = format!("https://clock.test/{batch}/{i}");
                rows.push(exo_store::HistoryEntry {
                    url: url.clone(), title: format!("Page {i}"), visit_count: 1, last_visit_unix: stamp,
                });
                let (date, time) = crate::clock::day_and_time(stamp, day * 86_400);
                if previous != date {
                    expected.push((format!("section-h-{url}"), date.clone()));
                    previous = date;
                }
                expected.push((format!("h-{url}"), time));
            }
            pages.visit_lines(rows);
        }
        let actual: Vec<_> = pages.lines.iter().map(|line| (line.key.clone(), match &line.item {
            Item::Heading(_) => line.title.clone(),
            Item::Visit(time) => time.clone(),
            Item::Bookmark(_) => panic!("bookmark in History"),
        })).collect();
        assert_eq!(actual, expected);
    }
}
