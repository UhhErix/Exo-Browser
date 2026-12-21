//! Exo Browser's own updates, from Exo's update address only (updates.getexo.app/v1/browser). A
//! quiet check a minute after start and every six hours; a newer release's Setup is downloaded,
//! checked against the size and SHA-256 the release names and against its own version details,
//! and kept in <data>\updates. It installs, silently, once Exo Browser closes, or now from the
//! menu ("Restart to update"), under a picture of the window. Only the installed copy updates
//! itself. No answer means no update this time; nothing else is ever asked.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use sha2::{Digest, Sha256};

/// The update address; a build made for a test may name a local one instead.
const FEED: &str = match option_env!("EXO_BROWSER_TEST_FEED") {
    Some(feed) => feed,
    None => "https://updates.getexo.app/v1/browser",
};
/// The handover events' app name (Setup's product id).
pub const APP: &str = "ExoBrowser";
const SETUP: &str = "ExoBrowser-Setup.exe";
const SETUP_DESCRIPTION: &str = "Exo Browser Setup";
const MAX_SETUP: u64 = 1 << 30;
const FIRST_CHECK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// An update waiting this long puts a dot on the menu button.
const NUDGE_AFTER: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: [u32; 3],
    pub size: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub version: [u32; 3],
    pub setup: PathBuf,
    /// When it was downloaded (seconds since 1970).
    pub since: i64,
}

impl Staged {
    pub fn label(&self) -> String { dotted(self.version) }
    /// Waiting long enough that the menu button carries a dot.
    #[cfg(test)]
    pub fn nudges(&self, now: i64) -> bool { now - self.since >= NUDGE_AFTER }
}

/// The update waiting to install, set by the thread that finds it.
static WAITING: Mutex<Option<Staged>> = Mutex::new(None);
/// Lock-free mirror of `WAITING.since` (`i64::MIN` when no update is waiting) so every UI frame
/// checks the menu dot without locking a mutex or cloning `PathBuf`.
static WAITING_SINCE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);

pub fn waiting() -> Option<Staged> {
    if WAITING_SINCE.load(std::sync::atomic::Ordering::Acquire) == i64::MIN { return None }
    WAITING.lock().ok().and_then(|s| s.clone())
}

/// Lock-free check for whether a waiting update has waited long enough to nudge the menu button.
pub fn nudges(now: i64) -> bool {
    let since = WAITING_SINCE.load(std::sync::atomic::Ordering::Acquire);
    since != i64::MIN && now - since >= NUDGE_AFTER
}

fn set_waiting(staged: Option<Staged>) {
    let since = staged.as_ref().map_or(i64::MIN, |s| s.since);
    if let Ok(mut s) = WAITING.lock() {
        *s = staged;
        WAITING_SINCE.store(since, std::sync::atomic::Ordering::Release);
    }
}

pub fn dotted(v: [u32; 3]) -> String { format!("{}.{}.{}", v[0], v[1], v[2]) }

/// "1.2.3" as numbers; anything else is no version.
pub fn version_of(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut out = [0u32; 3];
    for slot in &mut out {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 4 || !part.bytes().all(|b| b.is_ascii_digit()) { return None }
        *slot = part.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

pub fn running() -> [u32; 3] { version_of(env!("CARGO_PKG_VERSION")).unwrap_or([0, 0, 0]) }

fn hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) { return None }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() { *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()? }
    Some(out)
}

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

/// The address's answer for the newest release: Exo Browser's, on the current line (epoch 2), with
/// Setup's name, size and SHA-256. Anything else is no release.
pub fn read_latest(json: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    if v.get("app")?.as_str()? != "browser" || v.get("epoch")?.as_u64()? < 2 { return None }
    let version = version_of(v.get("tag")?.as_str()?.strip_prefix('v')?)?;
    let setup = v.get("checks")?.get("setup")?;
    if setup.get("name")?.as_str()? != SETUP { return None }
    let size = setup.get("size")?.as_u64().filter(|s| (1..=MAX_SETUP).contains(s))?;
    let sha256 = hex32(setup.get("sha256")?.as_str()?)?;
    Some(Release { version, size, sha256 })
}

