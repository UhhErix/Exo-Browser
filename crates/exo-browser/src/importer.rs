//! Bringing everything over from another browser in one go: bookmarks, history, Arc's spaces,
//! sign-ins (its cookies), saved passwords and extensions. Read on a thread of its own and added
//! on the UI thread. Passwords go into the engine's own store before it starts (WebView2 has no
//! way to add them while it runs), so until the next start they wait on disk sealed for this
//! Windows user.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use exo_import::signins::{self, Login};
use exo_import::{ArcSpace, Bookmark, Browser, Item, Source, Visit};

use crate::model::{State, Tab};

/// History from another browser, at most this many pages (most visited first).
const HISTORY_LIMIT: usize = 20_000;

#[derive(Default)]
pub struct Importer {
    pub sources: Vec<Source>,
    /// The source being read.
    pub busy: Option<usize>,
    pub done: Arc<Mutex<Option<Result<Haul, String>>>>,
    /// What the last import brought, per source (by its profile folder: the list's order can
    /// change when it is looked for again).
    pub reports: Vec<(PathBuf, String)>,
    /// Sources that were open and kept their sign-ins to themselves at the last import.
    pub held: Vec<PathBuf>,
    /// Site data was cleared while the current import was reading: its cookies and history don't
    /// come in. Shared with the import's thread, which then keeps no cookies on disk.
    pub cleared: Arc<std::sync::atomic::AtomicBool>,
    /// Other browsers looked for on a thread of their own, waiting to become `sources`.
    pub found: Arc<Mutex<Option<Vec<Source>>>>,
    /// True while a background browser scan is running.
    pub scanning: bool,
    /// The running import was the start page's offer.
    pub offered: bool,
}

pub struct Haul {
    pub from: String,
    pub browser: Browser,
    pub bookmarks: Vec<Bookmark>,
    pub visits: Vec<Visit>,
    pub arc: Vec<ArcSpace>,
    pub cookies: Vec<signins::Cookie>,
    /// Passwords now waiting for the next start (read and sealed on the import's thread).
    pub passwords: usize,
    /// Extensions in this browser's data folder, each with whether this import copied it anew.
    pub extensions: Vec<(PathBuf, bool)>,
    /// Sign-ins and passwords sealed to the other browser.
    pub sealed: usize,
    /// What couldn't come, in a few words each.
    pub problems: Vec<String>,
    /// The browser was open and kept its sign-ins and passwords to itself.
    pub held: bool,
    /// The programs closed for a moment, when they didn't come back.
    pub not_reopened: bool,
}

/// Extensions Chrome installs by itself (Docs offline, Web Store payments, the Google apps).
const BUILT_IN: [&str; 8] = [
    "ghbmnnjooekpmoecnnnilnnbdlolhkhi", "nmmhkkegccagdldgiimedpiccmgmieda", "pjkljhegncpnkpknbcohdijeoejaedia",
    "apdfllckaahabafndbhieahigkjlhalf", "blpcfgokakmgnkcojhhkbfbldkacnbeo", "aohghmighlieiainnegkcijnfilokake",
    "felcaaldnbdncclmgdcncolpebgiejap", "aapocclcgogkmnckokdopfmhonfmgoek",
];

/// Passwords waiting for the next start, sealed for this Windows user.
const PENDING_LOGINS: &str = "pending-logins.bin";
/// Cookies not yet in the engine, sealed for this Windows user: a restart (or a quit) before
/// they are all added doesn't lose them.
const PENDING_COOKIES: &str = "pending-cookies.bin";

pub fn browser_name(b: &Browser) -> &'static str {
    match b {
        Browser::Chrome => "Chrome",
        Browser::Edge => "Edge",
        Browser::Brave => "Brave",
        Browser::Vivaldi => "Vivaldi",
        Browser::Opera => "Opera",
        Browser::OperaGx => "Opera GX",
        Browser::Helium => "Helium",
        Browser::Arc => "Arc",
        Browser::Chromium => "Chromium",
        Browser::Firefox => "Firefox",
        Browser::Zen => "Zen",
        Browser::Floorp => "Floorp",
        Browser::LibreWolf => "LibreWolf",
    }
}

/// What an import from this browser brings, before it runs.
pub fn brings(b: &Browser) -> &'static str {
    match b {
        Browser::Firefox | Browser::Zen | Browser::Floorp | Browser::LibreWolf =>
            "Bookmarks, history and sign-ins. Passwords and add-ons are excluded.",
        Browser::Arc => "Spaces, pins, bookmark folders, history, sign-ins, passwords and extensions.",
        _ => "Bookmarks, history, sign-ins, passwords and extensions.",
    }
}

/// A profile's name as shown: the browser's alone unless it has others here (Chromium calls a
/// lone profile "Your Chrome" or "Person 1").
pub fn shown_label(src: &Source, all: &[Source]) -> String {
    if all.iter().filter(|other| other.browser == src.browser).count() > 1 { source_label(src) } else { browser_name(&src.browser).to_string() }
}

pub fn source_label(src: &Source) -> String {
    let name = browser_name(&src.browser);
    if src.profile_name.is_empty() || src.profile_name == "Default" { name.to_string() } else { format!("{name} · {}", src.profile_name) }
}

impl Importer {
    /// The browsers on this PC, the one used last first.
    pub fn detect(&mut self) {
        if self.busy.is_none() { self.sources = exo_import::by_last_use(exo_import::detect_default()); }
    }

    /// The same, off the UI thread (a start whose page may offer the one used last, or Import panel).
    pub fn detect_soon(&mut self, wake: Option<rune::Waker>) {
        if self.scanning || self.busy.is_some() { return }
        self.scanning = true;
        let found = self.found.clone();
        std::thread::spawn(move || {
            let sources = exo_import::by_last_use(exo_import::detect_default());
            *found.lock().unwrap_or_else(|e| e.into_inner()) = Some(sources);
            if let Some(w) = wake { w(); }
        });
    }

    pub fn start(&mut self, index: usize, wake: Option<rune::Waker>) { self.run(index, false, wake) }

