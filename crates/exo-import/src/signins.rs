//! Sign-ins from another browser: its cookies (so sites stay signed in), its saved passwords and
//! its extensions. Values are opened with the profile's own key (see [`crate::secrets`]); values
//! sealed with Chrome's app-bound key can't be opened outside Chrome and are only counted.

use std::fs;
use std::path::{Component, Path, PathBuf};

use rusqlite::types::Value as Sql;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::secrets::{self, Key, Opened};
use crate::util::{self, chromium_time_to_unix};
use crate::{Browser, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SameSite { None, Lax, Strict }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Cookie {
    /// Leading dot: the cookie is for the domain and its subdomains; otherwise for the host only.
    pub domain: String,
    pub name: String,
    pub value: String,
    pub path: String,
    /// Unix seconds; `None` for a session cookie.
    pub expires: Option<f64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Login {
    pub origin_url: String,
    pub action_url: String,
    pub signon_realm: String,
    pub username_element: String,
    pub username: String,
    pub password_element: String,
    pub password: String,
    pub submit_element: String,
    pub display_name: String,
    pub scheme: i64,
    pub password_type: i64,
    pub times_used: i64,
    /// Chromium time (microseconds since 1601).
    pub date_created: i64,
    pub date_last_used: i64,
    pub date_password_modified: i64,
}

// Cookie values and passwords are secrets: never printed, wiped from memory when dropped.
impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cookie").field("domain", &self.domain).field("name", &self.name).field("value", &"…")
            .field("path", &self.path).field("expires", &self.expires).field("secure", &self.secure)
            .field("http_only", &self.http_only).field("same_site", &self.same_site).finish()
    }
}

impl Drop for Cookie {
    fn drop(&mut self) { self.value.zeroize(); }
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login").field("signon_realm", &self.signon_realm).field("username", &self.username)
            .field("password", &"…").finish_non_exhaustive()
    }
}

impl Drop for Login {
    fn drop(&mut self) { self.password.zeroize(); }
}

/// An unpacked extension in another browser's profile.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    /// It needs an API the engine's extensions don't have (`debugger`, `nativeMessaging`), so it
    /// can't run here.
    pub unsupported: bool,
}

/// Permissions an extension can't do without that WebView2 doesn't offer extensions.
const UNSUPPORTED: [&str; 2] = ["debugger", "nativeMessaging"];

#[derive(Debug, Default)]
pub struct SignIns {
    pub cookies: Vec<Cookie>,
    pub logins: Vec<Login>,
    pub extensions: Vec<Extension>,
    /// Cookies and passwords sealed to the other browser (Chrome's app-bound key).
    pub sealed: usize,
    /// What couldn't be read; the rest still comes.
    pub problems: Vec<String>,
    /// The browser is open and keeps its cookies or passwords to itself (see [`crate::held`]).
    pub held: bool,
}

/// The files a Chromium profile keeps its sign-ins and passwords in (those there).
pub fn files(src: &Source) -> Vec<PathBuf> {
    [src.profile_dir.join("Network").join("Cookies"), src.profile_dir.join("Cookies"), src.profile_dir.join("Login Data"),
        src.profile_dir.join("cookies.sqlite")]
        .into_iter().filter(|p| p.is_file()).collect()
}

fn is_firefox(b: &Browser) -> bool { matches!(b, Browser::Firefox | Browser::Zen | Browser::Floorp | Browser::LibreWolf) }

