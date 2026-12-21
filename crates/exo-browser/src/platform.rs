//! Windows glue: being the default browser, launch arguments, and showing files.

use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const APP: &str = "Exo Browser";
const CLIENT: &str = r"Software\Clients\StartMenuInternet\ExoBrowser";
const URL_CLASS: &str = "ExoBrowserURL";
const HTML_CLASS: &str = "ExoBrowserHTML";

/// What a launch asks for: pages to open, or a registry chore.
#[derive(Debug, Default, PartialEq)]
pub struct Launch {
    pub urls: Vec<String>,
    pub private: bool,
    pub register: bool,
    pub unregister: bool,
}

/// Reads the command line. Windows starts a default browser with `--single-argument <url>`:
/// everything after that flag is one address, whatever it holds.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Launch {
    let mut launch = Launch::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--single-argument" => {
                let rest: Vec<String> = args.by_ref().collect();
                let url = rest.join(" ");
                if !url.trim().is_empty() { launch.urls.push(url.trim().to_string()); }
            }
            "--private" | "--incognito" | "-private" => launch.private = true,
            "--register" => launch.register = true,
            "--unregister" => launch.unregister = true,
            a if a.starts_with('-') => {}
            a if !a.trim().is_empty() => launch.urls.push(a.trim().to_string()),
            _ => {}
        }
    }
    launch
}

fn reg(args: &[&str]) -> Result<(), String> {
    let mut cmd = Command::new("reg.exe");
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

fn set(key: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    let full = format!(r"HKCU\{key}");
    match name {
        Some(n) => reg(&["add", &full, "/v", n, "/t", "REG_SZ", "/d", value, "/f"]),
        None => reg(&["add", &full, "/ve", "/t", "REG_SZ", "/d", value, "/f"]),
    }
}

/// Registers this executable with Windows as a browser for the signed-in user (no admin), so it
/// is offered under Default apps. Windows lets only the user make it the default.
pub fn register(exe: &Path) -> Result<(), String> {
    let exe = exe.to_string_lossy();
    let icon = format!("{exe},0");
    let open = format!("\"{exe}\" --single-argument %1");
    for class in [URL_CLASS, HTML_CLASS] {
        let key = format!(r"Software\Classes\{class}");
        set(&key, None, if class == URL_CLASS { "Exo Browser URL" } else { "Exo Browser Document" })?;
        if class == URL_CLASS { set(&key, Some("URL Protocol"), "")?; }
        set(&format!(r"{key}\DefaultIcon"), None, &icon)?;
        set(&format!(r"{key}\shell\open\command"), None, &open)?;
    }
    set(CLIENT, None, APP)?;
    set(&format!(r"{CLIENT}\DefaultIcon"), None, &icon)?;
    set(&format!(r"{CLIENT}\shell\open\command"), None, &format!("\"{exe}\""))?;
    let caps = format!(r"{CLIENT}\Capabilities");
    set(&caps, Some("ApplicationName"), APP)?;
    set(&caps, Some("ApplicationDescription"), "A small, quiet browser.")?;
    set(&caps, Some("ApplicationIcon"), &icon)?;
    set(&format!(r"{caps}\StartMenu"), Some("StartMenuInternet"), "ExoBrowser")?;
    for scheme in ["http", "https"] { set(&format!(r"{caps}\URLAssociations"), Some(scheme), URL_CLASS)?; }
    for ext in [".htm", ".html", ".shtml", ".xht", ".xhtml", ".svg", ".pdf", ".webp"] {
        set(&format!(r"{caps}\FileAssociations"), Some(ext), HTML_CLASS)?;
    }
    set(r"Software\RegisteredApplications", Some(APP), &caps)?;
    Ok(())
}

/// Takes back everything [`register`] wrote.
pub fn unregister() -> Result<(), String> {
    let _ = reg(&["delete", r"HKCU\Software\RegisteredApplications", "/v", APP, "/f"]);
    for key in [CLIENT.to_string(), format!(r"Software\Classes\{URL_CLASS}"), format!(r"Software\Classes\{HTML_CLASS}")] {
        let _ = reg(&["delete", &format!(r"HKCU\{key}"), "/f"]);
    }
    Ok(())
}

/// Registers, then opens Windows' Default apps page for this browser.
pub fn make_default() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    register(&exe)?;
    open_uri("ms-settings:defaultapps?registeredAppUser=Exo%20Browser");
    Ok(())
}

