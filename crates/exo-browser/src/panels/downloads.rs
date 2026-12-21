//! Saved transfers are read in display order. Only rows intersecting
//! the viewport ask Windows about files, and never on the render thread.

use super::*;
use crate::platform::download::{self, Status};
use exo_store::{DownloadSelection, DownloadState, Store, StoredDownload};
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

const BATCH: usize = 256;
const PREFETCH: usize = 48;
const FILE_TTL: Duration = Duration::from_secs(5);

struct Record {
    data: Rc<StoredDownload>,
    key: String,
    name: String,
    status: Option<(Status, Instant)>,
}

impl From<StoredDownload> for Record {
    fn from(d: StoredDownload) -> Self {
        let name = crate::model::file_name(&d.entry.path, &d.entry.url);
        Self { key: format!("d-{}", d.entry.id), data: Rc::new(d), name, status: None }
    }
}

#[derive(Default)]
pub(crate) struct DownloadList {
    order: Option<DownloadSelection>,
    rows: Vec<Record>,
    offset: usize,
    // Epoch changes cancel held presses. A prepend changes the virtual
    // order but preserves the old visible rows and their scroll anchor.
    epoch: u64,
    version: u64,
    visible: Range<usize>,
    checks: rune::Latest<Vec<(usize, Status)>>,
    checked_at: Option<Instant>,
    focused: Option<Rc<StoredDownload>>,
    to_search: bool,
    // A damaged older record: keep the rows read so far, retry later.
    retry_at: Option<Instant>,
    reveal: Option<String>,
    reset_scroll: bool,
}

impl DownloadList {
    pub(crate) fn clear(&mut self) {
        if self.checked_at.is_none() { return }
        *self = Self { epoch: self.epoch.wrapping_add(1), version: self.version.wrapping_add(1), ..Default::default() };
    }

    pub(crate) fn contains(&self, row: &Rc<StoredDownload>) -> bool {
        self.rows.iter().any(|item| Rc::ptr_eq(&item.data, row))
    }

    fn count(&self) -> usize { self.order.as_ref().map_or(0, DownloadSelection::count) }

    fn stale(&self, store: &Store) -> bool {
        self.order.as_ref().is_none_or(|order| !order.current(store))
    }

