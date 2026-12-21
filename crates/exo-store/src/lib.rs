//! On-disk history, bookmarks and downloads for Exo Browser, plus address-field suggestions.
//!
//! All access goes through one SQLite connection used from the UI thread. Write paths log and
//! swallow errors (history must never crash the browser); read paths return empty on error.

use rusqlite::{params, params_from_iter, types::Value, Connection};
use serde::{Deserialize, Serialize};
use exo_url::{clean_title, visible_title, visible_url, without_userinfo};
use std::cell::{Cell, Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SCHEMA_VERSION: i32 = 1;
const MAX_URL_LEN: usize = 4096;
const DAY: i64 = 86_400;
const FUZZY_UPPER: char = '\u{10FFFF}';
const FOLDER_SEP: char = '\u{1f}';

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS history (
    url TEXT PRIMARY KEY,
    url_lower TEXT NOT NULL,
    host TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    visit_count INTEGER NOT NULL,
    last_visit INTEGER NOT NULL,
    typed INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_history_url_lower ON history(url_lower);
CREATE INDEX IF NOT EXISTS idx_history_last_visit ON history(last_visit);
CREATE INDEX IF NOT EXISTS idx_history_host ON history(host);

CREATE TABLE IF NOT EXISTS hosts (
    host TEXT PRIMARY KEY,
    url TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    visit_count INTEGER NOT NULL,
    last_visit INTEGER NOT NULL,
    typed INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS terms (
    word TEXT NOT NULL,
    url TEXT NOT NULL,
    PRIMARY KEY (word, url)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS bookmarks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    url TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    folder TEXT NOT NULL,
    folder_key TEXT NOT NULL,
    added_unix INTEGER NOT NULL,
    position INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_bookmarks_url ON bookmarks(url);
CREATE INDEX IF NOT EXISTS idx_bookmarks_folder ON bookmarks(folder_key, position);

CREATE TABLE IF NOT EXISTS downloads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    url TEXT NOT NULL,
    path TEXT NOT NULL DEFAULT '',
    mime TEXT NOT NULL DEFAULT '',
    total_bytes INTEGER NOT NULL DEFAULT 0,
    received_bytes INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL,
    started_unix INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_downloads_started ON downloads(started_unix);
"#;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visit_count: u32,
    pub last_visit_unix: i64,
}

/// Identifies the first unread row without carrying a legacy login URL.
pub struct HistoryCursor {
    at: i64,
    url: String,
    rowid: i64,
}

/// Continuations and retained row IDs refer to one database snapshot.
/// Two stores can have identical counters.
#[derive(Clone)]
pub struct StoreSnapshot {
    origin: std::sync::Arc<()>,
    revision: Revision,
}

#[derive(Clone)]
enum Revision {
    // Foreign commits change data_version; local writes change total_changes.
    Database { version: i64, changes: u64 },
    // An unrelated page changing its title must not interrupt a download
    // press or cause the visible file checks to start over.
    Downloads(i64),
}

impl StoreSnapshot {
    pub fn current(&self, store: &Store) -> bool {
        if !std::sync::Arc::ptr_eq(&self.origin, &store.identity) { return false }
        match self.revision {
            Revision::Database { version, changes } => changes == store.conn.total_changes()
                && Some(version) == store.data_version().ok(),
            Revision::Downloads(n) => store.download_revision() == Some(n),
        }
    }

    /// Check inside the same read transaction as the continuation. A
    /// writer cannot change its contents in between the check and the seek.
    pub fn read<T>(&self, store: &Store, fetch: impl FnOnce() -> T) -> Option<T> {
        let tx = store.conn.unchecked_transaction().ok()?;
        if !self.current(store) { return None }
        let result = fetch();
        tx.rollback().ok()?;
        // A WAL writer can commit during a valid read. Never publish that
        // final page after its snapshot has already been superseded.
        self.current(store).then_some(result)
    }
}

/// A selection belongs to one query and one store snapshot. Only row IDs
/// survive the scan, never the titles or the original URLs of old profiles.
pub struct HistorySelection {
    ids: Vec<i64>,
    snapshot: StoreSnapshot,
    pub focus: Option<usize>,
}

impl HistorySelection {
    pub fn snapshot(&self) -> &StoreSnapshot { &self.snapshot }
    pub fn count(&self) -> usize { self.ids.len() }

    /// Fetch only the visible slice. A write may have reused a row ID.
    pub fn page(&self, store: &Store, offset: usize, limit: usize) -> Option<Vec<HistoryEntry>> {
        self.snapshot.read(store, || {
            let mut stmt = store.conn.prepare_cached(
                "SELECT url, title, visit_count, last_visit, rowid FROM history WHERE rowid = ?",
            ).ok()?;
            let mut all = HistoryMatch::new("");
            let mut items = Vec::new();
            for id in self.ids.get(offset..)?.iter().take(limit) {
                let mut rows = stmt.query([id]).ok()?;
                let row = rows.next().ok()??;
                let (_, entry) = all.read(row, &HistoryRange::Before(None), None).ok()??;
                items.push(entry);
            }
            Some(items)
        })?
    }
}

enum HistoryRange {
    Before(Option<i64>),
    Page(Option<HistoryCursor>),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
    pub kind: SuggestionKind,
    /// Text to show after the caret, the already typed part excluded, when this is a prefix match.
    pub inline_completion: Option<String>,
    pub score: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum SuggestionKind {
    History,
    Bookmark,
    Host,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BookmarkEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub folder: Vec<String>,
    pub added_unix: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadEntry {
    pub id: i64,
    pub url: String,
    pub path: String,
    pub mime: String,
    pub total_bytes: i64,
    pub received_bytes: i64,
    pub state: DownloadState,
    pub started_unix: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadState {
    InProgress,
    Completed,
    Interrupted,
    Cancelled,
}

impl DownloadState {
    fn as_str(self) -> &'static str {
        match self {
            DownloadState::InProgress => "InProgress",
            DownloadState::Completed => "Completed",
            DownloadState::Interrupted => "Interrupted",
            DownloadState::Cancelled => "Cancelled",
        }
    }
    fn from_str(s: &str) -> Option<Self> {
        match s {
            "InProgress" => Some(DownloadState::InProgress),
            "Completed" => Some(DownloadState::Completed),
            "Interrupted" => Some(DownloadState::Interrupted),
            "Cancelled" => Some(DownloadState::Cancelled),
            _ => None,
        }
    }
}

#[derive(Default)]
struct HistoryLogins {
    version: Option<i64>,
    keys: Vec<HistoryCursor>,
    overflow: bool,
}

impl HistoryLogins {
    fn retain(&mut self, keep: impl FnMut(&HistoryCursor) -> bool) {
        if self.overflow {
            // An erase can bring the remaining set back within budget.
            *self = Self::default();
        } else {
            self.keys.retain(keep);
        }
    }
}

fn download_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<DownloadEntry> {
    let state_str: String = row.get(6)?;
    Ok(DownloadEntry {
        id: row.get(0)?,
        url: exo_url::download_source(row.get_ref(1)?.as_str()?).into_owned(),
        path: row.get(2)?,
        mime: row.get(3)?,
        total_bytes: row.get(4)?,
        received_bytes: row.get(5)?,
        state: DownloadState::from_str(&state_str).unwrap_or(DownloadState::Interrupted),
        started_unix: row.get(7)?,
    })
}

/// The completion-time file identity is absent on older downloads. Reading
/// a file today can never establish which file was downloaded in the past.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredDownload {
    pub entry: DownloadEntry,
    pub file_id: Option<Vec<u8>>,
}

// A partial index records just the IDs of inline URLs. SQLite can decide
// whether to read the URL column without bringing its overflow pages into
// memory. This also covers inserts from builds that still write data URLs.
// Rust checks the full scheme again, including noncanonical legacy forms.
macro_rules! inline_source {
    () => { "substr(url, 1, 5) = 'data:' COLLATE NOCASE" };
}
macro_rules! download_source_sql {
    () => { concat!(
        "CASE WHEN EXISTS(SELECT 1 FROM downloads AS src INDEXED BY idx_download_inline
                          WHERE src.id = d.id AND ", inline_source!(),
        ") THEN 'Data page' ELSE d.url END"
    ) };
}
const STORED_DOWNLOAD: &str = concat!(
    "SELECT d.id, ", download_source_sql!(),
    ", d.path, d.mime, d.total_bytes, d.received_bytes, d.state, d.started_unix, f.identity
    FROM downloads d LEFT JOIN download_files f ON d.id = f.id"
);

mod downloads;
pub use downloads::DownloadSelection;

fn stored_download(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredDownload> {
    Ok(StoredDownload { entry: download_entry(row)?, file_id: row.get(8)? })
}

fn current_download(conn: &Connection, id: i64) -> rusqlite::Result<Option<StoredDownload>> {
    use rusqlite::OptionalExtension;
    conn.prepare_cached(&format!("{STORED_DOWNLOAD} WHERE d.id = ?1"))?
        .query_row([id], stored_download).optional()
}

struct SuggestCache {
    version: i64,
    changes: u64,
    entries: HashMap<(String, usize), Vec<Suggestion>>,
}

pub struct Store {
    conn: Connection,
    identity: std::sync::Arc<()>,
    bookmark_index: Cell<bool>,
    history_logins: RefCell<HistoryLogins>,
    aliases: HashMap<String, Vec<i64>>,
    /// Cached set of bookmark URLs, keyed by `(data_version, total_changes)` so every local or external write invalidates it.
    bookmark_urls: RefCell<Option<(i64, u64, HashSet<String>)>>,
    /// Cached flag tracking whether any `http://` rows exist in `history` (lets HTTPS-only histories skip `http://` range scans).
    has_http_history: Cell<Option<(i64, u64, bool)>>,
    /// Bounded cache for recent `suggest()` queries, invalidated on every local or external write.
    suggest_cache: RefCell<Option<SuggestCache>>,
}

// Preserve the original rows in older profiles. Only the cleaned URL and
// bookmark id leave SQLite; lookup and removal still refer to the same item.
fn bookmark_aliases(conn: &Connection) -> rusqlite::Result<HashMap<String, Vec<i64>>> {
    let mut aliases: HashMap<String, Vec<i64>> = HashMap::new();
    let mut stmt = conn.prepare("SELECT id, url FROM bookmarks WHERE instr(url, '@') > 0")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let original = row.get::<_, String>(1)?;
        let clean = without_userinfo(&original);
        if clean != original { aliases.entry(clean.into_owned()).or_default().push(row.get(0)?); }
    }
    Ok(aliases)
}

fn visible_folder(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(json).unwrap_or_default()
        .into_iter().map(visible_title).collect()
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn has_prefix_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn valid_url(url: &str) -> bool {
    url.len() <= MAX_URL_LEN
        && (has_prefix_ci(url, "https://") || has_prefix_ci(url, "http://"))
        && scheme_and_rest(url).is_some()
}

fn scheme_and_rest(url: &str) -> Option<(&str, &str)> {
    let idx = url.find("://")?;
    let scheme = &url[..idx];
    let rest = &url[idx + 3..];
    if rest.is_empty() {
        return None;
    }
    Some((scheme, rest))
}

fn host_slice(url: &str) -> Option<&str> {
    let (_, rest) = scheme_and_rest(url)?;
    let end = rest
        .find(['/', '\\', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

fn host_of(url: &str) -> Option<String> {
    host_slice(url).map(str::to_lowercase)
}

fn host_matches_ci(host: &str, typed_lower: &str) -> bool {
    if host.is_ascii() {
        let h = host.as_bytes();
        let t = typed_lower.as_bytes();
        let starts = |slice: &[u8]| slice.len() >= t.len() && slice[..t.len()].eq_ignore_ascii_case(t);
        if starts(h) {
            return true;
        }
        if h.len() > 4 && h[..4].eq_ignore_ascii_case(b"www.") && starts(&h[4..]) {
            return true;
        }
        false
    } else {
        host_matches(&host.to_lowercase(), typed_lower)
    }
}

fn url_after_scheme(url: &str) -> Option<&str> {
    scheme_and_rest(url).map(|(_, rest)| rest)
}

fn title_words(title: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(lc);
            }
        } else if !cur.is_empty() {
            if !words.contains(&cur) {
                words.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if !cur.is_empty() && !words.contains(&cur) {
        words.push(cur);
    }
    words
}

fn upper_bound(prefix: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + 4);
    s.push_str(prefix);
    s.push(FUZZY_UPPER);
    s
}

fn configure(conn: &Connection, wal: bool) -> rusqlite::Result<()> {
    if wal {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        let _ = conn.pragma_update(None, "mmap_size", 67_108_864i64);
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "cache_size", -16_000)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version >= SCHEMA_VERSION {
        let ready: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='repairs')
                 AND EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='download_revision')
                 AND EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='download_files')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false)
            && conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM repairs WHERE name = 'schema-ready-v1')",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(false);
        if ready {
            let has_inline: bool = conn
                .query_row(
                    concat!("SELECT EXISTS(SELECT 1 FROM downloads INDEXED BY idx_download_inline WHERE ", inline_source!(), ")"),
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(true);
            if !has_inline {
                return Ok(());
            }
        }
    }
    if version < SCHEMA_VERSION {
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    // Keep file identities separate so v1 databases and older writers still
    // work. Reusing an ID, including via SQLite REPLACE, invalidates its proof.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS download_files(
             id INTEGER PRIMARY KEY REFERENCES downloads(id) ON DELETE CASCADE,
             identity BLOB NOT NULL
         );
         CREATE TRIGGER IF NOT EXISTS download_file_insert AFTER INSERT ON downloads
             BEGIN DELETE FROM download_files WHERE id = new.id; END;
         CREATE TRIGGER IF NOT EXISTS download_file_update AFTER UPDATE ON downloads
             BEGIN DELETE FROM download_files WHERE id IN (old.id, new.id); END;
         CREATE TRIGGER IF NOT EXISTS download_file_delete AFTER DELETE ON downloads
             BEGIN DELETE FROM download_files WHERE id = old.id; END;",
    )?;
    conn.execute_batch(concat!("CREATE INDEX IF NOT EXISTS idx_download_inline ON downloads(id) WHERE ", inline_source!()))?;
    // Keep the download epoch transactionally tied to the two tables.
    // Triggers also cover deletes and replacements made by older clients.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS download_revision(id INTEGER PRIMARY KEY CHECK(id=1), value INTEGER NOT NULL);
         INSERT OR IGNORE INTO download_revision VALUES(1, 0);"
    )?;
    for table in ["downloads", "download_files"] {
        for op in ["INSERT", "UPDATE", "DELETE"] {
            conn.execute_batch(&format!(
                "CREATE TRIGGER IF NOT EXISTS revision_{table}_{op} AFTER {op} ON {table}
                 BEGIN UPDATE download_revision SET value=value+1 WHERE id=1; END;"
            ))?;
        }
    }
    // An older build kept inline payloads in the address column. Rewrite
    // them through the partial index so later reads never traverse the
    // payload's overflow pages. Skip the write transaction completely on
    // normal startups when no inline rows exist.
    let has_inline: bool = conn.query_row(
        concat!("SELECT EXISTS(SELECT 1 FROM downloads INDEXED BY idx_download_inline WHERE ", inline_source!(), ")"),
        [],
        |r| r.get(0),
    )?;
    if has_inline {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(concat!(
            "CREATE TEMP TABLE IF NOT EXISTS kept_download_files(id INTEGER PRIMARY KEY, identity BLOB NOT NULL);
             DELETE FROM temp.kept_download_files;
             INSERT INTO temp.kept_download_files SELECT f.id, f.identity FROM download_files f
                 WHERE f.id IN (SELECT id FROM downloads INDEXED BY idx_download_inline WHERE ", inline_source!(), ");
             UPDATE downloads INDEXED BY idx_download_inline SET url = 'Data page' WHERE ", inline_source!(), ";
             INSERT OR REPLACE INTO download_files SELECT id, identity FROM temp.kept_download_files;
             DROP TABLE temp.kept_download_files;"
        ))?;
        tx.commit()?;
    }
    // Older builds could retain a site's aggregate after clearing its last
    // visit. Repair the derived table before any new visit can merge with it.
    // Keep this independent of optional indexes and backwards compatible.
    conn.execute_batch("CREATE TABLE IF NOT EXISTS repairs(name TEXT PRIMARY KEY) WITHOUT ROWID;")?;
    let repaired: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM repairs WHERE name = 'cleared-hosts-v1')",
        [], |row| row.get(0),
    )?;
    if !repaired {
        let tx = conn.unchecked_transaction()?;
        rebuild_hosts(&tx)?;
        tx.execute("INSERT OR IGNORE INTO repairs VALUES('cleared-hosts-v1')", [])?;
        tx.commit()?;
    }
    conn.execute("INSERT OR IGNORE INTO repairs VALUES('schema-ready-v1')", [])?;
    Ok(())
}