/// Everything that keeps someone signed in, read from a profile. Never writes to it. Each kind
/// is read on its own: one that can't be read is noted in `problems` and the others still come.
pub fn read(src: &Source) -> SignIns {
    let mut out = SignIns::default();
    if is_firefox(&src.browser) {
        match firefox_cookies(&src.profile_dir) {
            Ok(c) => out.cookies = c,
            Err(e) if crate::held::is_held(&e) => out.held = true,
            Err(e) => out.problems.push(format!("sign-ins: {e}")),
        }
        return out;
    }
    let key = [src.profile_dir.as_path(), src.profile_dir.parent().unwrap_or(&src.profile_dir)]
        .into_iter().find(|d| d.join("Local State").is_file())
        .and_then(|d| secrets::profile_key(d).ok());
    let now = now_unix();
    let cookie_db = [src.profile_dir.join("Network").join("Cookies"), src.profile_dir.join("Cookies")].into_iter().find(|p| p.is_file());
    if let Some(db) = cookie_db {
        match chromium_cookies(&db, key.as_ref(), now) {
            Ok((cookies, sealed)) => { out.cookies = cookies; out.sealed += sealed; }
            Err(e) if crate::held::is_held(&e) => out.held = true,
            Err(e) => out.problems.push(format!("sign-ins: {e}")),
        }
    }
    let logins = src.profile_dir.join("Login Data");
    if logins.is_file() {
        match chromium_logins(&logins, key.as_ref()) {
            Ok((logins, sealed)) => { out.logins = logins; out.sealed += sealed; }
            Err(e) if crate::held::is_held(&e) => out.held = true,
            Err(e) => out.problems.push(format!("passwords: {e}")),
        }
    }
    out.extensions = extensions(&src.profile_dir);
    out
}

fn now_unix() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn text(v: &Sql) -> String { if let Sql::Text(s) = v { s.clone() } else { String::new() } }
fn int(v: &Sql) -> i64 { if let Sql::Integer(i) = v { *i } else { 0 } }
fn blob(v: &Sql) -> Vec<u8> {
    match v { Sql::Blob(b) => b.clone(), Sql::Text(s) => s.as_bytes().to_vec(), _ => Vec::new() }
}

fn columns(conn: &rusqlite::Connection, table: &str) -> Result<Vec<(String, String, bool, bool)>, String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{table}\")")).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)? != 0, r.get::<_, Option<String>>(4)?.is_some())))
        .map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

/// Reads every row of `table` as name → value maps (so newer or older schemas both work).
fn rows(conn: &rusqlite::Connection, table: &str) -> Result<Vec<std::collections::HashMap<String, Sql>>, String> {
    let names: Vec<String> = columns(conn, table)?.into_iter().map(|c| c.0).collect();
    if names.is_empty() { return Err(format!("no {table} table")) }
    let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\"")).map_err(|e| e.to_string())?;
    let n = stmt.column_count();
    let cols: Vec<String> = (0..n).map(|i| stmt.column_name(i).map(str::to_string).unwrap_or_default()).collect();
    let mapped = stmt.query_map([], |r| {
        let mut m = std::collections::HashMap::new();
        for (i, c) in cols.iter().enumerate() { m.insert(c.clone(), r.get::<_, Sql>(i)?); }
        Ok(m)
    }).map_err(|e| e.to_string())?;
    Ok(mapped.flatten().collect())
}

fn chromium_cookies(db: &Path, key: Option<&Key>, now: f64) -> Result<(Vec<Cookie>, usize), String> {
    util::with_db_copy(db, &["-journal", "-wal"], |copy| {
        let conn = util::open_copy(copy)?;
        // From version 24 the plain value starts with a 32-byte hash of the cookie's domain.
        let version: i64 = conn.query_row("SELECT value FROM meta WHERE key='version'", [], |r| r.get::<_, String>(0))
            .ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut out = Vec::new();
        let mut sealed = 0;
        for row in rows(&conn, "cookies")? {
            let get = |k: &str| row.get(k).cloned().unwrap_or(Sql::Null);
            // Partitioned (third-party, per-site) cookies stay behind.
            if !text(&get("top_frame_site_key")).is_empty() { continue }
            let persistent = int(&get("has_expires")) != 0 || int(&get("is_persistent")) != 0;
            let expires = if persistent { chromium_time_to_unix(int(&get("expires_utc"))).map(|s| s as f64) } else { None };
            if persistent && expires.is_none_or(|e| e <= now) { continue }
            let mut value = text(&get("value"));
            if value.is_empty() {
                match secrets::open(key, &blob(&get("encrypted_value"))) {
                    Opened::Plain(mut plain) => {
                        // The domain hash must be this cookie's: a value moved to another
                        // domain's row doesn't come.
                        if version >= 24 {
                            let bound = plain.len() >= 32 && plain[..32] == Sha256::digest(text(&get("host_key")).as_bytes())[..];
                            if !bound { plain.zeroize(); continue }
                            plain.drain(..32);
                        }
                        value = String::from_utf8_lossy(&plain).into_owned();
                        plain.zeroize();
                    }
                    Opened::AppBound | Opened::Unreadable => { sealed += 1; continue }
                }
            }
            let same_site = match int(&get("samesite")) { 0 => SameSite::None, 2 => SameSite::Strict, _ => SameSite::Lax };
            let secure = int(&get("is_secure")) != 0;
            out.push(Cookie {
                domain: text(&get("host_key")), name: text(&get("name")), value,
                path: Some(text(&get("path"))).filter(|p| !p.is_empty()).unwrap_or_else(|| "/".into()),
                expires, secure, http_only: int(&get("is_httponly")) != 0,
                // SameSite=None needs Secure; Chromium would refuse it otherwise.
                same_site: if same_site == SameSite::None && !secure { SameSite::Lax } else { same_site },
            });
        }
        Ok((out, sealed))
    })
}