/// The folder Setup installed this copy into, when this is that copy.
pub fn installed_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?;
    (app.file_name()? == "app" && app.join("Uninstall.exe").is_file()).then(|| app.to_path_buf())
}

fn folder() -> PathBuf { crate::session::data_dir().join("updates") }

fn agent(feed: &str, timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .https_only(!feed.starts_with("http://127.0.0.1:"))
        .http_status_as_error(false)
        .user_agent(concat!("ExoBrowser/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn latest(feed: &str) -> Result<Option<Release>, String> {
    let mut answer = agent(feed, Duration::from_secs(15)).get(format!("{feed}/latest")).call().map_err(|e| e.to_string())?;
    if answer.status().as_u16() != 200 { return Ok(None) }
    let text = answer.body_mut().with_config().limit(16 * 1024).read_to_string().map_err(|e| e.to_string())?;
    Ok(read_latest(&text))
}

/// Setup for release, from the address, into dir: kept only when it has exactly the size and
/// SHA-256 the release names.
fn download(feed: &str, release: &Release, dir: &Path) -> Result<PathBuf, String> {
    let url = format!("{feed}/download/v{}/{SETUP}", dotted(release.version));
    let mut answer = agent(feed, Duration::from_secs(30 * 60)).get(&url).call().map_err(|e| e.to_string())?;
    if answer.status().as_u16() != 200 { return Err(format!("the address answered {}", answer.status().as_u16())) }
    let part = dir.join(format!("{SETUP}.{}.part", std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut body = answer.body_mut().with_config().limit(release.size + 1).reader();
        let (mut hash, mut done, mut buf) = (Sha256::new(), 0u64, vec![0u8; 1 << 16]);
        loop {
            let n = body.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break }
            done += n as u64;
            if done > release.size { return Err("the download is larger than the release says".to_string()) }
            hash.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
        file.sync_all().map_err(|e| e.to_string())?;
        if done != release.size { return Err("the download stopped short".to_string()) }
        if hash.finalize()[..] != release.sha256[..] { return Err("the download doesn't match the release's SHA-256".to_string()) }
        Ok(())
    })();
    if let Err(e) = result { let _ = std::fs::remove_file(&part); return Err(e) }
    Ok(part)
}

/// Finds, downloads and checks a newer release; the update waiting afterwards, if any.
fn check(feed: &str, dir: &Path, now: i64, waiting_now: Option<&Staged>) -> Result<Option<Staged>, String> {
    let Some(release) = latest(feed)? else { return Ok(None) };
    if release.version <= running() { return Ok(None) }
    if let Some(staged) = waiting_now && staged.version >= release.version { return Ok(Some(staged.clone())) }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?.file_type().is_symlink() {
        return Err("the updates folder is a link".to_string());
    }
    let part = download(feed, &release, dir)?;
    if !is_browser_setup(&part) {
        let _ = std::fs::remove_file(&part);
        return Err("the download isn't Exo Browser's Setup".to_string());
    }
    let setup = dir.join(format!("ExoBrowser-Setup-{}.exe", dotted(release.version)));
    std::fs::rename(&part, &setup).map_err(|e| e.to_string())?;
    let staged = Staged { version: release.version, setup, since: now };
    write_record(dir, &staged, &release.sha256)?;
    sweep(dir, Some(&staged.setup));
    Ok(Some(staged))
}

const RECORD: &str = "staged.json";

fn write_record(dir: &Path, staged: &Staged, sha256: &[u8; 32]) -> Result<(), String> {
    let size = std::fs::metadata(&staged.setup).map_err(|e| e.to_string())?.len();
    let record = serde_json::json!({ "version": dotted(staged.version), "sha256": hex(sha256), "size": size, "since": staged.since });
    let tmp = dir.join(format!("{RECORD}.tmp"));
    std::fs::write(&tmp, record.to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(RECORD)).map_err(|e| e.to_string())
}

/// The update downloaded on an earlier run, when it is still newer than running and its Setup is
/// still the bytes that were checked. Anything else in the folder goes.
fn restore(dir: &Path, running: [u32; 3]) -> Option<Staged> {
    let staged = (|| {
        let record: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(RECORD)).ok()?).ok()?;
        let version = version_of(record.get("version")?.as_str()?)?;
        if version <= running { return None }
        let sha256 = hex32(record.get("sha256")?.as_str()?)?;
        let size = record.get("size")?.as_u64()?;
        let since = record.get("since")?.as_i64()?;
        let setup = dir.join(format!("ExoBrowser-Setup-{}.exe", dotted(version)));
        let bytes = std::fs::read(&setup).ok()?;
        (bytes.len() as u64 == size && Sha256::digest(&bytes)[..] == sha256[..]).then_some(Staged { version, setup, since })
    })();
    match &staged {
        Some(s) => sweep(dir, Some(&s.setup)),
        None => { let _ = std::fs::remove_dir_all(dir); }
    }
    staged
}