    /// Closes the other browser for a moment (Windows asks it, as before an update), reads its
    /// sign-ins and passwords, and reopens it as it was.
    pub fn start_sign_ins(&mut self, index: usize, wake: Option<rune::Waker>) { self.run(index, true, wake) }

    fn run(&mut self, index: usize, close_first: bool, wake: Option<rune::Waker>) {
        if self.busy.is_some() { return }
        let Some(src) = self.sources.get(index).cloned() else { return };
        self.busy = Some(index);
        // A fresh flag each time: one set for an earlier import doesn't reach this one.
        self.cleared = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cleared = self.cleared.clone();
        let done = self.done.clone();
        let data = crate::session::data_dir();
        // The clears so far: the cookies it keeps on disk belong to this count, and a clear
        // after it makes them stale (never put back).
        let count = clears(&data);
        // Counted from now: this app doesn't quit or restart while the other browser may be closed.
        let busy = close_first.then(exo_import::held::Busy::new);
        std::thread::spawn(move || {
            let _busy = busy;
            let haul = if close_first { read_sign_ins(&src, &data, &cleared, count) } else { read(&src, &data, &cleared, count) };
            *done.lock().unwrap_or_else(|e| e.into_inner()) = Some(haul);
            if let Some(w) = wake { w(); }
        });
    }
}

fn read(src: &Source, data: &Path, cleared: &std::sync::atomic::AtomicBool, count: Option<u64>) -> Result<Haul, String> {
    let bookmarks = exo_import::bookmarks(src);
    let visits = exo_import::history(src, HISTORY_LIMIT);
    let mut found = signins::read(src);
    let arc = if src.browser == Browser::Arc {
        exo_import::arc_sidebar(src).unwrap_or_else(|e| {
            eprintln!("exo-browser: Arc sidebar: {e}");
            found.problems.push("Arc sidebar (couldn't read spaces and pins)".into());
            Vec::new()
        })
    } else { Vec::new() };
    let nothing = found.cookies.is_empty() && found.logins.is_empty() && found.extensions.is_empty() && !found.held;
    if let (Err(b), Err(h), true, true) = (&bookmarks, &visits, arc.is_empty(), nothing) {
        let mut problems = found.problems.clone();
        problems.insert(0, format!("bookmarks: {b}; history: {h}"));
        return Err(format!("Nothing could be read ({}).", problems.join("; ")));
    }
    let mut haul = keep_sign_ins(src, data, found, cleared, count);
    haul.bookmarks = bookmarks.unwrap_or_default();
    for space in &arc {
        folder_bookmarks(&space.pinned, &mut vec![space.title.clone()], &mut haul.bookmarks);
    }
    haul.visits = visits.unwrap_or_default();
    haul.arc = arc;
    Ok(haul)
}

/// The program files a browser runs as (Helium's is chrome.exe).
fn program_names(b: &Browser) -> &'static [&'static str] {
    match b {
        Browser::Chrome | Browser::Chromium => &["chrome.exe"],
        Browser::Helium => &["chrome.exe", "helium.exe"],
        Browser::Edge => &["msedge.exe"],
        Browser::Brave => &["brave.exe"],
        Browser::Vivaldi => &["vivaldi.exe"],
        Browser::Opera | Browser::OperaGx => &["opera.exe"],
        Browser::Arc => &["arc.exe"],
        Browser::Firefox => &["firefox.exe"],
        Browser::Zen => &["zen.exe"],
        Browser::Floorp => &["floorp.exe"],
        Browser::LibreWolf => &["librewolf.exe"],
    }
}

/// How long the other browser may stay closed while its sign-ins are read.
const READ_WHILE_PAUSED: std::time::Duration = std::time::Duration::from_secs(30);

/// The sign-ins alone, with the other browser closed for a moment and reopened after (also when
/// reading fails: `Paused` reopens it when dropped).
fn read_sign_ins(src: &Source, data: &Path, cleared: &std::sync::atomic::AtomicBool, count: Option<u64>) -> Result<Haul, String> {
    let name = browser_name(&src.browser);
    // A Chromium browser comes back on the same profile, with its last session's tabs.
    // Firefox and its kin, on the profile folder itself. Opera's data folder is the profile
    // (no profile folder to name).
    let args = match src.browser {
        Browser::Firefox | Browser::Zen | Browser::Floorp | Browser::LibreWolf => vec!["-profile".to_string(), src.profile_dir.to_string_lossy().into_owned()],
        Browser::Opera | Browser::OperaGx => vec!["--restore-last-session".to_string()],
        _ => {
            let profile = src.profile_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut args = vec!["--restore-last-session".to_string()];
            if !profile.is_empty() { args.push(format!("--profile-directory={profile}")); }
            args
        }
    };
    let paused = exo_import::held::pause(&signins::files(src), program_names(&src.browser), args, std::time::Duration::from_secs(15))
        .map_err(|e| format!("{name} couldn't be closed for a moment: {e}. Close {name} and import again."))?;
    // Windows gives the program a moment to finish closing. The read runs on its own thread so
    // that, should the disk stall, the other browser comes back after a while all the same.
    let (tx, rx) = std::sync::mpsc::channel();
    let (reader, waits) = (src.clone(), paused.is_some());
    std::thread::spawn(move || {
        let found = (0..20).find_map(|_| {
            let found = signins::read(&reader);
            if found.held && waits { std::thread::sleep(std::time::Duration::from_millis(250)); None } else { Some(found) }
        }).unwrap_or_else(|| signins::read(&reader));
        let _ = tx.send(found);
    });
    let (found, reopened) = match rx.recv_timeout(READ_WHILE_PAUSED) {
        Ok(found) => (found, paused.map_or(Ok(()), |p| p.resume())),
        Err(_) => {
            let reopened = paused.map_or(Ok(()), |p| p.resume());
            (rx.recv().map_err(|_| format!("reading {name}'s sign-ins stopped short"))?, reopened)
        }
    };
    let mut haul = keep_sign_ins(src, data, found, cleared, count);
    if let Err(e) = reopened { eprintln!("exo-browser: import: {e}"); haul.not_reopened = true; }
    Ok(haul)
}

