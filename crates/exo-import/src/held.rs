//! Files another program keeps to itself while it runs (a browser's cookies and passwords):
//! finding that program through Windows' Restart Manager, closing its windows as a click on
//! their close buttons would, and opening it again afterwards (Chromium browsers with the tabs
//! they had).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Whether a read failed because another program holds the file (Windows' sharing violation).
pub fn is_held(error: &str) -> bool { error.contains("os error 32") }

/// Programs closed for a moment and not yet opened again.
static PAUSED: AtomicUsize = AtomicUsize::new(0);

/// Waits (up to `limit`) until every program closed for an import is open again; called before
/// this app quits or restarts, so a browser it closed is never left closed.
pub fn wait_for_reopen(limit: Duration) {
    let until = Instant::now() + limit;
    while PAUSED.load(Ordering::SeqCst) > 0 && Instant::now() < until { std::thread::sleep(Duration::from_millis(50)); }
}

/// Whether a program is closed for an import right now (or about to be).
pub fn pausing() -> bool { PAUSED.load(Ordering::SeqCst) > 0 }

/// Held by an import that may close a program, from before its thread starts until it ends: this
/// app doesn't quit or restart under it.
pub struct Busy(());

impl Busy {
    pub fn new() -> Busy { PAUSED.fetch_add(1, Ordering::SeqCst); Busy(()) }
}

impl Default for Busy {
    fn default() -> Self { Busy::new() }
}

impl Drop for Busy {
    fn drop(&mut self) { PAUSED.fetch_sub(1, Ordering::SeqCst); }
}

/// A program whose windows were asked to close. It is opened again by [`Paused::resume`], or
/// when this is dropped (a failed read, a panic): a close always has its reopen.
pub struct Paused {
    /// The program, by its file.
    pub exe: PathBuf,
    /// What it is opened again with (a Chromium browser: its profile and last session's tabs).
    args: Vec<String>,
    /// Its processes when it was asked to close.
    pids: Vec<u32>,
    reopened: bool,
}

impl Paused {
    /// Opens the program again (a Chromium browser with its last session's tabs).
    pub fn resume(mut self) -> Result<(), String> { self.reopen() }

    fn reopen(&mut self) -> Result<(), String> {
        if self.reopened { return Ok(()) }
        self.reopened = true;
        let result = self.launch();
        PAUSED.fetch_sub(1, Ordering::SeqCst);
        result
    }

    fn launch(&self) -> Result<(), String> {
        // It never closed (a dialog asked something): its windows are still there.
        #[cfg(windows)]
        if has_windows(&self.pids) { return Ok(()) }
        let mut cmd = std::process::Command::new(&self.exe);
        // Its own program: nothing of ours (our error output, say) handed to it.
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        cmd.args(&self.args);
        cmd.spawn().map(drop).map_err(|e| format!("{} couldn't be opened again: {e}", self.exe.display()))
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        if let Err(e) = self.reopen() { eprintln!("exo-import: {e}"); }
    }
}

/// Closes the browser holding `files` for a moment: its windows are asked to close (as a click
/// on their close buttons would), then this waits (up to `wait`) for the files to come free.
/// Only a holder that is this browser is touched: its program file is named one of `names`,
/// it runs in this Windows session, and it is the process Windows reported (not a later one with
/// its number). `None` when nothing holds the files (read them as they are). `args` are what
/// it is opened again with.
#[cfg(windows)]
pub fn pause(files: &[PathBuf], names: &[&str], args: Vec<String>, wait: Duration) -> Result<Option<Paused>, String> {
    let holders = holders(files)?;
    if holders.is_empty() { return Ok(None) }
    let ours = session(std::process::id());
    let mut exe = None;
    let mut others = Vec::new();
    for (pid, started) in holders {
        let Some(path) = image(pid, Some(started)) else { continue };
        let file = path.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        if names.iter().any(|n| n.eq_ignore_ascii_case(&file)) && ours.is_some() && session(pid) == ours {
            exe.get_or_insert((path, pid));
        } else if !others.contains(&file) {
            others.push(file);
        }
    }
    let Some((exe, holder)) = exe else {
        return Err(if others.is_empty() { "Windows couldn't tell what holds its files".into() } else { format!("{} holds its files", others.join(", ")) });
    };
    // This browser is the holder's whole family of processes (the holder may be a helper of
    // it): its first ancestor of the same program, and what came of that. Another copy of the
    // program (another profile, run on its own) isn't touched.
    let all = instance(holder, &exe)?;
    PAUSED.fetch_add(1, Ordering::SeqCst);
    let paused = Paused { exe, args, pids: all.clone(), reopened: false };
    close_windows(&all);
    // The files, not the processes: a browser left running in the background (for its apps) can
    // let go of them and keep a process.
    let until = Instant::now() + wait;
    while Instant::now() < until && !free(files) { std::thread::sleep(Duration::from_millis(200)); }
    Ok(Some(paused))
}

#[cfg(not(windows))]
pub fn pause(_files: &[PathBuf], _names: &[&str], _args: Vec<String>, _wait: Duration) -> Result<Option<Paused>, String> { Ok(None) }

/// Whether every one of `files` that exists opens (no other program holds it).
fn free(files: &[PathBuf]) -> bool {
    files.iter().filter(|f| f.is_file()).all(|f| !std::fs::File::open(f).is_err_and(|e| e.raw_os_error() == Some(32)))
}

/// The Windows session a process runs in.
#[cfg(windows)]
fn session(pid: u32) -> Option<u32> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut id = 0u32;
    // SAFETY: id is a local out-parameter.
    (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
}