/// Leaves only keep (and its record) in dir.
fn sweep(dir: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if Some(path.as_path()) == keep || path.file_name().is_some_and(|n| n == RECORD) { continue }
        let _ = std::fs::remove_file(&path);
    }
}

/// Starts the quiet checks, for the installed copy only.
pub fn start() {
    if installed_app().is_none() { return }
    let _ = std::thread::Builder::new().name("exo-update".into()).spawn(|| {
        let dir = folder();
        set_waiting(restore(&dir, running()));
        std::thread::sleep(FIRST_CHECK);
        // What the start couldn't remove (the Setup that just installed this version was still running).
        if waiting().is_none() { let _ = std::fs::remove_dir_all(&dir); }
        loop {
            let current = waiting();
            match check(FEED, &dir, crate::model::now_unix(), current.as_ref()) {
                Ok(Some(staged)) if Some(&staged) != current.as_ref() => set_waiting(Some(staged)),
                Ok(_) => {}
                Err(e) => eprintln!("exo-browser: update: {e}"),
            }
            std::thread::sleep(EVERY);
        }
    });
}

/// Runs the waiting update's Setup now: it closes Exo Browser (which saves its session as on any
/// close), installs, and opens the new version under a picture of the window.
pub fn install_now(window: Option<isize>) -> bool {
    let Some(staged) = waiting() else { return false };
    let mut args = vec!["/S".to_string(), "/UPDATE".to_string()];
    if let Some(window) = window { args.push(format!("/HANDOVER={window}")) }
    run(&staged.setup, &args)
}

/// Exo Browser has closed: the waiting update installs now, without a window, and Exo Browser
/// isn't opened after it. Not while any Exo Browser Setup is already at work (one the user ran,
/// or "Restart to update"'s).
pub fn install_on_exit() {
    let Some(staged) = waiting() else { return };
    if staged.version <= running() || setup_at_work().is_some() { return }
    run(&staged.setup, &["/S".to_string(), "/UPDATE".to_string(), "/NOLAUNCH".to_string()]);
}