/// Copies of imported extensions taken out of Settings since: the engine let them go at this
/// start, so their folders go too (on a thread; a half-made copy is left to the next import).
pub fn forget_removed_extensions(data: &Path, kept: Vec<std::path::PathBuf>) {
    let root = data.join("Extensions");
    if !root.is_dir() { return }
    std::thread::spawn(move || {
        let Ok(entries) = std::fs::read_dir(&root) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
            // Only a copy an import made: an extension's id (32 letters a to p) with the note of
            // where it came from beside it; not a staged or set-aside copy, a link, or anything else.
            let id = name.len() == 32 && name.bytes().all(|b| (b'a'..=b'p').contains(&b));
            if !id || !entry.file_type().is_ok_and(|t| t.is_dir()) || !root.join(format!("{name}.from")).is_file() { continue }
            // Kept by any spelling of its path (case, slashes, a verbatim prefix, ".", a link or
            // short name to it), or by name: a copy any kept path ends in is never deleted. One
            // whose real path can't be found is left, and so is every one while a kept path that
            // doesn't match by its spelling can't be resolved (it may be an alias of this one).
            let Some(folder) = real_key(&path) else { continue };
            let tail = format!("\\extensions\\{}", name.to_lowercase());
            let matches = |k: &String| k == &folder || k.starts_with(&format!("{folder}\\")) || k.ends_with(&tail) || k.contains(&format!("{tail}\\"));
            let mut unsure = false;
            let held = kept.iter().any(|k| matches(&path_key(k)) || match real_key(k) { Some(r) => matches(&r), None => { unsure = true; false } });
            if held || unsure { continue }
            if let Err(e) = std::fs::remove_dir_all(&path) { eprintln!("exo-browser: removed extension {name} not deleted: {e}"); continue }
            let _ = std::fs::remove_file(root.join(format!("{name}.from")));
        }
    });
}

/// A path as Windows matches it: lowercase, its parts alone (no verbatim prefix, "." or "..",
/// doubled or trailing separators).
fn path_key(path: &Path) -> String {
    use std::path::{Component, Prefix};
    let mut parts: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => parts.push(match p.kind() {
                Prefix::VerbatimDisk(d) | Prefix::Disk(d) => format!("{}:", char::from(d).to_ascii_lowercase()),
                _ => p.as_os_str().to_string_lossy().to_lowercase(),
            }),
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => { if parts.len() > 1 { parts.pop(); } }
            Component::Normal(n) => parts.push(n.to_string_lossy().to_lowercase()),
        }
    }
    parts.join("\\")
}

/// The real path's key when it can be found (links, short names and aliases resolved).
fn real_key(path: &Path) -> Option<String> { std::fs::canonicalize(path).ok().map(|p| path_key(&p)) }

/// Copies the extensions and keeps the passwords from what was read; the rest of the haul is
/// left empty for the caller.
fn keep_sign_ins(src: &Source, data: &Path, mut found: signins::SignIns, cleared: &std::sync::atomic::AtomicBool, count: Option<u64>) -> Haul {
    let mut problems = std::mem::take(&mut found.problems);
    let mut extensions = Vec::new();
    let root = data.join("Extensions");
    for ext in found.extensions.iter().filter(|e| !e.unsupported && !BUILT_IN.contains(&e.id.as_str())) {
        match std::fs::create_dir_all(&root).map_err(|e| e.to_string()).and_then(|()| signins::copy_extension(ext, &root)) {
            Ok(copied) => extensions.push(copied),
            Err(e) => problems.push(format!("extension {e}")),
        }
    }
    let mut passwords = 0;
    if !found.logins.is_empty() {
        match stash_logins(data, &found.logins) {
            Ok(added) => passwords = added,
            Err(e) => problems.push(format!("passwords: {e}")),
        }
    }
    // Site data cleared meanwhile: no cookies on disk (looked at again once written, as the
    // clear may have come in between).
    use std::sync::atomic::Ordering::SeqCst;
    if !found.cookies.is_empty() && !cleared.load(SeqCst) {
        // With the clears not known, nothing is kept on disk (it couldn't be told stale later).
        let kept = count.ok_or_else(|| "the count of clears couldn't be read".to_string()).and_then(|n| stash_cookies(data, &found.cookies, n));
        if let Err(e) = kept {
            // They still go in now; only a restart before they're all in would lose the rest.
            eprintln!("exo-browser: import: cookies not kept on disk: {e}");
        }
        if cleared.load(SeqCst) { forget_pending_cookies(data); }
    }
    Haul {
        from: source_label(src), browser: src.browser.clone(),
        bookmarks: Vec::new(), visits: Vec::new(), arc: Vec::new(),
        cookies: std::mem::take(&mut found.cookies), passwords, extensions, sealed: found.sealed, problems,
        held: found.held, not_reopened: false,
    }
}

fn engine_cookie(c: &signins::Cookie) -> exo_webview::Cookie {
    exo_webview::Cookie {
        domain: c.domain.clone(), name: c.name.clone(), value: c.value.clone(), path: c.path.clone(),
        expires: c.expires, secure: c.secure, http_only: c.http_only,
        same_site: match c.same_site {
            signins::SameSite::None => exo_webview::SameSite::None,
            signins::SameSite::Lax => exo_webview::SameSite::Lax,
            signins::SameSite::Strict => exo_webview::SameSite::Strict,
        },
    }
}

/// A saved password's identity in Chromium's store (its unique key).
fn login_key(l: &Login) -> (String, String, String, String, String) {
    (l.origin_url.clone(), l.username_element.clone(), l.username.clone(), l.password_element.clone(), l.signon_realm.clone())
}

/// Keeps passwords for the next start, with any already waiting; how many are new. Waiting ones
/// that can't be opened are left as they are (and these not kept) rather than written over.
fn stash_logins(data: &Path, logins: &[Login]) -> Result<usize, String> {
    let file = data.join(PENDING_LOGINS);
    let mut all: Vec<Login> = read_sealed(&file, "passwords")?;
    let mut have: HashSet<_> = all.iter().map(login_key).collect();
    let before = all.len();
    for l in logins {
        if have.insert(login_key(l)) { all.push(l.clone()); }
    }
    let added = all.len() - before;
    if added > 0 { write_sealed(&file, &all)?; }
    Ok(added)
}