fn index_history(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_terms_url ON terms(url);
         CREATE INDEX IF NOT EXISTS idx_history_at ON history(url) WHERE instr(url, '@') > 0;
         CREATE INDEX IF NOT EXISTS idx_bookmarks_at ON bookmarks(url) WHERE instr(url, '@') > 0;
         CREATE INDEX IF NOT EXISTS idx_history_order ON history(last_visit DESC, url ASC);",
    )?;
    Ok(())
}

// If a damaged virtual table fails even to connect, DROP TABLE can fail
// too. The triggers must still be gone so that ordinary bookmarks can change.
fn detach_bookmark_index(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "DROP TRIGGER IF EXISTS bookmark_insert;
         DROP TRIGGER IF EXISTS bookmark_delete;
         DROP TRIGGER IF EXISTS bookmark_update;",
    )?;
    tx.commit()?;
    conn.execute_batch("DROP TABLE IF EXISTS bookmark_text;")
}

// A derived, backwards-compatible index. External content keeps the original
// strings in bookmarks only. Older builds writing that table fire the same
// triggers. Installation is atomic, including the initial backfill.
fn index_bookmarks(conn: &Connection) -> rusqlite::Result<()> {
    let installed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_schema
         WHERE (type='table' AND name='bookmark_text')
            OR (type='trigger' AND name IN ('bookmark_insert','bookmark_delete','bookmark_update'))",
        [],
        |row| row.get(0),
    )?;
    if installed == 4 && connect_bookmark_index(conn).is_ok() { return Ok(()) }
    if installed != 0 { detach_bookmark_index(conn)?; }
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE VIRTUAL TABLE bookmark_text USING fts5(
             url, title, content='bookmarks', content_rowid='id', tokenize='trigram'
         );
         CREATE TRIGGER bookmark_insert AFTER INSERT ON bookmarks BEGIN
             INSERT INTO bookmark_text(rowid, url, title) VALUES(new.id, new.url, new.title);
         END;
         CREATE TRIGGER bookmark_delete AFTER DELETE ON bookmarks BEGIN
             INSERT INTO bookmark_text(bookmark_text, rowid, url, title)
             VALUES('delete', old.id, old.url, old.title);
         END;
         CREATE TRIGGER bookmark_update AFTER UPDATE OF url, title ON bookmarks BEGIN
             INSERT INTO bookmark_text(bookmark_text, rowid, url, title)
             VALUES('delete', old.id, old.url, old.title);
             INSERT INTO bookmark_text(rowid, url, title) VALUES(new.id, new.url, new.title);
         END;
         INSERT INTO bookmark_text(bookmark_text) VALUES('rebuild');",
    )?;
    tx.commit()
}