    pub(crate) fn changed(&mut self, store: &Store) -> bool {
        if self.checked_at.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) { return false }
        self.checked_at = Some(Instant::now());
        self.stale(store)
    }

    pub(crate) fn refresh(&mut self, store: &Store, query: &str, reset: bool) {
        let focused = self.focused.take().filter(|_| !reset);
        let len = if reset { BATCH } else { self.rows.len().max(BATCH) };
        let at_end = self.offset > 0 && self.offset + self.rows.len() == self.count();
        let mut offset = if reset { 0 } else { self.offset };
        self.epoch = self.epoch.wrapping_add(1);
        self.version = self.version.wrapping_add(1);
        self.checks.cancel();
        self.visible = 0..0;
        self.reveal = None;
        self.retry_at = None;
        self.reset_scroll |= reset;
        self.checked_at = Some(Instant::now());
        if let Some(wake) = crate::waker() { self.checks.set_waker(wake); }
        // A read that races another writer never publishes half a list.
        // Retry from a new snapshot; an unavailable store is retried on idle.
        for _ in 0..2 {
            let Some(mut order) = self.order.take().filter(|o| o.current(store))
                .or_else(|| store.download_selection()) else { continue };
            if order.filter(store, query).is_none() { continue }
            let end = order.count().saturating_sub(len);
            offset = if at_end && !reset { end } else { offset.min(end) };
            let position = focused.as_ref().and_then(|item| order.position(store, item.entry.id));
            if let Some(position) = position && !(offset..offset + len).contains(&position) {
                offset = position.saturating_sub(len / 2).min(end);
            }
            let Some(rows) = order.page(store, offset..(offset + len).min(order.count())) else { continue };
            self.order = Some(order);
            self.offset = offset;
            self.rows = rows.into_iter().map(Record::from).collect();
            // Keyboard actions stay with the exact record that had focus. A
            // replacement under the same ID is a different download.
            if let Some(item) = &focused {
                match self.rows.iter().find(|r| r.data.entry.id == item.entry.id) {
                    Some(r) if r.data.as_ref() == item.as_ref() => {
                        self.focused = Some(r.data.clone());
                        self.reveal = Some(r.key.clone());
                    }
                    _ => self.to_search = true,
                }
            }
            return
        }
        self.rows.clear();
        self.offset = 0;
        self.to_search |= focused.is_some();
    }

    pub(crate) fn align_search(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.reset_scroll) { tx.scroll_to_instant("panel-body-Downloads", 0.0, 0.0); }
        if std::mem::take(&mut self.to_search) { tx.focus("panel-find", true); }
        if let Some(key) = self.reveal.take() { pages::focus_result(tx, &key); }
    }


    fn edge(&mut self, store: &Store, last: bool) -> bool {
        if (last && self.offset + self.rows.len() == self.count()) || (!last && self.offset == 0) {
            return false
        }
        let start = if last { self.count().saturating_sub(BATCH) } else { 0 };
        let end = (start + BATCH).min(self.count());
        let Some(rows) = self.order.as_ref().and_then(|o| o.page(store, start..end)) else { return false };
        self.checks.cancel();
        self.visible = 0..0;
        self.rows = rows.into_iter().map(Record::from).collect();
        self.version = self.version.wrapping_add(1);
        self.offset = start;
        self.reveal = None;
        true
    }

    fn probe_visible(&self) {
        let mut work = Vec::new();
        for i in self.visible.clone() {
            let row = &self.rows[i];
            let item = &row.data;
            if item.entry.state != DownloadState::Completed || row.status.is_some_and(|(_, at)| at.elapsed() < FILE_TTL) {
                continue
            }
            work.push((self.offset + i, item.entry.path.clone(), item.file_id.clone()));
        }
        if !work.is_empty() {
            self.checks.request(work, |work| work.into_iter()
                .map(|(at, path, tag)| (at, download::status(&path, tag.as_deref()))).collect());
        }
    }

    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(results) = self.checks.take() {
            let now = Instant::now();
            for (at, status) in results {
                // Prepending newer rows changes local indices, never the
                // position in this snapshot. A new snapshot cancels all work.
                if let Some(i) = at.checked_sub(self.offset) && let Some(row) = self.rows.get_mut(i) {
                    changed |= row.status.is_none_or(|(old, _)| old != status);
                    row.status = Some((status, now));
                }
            }
        }
        if !self.checks.is_busy() { self.probe_visible(); }
        changed
    }
}

fn visible(s: &mut State, version: u64, range: Range<usize>) -> bool {
    if s.panel != Some(Panel::Downloads) || s.panel_dirty || s.panel_query != s.find.text.trim()
        || version != s.saved_downloads.version || range.end > s.saved_downloads.rows.len()
    { return false }
    let Some(store) = &s.store else { return false };
    let list = &mut s.saved_downloads;
    list.visible = range.clone();
    if range.is_empty() { list.checks.cancel(); return false }
    list.probe_visible();
    let mut extra = 0..0;
    if list.offset > 0 && range.start < PREFETCH {
        extra = list.offset.saturating_sub(BATCH)..list.offset;
    } else if range.end + PREFETCH >= list.rows.len() {
        let end = list.offset + list.rows.len();
        extra = end..(end + BATCH).min(list.count());
    }
    if extra.is_empty() || list.retry_at.is_some_and(|t| Instant::now() < t) { return false }
    let newer = extra.start < list.offset;
    let anchor = if newer { list.rows.first() } else { list.rows.last() };
    let rows = list.order.as_ref().and_then(|o| o.adjacent(store, extra.clone(), &anchor?.data, newer));
    let Some(rows) = rows else {
        if list.stale(store) {
            s.panel_dirty = true;
            return s.refresh_panel()
        }
        // Rereading the same prefix would fail at the same boundary again.
        list.retry_at = Some(Instant::now() + Duration::from_secs(5));
        return false
    };
    if newer {
        list.visible = range.start + extra.len()..range.end + extra.len();
        list.rows.splice(0..0, rows.into_iter().map(Record::from));
        list.offset = extra.start;
        list.version = list.version.wrapping_add(1);
    } else {
        list.rows.extend(rows.into_iter().map(Record::from));
    }
    true
}