/// Exo Browser was opened while its update installs: the update would have to close it again, so
/// it opens once Setup is done instead (from a small waiting process, since this one holds the
/// app's folder). Not for the start Setup makes itself.
pub fn open_after_update() -> bool {
    if installed_app().is_none() || exo_handover::after_update(APP) { return false }
    let Some(setup) = updating_from(&folder()) else { return false };
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut script = format!("Wait-Process -Id {setup} -Timeout 300 -ErrorAction SilentlyContinue; Start-Process -FilePath {}", ps_quote(&exe.to_string_lossy()));
    let args: Vec<String> = std::env::args().skip(1).map(|a| ps_quote(&a)).collect();
    if !args.is_empty() { script.push_str(&format!(" -ArgumentList {}", args.join(","))) }
    spawn(Path::new("powershell.exe"), &["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script], &crate::session::data_dir())
}

/// A PowerShell string literal for text.
fn ps_quote(text: &str) -> String { format!("'{}'", text.replace('\'', "''")) }

fn run(setup: &Path, args: &[String]) -> bool {
    let Some(dir) = setup.parent() else { return false };
    spawn(setup, args, dir)
}

#[cfg(windows)]
fn spawn(program: &Path, args: &[String], dir: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    // A console of its own, never shown (Windows PowerShell ends at once with none at all); Setup
    // is a windowed program, which the flag leaves alone.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(program).args(args).current_dir(dir)
        .env_remove(exo_handover::READY_VARIABLE)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn().is_ok()
}

#[cfg(not(windows))]
fn spawn(_program: &Path, _args: &[String], _dir: &Path) -> bool { false }

/// Setup's version details: it describes itself as Exo Browser's Setup.
fn is_browser_setup(path: &Path) -> bool {
    version_strings(path, &["FileDescription", "ProductName"])
        .is_some_and(|v| v[0] == SETUP_DESCRIPTION && v[1].starts_with("Exo Browser"))
}

/// A running Exo Browser Setup, wherever it was started from.
fn setup_at_work() -> Option<u32> {
    find_process(|name| name.to_ascii_lowercase().contains("setup"), |image| version_strings(image, &["FileDescription"]).is_some_and(|v| v[0] == SETUP_DESCRIPTION))
}

/// A Setup running from dir (the update installing on close).
fn updating_from(dir: &Path) -> Option<u32> {
    let dir = std::fs::canonicalize(dir).ok()?;
    find_process(|name| name.to_ascii_lowercase().starts_with("exobrowser-setup"), |image| {
        image.parent().and_then(|p| std::fs::canonicalize(p).ok()).is_some_and(|p| p == dir)
    })
}

#[cfg(windows)]
fn find_process(by_name: impl Fn(&str) -> bool, by_image: impl Fn(&Path) -> bool) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    let me = std::process::id();
    // SAFETY: a process snapshot walked with a correctly sized entry, each handle closed here; the
    // image name buffer and its length agree.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return None }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut more = Process32FirstW(snap, &mut entry) != 0;
        while more && found.is_none() {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if entry.th32ProcessID != me && by_name(&name) {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !process.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut size = buf.len() as u32;
                    if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size) != 0
                        && by_image(Path::new(&String::from_utf16_lossy(&buf[..size as usize]))) {
                        found = Some(entry.th32ProcessID);
                    }
                    CloseHandle(process);
                }
            }
            more = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
fn find_process(_by_name: impl Fn(&str) -> bool, _by_image: impl Fn(&Path) -> bool) -> Option<u32> { None }

/// The named strings of a program's version details (its first language), all or none.
#[cfg(windows)]
fn version_strings(path: &Path, keys: &[&str]) -> Option<Vec<String>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let utf16 = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    // SAFETY: the version block is read into a buffer of the size Windows asked for, and every
    // pointer VerQueryValueW hands back points into that buffer with the length it gives.
    unsafe {
        let mut ignored = 0u32;
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), &mut ignored);
        if size == 0 || size > 1 << 20 { return None }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 { return None }
        let query = |sub: &str| -> Option<(*const u16, u32)> {
            let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut len = 0u32;
            (VerQueryValueW(data.as_ptr().cast(), utf16(sub).as_ptr(), &mut ptr, &mut len) != 0 && !ptr.is_null() && len > 0)
                .then_some((ptr as *const u16, len))
        };
        let (pair, len) = query("\\VarFileInfo\\Translation")?;
        if len < 4 { return None }
        let (lang, page) = (pair.read_unaligned(), pair.add(1).read_unaligned());
        keys.iter().map(|key| {
            let (text, len) = query(&format!("\\StringFileInfo\\{lang:04x}{page:04x}\\{key}"))?;
            let chars = std::slice::from_raw_parts(text, len as usize);
            Some(String::from_utf16_lossy(chars).trim_end_matches('\0').to_string())
        }).collect()
    }
}

#[cfg(not(windows))]
fn version_strings(_path: &Path, _keys: &[&str]) -> Option<Vec<String>> { None }

#[cfg(test)]
mod tests {
    use super::*;

