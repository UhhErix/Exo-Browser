//! One ordered download list for the duration of a panel visit. Keep
//! search keys within a byte budget; fetch complete records in pages.

use super::{STORED_DOWNLOAD, Store, StoreSnapshot, StoredDownload, stored_download};
use rusqlite::params;
use std::ops::Range;
use std::path::Path;

const KEY_BUDGET: usize = 4 * 1024 * 1024;

struct Key {
    id: i64,
    name: Box<str>,
    url: Box<str>,
}

impl Key {
    fn matches(&self, query: &str) -> bool { self.name.contains(query) || self.url.contains(query) }
}

pub struct DownloadSelection {
    snapshot: StoreSnapshot,
    total: usize,
    keys: Vec<Key>,
    matches: Option<Vec<i64>>,
}

impl Store {
    pub(super) fn download_revision(&self) -> Option<i64> {
        self.conn.prepare_cached("SELECT value FROM download_revision WHERE id=1").ok()?
            .query_row([], |row| row.get(0)).ok()
    }

    pub fn download_selection(&self) -> Option<DownloadSelection> {
        let snapshot = StoreSnapshot {
            origin: self.identity.clone(), revision: super::Revision::Downloads(self.download_revision()?),
        };
        let total = snapshot.read(self, || {
            self.conn.query_row("SELECT count(*) FROM downloads", [], |row| row.get::<_, i64>(0))
                .ok()
                .and_then(|n| usize::try_from(n).ok())
        })??;
        Some(DownloadSelection { snapshot, total, keys: Vec::new(), matches: None })
    }
}

impl DownloadSelection {
    pub fn current(&self, store: &Store) -> bool { self.snapshot.current(store) }
    pub fn count(&self) -> usize { self.matches.as_ref().map_or(self.total, Vec::len) }

    /// Search only the visible URL and filename, never the private
    /// directory name or embedded credentials from older databases.
    /// A large profile streams the uncached suffix on each new search.
    pub fn filter(&mut self, store: &Store, query: &str) -> Option<()> {
        self.filter_with_budget(store, query, KEY_BUDGET)
    }

    fn filter_with_budget(&mut self, store: &Store, query: &str, budget: usize) -> Option<()> {
        let query = query.trim().to_lowercase();
        let keys = &mut self.keys;
        let selected = self.snapshot.read(store, || -> rusqlite::Result<_> {
            if query.is_empty() { return Ok(None) }
            let mut hits: Vec<i64> = keys.iter().filter(|k| k.matches(&query)).map(|k| k.id).collect();
            if keys.len() < self.total {
                let mut stmt = store.conn.prepare_cached(concat!(
                    "SELECT d.id, d.path, ", download_source_sql!(),
                    " FROM downloads d ORDER BY d.started_unix DESC, d.id DESC LIMIT -1 OFFSET ?1"
                ))?;
                let mut rows = stmt.query([keys.len() as i64])?;
                // Only grow a prefix. The first key that doesn't fit and
                // every key after it stay in SQLite.
                let mut left = if keys.is_empty() { budget } else { 0 };
                while let Some(row) = rows.next()? {
                    let name = Path::new(row.get_ref(1)?.as_str()?).file_name()
                        .and_then(|n| n.to_str()).unwrap_or_default().to_lowercase();
                    let url = exo_url::download_source(row.get_ref(2)?.as_str()?).to_lowercase();
                    let key = Key { id: row.get(0)?, name: name.into(), url: url.into() };
                    if key.matches(&query) { hits.push(key.id); }
                    let size = std::mem::size_of::<Key>() + key.name.len() + key.url.len();
                    if size <= left {
                        left -= size;
                        keys.push(key);
                    } else {
                        left = 0;
                    }
                }
            }
            Ok(Some(hits))
        })?.ok()?;
        self.matches = selected;
        Some(())
    }