/// The processes holding any of `files`, as Windows' Restart Manager sees them, each with
/// when it started (a FILETIME, as one number).
#[cfg(windows)]
fn holders(files: &[PathBuf]) -> Result<Vec<(u32, u64)>, String> {
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
    };
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: session and key are local out-parameters of the sizes the API asks for.
    let err = unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) };
    if err != 0 { return Err(format!("Windows couldn't look (error {err})")) }
    let wide: Vec<Vec<u16>> = files.iter().map(|f| wide_nul(f)).collect();
    let names: Vec<*const u16> = wide.iter().map(|w| w.as_ptr()).collect();
    let result = (|| {
        // SAFETY: names points at NUL-terminated paths that outlive the call.
        let err = unsafe { RmRegisterResources(session, names.len() as u32, names.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) };
        if err != 0 { return Err(format!("Windows couldn't look at the files (error {err})")) }
        let (mut needed, mut count, mut reasons) = (0u32, 0u32, 0u32);
        // SAFETY: asking for the size first, with no buffer.
        let err = unsafe { RmGetList(session, &mut needed, &mut count, std::ptr::null_mut(), &mut reasons) };
        if err == 0 { return Ok(Vec::new()) }
        if err != ERROR_MORE_DATA { return Err(format!("Windows couldn't tell what holds the files (error {err})")) }
        // SAFETY: RM_PROCESS_INFO is plain data; zeroes are a valid value for it.
        let mut apps: Vec<RM_PROCESS_INFO> = (0..needed).map(|_| unsafe { std::mem::zeroed() }).collect();
        count = needed;
        // SAFETY: apps holds `count` entries for the API to fill.
        let err = unsafe { RmGetList(session, &mut needed, &mut count, apps.as_mut_ptr(), &mut reasons) };
        if err != 0 { return Err(format!("Windows couldn't tell what holds the files (error {err})")) }
        Ok(apps.iter().take(count as usize).map(|a| {
            let t = a.Process.ProcessStartTime;
            (a.Process.dwProcessId, (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime))
        }).collect())
    })();
    // SAFETY: ends the session started above.
    unsafe { RmEndSession(session) };
    result
}

/// A process's program file; with `started`, only if it is the process that started then (a
/// number Windows reuses could name another one by now).
#[cfg(windows)]
fn image(pid: u32, started: Option<u64>) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    // SAFETY: the handle is closed below; buf and the times are local out-parameters of the sizes passed.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return None }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let same = match started {
            None => true,
            Some(t) => GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0
                && ((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)) == t,
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = same && QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

/// The processes of one running copy of a program: from `holder` up to its first ancestor of the
/// same program file, then everything of that program descended from it.
#[cfg(windows)]
fn instance(holder: u32, exe: &Path) -> Result<Vec<u32>, String> {
    let same = processes_of(exe)?;
    let mut root = holder;
    for _ in 0..64 {
        match same.iter().find(|(pid, _)| *pid == root).map(|(_, parent)| *parent) {
            Some(parent) if same.iter().any(|(pid, _)| *pid == parent) => root = parent,
            _ => break,
        }
    }
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let at = out[i];
        for (pid, parent) in &same {
            if *parent == at && !out.contains(pid) { out.push(*pid); }
        }
        i += 1;
    }
    Ok(out)
}

/// Every running process of a program (with its parent's number); an error when Windows
/// couldn't list them.
#[cfg(windows)]
fn processes_of(exe: &Path) -> Result<Vec<(u32, u32)>, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let Some(file) = exe.file_name().map(|f| f.to_string_lossy().to_lowercase()) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    // SAFETY: the snapshot is closed below; entry is sized as the API asks.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return Err("Windows couldn't list the running programs".into()) }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut entry) != 0;
        while more {
            let n = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            // Same file name first (cheap), then the same program file (another browser's
            // chrome.exe isn't this one).
            if String::from_utf16_lossy(&entry.szExeFile[..n]).to_lowercase() == file
                && image(entry.th32ProcessID, None).is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(exe.as_os_str())) {
                out.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            more = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    Ok(out)
}

/// Whether any of these processes has a visible top-level window.
#[cfg(windows)]
fn has_windows(pids: &[u32]) -> bool {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    struct Look<'a> { pids: &'a [u32], found: bool }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the Look below, alive for the whole EnumWindows call.
        let look = unsafe { &mut *(lparam as *mut Look) };
        let mut pid = 0;
        // SAFETY: plain window queries on a window Windows handed us.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if look.pids.contains(&pid) && unsafe { IsWindowVisible(hwnd) } != 0 { look.found = true; return 0 }
        1
    }
    if pids.is_empty() { return false }
    let mut look = Look { pids, found: false };
    // SAFETY: the callback uses look only during this call.
    unsafe { EnumWindows(Some(each), &mut look as *mut Look as LPARAM) };
    look.found
}

/// Asks every visible top-level window of these processes to close.
#[cfg(windows)]
fn close_windows(pids: &[u32]) {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE};
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the pids slice passed below, alive for the whole EnumWindows call.
        let pids = unsafe { &*(lparam as *const &[u32]) };
        let mut pid = 0;
        // SAFETY: plain window queries on a window Windows handed us.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pids.contains(&pid) && IsWindowVisible(hwnd) != 0 { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
        }
        1
    }
    let pids: &[u32] = pids;
    // SAFETY: the callback reads the slice only during this call.
    unsafe { EnumWindows(Some(each), &pids as *const &[u32] as LPARAM) };
}

#[cfg(windows)]
fn wide_nul(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_sharing_violation_is_a_held_file() {
        assert!(super::is_held("cannot copy C:\\x\\Cookies: The process cannot access the file because it is being used by another process. (os error 32)"));
        assert!(!super::is_held("cannot copy C:\\x\\Cookies: Access is denied. (os error 5)"));
    }
}