enum OpenErr {
    Corrupt(String),
    Unavailable(String),
}

fn open_error(e: rusqlite::Error) -> OpenErr {
    use rusqlite::ffi::ErrorCode::{DatabaseCorrupt, NotADatabase};
    match e.sqlite_error_code() {
        Some(DatabaseCorrupt | NotADatabase) => OpenErr::Corrupt(e.to_string()),
        // A locked file, full disk or missing permission is never evidence
        // that a replacement database is needed.
        _ => OpenErr::Unavailable(e.to_string()),
    }
}

// Preparing a reference invokes SQLite's virtual-table constructor without
// reading any bookmark rows. A missing shadow table and an incompatible FTS
// version produce different errors here; both make the index unusable.
fn connect_bookmark_index(conn: &Connection) -> rusqlite::Result<()> {
    conn.prepare("SELECT rowid FROM bookmark_text LIMIT 0")?;
    Ok(())
}

fn check_store(conn: &Connection) -> Result<(), OpenErr> {
    let check = |sql: &str| -> rusqlite::Result<String> { conn.query_row(sql, [], |r| r.get(0)) };
    let verify = |result: String| {
        if result.eq_ignore_ascii_case("ok") { Ok(()) }
        else { Err(OpenErr::Corrupt(format!("quick_check: {result}"))) }
    };
    match check("PRAGMA quick_check(1)") {
        Ok(result) => verify(result),
        // SQLite connects to virtual tables even during quick_check. When
        // only the optional FTS table cannot start, check each source table
        // independently. The index code detaches its triggers on failure.
        Err(_) if conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='bookmark_text')",
            [], |row| row.get::<_, bool>(0),
        ).unwrap_or(false) && connect_bookmark_index(conn).is_err() => {
            for table in ["history", "hosts", "terms", "bookmarks", "downloads"] {
                verify(check(&format!("PRAGMA quick_check('{table}')")).map_err(open_error)?)?;
            }
            Ok(())
        }
        Err(e) => Err(open_error(e)),
    }
}

fn open_connection(path: &Path) -> Result<Connection, OpenErr> {
    let conn = Connection::open(path).map_err(open_error)?;
    configure(&conn, true).map_err(open_error)?;
    check_store(&conn)?;
    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(open_error)?;
    if version > SCHEMA_VERSION {
        return Err(OpenErr::Unavailable(format!(
            "database schema version {version} is newer than supported {SCHEMA_VERSION}"
        )));
    }
    migrate(&conn).map_err(open_error)?;
    Ok(conn)
}

fn corrupt_target(dir: &Path, stamp: i64) -> PathBuf {
    let mut candidate = dir.join(format!("exo.sqlite.corrupt-{stamp}"));
    let mut n = 1;
    while candidate.exists() {
        candidate = dir.join(format!("exo.sqlite.corrupt-{stamp}-{n}"));
        n += 1;
    }
    candidate
}

fn rename_sidecar(src: &Path, dst: &Path, suffix: &str) {
    if src.exists() {
        let mut p = dst.as_os_str().to_os_string();
        p.push(suffix);
        let _ = std::fs::rename(src, PathBuf::from(p));
    }
}

const HISTORY_LOGINS: &str = "SELECT url, last_visit, rowid FROM history WHERE instr(url, '@') > 0";
const HISTORY_KEY_BYTES: usize = 2 * 1024 * 1024;
const HISTORY_NEWER_TIE: &str = "SELECT url, title, visit_count, last_visit, rowid FROM history
    WHERE last_visit = ? AND url < ? ORDER BY last_visit ASC, url DESC";
const HISTORY_SELECTION: &str = "SELECT url, title, last_visit, rowid FROM history ORDER BY last_visit DESC, url ASC";

impl HistoryCursor {
    fn order(&self) -> (std::cmp::Reverse<i64>, &str, i64) {
        (std::cmp::Reverse(self.at), &self.url, self.rowid)
    }
}

fn visit_order((id, entry): &(i64, HistoryEntry)) -> (std::cmp::Reverse<i64>, &str, i64) {
    (std::cmp::Reverse(entry.last_visit_unix), &entry.url, *id)
}

fn history_order(a: &(i64, HistoryEntry), b: &(i64, HistoryEntry)) -> std::cmp::Ordering {
    visit_order(a).cmp(&visit_order(b))
}

impl HistoryRange {
    fn precedes(&self, at: i64, url: &str, rowid: i64) -> bool {
        match self {
            Self::Before(Some(before)) => at >= *before,
            Self::Page(Some(after)) => at > after.at ||
                (at == after.at && (url, rowid) < (after.url.as_str(), after.rowid)),
            _ => false,
        }
    }
}

// Seek into one second first, then read older seconds. Separate ranges let
// SQLite seek on both columns of idx_history_order, even when a whole import
// shares one timestamp. An OR would scan the same prefix on every page.
fn history_select(range: &HistoryRange) -> (String, Vec<Value>) {
    let (condition, args) = match range {
        HistoryRange::Before(Some(before)) => (" WHERE last_visit < ?", vec![Value::Integer(*before)]),
        HistoryRange::Page(Some(after)) => (
            " WHERE last_visit = ? AND url >= ?",
            vec![Value::Integer(after.at), Value::Text(after.url.clone())],
        ),
        _ => ("", vec![]),
    };
    let sql = format!("SELECT url, title, visit_count, last_visit, rowid FROM history{condition}
                       ORDER BY last_visit DESC, url ASC");
    (sql, args)
}

struct HistoryMatch<'a> {
    words: Vec<&'a str>,
    text: String,
}

impl<'a> HistoryMatch<'a> {
    fn new(lowercase: &'a str) -> Self {
        let mut words: Vec<_> = lowercase.split_whitespace().collect();
        // A paste can contain thousands of repetitions. Match each term
        // once and try the longest (usually most selective) first.
        words.sort_unstable();
        words.dedup();
        words.sort_unstable_by_key(|w| std::cmp::Reverse(w.len()));
        Self { words, text: String::new() }
    }

    // Filter only the text the panel can show. A raw SQL prefix match
    // would depend on hidden logins and lower() only folds ASCII.
    fn matches(&mut self, url: &str, title: &str) -> bool {
        if self.words.is_empty() { return true }
        self.text.clear();
        if url.is_ascii() && title.is_ascii() {
            self.text.push_str(url);
            self.text.push(' ');
            self.text.push_str(title);
            self.text.make_ascii_lowercase();
        } else {
            self.text.push_str(&url.to_lowercase());
            self.text.push(' ');
            self.text.push_str(&title.to_lowercase());
        }
        self.words.iter().all(|&w| self.text.contains(w))
    }

    // Some selects one side of the login merge. Preselected row IDs can
    // come from either side; both are redacted before leaving this method.
    fn read(&mut self, row: &rusqlite::Row<'_>, range: &HistoryRange, legacy: Option<bool>)
        -> rusqlite::Result<Option<(i64, HistoryEntry)>>
    {
        let raw = row.get_ref(0)?.as_str()?;
        let url = without_userinfo(raw);
        if legacy.is_some_and(|expected| expected != (url != raw)) { return Ok(None) }
        let at = row.get(3)?;
        let rowid = row.get(4)?;
        if range.precedes(at, &url, rowid) { return Ok(None) }
        let title = clean_title(row.get_ref(1)?.as_str()?);
        if !self.matches(&url, &title) { return Ok(None) }
        Ok(Some((rowid, HistoryEntry {
            url: url.into_owned(),
            title: title.into_owned(),
            visit_count: row.get::<_, i64>(2)?.max(0) as u32,
            last_visit_unix: at,
        })))
    }
}

impl Store {
    fn with_index(conn: Connection) -> Self {
        // Deleting a title's old search terms must seek by URL. A scan per
        // imported visit makes a large import quadratic, even on new rows.
        if let Err(e) = index_history(&conn) {
            eprintln!("exo-store: title index unavailable: {e}");
        }
        // If creating the optional index fails, keep the database intact and
        // fall back to substring search.
        let bookmark_index = index_bookmarks(&conn)
            .map_err(|e| eprintln!("exo-store: bookmark search index unavailable: {e}"))
            .is_ok();
        let aliases = bookmark_aliases(&conn).unwrap_or_default();
        Self {
            conn,
            identity: Default::default(),
            bookmark_index: Cell::new(bookmark_index),
            history_logins: Default::default(),
            aliases,
            bookmark_urls: RefCell::new(None),
            has_http_history: Cell::new(None),
            suggest_cache: RefCell::new(None),
        }
    }

    fn has_http_rows(&self, version: i64, changes: u64) -> bool {
        if let Some((v, c, has)) = self.has_http_history.get()
            && v == version
            && c == changes
        {
            return has;
        }
        let has = self
            .conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM history WHERE url_lower >= 'http://' AND url_lower < 'http:/0')")
            .and_then(|mut s| s.query_row([], |r| r.get::<_, bool>(0)))
            .unwrap_or(true);
        self.has_http_history.set(Some((version, changes, has)));
        has
    }