fn chromium_logins(db: &Path, key: Option<&Key>) -> Result<(Vec<Login>, usize), String> {
    util::with_db_copy(db, &["-journal", "-wal"], |copy| {
        let conn = util::open_copy(copy)?;
        let mut out = Vec::new();
        let mut sealed = 0;
        for row in rows(&conn, "logins")? {
            let get = |k: &str| row.get(k).cloned().unwrap_or(Sql::Null);
            if int(&get("blacklisted_by_user")) != 0 { continue }
            let password = match secrets::open(key, &blob(&get("password_value"))) {
                Opened::Plain(mut p) => { let s = String::from_utf8_lossy(&p).into_owned(); p.zeroize(); s }
                Opened::AppBound | Opened::Unreadable => { sealed += 1; continue }
            };
            if password.is_empty() { continue }
            out.push(Login {
                origin_url: text(&get("origin_url")), action_url: text(&get("action_url")),
                signon_realm: text(&get("signon_realm")), username_element: text(&get("username_element")),
                username: text(&get("username_value")), password_element: text(&get("password_element")),
                password, submit_element: text(&get("submit_element")), display_name: text(&get("display_name")),
                scheme: int(&get("scheme")), password_type: int(&get("password_type")), times_used: int(&get("times_used")),
                date_created: int(&get("date_created")), date_last_used: int(&get("date_last_used")),
                date_password_modified: int(&get("date_password_modified")),
            });
        }
        Ok((out, sealed))
    })
}

fn firefox_cookies(profile: &Path) -> Result<Vec<Cookie>, String> {
    let db = profile.join("cookies.sqlite");
    if !db.is_file() { return Ok(Vec::new()) }
    let now = now_unix();
    util::with_db_copy(&db, &["-wal", "-journal"], |copy| {
        let conn = util::open_copy(copy)?;
        let mut out = Vec::new();
        for row in rows(&conn, "moz_cookies")? {
            let get = |k: &str| row.get(k).cloned().unwrap_or(Sql::Null);
            // Containers and partitioned cookies stay behind.
            if !text(&get("originAttributes")).is_empty() { continue }
            let raw = int(&get("expiry")) as f64;
            // Newer Firefox keeps milliseconds.
            let expires = if raw > 1e11 { raw / 1000.0 } else { raw };
            if expires <= now { continue }
            let secure = int(&get("isSecure")) != 0;
            let same_site = match int(&get("sameSite")) { 0 if secure => SameSite::None, 2 => SameSite::Strict, _ => SameSite::Lax };
            out.push(Cookie {
                domain: text(&get("host")), name: text(&get("name")), value: text(&get("value")),
                path: Some(text(&get("path"))).filter(|p| !p.is_empty()).unwrap_or_else(|| "/".into()),
                expires: Some(expires), secure, http_only: int(&get("isHttpOnly")) != 0, same_site,
            });
        }
        Ok(out)
    })
}

/// A Chromium extension id: 32 letters a to p.
pub fn valid_id(id: &str) -> bool { id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b)) }