    /// Read in display order. The time index includes the row ID as
    /// a tie-breaker, so both ends can start at their nearest edge.
    pub fn page(&self, store: &Store, range: Range<usize>) -> Option<Vec<StoredDownload>> {
        if range.start > range.end || range.end > self.count() { return None }
        self.snapshot.read(store, || -> rusqlite::Result<Vec<_>> {
            if let Some(matches) = &self.matches {
                let mut stmt = store.conn.prepare_cached(&format!("{STORED_DOWNLOAD} WHERE d.id = ?1"))?;
                return matches[range.clone()].iter().map(|&id| stmt.query_row([id], stored_download)).collect()
            }
            let older = self.total - range.end;
            let reverse = range.start > older;
            let direction = if reverse { "ASC" } else { "DESC" };
            let skip = if reverse { older } else { range.start };
            let mut stmt = store.conn.prepare_cached(&format!(
                "{STORED_DOWNLOAD} ORDER BY d.started_unix {direction}, d.id {direction} LIMIT ?1 OFFSET ?2"
            ))?;
            let mut rows: Vec<_> = stmt.query_map(params![range.len() as i64, skip as i64], stored_download)?
                .collect::<rusqlite::Result<_>>()?;
            if reverse { rows.reverse(); }
            Ok(rows)
        })?.ok().filter(|rows| rows.len() == range.len())
    }

    /// Extend a loaded window without walking over all previously read
    /// rows. The explicit ID seek covers even a single, very large tie.
    pub fn adjacent(&self, store: &Store, range: Range<usize>, anchor: &StoredDownload, newer: bool)
        -> Option<Vec<StoredDownload>>
    {
        if self.matches.is_some() { return self.page(store, range) }
        if range.start > range.end || range.end > self.total { return None }
        let (cmp, direction) = if newer { (">", "ASC") } else { ("<", "DESC") };
        let (at, id) = (anchor.entry.started_unix, anchor.entry.id);
        self.snapshot.read(store, || -> rusqlite::Result<Vec<_>> {
            let mut result = Vec::new();
            let mut read = |condition: &str, args: &[&dyn rusqlite::ToSql]| -> rusqlite::Result<()> {
                if result.len() == range.len() { return Ok(()) }
                let mut stmt = store.conn.prepare_cached(&format!(
                    "{STORED_DOWNLOAD} WHERE {condition} ORDER BY d.started_unix {direction}, d.id {direction}"
                ))?;
                let mut rows = stmt.query(args)?;
                while let Some(row) = rows.next()? {
                    result.push(stored_download(row)?);
                    if result.len() == range.len() { break }
                }
                Ok(())
            };
            read(&format!("d.started_unix = ?1 AND d.id {cmp} ?2"), &[&at, &id])?;
            read(&format!("d.started_unix {cmp} ?1"), &[&at])?;
            if newer { result.reverse(); }
            Ok(result)
        })?.ok().filter(|rows| rows.len() == range.len())
    }