    fn ensure_bookmark_urls(&self) -> rusqlite::Result<()> {
        let version = self.data_version()?;
        let changes = self.conn.total_changes();
        {
            let guard = self.bookmark_urls.borrow();
            if let Some((v, c, _)) = guard.as_ref()
                && *v == version
                && *c == changes
            {
                return Ok(());
            }
        }
        let mut set = HashSet::new();
        let mut stmt = self.conn.prepare_cached("SELECT url FROM bookmarks")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            set.insert(row.get::<_, String>(0)?);
        }
        *self.bookmark_urls.borrow_mut() = Some((version, changes, set));
        Ok(())
    }

    /// An optional index must never prevent access to the real tables. If an
    /// FTS query or trigger fails, roll back the entire operation, detach the
    /// triggers and retry once. The next open attempts to rebuild it.
    fn index_failed(&self, err: &rusqlite::Error) -> bool {
        use rusqlite::ffi::ErrorCode::{DatabaseCorrupt, Unknown};
        if !matches!(err.sqlite_error_code(), Some(DatabaseCorrupt | Unknown)) {
            return false;
        }
        eprintln!("exo-store: using unindexed bookmark search: {err}");
        self.bookmark_index.set(false);
        self.conn.flush_prepared_statement_cache();
        if let Err(e) = detach_bookmark_index(&self.conn) {
            eprintln!("exo-store: bookmark index could not be detached: {e}");
        }
        true
    }

    fn bookmark_write<T>(&mut self, write: impl Fn(&mut Self) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        match write(self) {
            Err(e) if self.index_failed(&e) => write(self),
            result => result,
        }
    }

    /// Opens or creates `dir/exo.sqlite` (WAL, synchronous=NORMAL, foreign keys on), migrating
    /// the schema with `user_version`. A corrupt file is renamed aside, never deleted.
    pub fn open(dir: &Path) -> Result<Store, String> {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return Err(format!("create store dir failed: {e}"));
        }
        let path = dir.join("exo.sqlite");
        match open_connection(&path) {
            Ok(conn) => Ok(Self::with_index(conn)),
            Err(OpenErr::Unavailable(msg)) => Err(msg),
            Err(OpenErr::Corrupt(first_err)) => {
                if path.exists() {
                    let target = corrupt_target(dir, now_unix());
                    if let Err(e) = std::fs::rename(&path, &target) {
                        return Err(format!(
                            "store corrupt ({first_err}) and could not be moved aside: {e}"
                        ));
                    }
                    rename_sidecar(&dir.join("exo.sqlite-wal"), &target, "-wal");
                    rename_sidecar(&dir.join("exo.sqlite-shm"), &target, "-shm");
                }
                match open_connection(&path) {
                    Ok(conn) => Ok(Self::with_index(conn)),
                    Err(OpenErr::Unavailable(msg)) => Err(msg),
                    Err(OpenErr::Corrupt(e)) => {
                        Err(format!("store corrupt ({first_err}); fresh open failed: {e}"))
                    }
                }
            }
        }
    }

    pub fn open_in_memory() -> Store {
        let conn = Connection::open_in_memory().expect("open in-memory sqlite");
        configure(&conn, false).expect("configure in-memory sqlite");
        migrate(&conn).expect("migrate in-memory sqlite");
        Self::with_index(conn)
    }

    // ---------------------------------------------------------------- History

    pub fn record_visit(&mut self, url: &str, title: &str, at_unix: i64) {
        let url = without_userinfo(url);
        if !valid_url(&url) {
            return;
        }
        if let Err(e) = self.record_visit_inner(&url, &clean_title(title), at_unix) {
            eprintln!("exo-store: record_visit failed: {e}");
        }
    }

    fn record_visit_inner(
        &mut self,
        url: &str,
        title: &str,
        at_unix: i64,
    ) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        let url_lower = url.to_lowercase();
        let host = host_of(url).unwrap_or_default();
        tx.prepare_cached(
            "INSERT INTO history(url, url_lower, host, title, visit_count, last_visit, typed)
             VALUES(?1, ?2, ?3, ?4, 1, ?5, 0)
             ON CONFLICT(url) DO UPDATE SET
                visit_count = history.visit_count + 1,
                last_visit = MAX(history.last_visit, excluded.last_visit),
                title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE history.title END",
        )?
        .execute(params![url, url_lower, host, title, at_unix])?;
        if !title.is_empty() {
            refresh_terms(&tx, url, title)?;
        }
        if !host.is_empty() {
            tx.prepare_cached(
                "INSERT INTO hosts(host, url, title, visit_count, last_visit, typed)
                 VALUES(?1, ?2, ?3, 1, ?4, 0)
                 ON CONFLICT(host) DO UPDATE SET
                    visit_count = hosts.visit_count + 1,
                    last_visit = MAX(hosts.last_visit, excluded.last_visit),
                    url = excluded.url,
                    title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE hosts.title END",
            )?
            .execute(params![host, url, title, at_unix])?;
        }
        tx.commit()
    }

    pub fn set_title(&mut self, url: &str, title: &str) {
        let url = without_userinfo(url);
        if !valid_url(&url) || title.is_empty() {
            return;
        }
        if let Err(e) = self.set_title_inner(&url, &clean_title(title)) {
            eprintln!("exo-store: set_title failed: {e}");
        }
    }

    fn set_title_inner(&mut self, url: &str, title: &str) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        let changed = tx
            .prepare_cached("UPDATE history SET title = ?1 WHERE url = ?2")?
            .execute(params![title, url])?;
        if changed > 0 {
            refresh_terms(&tx, url, title)?;
            tx.prepare_cached("UPDATE hosts SET title = ?1 WHERE url = ?2 AND host = ?3")?
                .execute(params![title, url, host_of(url).unwrap_or_default()])?;
        }
        tx.commit()
    }

    /// Newest first. Query matches url or title (case-insensitive substring, all
    /// whitespace-separated words must match); empty query returns all entries.
    pub fn history(&self, query: &str, limit: usize, before_unix: Option<i64>) -> Vec<HistoryEntry> {
        self.read_history(query, limit, HistoryRange::Before(before_unix)).0
    }

    /// One row per destination in current profiles. Legacy logins can
    /// collapse onto a public address, so their distinct total is unknown
    /// until the caller has merged all matches.
    pub fn history_size(&self) -> Option<usize> {
        let aliases = self.history_logins().ok()?;
        if aliases.overflow || !aliases.keys.is_empty() { return None }
        self.conn.prepare_cached("SELECT count(*) FROM history").ok()?
            .query_row([], |row| row.get::<_, i64>(0)).ok()
            .and_then(|n| usize::try_from(n).ok())
    }

    /// An oversized legacy key set is better read in a single pass than
    /// revisited for every batch of the same query.
    pub fn history_needs_selection(&self) -> bool {
        self.history_logins().is_ok_and(|aliases| aliases.overflow)
    }

    /// Walk toward the newest visit using the same covering index in
    /// reverse. Seek both halves of a tied timestamp without an OFFSET.
    pub fn newer_history(&self, boundary: Option<(i64, &str)>, limit: usize) -> Option<Vec<HistoryEntry>> {
        let aliases = self.history_logins().ok()?;
        if aliases.overflow || !aliases.keys.is_empty() { return None }
        let mut matches = Vec::new();
        let mut all = HistoryMatch::new("");
        let mut read = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Option<()> {
            if matches.len() == limit { return Some(()) }
            let mut stmt = self.conn.prepare_cached(sql).ok()?;
            let mut rows = stmt.query(args).ok()?;
            while let Some(row) = rows.next().ok()? {
                let (_, entry) = all.read(row, &HistoryRange::Before(None), Some(false)).ok()??;
                matches.push(entry);
                if matches.len() == limit { break }
            }
            Some(())
        };
        if let Some((at, url)) = boundary {
            read(HISTORY_NEWER_TIE, &[&at, &url])?;
            read("SELECT url, title, visit_count, last_visit, rowid FROM history
                  WHERE last_visit > ? ORDER BY last_visit ASC, url DESC", &[&at])?;
        } else {
            read("SELECT url, title, visit_count, last_visit, rowid FROM history
                  ORDER BY last_visit ASC, url DESC", &[])?;
        }
        matches.reverse();
        Some(matches)
    }

    pub fn snapshot(&self) -> Option<StoreSnapshot> {
        Some(StoreSnapshot {
            origin: self.identity.clone(),
            revision: Revision::Database { version: self.data_version().ok()?, changes: self.conn.total_changes() },
        })
    }

    fn data_version(&self) -> rusqlite::Result<i64> {
        self.conn.prepare_cached("PRAGMA data_version")?.query_row([], |r| r.get(0))
    }

    /// A search needs an exact match count to announce its last result.
    /// A legacy profile also needs a single public order across login aliases.
    /// In both cases visit the source once and reuse the row IDs on scroll.
    pub fn history_selection(&self, query: &str, focus: Option<&str>) -> rusqlite::Result<HistorySelection> {
        let tx = self.conn.unchecked_transaction()?;
        let version = self.data_version()?;
        let legacy = {
            let logins = self.history_logins()?;
            logins.overflow || !logins.keys.is_empty()
        };
        let mut ids = Vec::new();
        let mut position = None;
        let mut push = |url: &str, id| {
            if focus == Some(url) { position = Some(ids.len()); }
            ids.push(id);
        };
        let lower = query.to_lowercase();
        let mut filter = HistoryMatch::new(&lower);
        {
            // The scratch table contains only public sort keys. SQLite can
            // spill a large sort without retaining every title or login in
            // the browser. Rollback drops it even on an early error.
            let mut insert = if legacy {
                tx.execute_batch("CREATE TEMP TABLE picked_visits(
                    address TEXT PRIMARY KEY, visited INTEGER, id INTEGER
                ) WITHOUT ROWID")?;
                Some(tx.prepare("INSERT INTO temp.picked_visits VALUES(?, ?, ?)
                    ON CONFLICT(address) DO UPDATE SET visited = excluded.visited, id = excluded.id
                    WHERE excluded.visited > visited OR (excluded.visited = visited AND excluded.id < id)")?)
            } else { None };
            let mut stmt = tx.prepare_cached(HISTORY_SELECTION)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let url = without_userinfo(row.get_ref(0)?.as_str()?);
                if !filter.words.is_empty() && !filter.matches(&url, &clean_title(row.get_ref(1)?.as_str()?)) { continue }
                let id: i64 = row.get(3)?;
                if let Some(insert) = &mut insert {
                    insert.execute(params![url, row.get::<_, i64>(2)?, id])?;
                } else {
                    push(&url, id);
                }
            }
        }
        if legacy {
            let mut stmt = tx.prepare("SELECT address, id FROM temp.picked_visits ORDER BY visited DESC, address")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                push(row.get_ref(0)?.as_str()?, row.get(1)?);
            }
        }
        tx.rollback()?;
        let snapshot = StoreSnapshot {
            origin: self.identity.clone(), revision: Revision::Database { version, changes: self.conn.total_changes() },
        };
        Ok(HistorySelection { ids, focus: position, snapshot })
    }

    /// A continuation belongs to one query and one snapshot. Discard it on a
    /// history write. A strict timestamp cutoff alone loses the rest of a tie.
    pub fn history_page(
        &self,
        query: &str,
        limit: usize,
        after: Option<HistoryCursor>,
    ) -> (Vec<HistoryEntry>, Option<HistoryCursor>) {
        self.read_history(query, limit, HistoryRange::Page(after))
    }

    fn read_history(
        &self,
        query: &str,
        limit: usize,
        range: HistoryRange,
    ) -> (Vec<HistoryEntry>, Option<HistoryCursor>) {
        if limit == 0 { return (Vec::new(), None) }
        self.history_inner(query, limit, range).unwrap_or_else(|e| {
            eprintln!("exo-store: history failed: {e}");
            (Vec::new(), None)
        })
    }

    // Keep only sort keys: a one-line result must not hold every title in
    // a legacy profile. Large collections fall back to a bounded merge.
    fn history_logins(&self) -> rusqlite::Result<Ref<'_, HistoryLogins>> {
        // SQLite changes this counter only for other connections. Our own
        // successful erases remove matching entries at commit below.
        let version = self.data_version()?;
        if self.history_logins.borrow().version != Some(version) {
            let mut cache = self.history_logins.borrow_mut();
            *cache = HistoryLogins::default();
            let mut budget = HISTORY_KEY_BYTES;
            let mut stmt = self.conn.prepare_cached(HISTORY_LOGINS)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let raw = row.get_ref(0)?.as_str()?;
                let url = without_userinfo(raw);
                if url == raw { continue }
                let size = std::mem::size_of::<HistoryCursor>() + url.len();
                let Some(left) = budget.checked_sub(size) else {
                    cache.keys = Vec::new();
                    cache.overflow = true;
                    break;
                };
                budget = left;
                cache.keys.push(HistoryCursor { at: row.get(1)?, url: url.to_string(), rowid: row.get(2)? });
            }
            cache.keys.shrink_to_fit();
            cache.keys.sort_unstable_by(|a, b| a.order().cmp(&b.order()));
            cache.version = Some(version);
        }
        Ok(self.history_logins.borrow())
    }

    fn merge_logins(
        &self,
        entries: &mut Vec<(i64, HistoryEntry)>,
        filter: &mut HistoryMatch<'_>,
        range: &HistoryRange,
        wanted: usize,
    ) -> rusqlite::Result<()> {
        let cache = self.history_logins()?;
        if cache.overflow {
            // The raw key order need not match the public one. Retain the
            // best page so far, with at most one extra page of candidates.
            let mut stmt = self.conn.prepare_cached(
                "SELECT url, title, visit_count, last_visit, rowid FROM history WHERE instr(url, '@') > 0",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if let Some(item) = filter.read(row, range, Some(true))? {
                    entries.push(item);
                    if entries.len() >= wanted.saturating_mul(2) {
                        entries.select_nth_unstable_by(wanted, history_order);
                        entries.truncate(wanted);
                    }
                }
            }
        } else {
            let start = cache.keys.partition_point(|key| range.precedes(key.at, &key.url, key.rowid));
            if start == cache.keys.len() { return Ok(()) }
            let mut stmt = self.conn.prepare_cached(
                "SELECT url, title, visit_count, last_visit, rowid FROM history WHERE rowid = ?",
            )?;
            let ordinary = entries.len();
            for key in &cache.keys[start..] {
                if ordinary == wanted && key.order() > visit_order(&entries[ordinary - 1]) { break }
                if let Some(row) = stmt.query([key.rowid])?.next()?
                    && let Some(item) = filter.read(row, range, Some(true))?
                {
                    entries.push(item);
                    if entries.len() - ordinary == wanted { break }
                }
            }
            if entries.len() == ordinary { return Ok(()) }
        }
        entries.sort_unstable_by(history_order);
        Ok(())
    }

    fn history_inner(
        &self,
        query: &str,
        limit: usize,
        range: HistoryRange,
    ) -> rusqlite::Result<(Vec<HistoryEntry>, Option<HistoryCursor>)> {
        let paged = matches!(range, HistoryRange::Page(_));
        let wanted = limit.saturating_add(usize::from(paged));
        let query = query.to_lowercase();
        let mut filter = HistoryMatch::new(&query);
        let mut entries = Vec::new();
        let older = match &range {
            HistoryRange::Page(Some(after)) => Some(HistoryRange::Before(Some(after.at))),
            _ => None,
        };
        for part in std::iter::once(&range).chain(older.as_ref()) {
            let (sql, args) = history_select(part);
            let mut stmt = self.conn.prepare_cached(&sql)?;
            let mut rows = stmt.query(params_from_iter(args.iter()))?;
            while let Some(row) = rows.next()? {
                if let Some(item) = filter.read(row, &range, Some(false))? {
                    entries.push(item);
                    if entries.len() == wanted { break }
                }
            }
            if entries.len() == wanted { break }
        }

        self.merge_logins(&mut entries, &mut filter, &range, wanted)?;
        let next = if paged {
            entries.get(limit).map(|(rowid, h)| HistoryCursor {
                at: h.last_visit_unix, url: h.url.clone(), rowid: *rowid,
            })
        } else { None };
        entries.truncate(limit);
        Ok((entries.into_iter().map(|(_, h)| h).collect(), next))
    }

    pub fn forget_url(&mut self, url: &str) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        let url = without_userinfo(url);
        let mut hosts = std::collections::HashSet::new();
        // Before this protection a profile could have more than one login
        // for the same address. Match only exact redacted destinations.
        let mut targets = vec![url.to_string()];
        {
            let mut stmt = tx.prepare("SELECT url FROM history WHERE instr(url, '@') > 0")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let stored: String = row.get(0)?;
                if stored != url && without_userinfo(&stored) == url { targets.push(stored); }
            }
        }
        for target in &targets {
            tx.execute("DELETE FROM terms WHERE url = ?1", [target])?;
            // An old host may include a default port or non-canonical
            // spelling. Rebuild the aggregate that actually owned this row.
            let mut stmt = tx.prepare_cached("DELETE FROM history WHERE url = ?1 RETURNING host")?;
            let mut rows = stmt.query([target])?;
            while let Some(row) = rows.next()? { hosts.insert(row.get::<_, String>(0)?); }
        }
        for host in hosts {
            if !host.is_empty() { rebuild_host(&tx, &host)?; }
        }
        tx.commit()?;
        self.history_logins.get_mut().retain(|key| key.url != url);
        Ok(())
    }

    /// Forgets visits whose last visit is at or after `since_unix` ("clear the last hour/day").
    pub fn forget_since(&mut self, since_unix: i64) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM terms WHERE url IN (SELECT url FROM history WHERE last_visit >= ?1)",
            params![since_unix],
        )?;
        let deleted = tx.execute(
            "DELETE FROM history WHERE last_visit >= ?1",
            params![since_unix],
        )?;
        if deleted > 0 {
            rebuild_hosts(&tx)?;
        }
        tx.commit()?;
        self.history_logins.get_mut().retain(|key| key.at < since_unix);
        Ok(())
    }

    pub fn forget_all_history(&mut self) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM terms", [])?;
        tx.execute("DELETE FROM hosts", [])?;
        tx.execute("DELETE FROM history", [])?;
        tx.commit()?;
        self.history_logins.take();
        Ok(())
    }

    // ------------------------------------------------------------ Suggestions

    /// Up to `limit` suggestions for what was typed, best first.
    pub fn suggest(&self, typed: &str, limit: usize) -> Vec<Suggestion> {
        if limit == 0 {
            return Vec::new();
        }
        let typed_trim = typed.trim();
        if typed_trim.is_empty() || typed_trim.len() > MAX_URL_LEN || typed_trim.contains('\0') {
            return Vec::new();
        }
        let stamp = self.data_version().ok().map(|v| (v, self.conn.total_changes()));
        if let Some((version, changes)) = stamp
            && let Some(cache) = self.suggest_cache.borrow().as_ref()
            && cache.version == version
            && cache.changes == changes
            && let Some(hit) = cache.entries.get(&(typed_trim.to_owned(), limit))
        {
            return hit.clone();
        }
        let query = || self.suggest_inner(typed_trim, limit);
        let result = match query() {
            Err(e) if self.bookmark_index.get() && self.index_failed(&e) => query(),
            result => result,
        };
        match result {
            Ok(v) => {
                if let Some((version, changes)) = stamp {
                    let mut guard = self.suggest_cache.borrow_mut();
                    let cache = guard.get_or_insert_with(|| SuggestCache {
                        version,
                        changes,
                        entries: HashMap::new(),
                    });
                    if cache.version != version || cache.changes != changes || cache.entries.len() >= 64 {
                        cache.entries.clear();
                        cache.version = version;
                        cache.changes = changes;
                    }
                    cache.entries.insert((typed_trim.to_owned(), limit), v.clone());
                }
                v
            }
            Err(e) => {
                eprintln!("exo-store: suggest failed: {e}");
                Vec::new()
            }
        }
    }

    fn suggest_inner(&self, typed_trim: &str, limit: usize) -> rusqlite::Result<Vec<Suggestion>> {
        if typed_trim.is_empty() || typed_trim.len() > MAX_URL_LEN || typed_trim.contains('\0') {
            return Ok(Vec::new());
        }
        let typed_l = typed_trim.to_lowercase();
        let now = now_unix();
        let typed_after_scheme = typed_l
            .strip_prefix("https://")
            .or_else(|| typed_l.strip_prefix("http://"))
            .unwrap_or(&typed_l);
        let token = typed_l.split_whitespace().last().unwrap_or(&typed_l);

        // Load bookmark URLs once per write epoch instead of issuing an N+1 query per candidate row.
        self.ensure_bookmark_urls()?;
        let bm_guard = self.bookmark_urls.borrow();
        let bm_set = bm_guard.as_ref().map(|(_, _, set)| set);
        let is_bm = |u: &str| bm_set.is_some_and(|s| s.contains(u));
        let mut best: HashMap<String, Suggestion> = HashMap::new();
        let mut put = |s: Suggestion| {
            // Never complete or match the login in a legacy row.
            if without_userinfo(&s.url) != s.url || clean_title(&s.title) != s.title { return }
            match best.get(&s.url) {
                Some(old) => {
                    let better = s.score > old.score + 1e-9
                        || ((s.score - old.score).abs() <= 1e-9
                            && s.kind == SuggestionKind::Bookmark
                            && old.kind != SuggestionKind::Bookmark);
                    if better {
                        best.insert(s.url.clone(), s);
                    }
                }
                None => {
                    best.insert(s.url.clone(), s);
                }
            }
        };

        // 1. Host prefix matches from the per-host aggregate table.
        // Valid hosts and URLs never contain whitespace; skip both prefix scans for multi-word queries.
        let has_space = typed_l.contains(char::is_whitespace);
        if !has_space {
        let mut host_prefixes = vec![typed_l.clone()];
        if !typed_l.starts_with("www.") {
            host_prefixes.push(format!("www.{typed_l}"));
        }
        for hp in &host_prefixes {
            let upper = upper_bound(hp);
            let mut stmt = self.conn.prepare_cached(
                "SELECT * FROM (
                     SELECT host, url, title, visit_count, last_visit, typed FROM hosts
                     WHERE host >= ?1 AND host < ?2 ORDER BY visit_count DESC LIMIT 50
                 ) h WHERE EXISTS(SELECT 1 FROM history WHERE url = h.url AND host = h.host)",
            )?;
            let rows = stmt.query_map(params![hp, upper], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?;
            for row in rows {
                let (host, stored_url, title, visits, last, typed_flag) = row?;
                if !host_matches(&host, &typed_l) {
                    continue;
                }
                let scheme = scheme_and_rest(&stored_url)
                    .map(|(s, _)| if s.eq_ignore_ascii_case("http") { "http" } else { "https" })
                    .unwrap_or("https");
                let url = format!("{scheme}://{host}/");
                let inline = host_inline(&host, &typed_l);
                let bookmark = is_bm(&url);
                let score = score_of(
                    visits.max(1) as u32,
                    last,
                    typed_flag != 0,
                    bookmark,
                    title_matches(&title, token),
                    true,
                    true,
                    now,
                );
                put(Suggestion {
                    url,
                    title,
                    kind: SuggestionKind::Host,
                    inline_completion: inline,
                    score,
                });
            }
        }

        // 2. URL prefix matches after the scheme (index range scan on url_lower).
        let (version, changes) = (self.data_version()?, self.conn.total_changes());
        let check_http = self.has_http_rows(version, changes);
        let mut url_prefixes: Vec<String> = Vec::new();
        if typed_l.starts_with("http://") || typed_l.starts_with("https://") {
            url_prefixes.push(typed_l.clone());
        } else {
            let schemes: &[&str] = if check_http { &["http", "https"] } else { &["https"] };
            for scheme in schemes {
                let p = format!("{scheme}://{typed_l}");
                if !url_prefixes.contains(&p) {
                    url_prefixes.push(p);
                }
                if !typed_l.starts_with("www.") {
                    let p = format!("{scheme}://www.{typed_l}");
                    if !url_prefixes.contains(&p) {
                        url_prefixes.push(p);
                    }
                }
            }
        }
        for p in &url_prefixes {
            let upper = upper_bound(p);
            let mut stmt = self.conn.prepare_cached(
                "SELECT url, title, visit_count, last_visit, typed FROM history
                 WHERE url_lower >= ?1 AND url_lower < ?2
                 ORDER BY visit_count DESC LIMIT 150",
            )?;
            let rows = stmt.query_map(params![p, upper], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (url, title, visits, last, typed_flag) = row?;
                let url_prefix = url_prefix_match(&url, typed_after_scheme);
                let host_prefix = host_slice(&url)
                    .is_some_and(|h| host_matches_ci(h, &typed_l));
                let bookmark = is_bm(&url);
                let title_prefix = title_matches(&title, token);
                let score = score_of(
                    visits.max(1) as u32,
                    last,
                    typed_flag != 0,
                    bookmark,
                    title_prefix,
                    host_prefix,
                    url_prefix,
                    now,
                );
                let inline = url_inline(&url, &typed_l);
                put(Suggestion {
                    url,
                    title,
                    kind: if bookmark {
                        SuggestionKind::Bookmark
                    } else {
                        SuggestionKind::History
                    },
                    inline_completion: inline,
                    score,
                });
            }
        }
        }

        // 3. Title word-prefix matches via the indexed terms table.
        if !token.is_empty() {
            let upper = upper_bound(token);
            let mut stmt = self.conn.prepare_cached(
                "SELECT h.url, h.title, h.visit_count, h.last_visit, h.typed
                 FROM terms t JOIN history h ON h.url = t.url
                 WHERE t.word >= ?1 AND t.word < ?2
                 LIMIT 250",
            )?;
            let rows = stmt.query_map(params![token, upper], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (url, title, visits, last, typed_flag) = row?;
                let url_prefix = url_prefix_match(&url, typed_after_scheme);
                let host_prefix = host_slice(&url)
                    .is_some_and(|h| host_matches_ci(h, &typed_l));
                let bookmark = is_bm(&url);
                let score = score_of(
                    visits.max(1) as u32,
                    last,
                    typed_flag != 0,
                    bookmark,
                    true,
                    host_prefix,
                    url_prefix,
                    now,
                );
                let inline = url_inline(&url, &typed_l)
                    .or_else(|| host_of(&url).and_then(|h| host_inline(&h, &typed_l)));
                put(Suggestion {
                    url,
                    title,
                    kind: if bookmark {
                        SuggestionKind::Bookmark
                    } else {
                        SuggestionKind::History
                    },
                    inline_completion: inline,
                    score,
                });
            }
        }

        // 4. Literal substrings. A quoted FTS phrase keeps punctuation, spaces
        // and operators literal. For one or two characters there is no trigram.
        if bm_set.is_none_or(|s| !s.is_empty()) {
            let indexed = self.bookmark_index.get() && typed_l.chars().nth(2).is_some();
            let (sql, query) = if indexed {
                (
                    "SELECT b.url, b.title, h.visit_count, h.last_visit, h.typed
                     FROM bookmark_text f JOIN bookmarks b ON b.id = f.rowid
                     LEFT JOIN history h ON h.url = b.url
                     WHERE bookmark_text MATCH ?1 ORDER BY f.rowid LIMIT 250",
                    format!("\"{}\"", typed_l.replace('"', "\"\"")),
                )
            } else {
                (
                    "SELECT b.url, b.title, h.visit_count, h.last_visit, h.typed
                     FROM bookmarks b LEFT JOIN history h ON h.url = b.url
                     WHERE instr(lower(b.url), ?1) > 0 OR instr(lower(b.title), ?1) > 0
                     ORDER BY b.id LIMIT 250",
                    typed_l.clone(),
                )
            };
            let mut stmt = self.conn.prepare_cached(sql)?;
            let rows = stmt.query_map(params![query], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            })?;
            for row in rows {
                let (url, title, visits, last, typed_flag) = row?;
                let url_prefix = url_prefix_match(&url, typed_after_scheme);
                let host_prefix = host_slice(&url)
                    .is_some_and(|h| host_matches_ci(h, &typed_l));
                let score = score_of(
                    visits.unwrap_or(0).max(0) as u32,
                    last.unwrap_or(0),
                    typed_flag.unwrap_or(0) != 0,
                    true,
                    title_matches(&title, token),
                    host_prefix,
                    url_prefix,
                    now,
                );
                let inline = url_inline(&url, &typed_l)
                    .or_else(|| host_of(&url).and_then(|h| host_inline(&h, &typed_l)));
                put(Suggestion {
                    url,
                    title,
                    kind: SuggestionKind::Bookmark,
                    inline_completion: inline,
                    score,
                });
            }
        }

        let mut out: Vec<Suggestion> = best.into_values().collect();
        out.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.url.cmp(&b.url))
        });
        out.truncate(limit);
        Ok(out)
    }

    /// The user typed or picked this URL in the address field.
    pub fn mark_typed(&mut self, url: &str) {
        if let Err(e) = self.mark_typed_inner(&without_userinfo(url)) {
            eprintln!("exo-store: mark_typed failed: {e}");
        }
    }

    fn mark_typed_inner(&mut self, url: &str) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        tx.prepare_cached("UPDATE history SET typed = 1 WHERE url = ?1")?
            .execute(params![url])?;
        if let Some(host) = host_of(url) {
            tx.prepare_cached("UPDATE hosts SET typed = 1 WHERE host = ?1")?
                .execute(params![host])?;
        }
        tx.commit()
    }

    // -------------------------------------------------------------- Bookmarks

    pub fn add_bookmark(&mut self, url: &str, title: &str, folder: &[String]) -> i64 {
        let url = without_userinfo(url);
        let title = clean_title(title);
        if !valid_url(&url) {
            return 0;
        }
        match self.bookmark_write(|s| s.add_bookmark_inner(&url, &title, folder)) {
            Ok(id) => id,
            Err(e) => {
                eprintln!("exo-store: add_bookmark failed: {e}");
                0
            }
        }
    }

    fn add_bookmark_inner(
        &mut self,
        url: &str,
        title: &str,
        folder: &[String],
    ) -> rusqlite::Result<i64> {
        let tx = self.conn.transaction()?;
        let folder: Vec<_> = folder.iter().map(|part| clean_title(part)).collect();
        let folder_json = serde_json::to_string(&folder).unwrap_or_else(|_| "[]".into());
        let folder_key = folder.join(&FOLDER_SEP.to_string());
        let pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM bookmarks WHERE folder_key = ?1",
            params![folder_key],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO bookmarks(url, title, folder, folder_key, added_unix, position)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![url, title, folder_json, folder_key, now_unix(), pos],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn remove_bookmark(&mut self, id: i64) -> bool {
        match self.bookmark_write(|s| {
            s.conn.execute("DELETE FROM bookmarks WHERE id = ?1", params![id])
        }) {
            Ok(count) => {
                self.aliases.retain(|_, ids| {
                    ids.retain(|&old| old != id);
                    !ids.is_empty()
                });
                count > 0
            }
            Err(e) => { eprintln!("exo-store: remove_bookmark failed: {e}"); false }
        }
    }

    /// The star removes all copies, including ones in other folders. No
    /// need to deserialize an entire large bookmark collection to toggle it.
    pub fn remove_bookmarks_for(&mut self, url: &str) -> bool {
        let url = without_userinfo(url);
        let result = self.bookmark_write(|s| {
            let tx = s.conn.transaction()?;
            let mut count = tx.execute("DELETE FROM bookmarks WHERE url = ?1", params![url])?;
            if let Some(ids) = s.aliases.get(url.as_ref()) {
                for id in ids { count += tx.execute("DELETE FROM bookmarks WHERE id = ?1", [id])?; }
            }
            tx.commit()?;
            Ok(count)
        });
        match result {
            Ok(count) => { self.aliases.remove(url.as_ref()); count > 0 }
            Err(e) => { eprintln!("exo-store: remove_bookmarks_for failed: {e}"); false }
        }
    }

    /// Ordered by folder path, then position within the folder.
    pub fn bookmarks(&self) -> Vec<BookmarkEntry> {
        match self.bookmarks_inner() {
            Ok(v) => v,
            Err(e) => {
                eprintln!("exo-store: bookmarks failed: {e}");
                Vec::new()
            }
        }
    }

    fn bookmarks_inner(&self) -> rusqlite::Result<Vec<BookmarkEntry>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, url, title, folder, added_unix FROM bookmarks
             ORDER BY folder_key ASC, position ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let folder_json: String = row.get(3)?;
            let folder = visible_folder(&folder_json);
            Ok(BookmarkEntry {
                id: row.get(0)?,
                url: visible_url(row.get(1)?),
                title: visible_title(row.get(2)?),
                folder,
                added_unix: row.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// The first `limit` web bookmarks in their order (a new tab shows them), without reading
    /// the rest.
    pub fn first_bookmarks(&self, limit: usize) -> Vec<BookmarkEntry> {
        let run = || -> rusqlite::Result<Vec<BookmarkEntry>> {
            let mut stmt = self.conn.prepare_cached(
                "SELECT id, url, title, folder, added_unix FROM bookmarks
                 WHERE url LIKE 'http%'
                 ORDER BY folder_key ASC, position ASC, id ASC LIMIT ?1",
            )?;
            let rows = stmt.query_map([limit as i64], |row| {
                let folder_json: String = row.get(3)?;
                Ok(BookmarkEntry {
                    id: row.get(0)?,
                    url: visible_url(row.get(1)?),
                    title: visible_title(row.get(2)?),
                    folder: visible_folder(&folder_json),
                    added_unix: row.get(4)?,
                })
            })?;
            rows.collect()
        };
        run().unwrap_or_else(|e| { eprintln!("exo-store: bookmarks failed: {e}"); Vec::new() })
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        let url = without_userinfo(url);
        if self.aliases.contains_key(url.as_ref()) {
            return true;
        }
        if self.ensure_bookmark_urls().is_ok() {
            return self
                .bookmark_urls
                .borrow()
                .as_ref()
                .is_some_and(|(_, _, set)| set.contains(url.as_ref()));
        }
        self.conn
            .prepare_cached("SELECT 1 FROM bookmarks WHERE url = ?1 LIMIT 1")
            .and_then(|mut s| s.exists(params![url.as_ref()]))
            .unwrap_or(false)
    }

    // -------------------------------------------------------------- Downloads

    /// Inserts a new download (id 0) or updates/inserts by `d.id` when nonzero.
    pub fn record_download(&mut self, d: &DownloadEntry) -> i64 {
        match self.record_download_inner(d) {
            Ok(id) => id,
            Err(e) => {
                eprintln!("exo-store: record_download failed: {e}");
                d.id
            }
        }
    }

    fn record_download_inner(&self, d: &DownloadEntry) -> rusqlite::Result<i64> {
        let state = d.state.as_str();
        if d.id != 0 {
            self.conn
                .prepare_cached(
                    "INSERT INTO downloads(id, url, path, mime, total_bytes, received_bytes, state, started_unix)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(id) DO UPDATE SET
                        url = excluded.url, path = excluded.path, mime = excluded.mime,
                        total_bytes = excluded.total_bytes, received_bytes = excluded.received_bytes,
                        state = excluded.state, started_unix = excluded.started_unix",
                )?
                .execute(params![
                    d.id,
                    exo_url::download_source(&d.url),
                    d.path,
                    d.mime,
                    d.total_bytes,
                    d.received_bytes,
                    state,
                    d.started_unix
                ])?;
            Ok(d.id)
        } else {
            self.conn
                .prepare_cached(
                    "INSERT INTO downloads(url, path, mime, total_bytes, received_bytes, state, started_unix)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?
                .execute(params![
                    exo_url::download_source(&d.url),
                    d.path,
                    d.mime,
                    d.total_bytes,
                    d.received_bytes,
                    state,
                    d.started_unix
                ])?;
            Ok(self.conn.last_insert_rowid())
        }
    }

    /// Newest first by start time.
    pub fn downloads(&self, limit: usize) -> Vec<DownloadEntry> {
        if limit == 0 {
            return Vec::new();
        }
        match self.downloads_inner(limit) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("exo-store: downloads failed: {e}");
                Vec::new()
            }
        }
    }

    fn downloads_inner(&self, limit: usize) -> rusqlite::Result<Vec<DownloadEntry>> {
        let mut stmt = self.conn.prepare_cached(concat!(
            "SELECT d.id, ", download_source_sql!(),
            ", d.path, d.mime, d.total_bytes, d.received_bytes, d.state, d.started_unix
             FROM downloads d ORDER BY d.started_unix DESC, d.id DESC LIMIT ?1"
        ))?;
        stmt.query_map([limit as i64], download_entry)?.collect()
    }

    /// A failed proof write rolls back the record too. Never treat a
    /// newly completed file as an unverified, pre-upgrade download.
    pub fn record_download_file(&mut self, d: &DownloadEntry, file_id: &[u8]) -> rusqlite::Result<i64> {
        if d.state != DownloadState::Completed || file_id.is_empty() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let tx = self.conn.unchecked_transaction()?;
        let id = self.record_download_inner(d)?;
        tx.execute("INSERT INTO download_files(id, identity) VALUES (?1, ?2)", params![id, file_id])?;
        tx.commit()?;
        Ok(id)
    }

    pub fn stored_downloads(&self, limit: usize) -> rusqlite::Result<Vec<StoredDownload>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{STORED_DOWNLOAD} ORDER BY d.started_unix DESC, d.id DESC LIMIT ?1"
        ))?;
        stmt.query_map([limit as i64], stored_download)?.collect()
    }

    /// A layout can outlive a changed or removed record.
    pub fn download(&self, id: i64) -> rusqlite::Result<Option<StoredDownload>> {
        current_download(&self.conn, id)
    }

    /// Compare and remove in one transaction, including for legacy rows
    /// whose stored URL still has credentials. Never touch the file.
    pub fn forget_matching_download(&mut self, shown: &StoredDownload) -> rusqlite::Result<bool> {
        let entry = &shown.entry;
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if current_download(&tx, entry.id)?.as_ref() != Some(shown) { return Ok(false) }
        let removed = tx.execute("DELETE FROM downloads WHERE id = ?1", [entry.id])?;
        tx.commit()?;
        Ok(removed == 1)
    }

    pub fn forget_download(&mut self, id: i64) {
        if let Err(e) = self
            .conn
            .execute("DELETE FROM downloads WHERE id = ?1", params![id])
        {
            eprintln!("exo-store: forget_download failed: {e}");
        }
    }

    // ----------------------------------------------------------------- Import

    /// Imports bookmarks in one transaction, prefixing each folder with `[from]`. Skips
    /// duplicates (same url and folder). Returns the number of bookmarks added.
    pub fn import_bookmarks(&mut self, from: &str, items: &[exo_import::Bookmark]) -> usize {
        match self.bookmark_write(|s| s.import_bookmarks_inner(from, items)) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("exo-store: import_bookmarks failed: {e}");
                0
            }
        }
    }

    fn import_bookmarks_inner(
        &mut self,
        from: &str,
        items: &[exo_import::Bookmark],
    ) -> rusqlite::Result<usize> {
        let tx = self.conn.transaction()?;
        let mut added = 0usize;
        let now = now_unix();
        let from_clean = clean_title(from);
        let sep = FOLDER_SEP.to_string();
        let mut folder_next_pos: HashMap<String, i64> = HashMap::new();
        for item in items {
            let url = without_userinfo(&item.url);
            let title = clean_title(&item.title);
            if !valid_url(&url) {
                continue;
            }
            let mut folder = Vec::with_capacity(item.folder.len() + 1);
            folder.push(from_clean.clone());
            folder.extend(item.folder.iter().map(|part| clean_title(part)));
            let folder_json = serde_json::to_string(&folder).unwrap_or_else(|_| "[]".into());
            let folder_key = folder.join(&sep);
            let exists: bool = tx
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE url = ?1 AND folder = ?2)",
                )?
                .query_row(params![url, folder_json], |r| r.get(0))?;
            if exists {
                continue;
            }
            let pos = match folder_next_pos.get_mut(&folder_key) {
                Some(next) => {
                    let current = *next;
                    *next += 1;
                    current
                }
                None => {
                    let first: i64 = tx
                        .prepare_cached(
                            "SELECT COALESCE(MAX(position), 0) + 1 FROM bookmarks WHERE folder_key = ?1",
                        )?
                        .query_row(params![folder_key], |r| r.get(0))?;
                    folder_next_pos.insert(folder_key.clone(), first + 1);
                    first
                }
            };
            tx.prepare_cached(
                "INSERT INTO bookmarks(url, title, folder, folder_key, added_unix, position)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                url,
                title,
                folder_json,
                folder_key,
                item.added_unix.unwrap_or(now),
                pos
            ])?;
            added += 1;
        }
        tx.commit()?;
        Ok(added)
    }

    /// Imports history in one transaction. Existing URLs merge counts with max(visit_count)
    /// and max(last_visit). Returns how many pages were new to the history.
    pub fn import_history(&mut self, items: &[exo_import::Visit]) -> usize {
        match self.import_history_inner(items) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("exo-store: import_history failed: {e}");
                0
            }
        }
    }

    fn import_history_inner(&mut self, items: &[exo_import::Visit]) -> rusqlite::Result<usize> {
        let tx = self.conn.transaction()?;
        let mut added = 0usize;
        let mut changed = false;
        for item in items {
            let url = without_userinfo(&item.url);
            let title = clean_title(&item.title);
            if !valid_url(&url) {
                continue;
            }
            let url_lower = url.to_lowercase();
            let host = host_of(&url).unwrap_or_default();
            let visits = item.visits.max(1) as i64;
            let known: bool = tx
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM history WHERE url = ?1)")?
                .query_row(params![url], |r| r.get(0))?;
            tx.prepare_cached(
                "INSERT INTO history(url, url_lower, host, title, visit_count, last_visit, typed)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, 0)
                 ON CONFLICT(url) DO UPDATE SET
                    visit_count = MAX(history.visit_count, excluded.visit_count),
                    last_visit = MAX(history.last_visit, excluded.last_visit),
                    title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE history.title END",
            )?
            .execute(params![
                url,
                url_lower,
                host,
                title,
                visits,
                item.last_visit_unix
            ])?;
            if !title.is_empty() {
                refresh_terms(&tx, &url, &title)?;
            }
            if !host.is_empty() {
                changed = true;
            }
            if !known {
                added += 1;
            }
        }
        if changed {
            rebuild_hosts(&tx)?;
        }
        tx.commit()?;
        Ok(added)
    }
}