    fn latest_json(app: &str, epoch: serde_json::Value, tag: &str, name: &str, size: u64, sha: &str) -> String {
        serde_json::json!({ "app": app, "tag": tag, "version": tag.trim_start_matches('v'), "epoch": epoch, "source": "mirror",
            "files": { "setup": format!("https://updates.getexo.app/v1/browser/download/{tag}/{name}") },
            "checks": { "setup": { "name": name, "size": size, "sha256": sha } } }).to_string()
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn versions_read_three_plain_numbers() {
        assert_eq!(version_of("0.1.0"), Some([0, 1, 0]));
        assert_eq!(version_of("1.10.2"), Some([1, 10, 2]));
        for bad in ["", "1.2", "1.2.3.4", "1.2.x", "1..2", "+1.2.3", "1.2.-3", "12345.0.0", " 1.2.3"] { assert_eq!(version_of(bad), None, "{bad}") }
        assert!([0, 1, 10] > [0, 1, 9] && [1, 0, 0] > [0, 99, 99]);
        assert_eq!(running(), version_of(env!("CARGO_PKG_VERSION")).unwrap());
    }

    #[test]
    fn only_the_browsers_current_release_is_read() {
        let good = read_latest(&latest_json("browser", 2.into(), "v0.1.1", SETUP, 1234, SHA)).unwrap();
        assert_eq!(good.version, [0, 1, 1]);
        assert_eq!(good.size, 1234);
        assert_eq!(hex(&good.sha256), SHA);
        assert!(read_latest(&latest_json("browser", 3.into(), "v0.2.0", SETUP, 1, SHA)).is_some());
        for bad in [
            latest_json("cinema", 2.into(), "v0.1.1", SETUP, 1234, SHA),
            latest_json("browser", 1.into(), "v0.1.1", SETUP, 1234, SHA),
            latest_json("browser", "2".into(), "v0.1.1", SETUP, 1234, SHA),
            latest_json("browser", serde_json::Value::Null, "v0.1.1", SETUP, 1234, SHA),
            latest_json("browser", 2.into(), "0.1.1", SETUP, 1234, SHA),
            latest_json("browser", 2.into(), "v0.1", SETUP, 1234, SHA),
            latest_json("browser", 2.into(), "v0.1.1", "ExoCinema-Setup.exe", 1234, SHA),
            latest_json("browser", 2.into(), "v0.1.1", SETUP, 0, SHA),
            latest_json("browser", 2.into(), "v0.1.1", SETUP, MAX_SETUP + 1, SHA),
            latest_json("browser", 2.into(), "v0.1.1", SETUP, 1234, &SHA[1..]),
            latest_json("browser", 2.into(), "v0.1.1", SETUP, 1234, &format!("+{}", &SHA[1..])),
            "not json".to_string(),
            "{}".to_string(),
        ] { assert_eq!(read_latest(&bad), None, "{bad}") }
    }

    #[test]
    fn powershell_strings_keep_quotes_and_spaces() {
        assert_eq!(ps_quote(r"C:\Users\O'Brien\AppData\Local\ExoBrowser\app\exo-browser.exe"), r"'C:\Users\O''Brien\AppData\Local\ExoBrowser\app\exo-browser.exe'");
        assert_eq!(ps_quote("https://a.test/?q=1&b='x'"), "'https://a.test/?q=1&b=''x'''");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("exo-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stage(dir: &Path, version: [u32; 3], bytes: &[u8]) -> Staged {
        let staged = Staged { version, setup: dir.join(format!("ExoBrowser-Setup-{}.exe", dotted(version))), since: 1_800_000_000 };
        std::fs::write(&staged.setup, bytes).unwrap();
        let sha: [u8; 32] = Sha256::digest(bytes).into();
        write_record(dir, &staged, &sha).unwrap();
        staged
    }

    #[test]
    fn a_waiting_update_survives_a_restart_while_it_is_newer_and_intact() {
        let dir = scratch("restore");
        let staged = stage(&dir, [0, 1, 1], b"setup bytes");
        std::fs::write(dir.join("ExoBrowser-Setup.exe.99.part"), b"half").unwrap();
        assert_eq!(restore(&dir, [0, 1, 0]), Some(staged.clone()));
        assert!(!dir.join("ExoBrowser-Setup.exe.99.part").exists());
        assert!(staged.setup.exists());
        // Installed by now (or older than what runs): the folder goes.
        assert_eq!(restore(&dir, [0, 1, 1]), None);
        assert!(!dir.exists());
    }

    #[test]
    fn a_changed_setup_is_never_kept() {
        let dir = scratch("changed");
        let staged = stage(&dir, [0, 2, 0], b"setup bytes");
        std::fs::write(&staged.setup, b"setup bytez").unwrap();
        assert_eq!(restore(&dir, [0, 1, 0]), None);
        assert!(!dir.exists());
        let dir = scratch("missing");
        let staged = stage(&dir, [0, 2, 0], b"setup bytes");
        std::fs::remove_file(&staged.setup).unwrap();
        assert_eq!(restore(&dir, [0, 1, 0]), None);
    }

    #[test]
    fn a_day_waiting_puts_the_dot_up() {
        let staged = Staged { version: [0, 1, 1], setup: PathBuf::new(), since: 1_000 };
        assert!(!staged.nudges(1_000 + NUDGE_AFTER - 1));
        assert!(staged.nudges(1_000 + NUDGE_AFTER));
        assert_eq!(staged.label(), "0.1.1");
    }

    /// Answers each request on 127.0.0.1 with the next of answers (status, body), then stops.
    fn serve(answers: Vec<(u16, Vec<u8>)>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (status, body) in answers {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) { head.push(byte[0]) }
                let _ = write!(stream, "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://127.0.0.1:{port}/v1/browser")
    }

    fn release_of(bytes: &[u8], version: [u32; 3]) -> Release {
        Release { version, size: bytes.len() as u64, sha256: Sha256::digest(bytes).into() }
    }

    #[test]
    fn a_download_is_kept_only_with_the_releases_size_and_sha256() {
        let dir = scratch("download");
        let bytes = b"the new setup".to_vec();
        let release = release_of(&bytes, [0, 9, 0]);
        let feed = serve(vec![(200, bytes.clone()), (200, b"the new setuq".to_vec()), (200, b"the new setup!".to_vec()), (200, b"the new".to_vec()), (404, Vec::new())]);
        let part = download(&feed, &release, &dir).unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), bytes);
        std::fs::remove_file(&part).unwrap();
        for _ in 0..4 {
            assert!(download(&feed, &release, &dir).is_err());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing is left behind");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_release_that_isnt_setup_is_not_kept() {
        let dir = scratch("not-setup");
        let bytes = b"MZ but not a setup".to_vec();
        let release = release_of(&bytes, [9, 0, 0]);
        let answer = latest_json("browser", 2.into(), "v9.0.0", SETUP, release.size, &hex(&release.sha256));
        let feed = serve(vec![(200, answer.into_bytes()), (200, bytes)]);
        assert!(check(&feed, &dir, 1, None).is_err());
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_answer_or_an_older_release_is_no_update() {
        let dir = scratch("none");
        let older = latest_json("browser", 2.into(), "v0.0.9", SETUP, 10, SHA);
        let feed = serve(vec![(503, b"No release found".to_vec()), (200, older.into_bytes()), (200, b"{\"app\":\"browser\"}".to_vec())]);
        for _ in 0..3 { assert_eq!(check(&feed, &dir, 1, None), Ok(None)) }
        let waiting = Staged { version: [9, 9, 9], setup: dir.join("x"), since: 5 };
        let newer = latest_json("browser", 2.into(), "v9.9.9", SETUP, 10, SHA);
        let feed = serve(vec![(200, newer.into_bytes())]);
        assert_eq!(check(&feed, &dir, 1, Some(&waiting)), Ok(Some(waiting.clone())), "the same release isn't fetched twice");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exo_browsers_own_setup_reads_as_one_and_other_programs_do_not() {
        let setup = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/ExoBrowser-Setup.exe");
        if setup.is_file() { assert!(is_browser_setup(&setup)) }
        if let Ok(me) = std::env::current_exe() { assert!(!is_browser_setup(&me)) }
        assert!(!is_browser_setup(Path::new(r"C:\Windows\notepad.exe")));
        assert!(version_strings(Path::new(r"C:\Windows\System32\kernel32.dll"), &["FileDescription"]).is_some());
    }
}