    /// Retain a focused item when an insertion shifts its row.
    pub fn position(&self, store: &Store, id: i64) -> Option<usize> {
        self.snapshot.read(store, || {
            if let Some(ids) = &self.matches { return ids.iter().position(|&n| n == id) }
            let time: i64 = store.conn.query_row(
                "SELECT started_unix FROM downloads WHERE id = ?1", [id], |r| r.get(0)
            ).ok()?;
            store.conn.query_row(
                "SELECT count(*) FROM downloads WHERE (started_unix, id) > (?1, ?2)",
                params![time, id], |r| r.get::<_, i64>(0)
            ).ok().and_then(|n| usize::try_from(n).ok())
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DownloadEntry, DownloadState};

    #[test]
    fn download_search_excludes_inline_file_contents_in_new_and_legacy_rows() {
        let mut store = Store::open_in_memory();
        let payload = format!("DaTa:text/plain,{}hidden-word", "x".repeat(4 * 1024 * 1024));
        let row = DownloadEntry {
            id: 0, started_unix: 1, path: "Report.txt".into(), url: payload,
            mime: String::new(), received_bytes: 10, total_bytes: 10, state: DownloadState::Completed,
        };
        assert_eq!(store.record_download(&row), 1);
        assert_eq!(store.conn.query_row("SELECT url FROM downloads", [], |r| r.get::<_, String>(0)).unwrap(), "Data page");
        store.conn.execute("INSERT INTO downloads(url, path, state, started_unix) VALUES (?1,'note.txt','Completed',1)", [&row.url]).unwrap();
        // Check the SQL result, before any Rust redaction. The ordinary
        // address must not even be loaded from SQLite for this legacy row.
        let projected = store.conn.query_row(&format!("{STORED_DOWNLOAD} WHERE d.id = 2"), [], |r| r.get::<_, String>(1)).unwrap();
        assert_eq!(projected.len(), 9);
        assert_eq!(projected, "Data page");
        let mut order = store.download_selection().unwrap();
        order.filter(&store, "hidden-word").unwrap();
        assert_eq!(order.count(), 0);
        assert_eq!(order.keys.len(), 2);
        order.filter(&store, "Data page").unwrap();
        assert_eq!(order.count(), 2);
        let rows = order.page(&store, 0..2).unwrap();
        assert!(rows.iter().all(|d| d.entry.url == "Data page"));
        assert!(store.forget_matching_download(&rows[0]).unwrap());
    }

    #[test]
    fn unrelated_writes_cannot_interrupt_download_checks_or_presses() {
        let dir = std::env::current_exe().unwrap().parent().unwrap().join(format!("download-clock-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = Store::open(&dir).unwrap();
        let mut other = Store::open(&dir).unwrap();
        let row = DownloadEntry {
            id: 0, started_unix: 1, path: "Report.txt".into(), url: "https://files.test/doc".into(),
            mime: String::new(), received_bytes: 10, total_bytes: 10, state: DownloadState::Completed,
        };
        let id = store.record_download_file(&row, b"v1").unwrap();
        let list = store.download_selection().unwrap();
        store.record_visit("https://docs.test/", "Docs", 8);
        other.set_title("https://docs.test/", "Docs changed");
        let remained = list.current(&store);
        assert!(!list.current(&other));
        other.conn.execute("UPDATE download_files SET identity=x'02' WHERE id=?1", [id]).unwrap();
        let proof_changed = !list.current(&store);
        let list = store.download_selection().unwrap();
        other.forget_download(id);
        let entry_changed = !list.current(&store);
        drop(store);
        drop(other);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(remained && proof_changed && entry_changed, "current: {remained}, invalidated: {proof_changed}, {entry_changed}");
    }

    #[test]
    fn selection_pages_ties_and_public_literals_across_the_cache_boundary() {
        let mut store = Store::open_in_memory();
        for i in 1..=41 {
            let row = DownloadEntry {
                id: 0, started_unix: i / 5, path: format!("hidden-dir/Étude [{i}%].txt"),
                url: format!("https://files.test/{i}"), mime: "text/plain".into(),
                received_bytes: i, total_bytes: i, state: DownloadState::Completed,
            };
            assert_eq!(store.record_download_file(&row, &[i as u8]).unwrap(), i);
        }
        store.conn.execute("UPDATE downloads SET url='https://old:secret@files.test/legacy' WHERE id=1", []).unwrap();
        let mut list = store.download_selection().unwrap();
        assert_eq!(list.count(), 41);
        let expected = store.stored_downloads(100).unwrap();
        for range in [0..3, 4..9, 20..28, 38..41, 41..41] {
            assert_eq!(list.page(&store, range.clone()).unwrap(), expected[range]);
        }
        for (i, item) in expected.iter().enumerate() { assert_eq!(list.position(&store, item.entry.id), Some(i)); }
        for edge in 1_usize..41 {
            let left = edge.saturating_sub(6)..edge;
            let right = edge..(edge + 6).min(41);
            assert_eq!(list.adjacent(&store, left.clone(), &expected[edge], true).unwrap(), expected[left]);
            assert_eq!(list.adjacent(&store, right.clone(), &expected[edge - 1], false).unwrap(), expected[right]);
        }
        assert!(list.page(&store, 39..42).is_none());
        for (query, count) in [("étUDe [", 41), ("secret", 0), ("hidden-dir", 0), ("[1%]", 1),
            ("[3", 11), ("legacy", 1), ("FILES.test", 41), ("", 41)] {
            list.filter_with_budget(&store, query, 256).unwrap();
            assert!(!list.keys.is_empty() && list.keys.len() < list.total);
            assert_eq!(list.count(), count, "{query}");
            let rows = list.page(&store, 0..count).unwrap();
            assert!(rows.windows(2).all(|pair| pair[0].entry.id > pair[1].entry.id));
            for (i, item) in rows.iter().enumerate() { assert_eq!(list.position(&store, item.entry.id), Some(i)); }
            if count == 1 { assert_eq!(rows[0].entry.id, 1); }
        }
        let mut full = store.download_selection().unwrap();
        full.filter(&store, "files.test").unwrap();
        assert_eq!(full.keys.len(), 41);
        assert_eq!(full.page(&store, 0..41).unwrap(), expected);
        assert!(full.page(&Store::open_in_memory(), 0..1).is_none());
        store.forget_download(1);
        assert!(!full.current(&store));
        assert!(full.page(&store, 0..1).is_none());
        assert!(full.filter(&store, "files.test").is_none());
        assert!(full.position(&store, 41).is_none());
    }
}