fn refresh_terms(conn: &Connection, url: &str, title: &str) -> rusqlite::Result<()> {
    conn.prepare_cached("DELETE FROM terms WHERE url = ?1")?.execute(params![url])?;
    let mut stmt = conn.prepare_cached("INSERT OR IGNORE INTO terms(word, url) VALUES(?1, ?2)")?;
    for word in title_words(title) {
        stmt.execute(params![word, url])?;
    }
    Ok(())
}

// MAX(last_visit) is the only min/max here: SQLite then takes the bare URL
// and title from a row with that timestamp, independent of the typed flag.
const HOST_TOTALS: &str =
    "INSERT INTO hosts(host, url, title, visit_count, last_visit, typed)
     SELECT host, url, title, SUM(visit_count), MAX(last_visit), SUM(typed) > 0
     FROM history";

fn rebuild_host(conn: &Connection, host: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM hosts WHERE host = ?1", params![host])?;
    conn.execute(
        &format!("{HOST_TOTALS} WHERE host = ?1 GROUP BY host"),
        params![host],
    )?;
    Ok(())
}

fn rebuild_hosts(conn: &Connection) -> rusqlite::Result<()> {
    // A site with no surviving visits must disappear from inline completion.
    conn.execute("DELETE FROM hosts", [])?;
    conn.execute(&format!("{HOST_TOTALS} WHERE host <> '' GROUP BY host"), [])?;
    Ok(())
}

