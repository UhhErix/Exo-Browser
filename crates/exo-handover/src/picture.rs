//! The updater's side: the picture taken, held in the window's place, and let go.

use crate::{
    READY_VARIABLE, blank, crop, draw_line, fade_alpha, held_event, inside, line_reach, line_rows,
    ready_event, visible_part,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The longest the picture waits for the new version after it starts.
const READY_MOST: Duration = Duration::from_secs(12);
/// The longest it holds before anything starts (an update that is refused or stuck).
const HOLD_MOST: Duration = Duration::from_secs(60);
/// A window of the new version up this long counts as drawn, should it never say so.
const SHOWN_SETTLE: Duration = Duration::from_millis(2500);

enum Ask {
    Launched(PathBuf),
    Progress(f32),
}

/// The picture, up. Dropping it lets the fade finish before the updater exits.
pub struct Held(());

impl Held {
    /// How far the update has come, 0 to 1: the line along the picture's top edge fills to it.
    pub fn progress(&self, fraction: f32) {
        send(Ask::Progress(fraction));
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        finish();
    }
}

/// Takes the picture of `window` (one of `app`'s, running from `folder`) and holds it in the
/// window's place, then tells the app, which waits for that before it closes. None when it can't:
/// the update then goes as before.
pub fn hold(app: &str, window: isize, folder: &Path) -> Option<Held> {
    hold_for(app, window, folder, std::process::id())
}

/// Like `hold`, with the ready event's number chosen by the caller: for an update whose new version
/// something else starts, told the event's name before this program ran.
pub fn hold_for(app: &str, window: isize, folder: &Path, ready: u32) -> Option<Held> {
    start(app, window, folder, ready).then_some(Held(()))
}

/// Holds the picture for an update something else swaps in: until the window has gone with its
/// program and the version after it is up. False when there is no picture (nothing waits then).
pub fn hold_until_replaced(app: &str, window: isize, folder: &Path, ready: u32) -> bool {
    let Some(held) = hold_for(app, window, folder, ready) else {
        return false;
    };
    wait_gone(window, HOLD_MOST);
    launched(folder);
    drop(held);
    true
}

/// A version of the app was started from `folder`: the picture waits for it, then fades. A later
/// start (the version that is there again, after a failed one) is the one waited for.
pub fn launched(folder: &Path) {
    send(Ask::Launched(folder.to_path_buf()));
}

#[cfg(windows)]
pub use win::launch_env;
#[cfg(windows)]
use win::{finish, send, start, wait_gone};

/// The variable a start of the new version carries while a picture is held.
#[cfg(not(windows))]
pub fn launch_env() -> Option<(&'static str, String)> {
    None
}
#[cfg(not(windows))]
fn start(_app: &str, _window: isize, _folder: &Path, _ready: u32) -> bool {
    false
}
#[cfg(not(windows))]
fn wait_gone(_window: isize, _most: Duration) {}
#[cfg(not(windows))]
fn send(_ask: Ask) {}
#[cfg(not(windows))]
fn finish() {}

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
    use std::thread::JoinHandle;
    use std::time::Instant;
    use windows::Win32::Foundation::{
        COLORREF, CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WAIT_OBJECT_0,
        WPARAM,
    };
    use windows::Win32::Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DwmGetWindowAttribute, DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        HBITMAP, HDC, HGDIOBJ, ReleaseDC, SelectObject,
    };
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, OpenEventW, OpenProcess, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, SetEvent,
        WaitForSingleObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GW_HWNDPREV,
        GW_OWNER, GetForegroundWindow, GetWindow, GetWindowRect, GetWindowThreadProcessId,
        HWND_TOP, IDC_APPSTARTING, IsIconic, IsWindow, IsWindowVisible, IsZoomed, LoadCursorW, MSG,
        PM_REMOVE, PeekMessageW, RegisterClassExW, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA,
        UpdateLayeredWindow, WM_CLOSE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_POPUP,
    };
    use windows::core::{BOOL, PCWSTR, PWSTR, w};

    /// PrintWindow's PW_RENDERFULLCONTENT: what DirectX and DWM drew too, not only GDI.
    const FULL_CONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    const CLASS: PCWSTR = w!("ExoUpdateHandover");

    struct Active {
        tx: Sender<Ask>,
        thread: JoinHandle<()>,
        ready: String,
    }

    static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

    struct Picture {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        round: bool,
        /// The window was the one in use: the picture stays on top of everything until it fades.
        /// Otherwise it sits just where the window was among the others.
        in_use: bool,
        window: isize,
        bgra: Vec<u8>,
    }

    /// The picture's window and the bitmap it shows, kept so the line can be drawn into it.
    struct Shown {
        window: HWND,
        dc: HDC,
        bitmap: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u8,
    }

    pub(super) fn start(app: &str, window: isize, folder: &Path, ready_number: u32) -> bool {
        let target = HWND(window as *mut _);
        if !owned_by(target, folder) {
            return false;
        }
        let Some(picture) = take(target) else {
            return false;
        };
        let ready = ready_event(app, ready_number);
        let Some(ready_handle) = create_event(&ready) else {
            return false;
        };
        let (shown_tx, shown_rx) = channel::<bool>();
        let (tx, rx) = channel::<Ask>();
        let thread = std::thread::spawn(move || held_thread(picture, ready_handle, rx, shown_tx));
        if !shown_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false)
        {
            // A picture that does come up after all finds nobody holding it and goes at once.
            return false;
        }
        set_event(&held_event(app, window));
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Active { tx, thread, ready });
        true
    }

    pub(super) fn wait_gone(window: isize, most: Duration) {
        let since = Instant::now();
        // SAFETY: only asks whether the handle still names a window.
        while unsafe { IsWindow(Some(HWND(window as *mut _))) }.as_bool() && since.elapsed() < most
        {
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    pub fn launch_env() -> Option<(&'static str, String)> {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|active| (READY_VARIABLE, active.ready.clone()))
    }

    pub(super) fn send(ask: Ask) {
        if let Some(active) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = active.tx.send(ask);
        }
    }

    pub(super) fn finish() {
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(active) = active {
            drop(active.tx);
            let _ = active.thread.join();
        }
    }

    fn held_thread(picture: Picture, ready: isize, rx: Receiver<Ask>, shown: Sender<bool>) {
        let Some(mut up) = show(&picture) else {
            let _ = shown.send(false);
            close_handle(ready);
            return;
        };
        let _ = shown.send(true);
        let rows = line_rows(picture.h);
        let mut reached = 0;
        let held_since = Instant::now();
        let mut waiting: Option<(Instant, PathBuf)> = None;
        let mut seen: Option<Instant> = None;
        loop {
            pump();
            let mut gone = false;
            loop {
                match rx.try_recv() {
                    Ok(Ask::Launched(folder)) => {
                        if reached > 0 {
                            up.line(&picture, rows, reached, picture.w);
                            reached = picture.w;
                        }
                        waiting = Some((Instant::now(), folder));
                        seen = None;
                    }
                    Ok(Ask::Progress(fraction)) => {
                        let reach = line_reach(picture.w, fraction);
                        if reach > reached {
                            up.line(&picture, rows, reached, reach);
                            reached = reach;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        gone = true;
                        break;
                    }
                }
            }
            let done = match &waiting {
                Some((since, folder)) => {
                    if seen.is_none() && app_window_shown(folder, up.window) {
                        seen = Some(Instant::now());
                    }
                    event_set(ready)
                        || seen.is_some_and(|at| at.elapsed() >= SHOWN_SETTLE)
                        || since.elapsed() >= READY_MOST
                }
                None => gone || held_since.elapsed() >= HOLD_MOST,
            };
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        fade(&up, &picture);
        up.close();
        close_handle(ready);
    }

    impl Shown {
        fn line(&mut self, picture: &Picture, rows: i32, from: i32, to: i32) {
            // SAFETY: `bits` is this bitmap's memory, w×h pixels of four bytes, alive until `close`.
            let bgra = unsafe {
                std::slice::from_raw_parts_mut(self.bits, (picture.w * picture.h * 4) as usize)
            };
            draw_line(bgra, picture.w, rows, from, to);
            let at = POINT {
                x: picture.x,
                y: picture.y,
            };
            let size = SIZE {
                cx: picture.w,
                cy: picture.h,
            };
            let origin = POINT { x: 0, y: 0 };
            // SAFETY: this thread's own layered window, shown from its own bitmap.
            let _ = unsafe {
                UpdateLayeredWindow(
                    self.window,
                    None,
                    Some(&at),
                    Some(&size),
                    Some(self.dc),
                    Some(&origin),
                    COLORREF(0),
                    Some(&blend(255)),
                    ULW_ALPHA,
                )
            };
        }

        fn close(self) {
            // SAFETY: the objects made in `show`, released once, here.
            unsafe {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bitmap.into());
                let _ = DeleteDC(self.dc);
                let _ = DestroyWindow(self.window);
            }
        }
    }

    fn fade(up: &Shown, picture: &Picture) {
        let start = Instant::now();
        loop {
            let alpha = fade_alpha(start.elapsed());
            let at = POINT {
                x: picture.x,
                y: picture.y,
            };
            // SAFETY: changing only the opacity of this thread's own layered window.
            let _ = unsafe {
                UpdateLayeredWindow(
                    up.window,
                    None,
                    Some(&at),
                    None,
                    None,
                    None,
                    COLORREF(0),
                    Some(&blend(alpha)),
                    ULW_ALPHA,
                )
            };
            if alpha == 0 {
                break;
            }
            pump();
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    fn blend(alpha: u8) -> BLENDFUNCTION {
        BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        }
    }

    unsafe extern "system" fn held_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // The picture goes only when the new version is there; Alt+F4 on it does nothing.
        if message == WM_CLOSE {
            return LRESULT(0);
        }
        // SAFETY: the default handling of a message to this window, as Windows asks.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn show(picture: &Picture) -> Option<Shown> {
        // SAFETY: plain Win32 calls on objects made here and kept in `Shown`; the DIB's bits are
        // written only within its size.
        unsafe {
            let instance = GetModuleHandleW(None).ok()?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(held_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_APPSTARTING).unwrap_or_default(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&class);
            let on_top = if picture.in_use {
                WS_EX_TOPMOST
            } else {
                Default::default()
            };
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | on_top,
                CLASS,
                w!("Updating"),
                WS_POPUP,
                picture.x,
                picture.y,
                picture.w,
                picture.h,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .ok()?;
            if picture.round {
                let round = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    window,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &round as *const _ as *const _,
                    size_of_val(&round) as u32,
                );
            }
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                Some(screen),
                &bitmap_info(picture.w, picture.h),
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            );
            ReleaseDC(None, screen);
            let Ok(bitmap) = bitmap else {
                let _ = DeleteDC(dc);
                let _ = DestroyWindow(window);
                return None;
            };
            std::ptr::copy_nonoverlapping(
                picture.bgra.as_ptr(),
                bits as *mut u8,
                picture.bgra.len(),
            );
            let old = SelectObject(dc, bitmap.into());
            let up = Shown {
                window,
                dc,
                bitmap,
                old,
                bits: bits as *mut u8,
            };
            let at = POINT {
                x: picture.x,
                y: picture.y,
            };
            let size = SIZE {
                cx: picture.w,
                cy: picture.h,
            };
            let origin = POINT { x: 0, y: 0 };
            if UpdateLayeredWindow(
                window,
                None,
                Some(&at),
                Some(&size),
                Some(dc),
                Some(&origin),
                COLORREF(0),
                Some(&blend(255)),
                ULW_ALPHA,
            )
            .is_err()
            {
                up.close();
                return None;
            }
            if picture.in_use {
                let _ = ShowWindow(window, SW_SHOW);
                let _ = SetForegroundWindow(window);
            } else {
                let above = GetWindow(HWND(picture.window as *mut _), GW_HWNDPREV).ok();
                let after = above.filter(|above| *above != window).unwrap_or(HWND_TOP);
                let _ = SetWindowPos(
                    window,
                    Some(after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            pump();
            Some(up)
        }
    }

    fn take(window: HWND) -> Option<Picture> {
        // SAFETY: read-only questions about another window, and a DIB made, filled by PrintWindow and released here.
        unsafe {
            if !IsWindow(Some(window)).as_bool()
                || !IsWindowVisible(window).as_bool()
                || IsIconic(window).as_bool()
                || cloaked(window)
            {
                return None;
            }
            let mut outer = RECT::default();
            GetWindowRect(window, &mut outer).ok()?;
            let mut bounds = RECT::default();
            if DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut bounds as *mut _ as *mut _,
                size_of::<RECT>() as u32,
            )
            .is_err()
            {
                bounds = outer;
            }
            let (full_w, full_h) = (outer.right - outer.left, outer.bottom - outer.top);
            if !(1..=16384).contains(&full_w) || !(1..=16384).contains(&full_h) {
                return None;
            }
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                Some(screen),
                &bitmap_info(full_w, full_h),
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            );
            ReleaseDC(None, screen);
            let Ok(bitmap) = bitmap else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bitmap.into());
            let printed = PrintWindow(window, dc, FULL_CONTENT).as_bool();
            let full =
                std::slice::from_raw_parts(bits as *const u8, (full_w * full_h * 4) as usize)
                    .to_vec();
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            if !printed {
                return None;
            }
            let (x, y, w, h) = visible_part(
                (outer.left, outer.top, outer.right, outer.bottom),
                (bounds.left, bounds.top, bounds.right, bounds.bottom),
            );
            let bgra = crop(&full, full_w, x, y, w, h);
            if blank(&bgra) {
                return None;
            }
            Some(Picture {
                x: outer.left + x,
                y: outer.top + y,
                w,
                h,
                round: !IsZoomed(window).as_bool(),
                in_use: GetForegroundWindow() == window,
                window: window.0 as isize,
                bgra,
            })
        }
    }

    #[cfg(test)]
    pub(super) fn picture_of(window: isize) -> Option<(i32, i32, Vec<u8>)> {
        take(HWND(window as *mut _)).map(|picture| (picture.w, picture.h, picture.bgra))
    }

    fn bitmap_info(w: i32, h: i32) -> BITMAPINFO {
        BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn cloaked(window: HWND) -> bool {
        let mut value = 0u32;
        // SAFETY: a u32 out-parameter of the size given.
        let asked = unsafe {
            DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED,
                &mut value as *mut _ as *mut _,
                size_of::<u32>() as u32,
            )
        };
        asked.is_ok() && value != 0
    }

    fn owned_by(window: HWND, folder: &Path) -> bool {
        let mut pid = 0u32;
        // SAFETY: an out-parameter for the window's process id.
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        pid != 0 && image_of(pid).is_some_and(|image| inside(&image, folder))
    }

    fn image_of(pid: u32) -> Option<PathBuf> {
        // SAFETY: a query-only handle, closed here; the name is read within the buffer's length.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = [0u16; 1024];
            let mut len = buffer.len() as u32;
            let named = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(process);
            named.then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize])))
        }
    }

    struct Search<'a> {
        folder: &'a Path,
        except: HWND,
        found: bool,
    }

    unsafe extern "system" fn each_window(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Search` `app_window_shown` passed, alive for the whole enumeration.
        let search = unsafe { &mut *(data.0 as *mut Search) };
        // SAFETY: read-only questions about a window Windows just listed.
        let shown = unsafe {
            window != search.except
                && IsWindowVisible(window).as_bool()
                && !IsIconic(window).as_bool()
                && GetWindow(window, GW_OWNER).is_err()
                && !cloaked(window)
        };
        if shown && owned_by(window, search.folder) {
            search.found = true;
            return BOOL(0);
        }
        BOOL(1)
    }

    fn app_window_shown(folder: &Path, except: HWND) -> bool {
        let mut search = Search {
            folder,
            except,
            found: false,
        };
        // SAFETY: the callback reads `search` only during this call.
        let _ = unsafe {
            EnumWindows(
                Some(each_window),
                LPARAM(&mut search as *mut Search as isize),
            )
        };
        search.found
    }

    fn create_event(name: &str) -> Option<isize> {
        let wide = wide(name);
        // SAFETY: a NUL-terminated name that outlives the call.
        let handle = unsafe { CreateEventW(None, true, false, PCWSTR(wide.as_ptr())) }.ok()?;
        Some(handle.0 as isize)
    }

    fn event_set(handle: isize) -> bool {
        // SAFETY: a handle this process made and still holds.
        unsafe { WaitForSingleObject(HANDLE(handle as *mut _), 0) == WAIT_OBJECT_0 }
    }

    fn close_handle(handle: isize) {
        // SAFETY: a handle this process made, closed once.
        let _ = unsafe { CloseHandle(HANDLE(handle as *mut _)) };
    }

    fn set_event(name: &str) {
        let wide = wide(name);
        // SAFETY: a NUL-terminated name; the handle opened here is closed here.
        unsafe {
            if let Ok(handle) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wide.as_ptr())) {
                let _ = SetEvent(handle);
                let _ = CloseHandle(handle);
            }
        }
    }

    fn pump() {
        let mut message = MSG::default();
        // SAFETY: this thread's own message queue.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}
#[cfg(all(test, windows))]
mod live {
    use super::*;
    use crate::blank;

    #[cfg(windows)]
    #[test]
    #[ignore = "opens windows on the desktop: run only when nobody is using it"]
    fn the_picture_takes_the_windows_place_and_fades_once_the_new_version_says_it_is_up() {
        use std::time::Instant;
        use windows::Win32::Foundation::{CloseHandle, HWND, RECT, WAIT_OBJECT_0};
        use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
        use windows::Win32::System::Threading::{
            CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CW_USEDEFAULT, CreateWindowExW, DispatchMessageW, FindWindowW, GetMessageW,
            GetWindowRect, IsWindow, MSG, PostMessageW, SW_SHOW, SetForegroundWindow, ShowWindow,
            TranslateMessage, WINDOW_EX_STYLE, WM_CLOSE, WS_OVERLAPPEDWINDOW,
        };
        use windows::core::{HSTRING, PCWSTR, w};

        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(30));
            eprintln!("the hand-over test is stuck");
            std::process::exit(3);
        });
        let app = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel::<isize>();
        let owner = std::thread::spawn(move || unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Exo hand-over test"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                900,
                600,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
            tx.send(window.0 as isize).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
                if !IsWindow(Some(window)).as_bool() {
                    break;
                }
            }
        });
        let window = rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let target = HWND(window as *mut _);

        unsafe {
            let held_name = HSTRING::from(held_event("ExoTest", window));
            let app_side = CreateEventW(None, true, false, PCWSTR(held_name.as_ptr())).unwrap();
            let picture = hold("ExoTest", window, &app).expect("a picture of a window on screen");
            assert_eq!(
                WaitForSingleObject(app_side, 0),
                WAIT_OBJECT_0,
                "the app is told the picture is up"
            );
            assert!(
                launch_env().is_some_and(|(name, value)| name == READY_VARIABLE
                    && value == ready_event("ExoTest", std::process::id()))
            );

            let shown =
                FindWindowW(w!("ExoUpdateHandover"), None).expect("the picture is a window");
            let mut bounds = RECT::default();
            DwmGetWindowAttribute(
                target,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut bounds as *mut _ as *mut _,
                size_of::<RECT>() as u32,
            )
            .unwrap();
            let mut placed = RECT::default();
            GetWindowRect(shown, &mut placed).unwrap();
            assert_eq!(
                (placed.left, placed.top, placed.right, placed.bottom),
                (bounds.left, bounds.top, bounds.right, bounds.bottom)
            );

            let shown_at = shown.0 as isize;
            let (w, h, before) = win::picture_of(shown_at).expect("the picture can be read back");
            picture.progress(0.5);
            std::thread::sleep(Duration::from_millis(150));
            let (_, _, after) = win::picture_of(shown_at).expect("the picture can be read back");
            let rows = crate::line_rows(h);
            let near = |a: u8, b: u8| a.abs_diff(b) <= 3;
            for row in [0, rows - 1, rows] {
                for x in [0, w / 4, w / 2 - 2, w / 2 + 2, w - 1] {
                    let at = ((row * w + x) * 4) as usize;
                    let lit = row < rows && x < w / 2;
                    let want = if lit {
                        ((u16::from(before[at]) + 255 * 7) / 8) as u8
                    } else {
                        before[at]
                    };
                    assert!(
                        near(after[at], want),
                        "row {row} x {x}: {} -> {}, want {want}",
                        before[at],
                        after[at]
                    );
                }
            }

            let _ = PostMessageW(
                Some(target),
                WM_CLOSE,
                Default::default(),
                Default::default(),
            );
            owner.join().unwrap();
            launched(&app);
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                IsWindow(Some(shown)).as_bool(),
                "it holds until the new version is up"
            );

            let ready_name = HSTRING::from(ready_event("ExoTest", std::process::id()));
            let ready = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(ready_name.as_ptr())).unwrap();
            let _ = SetEvent(ready);
            let _ = CloseHandle(ready);
            let at = Instant::now();
            drop(picture);
            assert!(
                at.elapsed() < Duration::from_secs(1),
                "it fades at once: {:?}",
                at.elapsed()
            );
            assert!(!IsWindow(Some(shown)).as_bool());
            assert!(launch_env().is_none());
            let _ = CloseHandle(app_side);
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "reads a running app's window: set EXO_HANDOVER_WINDOW and EXO_HANDOVER_SHOT"]
    fn a_running_rune_window_comes_out_as_a_real_picture() {
        let window: isize = std::env::var("EXO_HANDOVER_WINDOW")
            .unwrap()
            .parse()
            .unwrap();
        let (w, h, bgra) = win::picture_of(window).expect("a picture of the window");
        assert!(!blank(&bgra));
        let mut bmp = Vec::with_capacity(54 + bgra.len());
        let size = (54 + bgra.len()) as u32;
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&size.to_le_bytes());
        bmp.extend_from_slice(&[0, 0, 0, 0]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&w.to_le_bytes());
        bmp.extend_from_slice(&(-h).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&[0; 24]);
        bmp.extend_from_slice(&bgra);
        std::fs::write(std::env::var("EXO_HANDOVER_SHOT").unwrap(), bmp).unwrap();
    }

    #[test]
    #[ignore = "opens windows on the desktop: run only when nobody is using it"]
    fn a_picture_held_for_another_swap_waits_for_the_window_to_go_and_the_new_version_to_say_so() {
        use std::time::Instant;
        use windows::Win32::Foundation::{CloseHandle, HWND};
        use windows::Win32::System::Threading::{
            CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CW_USEDEFAULT, CreateWindowExW, DispatchMessageW, FindWindowW, GetMessageW, IsWindow,
            MSG, PostMessageW, SW_SHOW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_CLOSE,
            WS_OVERLAPPEDWINDOW,
        };
        use windows::core::{HSTRING, PCWSTR, w};
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(30));
            eprintln!("the hand-over test is stuck");
            std::process::exit(3);
        });

        let app = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel::<isize>();
        let owner = std::thread::spawn(move || unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Exo hand-over test"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                700,
                500,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(window, SW_SHOW);
            tx.send(window.0 as isize).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
                if !IsWindow(Some(window)).as_bool() {
                    break;
                }
            }
        });
        let window = rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(400));

        unsafe {
            let held_name = HSTRING::from(held_event("ExoTest", window));
            let app_side = CreateEventW(None, true, false, PCWSTR(held_name.as_ptr())).unwrap();
            let folder = app.clone();
            let holder =
                std::thread::spawn(move || hold_until_replaced("ExoTest", window, &folder, 4242));
            assert_eq!(
                WaitForSingleObject(app_side, 3000),
                windows::Win32::Foundation::WAIT_OBJECT_0,
                "the picture is up"
            );
            let shown =
                FindWindowW(w!("ExoUpdateHandover"), None).expect("the picture is a window");

            std::thread::sleep(Duration::from_millis(300));
            assert!(
                IsWindow(Some(shown)).as_bool(),
                "it holds while the window is there"
            );
            let _ = PostMessageW(
                Some(HWND(window as *mut _)),
                WM_CLOSE,
                Default::default(),
                Default::default(),
            );
            owner.join().unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                IsWindow(Some(shown)).as_bool(),
                "and after it, until the new version says it is up"
            );

            let ready_name = HSTRING::from(ready_event("ExoTest", 4242));
            let ready = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(ready_name.as_ptr())).unwrap();
            let _ = SetEvent(ready);
            let _ = CloseHandle(ready);
            let at = Instant::now();
            assert!(holder.join().unwrap(), "a picture was held");
            assert!(
                at.elapsed() < Duration::from_secs(1),
                "it fades at once: {:?}",
                at.elapsed()
            );
            assert!(!IsWindow(Some(shown)).as_bool());
            let _ = CloseHandle(app_side);
        }
    }
}