fn jump(s: &mut State, tx: &mut Tx, last: bool, from_search: bool) -> bool {
    if s.saved_downloads.focused.is_some() && from_search { s.saved_downloads.focused = None; }
    if s.store.as_ref().is_some_and(|store| s.saved_downloads.stale(store)) { s.panel_dirty = true; }
    let changed = s.panel_dirty || s.panel_query != s.find.text.trim();
    if changed { s.refresh_panel(); }
    let Some(store) = &s.store else { return false };
    let list = &mut s.saved_downloads;
    if !list.edge(store, last) && !from_search && !changed { return false }
    let Some(row) = (if last { list.rows.last() } else { list.rows.first() }) else { return false };
    list.reset_scroll = false;
    list.reveal = None;
    pages::focus_result(tx, &row.key);
    true
}

pub(super) fn find_key(s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        rune::Key::Up => jump(s, tx, true, true),
        rune::Key::Down => jump(s, tx, false, true),
        rune::Key::Enter if !s.find.text.trim().is_empty() => jump(s, tx, false, true),
        _ => false,
    }
}

fn remove(s: &mut State, tx: &mut Tx, item: &Rc<StoredDownload>, keyboard: bool) {
    if !s.displayed_download(item) { return }
    let list = &s.saved_downloads;
    let Some(index) = list.rows.iter().position(|r| Rc::ptr_eq(&r.data, item)) else { return };
    let position = list.offset + index;
    let removed = s.forget_download(item);
    s.refresh_panel();
    if keyboard {
        let list = &mut s.saved_downloads;
        list.to_search = false;
        // A rejected removal means the list changed underneath. Never move
        // a repeated Delete onto a neighbour the user hasn't seen yet.
        if !removed {
            list.reveal = None;
            tx.focus("panel-find", true);
            return
        }
        let next = position.min(list.count().saturating_sub(1));
        list.reveal = None;
        if let Some(i) = next.checked_sub(list.offset) && let Some(row) = list.rows.get(i) {
            pages::focus_result(tx, &row.key);
        } else {
            tx.focus("panel-find", true);
        }
    }
}

pub(crate) fn size(bytes: i64) -> String {
    if bytes < 0 { return "Unknown size".into() }
    if bytes < 1024 { return format!("{bytes} B") }
    let mut number = bytes as f64 / 1024.0;
    for unit in ["KB", "MB", "GB", "TB"] {
        if number < 1024.0 || unit == "TB" {
            return if number.fract() < 0.05 { format!("{number:.0} {unit}") }
                else { format!("{number:.1} {unit}") }
        }
        number /= 1024.0;
    }
    unreachable!()
}

fn build(s: &State, i: usize) -> El {
    let list = &s.saved_downloads;
    let record = &list.rows[i];
    let status = record.status.map(|(kind, _)| kind);
    rune::memo(&record.key, (list.version, status, exo_kit::text_scale().to_bits()),
        || saved_row(record, status))
}