fn bucket_weight(last_visit: i64, now: i64) -> f64 {
    let age = now.saturating_sub(last_visit);
    if age < 4 * DAY {
        100.0
    } else if age < 14 * DAY {
        70.0
    } else if age < 31 * DAY {
        50.0
    } else if age < 90 * DAY {
        30.0
    } else {
        10.0
    }
}

fn frecency(visit_count: u32, last_visit: i64, now: i64) -> f64 {
    visit_count as f64 * bucket_weight(last_visit, now)
}

#[allow(clippy::too_many_arguments)]
fn score_of(
    visits: u32,
    last_visit: i64,
    typed: bool,
    bookmark: bool,
    title_prefix: bool,
    host_prefix: bool,
    url_prefix: bool,
    now: i64,
) -> f64 {
    let mut score = frecency(visits, last_visit, now).max(10.0);
    if typed {
        score *= 3.0;
    }
    if bookmark {
        score *= 4.0;
    }
    if title_prefix {
        score *= 2.0;
    }
    if host_prefix {
        score *= 150.0;
    }
    if url_prefix {
        score *= 100.0;
    }
    score
}

fn host_matches(host: &str, typed_l: &str) -> bool {
    if typed_l.is_empty() {
        return false;
    }
    let h = host.strip_prefix("www.").unwrap_or(host);
    let t = typed_l.strip_prefix("www.").unwrap_or(typed_l);
    h.starts_with(typed_l) || host.starts_with(typed_l) || h.starts_with(t)
}