/// The profile's record of its extensions (`extensions.settings` in `Secure Preferences` and
/// `Preferences`; the second's fields win, as Chromium merges them).
fn extension_settings(profile: &Path) -> serde_json::Map<String, serde_json::Value> {
    let mut all = serde_json::Map::new();
    for file in ["Secure Preferences", "Preferences"] {
        let Some(json) = fs::read_to_string(profile.join(file)).ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok()) else { continue };
        let Some(settings) = json.pointer("/extensions/settings").and_then(|v| v.as_object()) else { continue };
        for (id, fields) in settings {
            let Some(fields) = fields.as_object() else { continue };
            let entry = all.entry(id.clone()).or_insert_with(|| serde_json::Value::Object(Default::default()));
            if let Some(entry) = entry.as_object_mut() { for (k, v) in fields { entry.insert(k.clone(), v.clone()); } }
        }
    }
    all
}

/// On in its own browser: no reason to be off, not blocked.
fn enabled(fields: &serde_json::Value) -> bool {
    let off = |k: &str| fields.get(k).is_some_and(|v| match v {
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Number(n) => n.as_i64() != Some(0),
        _ => false,
    });
    fields.get("state").and_then(|v| v.as_i64()) != Some(0) && !off("disable_reasons") && !off("blacklist_state") && !off("blocklist_state")
}

/// The extensions a Chromium profile has on: each at the version the profile runs. Ones it turned
/// off, blocked or carries as part of the browser stay behind, as do folders it has no record of.
pub fn extensions(profile: &Path) -> Vec<Extension> {
    let root = profile.join("Extensions");
    let mut out = Vec::new();
    for (id, fields) in extension_settings(profile) {
        if !valid_id(&id) || !enabled(&fields) { continue }
        let location = fields.get("location").and_then(|v| v.as_i64()).unwrap_or(0);
        // 5 and 10: built into the browser.
        if matches!(location, 5 | 10) { continue }
        let Some(path) = fields.get("path").and_then(|v| v.as_str()).map(Path::new) else { continue };
        let dir = if path.is_absolute() {
            // 4: an unpacked extension the user loaded from a folder of their own.
            if location != 4 { continue }
            path.to_path_buf()
        } else {
            if path.components().any(|c| !matches!(c, Component::Normal(_))) { continue }
            root.join(path)
        };
        if !dir.join("manifest.json").is_file() { continue }
        let Some(name) = extension_name(&dir) else { continue };
        let unsupported = needs_unsupported(&dir);
        out.push(Extension { id, name, dir, unsupported });
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

fn needs_unsupported(dir: &Path) -> bool {
    let Some(manifest) = fs::read_to_string(dir.join("manifest.json")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok()) else { return true };
    manifest.get("permissions").and_then(|p| p.as_array())
        .is_some_and(|p| p.iter().filter_map(|v| v.as_str()).any(|p| UNSUPPORTED.contains(&p)))
}

/// The extension's name, resolving `__MSG_x__` from its default locale.
pub fn extension_name(dir: &Path) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(fs::read_to_string(dir.join("manifest.json")).ok()?.trim_start_matches('\u{feff}')).ok()?;
    let name = manifest.get("name")?.as_str()?.to_string();
    let Some(msg) = name.strip_prefix("__MSG_").and_then(|n| n.strip_suffix("__")) else { return Some(name) };
    let locale = manifest.get("default_locale").and_then(|v| v.as_str()).unwrap_or("en");
    let messages: serde_json::Value = serde_json::from_str(fs::read_to_string(dir.join("_locales").join(locale).join("messages.json")).ok()?.trim_start_matches('\u{feff}')).ok()?;
    let found = messages.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(msg))?;
    found.1.get("message")?.as_str().map(str::to_string)
}