fn saved_row(record: &Record, status: Option<Status>) -> El {
    let d = &record.data.entry;
    let id = d.id;
    let available = matches!(status, Some(Status::Available | Status::Unverified));
    let host = crate::urls::host_label(&d.url);
    // A cancelled or failed transfer leaves no file: its size means nothing.
    let bytes = if d.state == DownloadState::Completed { size(d.received_bytes) } else { String::new() };
    let detail = match (d.state, status) {
        (DownloadState::Cancelled, _) => "Cancelled".into(),
        (DownloadState::Interrupted | DownloadState::InProgress, _) => "Interrupted".into(),
        (_, Some(Status::Changed)) => "File changed".into(),
        (_, Some(Status::Missing)) => "Moved or deleted".into(),
        (_, Some(Status::Unavailable)) => "File unavailable".into(),
        _ if host.is_empty() => "Downloaded".into(),
        _ => host.clone(),
    };
    let mut actions = row().gap(SPACE_4).center_y()
        .child(el().pr(SPACE_8).child(text(bytes.clone()).font(type_caption()).color(fg_tertiary())));
    if available {
        let reveal = record.data.clone();
        actions = actions.child(IconBtn::quiet(format!("reveal-{id}"), "Show in folder",
            exo_kit::icon_folder_open(14.0, fg_secondary())).compact().press_on_release()
            .on_press(move |s: &mut State| s.reveal_download(&reveal))
            .focusable(false).no_focus_ring());
    } else {
        // A late file check must never move the remove button under a held pointer.
        actions = actions.child(el().size(exo_kit::CONTROL_H_COMPACT, exo_kit::CONTROL_H_COMPACT).a11y_hidden());
    }
    let forget = record.data.clone();
    actions = actions.child(IconBtn::quiet(format!("forget-{id}"), "Remove from the list",
        exo_kit::icon_close(14.0, fg_secondary())).compact().press_on_release()
        .on_press_tx(move |s: &mut State, tx| remove(s, tx, &forget, false))
        .focusable(false).no_focus_ring());
    let (open, forget, held) = (record.data.clone(), record.data.clone(), record.data.clone());
    let action = if available { "Show in folder · " } else { "" };
    let mut help = format!("{action}Delete removes this entry");
    if !host.is_empty() && host != detail { help = format!("{host}\n{help}"); }
    let icon = exo_kit::icon_download(16.0, if available { fg_secondary() } else { fg_tertiary() });
    SelectableRow::compact(&record.key, record.name.clone()).inset_focus().press_on_release()
        .aria_label(if bytes.is_empty() { format!("{}, {detail}", record.name) } else { format!("{}, {detail}, {bytes}", record.name) })
        .subtitle(detail).leading(icon).trailing(actions)
        .build_with(move |e| {
            let e = e.focus_return("panel-find")
                .on_focus_within_change(move |s: &mut State, on, _| {
                    let slot = &mut s.saved_downloads.focused;
                    if on { *slot = Some(held.clone()); }
                    else if slot.as_ref().is_some_and(|f| Rc::ptr_eq(f, &held)) { *slot = None; }
                })
                .on_key(move |s: &mut State, ev: &rune::KeyEvent, tx| {
                    if ev.key != rune::Key::Delete || ev.mods != Default::default() { return false }
                    remove(s, tx, &forget, true);
                    true
                });
            if available { e.on_press(move |s: &mut State| s.reveal_download(&open)) }
            else { e.cursor(rune::Cursor::Default) }
        })
        .help(help)
}

fn saved(s: &State) -> El {
    let list = &s.saved_downloads;
    let height = exo_kit::scaled(exo_kit::ROW_COMPACT_H).max(exo_kit::ROW_COMPACT_H);
    let version = list.version;
    let (offset, total) = (list.offset, list.count());
    col().key(format!("downloads-{}", list.epoch)).w_full().gap(6.0).role("listbox").label("Downloads")
        .focus_group().focus_group_wrap(false)
        .growth(rune::GrowthSpec::default())
        .virtual_rows(list.rows.len(), height, |s: &State, i| s.saved_downloads.rows[i].key.as_str().into(), build)
        .virtual_rows_version(version).virtual_rows_append_only()
        .virtual_row_set_pos(move |i| Some((offset + i + 1, Some(total))))
        .on_visible_rows(move |s: &mut State, range| visible(s, version, range))
        .on_key_preview(|s: &mut State, ev: &rune::KeyEvent, tx| {
            if ev.mods != Default::default() || !matches!(ev.key, rune::Key::Home | rune::Key::End) { return false }
            jump(s, tx, ev.key == rune::Key::End, false)
        })
        .virtual_row_labels(move |s: &State, i| {
            if s.saved_downloads.version != version { return "".into() }
            s.saved_downloads.rows[i].name.as_str().into()
        })
        .virtual_overscan(0.35, 0.16)
        .virtual_fill(rune::VirtualFill::Lazy)
}