fn host_inline(host: &str, typed_l: &str) -> Option<String> {
    if typed_l.is_empty() {
        return None;
    }
    let remaining = if let Some(t) = typed_l.strip_prefix("www.") {
        if let Some(rest) = host.strip_prefix(typed_l) {
            rest
        } else {
            let h = host.strip_prefix("www.").unwrap_or(host);
            h.strip_prefix(t)?
        }
    } else {
        let h = host.strip_prefix("www.").unwrap_or(host);
        match h.strip_prefix(typed_l) {
            Some(rest) => rest,
            None => host.strip_prefix(typed_l)?,
        }
    };
    if remaining.is_empty() {
        None
    } else {
        Some(remaining.to_string())
    }
}

fn url_prefix_match(url: &str, typed_after_scheme: &str) -> bool {
    if typed_after_scheme.is_empty() {
        return false;
    }
    let Some(rest) = url_after_scheme(url) else {
        return false;
    };
    if rest.is_ascii() && typed_after_scheme.is_ascii() {
        if has_prefix_ci(rest, typed_after_scheme) {
            return true;
        }
        if rest.len() >= 4 && rest.as_bytes()[..4].eq_ignore_ascii_case(b"www.") {
            return has_prefix_ci(&rest[4..], typed_after_scheme);
        }
        return false;
    }
    let rest_l = rest.to_lowercase();
    rest_l.starts_with(typed_after_scheme)
        || rest_l
            .strip_prefix("www.")
            .is_some_and(|r| r.starts_with(typed_after_scheme))
}