/// Whether Windows sends https links here.
#[cfg(windows)]
pub fn is_default() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    const SUBKEY: &str = "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice\0";
    const VALUE: &str = "ProgId\0";
    let subkey: Vec<u16> = SUBKEY.encode_utf16().collect();
    let value: Vec<u16> = VALUE.encode_utf16().collect();
    let mut buf = [0u16; 128];
    let mut bytes = (buf.len() * std::mem::size_of::<u16>()) as u32;
    // SAFETY: NUL-terminated UTF-16 strings and a stack buffer whose byte length is passed in `bytes`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 { return false }
    let len = (bytes as usize / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]);
    text.trim_end_matches('\0').contains(URL_CLASS)
}

#[cfg(not(windows))]
pub fn is_default() -> bool { false }

fn open_uri(uri: &str) {
    let mut cmd = Command::new("explorer.exe");
    cmd.arg(uri);
    let _ = cmd.spawn();
}

pub(crate) mod download;

/// Opens a file or folder with what Windows opens it with.
pub fn open(path: &Path) {
    let _ = Command::new("explorer.exe").arg(path).spawn();
}

/// The single-instance name: one per data folder, so a test copy never hands off to the real one.
pub fn instance_id(data_dir: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data_dir.to_string_lossy().to_lowercase().bytes() { h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3); }
    format!("app.exo.browser.{h:016x}")
}

/// Where downloads land by default: the user's Downloads known folder
/// (which may have been moved), else the profile's Downloads.
pub fn downloads_dir() -> PathBuf {
    #[cfg(windows)]
    {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Downloads, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath};
        // SAFETY: the shell allocates the returned string; it is freed once.
        if let Ok(name) = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KNOWN_FOLDER_FLAG(0), None) } {
            // SAFETY: a successful call returns a NUL-terminated string.
            let path = unsafe { name.to_string() }.ok();
            unsafe { CoTaskMemFree(Some(name.0.cast())) };
            if let Some(path) = path.filter(|p| !p.is_empty()) { return PathBuf::from(path) }
        }
    }
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads")).unwrap_or_else(std::env::temp_dir)
}

/// Exo's own window, when it is the one in front (a press just landed).
#[cfg(windows)]
pub fn own_window() -> Option<isize> {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain Win32 queries with an out-parameter on the stack.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() { return None }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (pid == GetCurrentProcessId())
            .then(|| GetAncestor(hwnd, GA_ROOT))
            .filter(|h| !h.is_null())
            .map(|h| h as isize)
    }
}

#[cfg(not(windows))]
pub fn own_window() -> Option<isize> { None }

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Launch { parse_args(a.iter().map(|s| s.to_string())) }

    #[test]
    fn launch_arguments() {
        assert_eq!(args(&["https://a.test", "b.test"]).urls, vec!["https://a.test", "b.test"]);
        assert_eq!(args(&["--single-argument", "https://a.test/?q=x", "--evil"]).urls, vec!["https://a.test/?q=x --evil"]);
        assert!(args(&["--private"]).private);
        assert!(args(&["--register"]).register);
        assert!(args(&["--flag-we-ignore", ""]).urls.is_empty());
    }

    #[test]
    fn instance_ids_differ_per_data_folder() {
        assert_ne!(instance_id(Path::new(r"C:\a")), instance_id(Path::new(r"C:\b")));
        assert_eq!(instance_id(Path::new(r"C:\A")), instance_id(Path::new(r"c:\a")));
    }
}
#[cfg(windows)]
pub fn control_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
    // SAFETY: reads the current state of a single modifier, with no pointers.
    unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) < 0 }
}

#[cfg(not(windows))]
pub fn control_held() -> bool { false }

/// Where the pointer is over this app's window, in the window's own units, when it is the
/// foreground window.
#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    pub x: f32,
    pub y: f32,
    pub inside: bool,
    /// At the window's (or, maximized, the screen's) left or top edge.
    pub at_left: bool,
    pub at_top: bool,
}

#[cfg(windows)]
pub fn pointer() -> Option<Pointer> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain Win32 queries on the foreground window with out-parameters that live on the stack.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() { return None }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != GetCurrentProcessId() { return None }
        let mut at = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut at) == 0 { return None }
        let mut origin = POINT { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut origin);
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(hwnd, &mut rc);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let inside = at.x >= origin.x && at.x < origin.x + rc.right && at.y >= origin.y && at.y < origin.y + rc.bottom;
        // A maximized window runs past the screen; the edge is the screen's then.
        let (left, top) = (origin.x.max(mi.rcMonitor.left), origin.y.max(mi.rcMonitor.top));
        let edge = (3.0 * scale) as i32;
        Some(Pointer {
            x: (at.x - origin.x) as f32 / scale,
            y: (at.y - origin.y) as f32 / scale,
            inside,
            at_left: inside && at.x <= left + edge,
            at_top: inside && at.y <= top + edge,
        })
    }
}

#[cfg(not(windows))]
pub fn pointer() -> Option<Pointer> { None }