/// Copies an extension into `<root>/<id>` as an unpacked extension (without the store's
/// signature folder, which unpacked extensions may not carry), and returns that folder. The copy
/// is made beside it first and only then takes the place of an older one, so a failed copy leaves
/// the older one working. The flag is false when the same copy was already there.
pub fn copy_extension(ext: &Extension, root: &Path) -> Result<(PathBuf, bool), String> {
    if !valid_id(&ext.id) { return Err(format!("{}: not an extension id", ext.id)) }
    let dest = root.join(&ext.id);
    let staged = root.join(format!("{}.importing", ext.id));
    let old = root.join(format!("{}.old", ext.id));
    let fail = |e: std::io::Error| format!("{}: {e}", ext.name);
    // The folder and the two above it (the version's, the id's) are the extension's own, not a
    // link to somewhere else.
    if ext.dir.ancestors().take(3).any(|p| is_link(p) != Some(false)) { return Err(format!("{}: its folder is a link, or couldn't be looked at", ext.name)) }
    // A replacement cut short last time (between its two renames) left only the older copy
    // aside: it comes back before anything else.
    if old.exists() {
        if dest.exists() { fs::remove_dir_all(&old).map_err(fail)?; } else { fs::rename(&old, &dest).map_err(fail)?; }
    }
    if staged.exists() { fs::remove_dir_all(&staged).map_err(fail)?; }
    // Already brought from this very folder: nothing to copy. Only for one the store installed
    // (in <id>/<version>, a new folder for each version); an unpacked one changes in place.
    let from = root.join(format!("{}.from", ext.id));
    let source = ext.dir.to_string_lossy();
    let versioned = ext.dir.parent().and_then(|p| p.file_name()).is_some_and(|n| n.eq_ignore_ascii_case(&ext.id));
    if versioned && dest.join("manifest.json").is_file() && fs::read_to_string(&from).is_ok_and(|f| f == source) { return Ok((dest, false)) }
    let copied = copy_tree(&ext.dir, &staged).map_err(fail).and_then(|()| {
        let manifest = fs::read(staged.join("manifest.json")).map_err(fail)?;
        let manifest = manifest.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&manifest);
        serde_json::from_slice::<serde_json::Value>(manifest).map(drop).map_err(|e| format!("{}: its manifest.json is unreadable: {e}", ext.name))
    });
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&staged);
        return Err(e);
    }
    // The older copy steps aside (not deleted) until the new one is in place, and comes back if
    // it can't be.
    let had = dest.exists();
    if had { fs::rename(&dest, &old).map_err(fail)?; }
    if let Err(e) = fs::rename(&staged, &dest) {
        let _ = fs::remove_dir_all(&staged);
        if had && let Err(back) = fs::rename(&old, &dest) {
            return Err(format!("{}: {e}; the older copy is kept in {} ({back})", ext.name, old.display()));
        }
        return Err(fail(e));
    }
    if had { let _ = fs::remove_dir_all(&old); }
    // Only spares a copy next time; without it the next import copies again.
    let _ = fs::write(&from, source.as_bytes());
    Ok((dest, true))
}

/// Whether a path is a symbolic link or junction (a reparse point), which could lead anywhere;
/// `None` when it can't be looked at.
fn is_link(p: &Path) -> Option<bool> {
    let meta = fs::symlink_metadata(p).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 { return Some(true) }
    }
    Some(meta.file_type().is_symlink())
}

/// Copies files and folders; links (which could lead out of the extension) stay behind.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "_metadata" { continue }
        let path = entry.path();
        if is_link(&path) != Some(false) { continue }
        let kind = entry.file_type()?;
        let target = to.join(&name);
        if kind.is_dir() { copy_tree(&path, &target)? } else if kind.is_file() { fs::copy(&path, target)?; }
    }
    Ok(())
}

/// Columns a Chromium password store must have for passwords to go in.
const LOGIN_COLUMNS: [&str; 5] = ["origin_url", "signon_realm", "username_value", "password_value", "date_created"];

/// SQLite's code for a UNIQUE constraint: the sign-in is already there.
const SQLITE_CONSTRAINT_UNIQUE: i32 = 2067;