/// Imported cookies kept on disk until they are in the engine, with the count of clears they
/// came after: a clear since makes them stale.
#[derive(serde::Serialize, serde::Deserialize)]
struct WaitingCookies { clears: u64, cookies: Vec<signins::Cookie> }

/// Keeps cookies until they are in the engine, with any already waiting from the same count of
/// clears (a newer one with the same domain, name and path replaces the older; ones from before
/// a clear are dropped, never merged in).
fn stash_cookies(data: &Path, cookies: &[signins::Cookie], count: u64) -> Result<(), String> {
    let file = data.join(PENDING_COOKIES);
    let mut all = match read_waiting(data)? { Some(w) if w.clears == count => w.cookies, _ => Vec::new() };
    let fresh: HashSet<(&str, &str, &str)> = cookies.iter().map(|c| (c.domain.as_str(), c.name.as_str(), c.path.as_str())).collect();
    all.retain(|c| !fresh.contains(&(c.domain.as_str(), c.name.as_str(), c.path.as_str())));
    all.extend(cookies.iter().cloned());
    write_sealed(&file, &WaitingCookies { clears: count, cookies: all })
}

/// The cookies waiting on disk, if there are any. A list from before counts came in belongs to
/// no clear (count 0) only with none owed or counted since; else it is stale.
fn read_waiting(data: &Path) -> Result<Option<WaitingCookies>, String> {
    use zeroize::Zeroize;
    let file = &data.join(PENDING_COOKIES);
    let sealed = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let mut plain = exo_import::secrets::unprotect(&sealed).ok_or("the cookies waiting couldn't be opened by this Windows user")?;
    // Stale too once a clear has been counted (the count may be written while a list from before
    // it waits).
    let legacy = if matches!(read_owed_clear(data), Ok(None)) && counted(data) == Some(0) { 0 } else { u64::MAX };
    let read = serde_json::from_slice::<WaitingCookies>(&plain).or_else(|_| serde_json::from_slice::<Vec<signins::Cookie>>(&plain).map(|cookies| WaitingCookies { clears: legacy, cookies }))
        .map_err(|e| format!("the cookies waiting are unreadable: {e}"));
    plain.zeroize();
    read.map(Some)
}

/// How many clears of site data there have been (0 before the first): the higher of the count
/// kept and the one an owed clear's note carries (its count may not have been written). None
/// when either can't be read.
pub fn clears(data: &Path) -> Option<u64> {
    let kept = counted(data)?;
    let owed = read_owed_clear(data).ok()?.map_or(0, |o| o.clears);
    Some(kept.max(owed))
}

/// The count of clears as written in its own file.
fn counted(data: &Path) -> Option<u64> {
    match std::fs::read_to_string(data.join(CLEARS)) {
        Ok(text) => text.trim().parse().ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    }
}

/// Writes the count of clears: beside its file, then put in its place.
fn write_count(data: &Path, n: u64) -> bool {
    let tmp = data.join("clears.txt.tmp");
    match std::fs::write(&tmp, n.to_string()).and_then(|()| std::fs::rename(&tmp, data.join(CLEARS))) {
        Ok(()) => true,
        Err(e) => { eprintln!("exo-browser: clear not counted: {e}"); false }
    }
}

/// Counts a clear: imported cookies kept on disk before it are stale from now. A count that
/// couldn't be read is passed by the time (seconds), so it still goes up. The new count (the
/// owed clear's note carries it too, so it holds even if this write failed).
pub fn count_clear(data: &Path) -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let next = clears(data).map_or(now, |n| n + 1);
    write_count(data, next);
    next
}

/// Seals `items` for this Windows user into `file`: written beside it, then put in its place,
/// never a half-written file.
fn write_sealed<T: serde::Serialize>(file: &Path, items: &T) -> Result<(), String> {
    use zeroize::Zeroize;
    let mut plain = serde_json::to_vec(items).map_err(|e| e.to_string())?;
    let sealed = exo_import::secrets::protect(&plain);
    plain.zeroize();
    let sealed = sealed.ok_or("they couldn't be sealed for this Windows user")?;
    let tmp = file.with_extension("bin.tmp");
    std::fs::write(&tmp, sealed).and_then(|()| std::fs::rename(&tmp, file)).map_err(|e| format!("{}: {e}", file.display()))
}

/// What waits in `file`; nothing when there is no file. An error when there is one that can't be
/// opened.
fn read_sealed<T: serde::de::DeserializeOwned>(file: &Path, what: &str) -> Result<Vec<T>, String> {
    use zeroize::Zeroize;
    let sealed = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let mut plain = exo_import::secrets::unprotect(&sealed).ok_or_else(|| format!("the {what} waiting couldn't be opened by this Windows user"))?;
    let items = serde_json::from_slice(&plain).map_err(|e| format!("the {what} waiting are unreadable: {e}"));
    plain.zeroize();
    items
}

/// The cookies an import left waiting (a restart, or the engine going, came before they were all
/// in): only ones kept since the last clear. Stale ones are deleted; with the count of clears
/// unknown they are left on disk unused. One that can't be opened is set aside (`.unreadable`).
pub fn pending_cookies(data: &Path) -> Vec<exo_webview::Cookie> {
    let file = data.join(PENDING_COOKIES);
    match read_waiting(data) {
        Ok(None) => Vec::new(),
        Ok(Some(w)) => match clears(data) {
            Some(n) if n == w.clears => w.cookies.iter().map(engine_cookie).collect(),
            Some(_) => { forget_pending_cookies(data); Vec::new() }
            None => Vec::new(),
        },
        Err(e) => {
            eprintln!("exo-browser: imported cookies not added: {e}");
            let _ = std::fs::rename(&file, file.with_extension("bin.unreadable"));
            Vec::new()
        }
    }
}

/// Forgets the cookies waiting on disk; false when the file is there and couldn't be removed.
pub fn forget_pending_cookies(data: &Path) -> bool {
    match std::fs::remove_file(data.join(PENDING_COOKIES)) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => { eprintln!("exo-browser: imported cookies' file not removed: {e}"); false }
    }
}