pub(super) fn list(s: &State) -> El {
    let mut c = col().w_full().gap(2.0);
    let q = s.find.text.trim().to_lowercase();
    let live: Vec<_> = s.downloads.iter()
        .filter(|d| d.done.is_none() && (q.is_empty() || (s.may_name(d.private)
            && (d.name().to_lowercase().contains(&q) || d.url.to_lowercase().contains(&q)))))
        .collect();
    let list = &s.saved_downloads;
    if list.rows.is_empty() && live.is_empty() {
        if list.order.is_none() { return empty("Downloads unavailable", "Couldn’t read the list. Exo will try again."); }
        return if q.is_empty() { empty("Nothing downloaded yet", "Files you download show up here.") }
            else { empty("No matches", "Try other words.") };
    }
    let both = !live.is_empty() && !list.rows.is_empty();
    if both { c = c.child(section("Now")); }
    for d in live {
        let id = d.id;
        let named = s.may_name(d.private);
        let name = if named { d.name() } else { "Private download".to_string() };
        let paused = d.paused;
        let detail = if !named { if paused { "Paused".to_string() } else { "In progress".to_string() } }
            else if d.total > 0 { format!("{} · {} of {}", crate::view::download_status(d), size(d.received), size(d.total)) }
            else if paused { format!("Paused · {}", size(d.received)) }
            else { size(d.received) };
        let fraction = if named && d.total > 0 { (d.received as f32 / d.total as f32).clamp(0.0, 1.0) } else { 0.0 };
        let toggle = if paused {
            Btn::quiet(format!("resume-{}", id.0), "Resume").compact().on_press(move |s: &mut State| s.resume_download(id))
        } else {
            Btn::quiet(format!("pause-{}", id.0), "Pause").compact().on_press(move |s: &mut State| s.pause_download(id))
        };
        c = c.child(ListRow::setting(name).key(format!("live-{}", id.0))
            .detail(Some(detail))
            .control(exo_kit::controls(vec![
                toggle,
                Btn::quiet(format!("cancel-{}", id.0), "Cancel").compact().on_press(move |s: &mut State| s.cancel_download(id)),
            ]))            .below(Some(progress_bar_fill(fraction))).build());
    }
    if both { c = c.child(section("Earlier")); }
    if list.rows.is_empty() { c } else { c.child(saved(s)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::State;

    #[test]
    fn a_paused_download_stays_live_unrecorded_and_offers_resume() {
        use exo_webview::{DownloadId, Event};
        let mut s = State::from_session(None, Default::default());
        s.store = Some(Store::open_in_memory());
        let id = DownloadId(77);
        s.apply(Event::Download {
            id, tab: exo_webview::TabId(1), path: "big.iso".into(), url: "https://files.test/big.iso".into(),
            mime: String::new(), total_bytes: 400,
        });
        s.apply(Event::DownloadPaused { id, paused: true, received: 100, total: 400 });
        let d = &s.downloads[0];
        assert!(d.paused && d.done.is_none() && d.received == 100);
        assert_eq!(crate::view::download_status(d), "Paused");
        // A pause is not an ending: nothing reaches the saved list.
        assert_eq!(s.store.as_ref().unwrap().stored_downloads(10).unwrap().len(), 0);
        s.open_panel(Panel::Downloads);
        let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| list(s), (700.0, 400.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        let has = |rt: &rune::Runtime<State>, label: &str| rt.elements().iter().any(|e| e.label.as_deref() == Some(label) || e.text.as_deref() == Some(label));
        assert!(has(&rt, "Resume") && has(&rt, "Cancel") && !has(&rt, "Pause"));
        rt.update(|s, _| { s.apply(Event::DownloadPaused { id, paused: false, received: 120, total: 400 }); });
        rt.frame(0.2);
        rt.settle_all();
        assert!(has(&rt, "Pause") && !has(&rt, "Resume"));
        assert!(!rt.state.downloads[0].paused);
    }

    #[test]
    fn only_visible_downloads_are_checked_and_old_results_cannot_land_after_a_query() {
        let mut s = State::from_session(None, Default::default());
        let mut store = Store::open_in_memory();
        for i in 1..=500 {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(if i == 1 { "Cargo.toml" } else { "absent.txt" });
            store.record_download(&exo_store::DownloadEntry {
                id: 0, url: format!("https://files.test/n-{i}/"), path: path.to_string_lossy().into_owned(),
                mime: String::new(), state: DownloadState::Completed, total_bytes: 12, received_bytes: 12, started_unix: i,
            });
        }
        s.store = Some(store);
        s.open_panel(Panel::Downloads);
        assert!(s.refresh_panel());
        let finish = |s: &mut State| {
            let start = Instant::now();
            while !s.saved_downloads.checks.has_ready() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
        };
        let version = s.saved_downloads.version;
        assert!(!s.saved_downloads.checks.is_busy());
        visible(&mut s, version, 7..13);
        finish(&mut s);
        assert!(s.refresh_panel());
        for (i, row) in s.saved_downloads.rows.iter().enumerate() {
            assert_eq!(row.status.map(|s| s.0), (7..13).contains(&i).then_some(Status::Missing));
        }
        visible(&mut s, version, 0..6);
        finish(&mut s);
        s.find = rune::TextEdit::new("n-1/");
        assert!(s.refresh_panel());
        assert_eq!(s.saved_downloads.rows.len(), 1);
        assert!(s.saved_downloads.checks.take().is_none());
        assert!(!visible(&mut s, version, 0..1));
        let new = s.saved_downloads.version;
        visible(&mut s, new, 0..1);
        finish(&mut s);
        assert!(s.refresh_panel());
        assert_eq!(s.saved_downloads.rows[0].status.unwrap().0, Status::Unverified);
        s.saved_downloads.rows[0].status = Some((Status::Missing, Instant::now() - FILE_TTL));
        s.refresh_panel();
        finish(&mut s);
        assert!(s.refresh_panel());
        assert_eq!(s.saved_downloads.rows[0].status.unwrap().0, Status::Unverified);
        s.close_panel();
        s.refresh_panel();
        assert!(s.saved_downloads.rows.is_empty());
        assert!(s.saved_downloads.order.is_none());
    }

    #[test]
    fn a_damaged_older_download_does_not_remount_or_recheck_the_readable_prefix() {
        let dir = std::env::current_exe().unwrap().parent().unwrap().join(format!("older-download-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let store = Store::open(&dir).unwrap();
        let db = rusqlite::Connection::open(dir.join("exo.sqlite")).unwrap();
        db.execute_batch(
            "WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n<300)
             INSERT INTO downloads(id, url, path, state, started_unix)
             SELECT n, 'https://files.test/', 'report.txt', 'Completed', n FROM numbers;
             UPDATE downloads SET path = x'ff' WHERE id = 1;"
        ).unwrap();
        let mut s = State::from_session(None, Default::default());
        s.store = Some(store);
        s.open_panel(Panel::Downloads);
        assert!(s.refresh_panel());
        let (epoch, version) = (s.saved_downloads.epoch, s.saved_downloads.version);
        assert_eq!(s.saved_downloads.rows.len(), BATCH);
        let redraw = visible(&mut s, version, BATCH - 14..BATCH);
        let retained = s.saved_downloads.epoch == epoch && s.saved_downloads.rows.len() == BATCH;
        drop(db);
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(retained && !redraw, "a failed extension remounted the same prefix");
    }

    #[test]
    fn idle_downloads_refresh_external_removals_without_accepting_old_rows() {
        let dir = std::env::current_exe().unwrap().parent().unwrap().join(format!("idle-download-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = Store::open(&dir).unwrap();
        let id = store.record_download(&exo_store::DownloadEntry {
            id: 0, url: "https://files.test/one".into(), path: "one.txt".into(), mime: String::new(),
            state: DownloadState::Completed, total_bytes: 1, received_bytes: 1, started_unix: 1,
        });
        let mut s = State::from_session(None, Default::default());
        s.store = Some(store);
        s.open_panel(Panel::Downloads);
        assert!(s.refresh_panel());
        let old = s.saved_downloads.rows[0].data.clone();
        let mut other = Store::open(&dir).unwrap();
        other.forget_download(id);
        s.saved_downloads.checked_at = Some(Instant::now() - Duration::from_secs(2));
        assert!(s.refresh_panel());
        assert!(s.saved_downloads.rows.is_empty());
        assert!(!s.displayed_download(&old));
        drop(other);
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