/// Adds passwords to a Chromium `Login Data` database (the engine's own, while it isn't
/// running), sealed with that profile's key. Rows already there stay as they are. All or
/// nothing: any other failure leaves the store as it was. A copy of the store from before is kept
/// beside it (`Login Data.exo-backup`). Returns how many were added.
pub fn write_logins(login_db: &Path, key: &Key, logins: &[Login]) -> Result<usize, String> {
    let conn = rusqlite::Connection::open(login_db).map_err(|e| format!("{}: {e}", login_db.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(3)).map_err(|e| e.to_string())?;
    let cols = columns(&conn, "logins")?;
    if let Some(missing) = LOGIN_COLUMNS.iter().find(|c| !cols.iter().any(|(n, ..)| n == *c)) {
        return Err(format!("the engine's password store isn't one this version knows (no {missing})"));
    }
    // A consistent copy (what the write-ahead log holds too), made whole beside the backup and
    // only then put in its place: the previous backup stays until the new one is complete.
    let backup = login_db.with_file_name("Login Data.exo-backup");
    let fresh = login_db.with_file_name("Login Data.exo-backup.tmp");
    let _ = fs::remove_file(&fresh);
    conn.execute("VACUUM INTO ?1", [fresh.to_string_lossy().as_ref()]).map_err(|e| format!("the password store couldn't be backed up first: {e}"))?;
    fs::rename(&fresh, &backup).map_err(|e| format!("{}: {e}", backup.display()))?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut added = 0;
    for login in logins {
        let mut names = Vec::new();
        let mut values: Vec<Sql> = Vec::new();
        for (name, ty, not_null, has_default) in &cols {
            let v = match name.as_str() {
                "id" => continue,
                "origin_url" => Sql::Text(login.origin_url.clone()),
                "action_url" => Sql::Text(login.action_url.clone()),
                "signon_realm" => Sql::Text(login.signon_realm.clone()),
                "username_element" => Sql::Text(login.username_element.clone()),
                "username_value" => Sql::Text(login.username.clone()),
                "password_element" => Sql::Text(login.password_element.clone()),
                "password_value" => Sql::Blob(secrets::seal(key, login.password.as_bytes())),
                "submit_element" => Sql::Text(login.submit_element.clone()),
                "display_name" => Sql::Text(login.display_name.clone()),
                "scheme" => Sql::Integer(login.scheme),
                "password_type" => Sql::Integer(login.password_type),
                "times_used" => Sql::Integer(login.times_used),
                "date_created" => Sql::Integer(login.date_created),
                "date_last_used" => Sql::Integer(login.date_last_used),
                "date_password_modified" => Sql::Integer(login.date_password_modified),
                _ if *not_null && !*has_default => {
                    let ty = ty.to_ascii_uppercase();
                    if ty.contains("INT") { Sql::Integer(0) } else if ty.contains("BLOB") { Sql::Blob(Vec::new()) } else { Sql::Text(String::new()) }
                }
                _ => continue,
            };
            names.push(format!("\"{name}\""));
            values.push(v);
        }
        let marks = vec!["?"; names.len()].join(",");
        let sql = format!("INSERT OR IGNORE INTO logins ({}) VALUES ({marks})", names.join(","));
        match tx.execute(&sql.replacen("INSERT OR IGNORE", "INSERT", 1), rusqlite::params_from_iter(values.iter())) {
            Ok(n) => added += n,
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.extended_code.get() == SQLITE_CONSTRAINT_UNIQUE => {}
            Err(e) => return Err(e.to_string()),
        }
        for v in &mut values { if let Sql::Blob(b) = v { b.zeroize(); } }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(user: &str) -> Login {
        Login {
            origin_url: "https://site.test/login".into(), action_url: "https://site.test/login".into(),
            signon_realm: "https://site.test/".into(), username_element: "user".into(), username: user.into(),
            password_element: "pass".into(), password: "pw-".to_string() + user, submit_element: String::new(),
            display_name: String::new(), scheme: 0, password_type: 0, times_used: 1,
            date_created: 13_344_473_600_000_000, date_last_used: 0, date_password_modified: 0,
        }
    }

    #[test]
    fn only_extensions_on_in_their_browser_come_at_the_version_it_runs() {
        let profile = std::env::temp_dir().join(format!("exo-ext-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&profile);
        let id = |c: char| c.to_string().repeat(32);
        let manifest = |name: &str, perms: &str| format!(r#"{{"name":"{name}","manifest_version":3,"version":"1.0","permissions":{perms},"optional_permissions":["nativeMessaging"]}}"#);
        // a: on, two versions on disk, the profile runs 10.0 (which sorts before 9.0 as text).
        for (c, version, perms) in [('a', "9.0_0", r#"["storage"]"#), ('a', "10.0_0", r#"["storage"]"#), ('b', "1.0_0", r#"["debugger"]"#),
            ('c', "1.0_0", "[]"), ('d', "1.0_0", "[]"), ('e', "1.0_0", "[]")] {
            let dir = profile.join("Extensions").join(id(c)).join(version);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("manifest.json"), manifest(&format!("Ext {c} {version}"), perms)).unwrap();
        }
        // e has no record in the profile at all.
        let secure = format!(r#"{{"extensions":{{"settings":{{
            "{a}":{{"location":1,"path":"{a}\\10.0_0","disable_reasons":[]}},
            "{b}":{{"location":1,"path":"{b}\\1.0_0"}},
            "{c}":{{"location":1,"path":"{c}\\1.0_0","disable_reasons":[1]}},
            "{d}":{{"location":5,"path":"{d}\\1.0_0"}},
            "../escape":{{"location":1,"path":"..\\x"}}}}}}}}"#, a = id('a'), b = id('b'), c = id('c'), d = id('d'));
        fs::write(profile.join("Secure Preferences"), secure).unwrap();
        // Preferences can turn one off too.
        fs::write(profile.join("Preferences"), format!(r#"{{"extensions":{{"settings":{{"{b}":{{"state":1}}}}}}}}"#, b = id('b'))).unwrap();
        let found = extensions(&profile);
        let ids: Vec<&str> = found.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, [id('a').as_str(), id('b').as_str()], "{found:?}");
        assert_eq!(found[0].name, "Ext a 10.0_0");
        assert!(!found[0].unsupported, "optional permissions don't count");
        assert!(found[1].unsupported);
        // Copied under its id, replacing an older copy whole.
        let into = profile.join("Copied");
        fs::create_dir_all(into.join(id('a')).join("stale")).unwrap();
        let (dest, fresh) = copy_extension(&found[0], &into).unwrap();
        assert_eq!(dest, into.join(id('a')));
        assert!(fresh && dest.join("manifest.json").is_file() && !dest.join("stale").exists());
        // The same version again is left as it is; another version is copied over it.
        fs::write(dest.join("mark"), "").unwrap();
        assert_eq!(copy_extension(&found[0], &into).unwrap(), (dest.clone(), false));
        assert!(dest.join("mark").exists());
        let older = Extension { dir: profile.join("Extensions").join(id('a')).join("9.0_0"), ..found[0].clone() };
        assert_eq!(copy_extension(&older, &into).unwrap(), (dest.clone(), true));
        assert!(!dest.join("mark").exists());
        // An unpacked one (not in <id>/<version>) is copied every time: it can change in place.
        let loose = profile.join("loose");
        fs::create_dir_all(&loose).unwrap();
        fs::copy(found[0].dir.join("manifest.json"), loose.join("manifest.json")).unwrap();
        let unpacked = Extension { dir: loose, ..found[0].clone() };
        assert!(copy_extension(&unpacked, &into).unwrap().1);
        assert!(copy_extension(&unpacked, &into).unwrap().1);
        let bad = Extension { id: "..".into(), name: "x".into(), dir: found[0].dir.clone(), unsupported: false };
        assert!(copy_extension(&bad, &into).is_err());
        let _ = fs::remove_dir_all(&profile);
    }

    #[test]
    fn passwords_written_read_back_with_the_same_key() {
        let dir = std::env::temp_dir().join(format!("exo-signins-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("Login Data");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE logins (origin_url VARCHAR NOT NULL, action_url VARCHAR, username_element VARCHAR, username_value VARCHAR, password_element VARCHAR, password_value BLOB, submit_element VARCHAR, signon_realm VARCHAR NOT NULL, date_created INTEGER NOT NULL, blacklisted_by_user INTEGER NOT NULL, scheme INTEGER NOT NULL, password_type INTEGER, times_used INTEGER, form_data BLOB, display_name VARCHAR, icon_url VARCHAR, federation_url VARCHAR, skip_zero_click INTEGER, generation_upload_status INTEGER, possible_username_pairs BLOB, id INTEGER PRIMARY KEY AUTOINCREMENT, date_last_used INTEGER NOT NULL DEFAULT 0, moving_blocked_for BLOB, date_password_modified INTEGER NOT NULL DEFAULT 0, sender_email VARCHAR, UNIQUE (origin_url, username_element, username_value, password_element, signon_realm));
            CREATE TABLE meta (key LONGVARCHAR NOT NULL UNIQUE PRIMARY KEY, value LONGVARCHAR);").unwrap();
        drop(conn);
        let key = secrets::Key::from_bytes([3; 32]);
        assert_eq!(write_logins(&db, &key, &[login("a"), login("b")]).unwrap(), 2);
        // A second import of the same sign-in adds nothing.
        assert_eq!(write_logins(&db, &key, &[login("a")]).unwrap(), 0);
        let (back, sealed) = chromium_logins(&db, Some(&key)).unwrap();
        assert_eq!(sealed, 0);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].password, "pw-a");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cookies_open_and_keep_their_attributes() {
        let dir = std::env::temp_dir().join(format!("exo-cookies-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("Cookies");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE meta (key LONGVARCHAR NOT NULL UNIQUE PRIMARY KEY, value LONGVARCHAR); INSERT INTO meta VALUES ('version','24');
            CREATE TABLE cookies (creation_utc INTEGER, host_key TEXT, top_frame_site_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INTEGER, is_secure INTEGER, is_httponly INTEGER, has_expires INTEGER, is_persistent INTEGER, samesite INTEGER);").unwrap();
        let key = secrets::Key::from_bytes([5; 32]);
        let mut plain = Sha256::digest(b".site.test").to_vec();
        plain.extend_from_slice(b"token");
        // Bound to another domain: stays behind.
        let mut moved = Sha256::digest(b".other.test").to_vec();
        moved.extend_from_slice(b"token");
        let far = (11_644_473_600_i64 + 4_000_000_000) * 1_000_000;
        let past = (11_644_473_600_i64 + 1_000) * 1_000_000;
        conn.execute("INSERT INTO cookies VALUES (0, '.site.test', '', 'sid', '', ?1, '/', ?2, 1, 1, 1, 1, 0)", rusqlite::params![secrets::seal(&key, &plain), far]).unwrap();
        conn.execute("INSERT INTO cookies VALUES (0, '.site.test', '', 'moved', '', ?1, '/', ?2, 1, 1, 1, 1, 0)", rusqlite::params![secrets::seal(&key, &moved), far]).unwrap();
        conn.execute("INSERT INTO cookies VALUES (0, '.site.test', '', 'short', '', ?1, '/', ?2, 1, 1, 1, 1, 0)", rusqlite::params![secrets::seal(&key, b"tok"), far]).unwrap();
        conn.execute("INSERT INTO cookies VALUES (0, 'old.test', '', 'gone', 'x', x'', '/', ?1, 0, 0, 1, 1, 1)", rusqlite::params![past]).unwrap();
        conn.execute("INSERT INTO cookies VALUES (0, 'part.test', 'https://other.test', 'p', 'x', x'', '/', ?1, 1, 0, 1, 1, 0)", rusqlite::params![far]).unwrap();
        conn.execute("INSERT INTO cookies VALUES (0, 'chrome.test', '', 'v20', '', x'7632300000000000000000000000000000000000000000000000000000000000', '/', ?1, 1, 0, 1, 1, 1)", rusqlite::params![far]).unwrap();
        drop(conn);
        let (cookies, sealed) = chromium_cookies(&db, Some(&key), now_unix()).unwrap();
        assert_eq!(sealed, 1);
        assert_eq!(cookies.len(), 1);
        let c = &cookies[0];
        assert_eq!((c.domain.as_str(), c.name.as_str(), c.value.as_str()), (".site.test", "sid", "token"));
        assert!(c.secure && c.http_only && c.same_site == SameSite::None && c.expires.is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