fn url_inline(url: &str, typed_l: &str) -> Option<String> {
    let typed_after_scheme = typed_l
        .strip_prefix("https://")
        .or_else(|| typed_l.strip_prefix("http://"))
        .unwrap_or(typed_l);
    if typed_after_scheme.is_empty() {
        return None;
    }
    let rest = url_after_scheme(url)?;
    let prefix_len = if rest.is_ascii() && typed_after_scheme.is_ascii() {
        if has_prefix_ci(rest, typed_after_scheme) {
            typed_after_scheme.len()
        } else if rest.len() >= 4
            && rest.as_bytes()[..4].eq_ignore_ascii_case(b"www.")
            && has_prefix_ci(&rest[4..], typed_after_scheme)
        {
            4 + typed_after_scheme.len()
        } else {
            return None;
        }
    } else {
        let rest_l = rest.to_lowercase();
        if rest_l.starts_with(typed_after_scheme) {
            typed_after_scheme.len()
        } else {
            let stripped = rest_l.strip_prefix("www.")?;
            if !stripped.starts_with(typed_after_scheme) {
                return None;
            }
            let offset = 4 + typed_after_scheme.len();
            if rest.is_char_boundary(offset) {
                offset
            } else {
                return None;
            }
        }
    };
    if prefix_len > rest.len() || !rest.is_char_boundary(prefix_len) {
        return None;
    }
    let rem = &rest[prefix_len..];
    if rem.is_empty() {
        None
    } else {
        Some(rem.to_string())
    }
}

fn title_matches(title: &str, token_l: &str) -> bool {
    if token_l.is_empty() {
        return false;
    }
    if title.is_ascii() && token_l.is_ascii() {
        if !token_l.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        let mut word_start = true;
        for (i, &b) in title.as_bytes().iter().enumerate() {
            if b.is_ascii_alphanumeric() {
                if word_start && has_prefix_ci(&title[i..], token_l) {
                    return true;
                }
                word_start = false;
            } else {
                word_start = true;
            }
        }
        return false;
    }
    let mut in_word = false;
    let mut want = token_l.chars();
    let mut matching = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            if !in_word {
                in_word = true;
                want = token_l.chars();
                matching = true;
            }
            if matching {
                for lc in ch.to_lowercase() {
                    match want.next() {
                        Some(w) if w == lc => {}
                        Some(_) => {
                            matching = false;
                            break;
                        }
                        None => return true,
                    }
                }
                if matching && want.as_str().is_empty() {
                    return true;
                }
            }
        } else {
            in_word = false;
            matching = false;
        }
    }
    false
}

#[cfg(test)]
mod tests;