/// A clear of site data that waits for the engine's first page, kept on disk so a quit before
/// then doesn't lose it.
const PENDING_CLEAR: &str = "pending-clear.json";

/// The count of clears of site data (see `clears`).
const CLEARS: &str = "clears.txt";

/// Remembers a clear until the engine has done it (`since` unix seconds, or all), so a quit
/// before then doesn't lose it, with the count of clears it made (`count`). One already owed
/// and wider is kept.
pub fn remember_clear(data: &Path, since: Option<i64>, count: u64) {
    let owed = read_owed_clear(data).ok().flatten();
    // A clear already done (its count not yet written on its own) isn't asked for again.
    let since = wider(owed.filter(|o| !o.done).map(|o| o.since), since);
    let count = owed.map_or(count, |o| o.clears.max(count));
    let text = serde_json::json!({ "since": since, "clears": count }).to_string();
    if let Err(e) = std::fs::write(data.join(PENDING_CLEAR), text) { eprintln!("exo-browser: clear not remembered: {e}"); }
}

/// The wider of a clear owed (if any) and one asked for now (`since` unix seconds, or all).
pub fn wider(owed: Option<Option<i64>>, since: Option<i64>) -> Option<i64> {
    match (owed, since) {
        (Some(None), _) | (_, None) => None,
        (Some(Some(a)), Some(b)) => Some(a.min(b)),
        (None, Some(b)) => Some(b),
    }
}

/// The clear still owed from before, if any (one whose note can't be read counts as none: it
/// isn't asked of the engine blind).
/// At start, from one reading of the note: the clear to ask the engine for (one owed), or none.
/// A clear done whose count wasn't written yet tries that again; a note that can't be read is
/// left as it is.
pub fn clear_at_start(data: &Path) -> Option<Option<i64>> {
    match read_owed_clear(data) {
        Ok(Some(o)) if !o.done => Some(o.since),
        Ok(Some(_)) => { clear_done(data); None }
        Ok(None) | Err(()) => None,
    }
}

pub fn owed_clear(data: &Path) -> Option<Option<i64>> { read_owed_clear(data).ok().flatten().filter(|o| !o.done).map(|o| o.since) }

/// A clear's note: its range (`since` unix seconds, or all), the count of clears it made, and
/// whether the engine has done it (kept only for its count, which couldn't be written yet).
#[derive(Clone, Copy)]
struct Owed { since: Option<i64>, clears: u64, done: bool }

/// The clear's note, telling one that isn't there from one that can't be read. A note from
/// before counts came in made the count after the one written.
fn read_owed_clear(data: &Path) -> Result<Option<Owed>, ()> {
    let text = match std::fs::read_to_string(data.join(PENDING_CLEAR)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| ())?;
    let clears = match v.get("clears").and_then(serde_json::Value::as_u64) {
        Some(n) => n,
        None => counted(data).map_or(1, |c| c + 1),
    };
    let done = v.get("done").and_then(serde_json::Value::as_bool).unwrap_or(false);
    Ok(Some(Owed { since: v.get("since").and_then(serde_json::Value::as_i64), clears, done }))
}

/// The owed clear is done: its note goes once the count it made is written on its own (till
/// then the note stays, marked done, so it keeps imported cookies from before it stale without
/// asking the engine again). A note that can't be read stays: it may be the only record.
pub fn clear_done(data: &Path) {
    let Ok(Some(o)) = read_owed_clear(data) else { return };
    if counted(data).is_some_and(|c| c >= o.clears) || write_count(data, o.clears) {
        let _ = std::fs::remove_file(data.join(PENDING_CLEAR));
    } else if !o.done {
        let text = serde_json::json!({ "since": o.since, "clears": o.clears, "done": true }).to_string();
        if let Err(e) = std::fs::write(data.join(PENDING_CLEAR), text) { eprintln!("exo-browser: clear not marked done: {e}"); }
    }
}

/// The engine's password store for the default profile.
pub fn login_store(data: &Path) -> PathBuf {
    data.join("Engine").join("EBWebView").join("WV2Profile_default").join("Login Data")
}

/// What became of the passwords an import left waiting.
pub enum PendingLogins {
    None,
    Added(usize),
    /// The engine hasn't made its password store yet (a new profile): they go in at the next start.
    NotReady,
    Failed(String),
}

/// At start, before the engine opens its store: adds the passwords an import left waiting.
/// They keep waiting when the store isn't there yet or is busy. A file that can't be opened is
/// set aside (`.unreadable`), not deleted.
pub fn apply_pending_logins(data: &Path, engine_dir: &Path, profile: &str) -> PendingLogins {
    let file = data.join(PENDING_LOGINS);
    if !file.is_file() { return PendingLogins::None }
    let logins: Vec<Login> = match read_sealed(&file, "passwords") {
        Ok(l) => l,
        Err(e) => {
            let _ = std::fs::rename(&file, file.with_extension("bin.unreadable"));
            return PendingLogins::Failed(e);
        }
    };
    let root = engine_dir.join("EBWebView");
    let db = root.join(format!("WV2Profile_{}", profile.to_lowercase())).join("Login Data");
    // The engine makes its store on its first start; the passwords go in on the next.
    if !db.is_file() { return PendingLogins::NotReady }
    match exo_import::secrets::profile_key(&root).and_then(|key| signins::write_logins(&db, &key, &logins)) {
        Ok(n) => { let _ = std::fs::remove_file(&file); PendingLogins::Added(n) }
        Err(e) => PendingLogins::Failed(e),
    }
}

/// "1 site", "3 sites".
fn count(n: usize, one: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") } }

/// "a, b and c".
fn list(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Keep the hierarchy of Arc's folders in Bookmarks as well as their links in
/// the tab column. Top-level pins need no extra copy.
fn folder_bookmarks(items: &[Item], path: &mut Vec<String>, out: &mut Vec<Bookmark>) {
    for item in items {
        match item {
            Item::Link { title, url } if path.len() > 1 => out.push(Bookmark {
                title: title.clone(), url: url.clone(), folder: path.clone(), added_unix: None,
            }),
            Item::Link { .. } => {}
            Item::Folder { title, children } => {
                path.push(title.clone());
                folder_bookmarks(children, path, out);
                path.pop();
            }
        }
    }
}

fn links(items: &[Item], out: &mut Vec<(String, String)>) {
    for item in items {
        match item {
            Item::Link { title, url } => out.push((
                exo_url::clean_title(title).into_owned(), exo_url::without_userinfo(url).into_owned(),
            )),
            Item::Folder { children, .. } => links(children, out),
        }
    }
}

/// Cookies added per `poll`.
const COOKIE_BATCH: usize = 200;

impl State {
    /// Adds the next batch of imported cookies; true while more wait. Once every one is in the
    /// engine (not only handed to it), the copy kept on disk goes.
    pub fn tend_cookies(&mut self) -> bool {
        let Some(engine) = &self.engine else { return false };
        if self.cookie_queue.is_empty() {
            // Not while an import reads: it may be writing the file afresh.
            if self.cookies_on_disk && engine.cookies_waiting() == 0 && self.import.busy.is_none() {
                self.cookies_on_disk = !forget_pending_cookies(&crate::session::data_dir());
            }
            return false;
        }
        let n = self.cookie_queue.len().min(COOKIE_BATCH);
        let Some(added) = engine.add_cookies(&self.cookie_queue.make_contiguous()[..n]) else { return true };
        self.cookie_queue.drain(..n);
        self.cookies_refused += n.saturating_sub(added);
        self.tell_refused_cookies();
        true
    }

    /// Once every imported cookie has been offered, says how many the engine wouldn't take.
    pub fn tell_refused_cookies(&mut self) {
        if !self.cookie_queue.is_empty() || self.cookies_refused == 0 { return }
        let refused = std::mem::take(&mut self.cookies_refused);
        eprintln!("exo-browser: {refused} imported cookies refused");
        self.say(format!("{refused} imported cookie{} didn't go in; a site that isn't signed in needs signing in again.", if refused == 1 { "" } else { "s" }));
    }

    /// Whether an import still has work going (reading, or cookies going in): a restart now
    /// would cut it short.
    pub fn import_working(&self) -> bool {
        self.import.busy.is_some() || !self.cookie_queue.is_empty() || exo_import::held::pausing()
    }

    /// The start page's offer, taken: everything from the browser used last.
    pub fn bring_offer(&mut self) {
        if self.import.busy.is_some() || self.import.sources.is_empty() { return }
        self.import.offered = true;
        self.import.start(0, crate::waker());
    }

    /// Not now: the start page doesn't offer it again (Import stays in the menu).
    pub fn end_offer(&mut self) {
        let mut next = self.settings.clone();
        next.offer_import = false;
        self.set_settings(next);
    }

    /// Adds other browsers found and a finished import; true when either was waiting.
    pub fn take_import(&mut self) -> bool {
        // Not while an import runs: its index points into the list it started from.
        let found = self.import.busy.is_none() && match self.import.found.lock().unwrap_or_else(|e| e.into_inner()).take() {
            Some(sources) => { self.import.sources = sources; self.import.scanning = false; true }
            None => false,
        };
        let Some(result) = self.import.done.lock().unwrap_or_else(|e| e.into_inner()).take() else { return found };
        let Some(index) = self.import.busy.take() else { return found };
        let offered = std::mem::take(&mut self.import.offered);
        let Some(source) = self.import.sources.get(index).map(|s| s.profile_dir.clone()) else { return found };
        let held = matches!(&result, Ok(h) if h.held);
        let read = result.is_ok();
        let line = match result {
            Err(e) => e,
            Ok(haul) => {
                // Site data cleared while it read: its history and cookies stay out (and the
                // cookies off the disk). Bookmarks aren't site data.
                let cleared = self.import.cleared.load(std::sync::atomic::Ordering::SeqCst);
                let (mut marks, mut pages) = (0, 0);
                if let Some(store) = &mut self.store {
                    marks = store.import_bookmarks(&haul.from, &haul.bookmarks);
                    if !cleared { pages = store.import_history(&haul.visits); }
                    self.start_key = 0;
                }
                let (pins, changed_spaces) = self.add_arc_spaces(&haul.arc);
                // Added a batch at a time in `poll`, so a big profile doesn't hold the window up.
                if cleared {
                    // Stale by the count anyway: one that can't go now is never put back.
                    forget_pending_cookies(&crate::session::data_dir());
                } else {
                    self.cookie_queue.extend(haul.cookies.iter().map(engine_cookie));
                    if !haul.cookies.is_empty() { self.cookies_on_disk = true; }
                }
                let sites: HashSet<&str> = if cleared { HashSet::new() } else { haul.cookies.iter().map(|c| c.domain.trim_start_matches('.')).collect() };
                let passwords = haul.passwords;
                // New passwords, and extensions (new ones, a new version, or one listed again),
                // take effect at the next start; one already here as it is changes nothing.
                let extensions = haul.extensions.iter().filter(|(dir, fresh)| *fresh || !self.settings.extensions.contains(dir)).count();
                // A fresh copy may be a new version under another name.
                for (dir, fresh) in &haul.extensions { if *fresh { self.extension_names.remove(dir); } }
                if passwords > 0 || extensions > 0 { self.restart_needed = true; }
                let mut next = self.settings.clone();
                let before = next.extensions.len();
                for (dir, _) in &haul.extensions { if !next.extensions.contains(dir) { next.extensions.push(dir.clone()); } }
                if next.extensions.len() != before { self.set_settings(next); } else { self.name_extensions(); }
                let mut parts = Vec::new();
                if marks > 0 { parts.push(count(marks, "bookmark")); }
                if pages > 0 { parts.push(count(pages, "page") + " of history"); }
                if pins > 0 { parts.push(format!("{} in {}", count(pins, "pinned tab"), count(changed_spaces, "space"))); }
                if !sites.is_empty() { parts.push(format!("sign-ins for {}", count(sites.len(), "site"))); }
                if passwords > 0 { parts.push(count(passwords, "password")); }
                if extensions > 0 { parts.push(count(extensions, "extension")); }
                let name = browser_name(&haul.browser);
                let mut line = if parts.is_empty() { "Nothing new to bring over.".to_string() } else { format!("Brought over {}.", list(&parts)) };
                if haul.held { line.push_str(&format!(" {name} is open and keeps its sign-ins and passwords to itself while it runs.")); }
                if haul.not_reopened { line.push_str(&format!(" Open {name} again yourself; Windows couldn't.")); }
                let waiting: Vec<&str> = [(passwords > 0, "passwords"), (extensions > 0, "extensions")].into_iter().filter(|w| w.0).map(|w| w.1).collect();
                if !waiting.is_empty() { line.push_str(&format!(" Restart to finish: the {} arrive then.", waiting.join(" and "))); }
                if haul.sealed > 0 {
                    line.push_str(&format!(" {} sign-ins stay sealed to {}; sign in to those sites again here.", haul.sealed, browser_name(&haul.browser)));
                }
                if !haul.problems.is_empty() {
                    for p in &haul.problems { eprintln!("exo-browser: import: {p}"); }
                    line.push_str(&format!(" Not brought: {}.", list(&haul.problems)));
                }
                line
            }
        };
        self.import.reports.retain(|(p, _)| *p != source);
        self.import.reports.push((source.clone(), line.clone()));
        // A close that failed leaves the offer to try again.
        if read {
            self.import.held.retain(|p| *p != source);
            if held { self.import.held.push(source); }
        }
        // The start page's offer with something left to do (a restart, or sign-ins the other
        // browser kept while open): Import opens on what came and what's next.
        if offered && (held || self.restart_needed) && self.panel != Some(crate::model::Panel::Import) {
            self.open_panel(crate::model::Panel::Import);
        } else {
            self.say(line);
        }
        self.panel_dirty = true;
        true
    }

    /// Arc's spaces become spaces here, their pinned tabs pins; Arc's favourites join the
    /// current space's pins. A space with the same name gains only pins it lacks.
    fn add_arc_spaces(&mut self, spaces: &[ArcSpace]) -> (usize, usize) {
        let mut added = 0;
        let mut changed = HashSet::new();
        for arc in spaces {
            let mut items = Vec::new();
            links(&arc.pinned, &mut items);
            if items.is_empty() { continue }
            let cleaned = exo_url::clean_title(arc.title.trim());
            let name = if cleaned.is_empty() { "Arc" } else { cleaned.as_ref() };
            let target = if arc.favorites {
                self.current
            } else if let Some(i) = self.spaces.iter().position(|sp| sp.name == arc.title)
                .or_else(|| self.spaces.iter().position(|sp| sp.name.trim().eq_ignore_ascii_case(name)))
            {
                i
            } else {
                self.add_space(name);
                self.spaces.len() - 1
            };
            let sp = &mut self.spaces[target];
            let at = sp.pins();
            // Check both a pin's current URL and its home. Insert the batch once
            // so a large sidebar never shifts the open tabs for every pin.
            let mut known: HashSet<_> = sp.tabs.iter().take(at)
                .flat_map(|t| [t.home_url.clone(), t.url.clone()]).collect();
            let mut pins = Vec::new();
            for (title, url) in items {
                if !known.insert(url.clone()) { continue }
                self.next_key += 1;
                let mut tab = Tab::new(self.next_key, &url, &title);
                tab.pinned = true;
                pins.push(tab);
            }
            if pins.is_empty() { continue }
            if !sp.tabs.is_empty() && sp.active >= at { sp.active += pins.len(); }
            added += pins.len();
            changed.insert(target);
            sp.edit_tabs().splice(at..at, pins);
            if target == self.current { self.sidebar_selection = None; }
        }
        if added > 0 { self.touch(); }
        (added, changed.len())
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn paths_match_as_windows_matches_them() {
        let a = path_key(Path::new("C:/Profiles/Exo/Extensions/abc/"));
        assert_eq!(a, path_key(Path::new(r"c:\PROFILES\Exo\\Extensions\abc")));
        assert_eq!(a, path_key(Path::new(r"\\?\C:\Profiles\Exo\Extensions\abc")));
        assert_ne!(a, path_key(Path::new(r"C:\Profiles\Exo\Extensions\abcd")));
        assert_eq!(a, path_key(Path::new(r"C:\Profiles\Exo\.\Extensions\x\..\abc")));
    }

    #[test]
    fn an_owed_clear_counts_until_its_count_is_written() {
        let dir = std::env::temp_dir().join(format!("exo-clears-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(clears(&dir), Some(0));
        assert_eq!(count_clear(&dir), 1);
        remember_clear(&dir, None, 1);
        // The count file lost (as if its write failed): the note still carries it.
        std::fs::remove_file(dir.join(CLEARS)).unwrap();
        assert_eq!(clears(&dir), Some(1));
        // A list from before counts came in is stale while a clear is owed.
        assert!(!matches!(read_owed_clear(&dir), Ok(None)));
        clear_done(&dir);
        assert_eq!(counted(&dir), Some(1));
        assert!(owed_clear(&dir).is_none());
        assert_eq!(clears(&dir), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_note_from_before_counts_still_counts_and_a_done_clear_is_not_asked_again() {
        let dir = std::env::temp_dir().join(format!("exo-clears-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A note an older version wrote: no count in it.
        std::fs::write(dir.join(PENDING_CLEAR), r#"{"since":null}"#).unwrap();
        assert_eq!(clears(&dir), Some(1));
        assert_eq!(owed_clear(&dir), Some(None));
        // The count can't be written (its temporary name is taken by a folder): the note stays,
        // marked done, still counting, and isn't asked of the engine again.
        std::fs::create_dir_all(dir.join("clears.txt.tmp")).unwrap();
        clear_done(&dir);
        assert_eq!(owed_clear(&dir), None);
        assert_eq!(clears(&dir), Some(1));
        // A later clear counts past it and is asked for (not widened by the done one).
        let n = count_clear(&dir);
        assert_eq!(n, 2);
        remember_clear(&dir, Some(100), n);
        assert_eq!(owed_clear(&dir), Some(Some(100)));
        std::fs::remove_dir_all(dir.join("clears.txt.tmp")).unwrap();
        clear_done(&dir);
        assert_eq!(counted(&dir), Some(2));
        assert!(!dir.join(PENDING_CLEAR).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_wider_clear_wins() {
        assert_eq!(wider(Some(None), Some(5)), None, "everything owed stays everything");
        assert_eq!(wider(Some(Some(10)), None), None);
        assert_eq!(wider(Some(Some(10)), Some(5)), Some(5));
        assert_eq!(wider(Some(Some(5)), Some(10)), Some(5), "a narrower one never shrinks what is owed");
        assert_eq!(wider(None, Some(7)), Some(7));
    }
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn browsers_found_arrive_between_imports_and_the_offer_opens_import_only_with_more_to_do() {
        let mut s = State::from_session(None, Settings::default());
        let chrome = Source { browser: Browser::Chrome, profile_name: "Default".into(), profile_dir: "C:/nowhere/Chrome/Default".into() };
        s.import.busy = Some(0);
        *s.import.found.lock().unwrap() = Some(vec![chrome.clone()]);
        assert!(!s.take_import());
        assert!(s.import.sources.is_empty());
        s.import.busy = None;
        assert!(s.take_import());
        assert_eq!(s.import.sources.len(), 1);
        assert!(!s.take_import());
        let lone = Source { profile_name: "Your Chrome".into(), ..chrome.clone() };
        assert_eq!(shown_label(&lone, std::slice::from_ref(&lone)), "Chrome");
        let work = Source { profile_name: "Work".into(), ..chrome.clone() };
        assert_eq!(shown_label(&work, &[lone.clone(), work.clone()]), "Chrome · Work");

        let finish = |s: &mut State, held: bool| {
            s.import.offered = true;
            s.import.busy = Some(0);
            *s.import.done.lock().unwrap() = Some(Ok(Haul {
                from: "Chrome".into(), browser: Browser::Chrome, bookmarks: Vec::new(), visits: Vec::new(), arc: Vec::new(),
                cookies: Vec::new(), passwords: 0, extensions: Vec::new(), sealed: 0, problems: Vec::new(), held, not_reopened: false,
            }));
            assert!(s.take_import());
            assert!(!s.import.offered && s.import.busy.is_none());
        };
        // Nothing left to do: one line says what came.
        finish(&mut s, false);
        assert_eq!(s.panel, None);
        assert!(s.notice.as_ref().is_some_and(|(line, _)| line.contains("Nothing new")));
        // Chrome was open and kept its sign-ins: Import opens on the way to bring them.
        s.notice = None;
        finish(&mut s, true);
        assert_eq!(s.panel, Some(crate::model::Panel::Import));
        assert!(s.notice.is_none(), "Import shows the line itself");
        assert_eq!(s.import.held, vec![chrome.profile_dir]);
    }

    #[test]
    fn arc_spaces_become_spaces_with_pins_once() {
        let mut s = State::from_session(None, Settings::default());
        let arc = vec![
            ArcSpace { title: "Work".into(), color: None, favorites: false, pinned: vec![
                Item::Link { title: "Mail".into(), url: "https://mail.test".into() },
                Item::Folder { title: "Docs".into(), children: vec![Item::Link { title: "Doc".into(), url: "https://doc.test".into() }] },
            ] },
            ArcSpace { title: String::new(), color: None, favorites: true, pinned: vec![
                Item::Link { title: "Music".into(), url: "https://music.test".into() },
            ] },
        ];
        let current = s.active_tab().unwrap().key;
        assert_eq!(s.add_arc_spaces(&arc), (3, 2));
        assert_eq!(s.active_tab().unwrap().key, current);
        let work = s.spaces.iter().find(|sp| sp.name == "Work").expect("space made");
        assert_eq!(work.pins(), 2);
        assert!(s.spaces[0].tabs.iter().any(|t| t.pinned && t.url == "https://music.test"));
        // A second import also recognises the untrimmed name saved by older versions.
        s.spaces[1].name = " Work ".into();
        assert_eq!(s.add_arc_spaces(&arc), (0, 0));
        assert_eq!(s.spaces.len(), 2);
    }

    #[test]
    fn arc_import_keeps_folder_paths_and_reports_a_broken_sidebar() {
        let data = std::env::temp_dir().join(format!("exo-arc-import-{}", std::process::id()));
        let dir = data.join("Arc");
        let profile = dir.join("User Data").join("Default");
        std::fs::create_dir_all(&profile).unwrap();
        let sidebar = dir.join("StorableSidebar.json");
        std::fs::write(&sidebar, include_str!("../../exo-import/tests/fixtures/arc_sidebar.json")).unwrap();
        std::fs::write(profile.join("Bookmarks"), r#"{"roots":{"other":{"children":[{"type":"url","url":"https://a.test/","name":"A"}]}}}"#).unwrap();
        let src = Source { browser: Browser::Arc, profile_name: "Arc".into(), profile_dir: profile };
        let mut s = State::from_session(None, Settings::default());
        let current = s.active_tab().unwrap().key;
        s.store = Some(exo_store::Store::open_in_memory());
        s.import.sources.push(src.clone());
        let bring = |s: &mut State| {
            let haul = read(&src, &data, &s.import.cleared, Some(0)).unwrap();
            *s.import.done.lock().unwrap() = Some(Ok(haul));
            s.import.busy = Some(0);
            assert!(s.take_import());
            assert_eq!(s.active_tab().unwrap().key, current);
            s.import.reports[0].1.clone()
        };
        assert!(bring(&mut s).contains("6 pinned tabs in 3 spaces"));
        let marks = s.store.as_ref().unwrap().bookmarks();
        assert_eq!(marks.len(), 3);
        assert!(marks.iter().any(|b| b.url == "https://crates.io/" && b.folder.ends_with(&["Work".into(), "Development".into(), "Rust".into()])));
        let again = bring(&mut s);
        assert!(again.contains("Nothing new"), "{again}");
        assert_eq!(s.store.as_ref().unwrap().bookmarks().len(), marks.len());
        std::fs::write(&sidebar, "{").unwrap();
        assert!(bring(&mut s).contains("Arc sidebar"));
        std::fs::remove_dir_all(data).unwrap();
    }
}