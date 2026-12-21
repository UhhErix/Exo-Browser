//! WebView2 backend (Windows). One CoreWebView2Environment per Engine, one controller per tab.
//! Everything runs on the UI thread (COM STA); all WebView2 work is asynchronous callbacks.

use super::{
    DownloadId, DownloadState, EngineConfig, Event, Hwnd, PermissionId, PermissionKind,
    KeyRoute, KeySource, RequestFilter, ResourceKind, Sink, TabId, key_route,
};

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler, ZoomFactorChangedEventHandler,
    BytesReceivedChangedEventHandler, CapturePreviewCompletedHandler,
    ContainsFullScreenElementChangedEventHandler, ContentLoadingEventHandler, ContextMenuRequestedEventHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, CustomItemSelectedEventHandler,
    DOMContentLoadedEventHandler, DocumentTitleChangedEventHandler, DownloadStartingEventHandler, ExecuteScriptCompletedHandler,
    FrameCreatedEventHandler, FrameChildFrameCreatedEventHandler, FrameWebMessageReceivedEventHandler,
    FaviconChangedEventHandler, FocusChangedEventHandler, GetFaviconCompletedHandler, HistoryChangedEventHandler, LaunchingExternalUriSchemeEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, IsMutedChangedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler,
    BrowserExtensionRemoveCompletedHandler, ProfileAddBrowserExtensionCompletedHandler,
    ProfileGetBrowserExtensionsCompletedHandler, SourceChangedEventHandler, StateChangedEventHandler,
    TrySuspendCompletedHandler, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
    BasicAuthenticationRequestedEventHandler, ClientCertificateRequestedEventHandler,
    take_pwstr,
};
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
    VK_CONTROL, VK_F,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClientRect, GetForegroundWindow, KillTimer, SetTimer, GA_ROOT, SC_KEYMENU, WM_MOVE, WM_SIZE, WM_SYSCOMMAND, WM_TIMER,
    WM_WINDOWPOSCHANGED,
};
use windows::core::{BOOL, Interface, PCWSTR, PWSTR};

static NEXT_TAB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Download and permission ids, unique across engines for the same reason.
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

const SUBCLASS_ID: usize = 0x4578_6F50; // "ExoP"
const ROOT_SUBCLASS_ID: usize = 0x4578_6F52; // "ExoR"
const HOST_PAINT_SUBCLASS_ID: usize = 0x4578_6F42; // "ExoB"
const PERMISSION_TIMEOUT_MS: u32 = 60_000;
const DOWNLOAD_PROGRESS_INTERVAL_MS: u64 = 250;
const TIMER_ID_BASE: usize = 0x4578_1000;
const DEFAULT_BACKGROUND: [u8; 4] = [0x16, 0x16, 0x18, 0xFF];

type SubclassMap = HashMap<(isize, usize), Weak<RefCell<State>>>;

struct RootEntry {
    refs: usize,
    engines: Vec<Weak<RefCell<State>>>,
}

type RootMap = HashMap<isize, RootEntry>;

thread_local! {
    /// Maps (parent HWND, TabId) to the Engine state that owns the page, for the parent subclass proc.
    static SUBCLASSES: RefCell<SubclassMap> = RefCell::new(HashMap::new());
    /// Maps a top-level (root) HWND to the engines with live pages inside it.
    static ROOTS: RefCell<RootMap> = RefCell::new(HashMap::new());
}

thread_local! {
    static CLOCK_ORIGIN: Instant = Instant::now();
}

fn monotonic_ms() -> u64 {
    CLOCK_ORIGIN.with(|origin| origin.elapsed().as_millis() as u64)
}

/// NUL-terminated UTF-16 buffer for PCWSTR arguments.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hwnd_from(raw: Hwnd) -> HWND {
    HWND(raw as *mut c_void)
}

pub fn init_ui_thread() -> Result<(), String> {
    // SAFETY: OleInitialize takes an optional reserved pointer (always NULL) and must run on the UI thread.
    match unsafe { OleInitialize(None) } {
        Ok(()) => Ok(()),
        Err(e) => {
            if e.code() == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
                Err(
                    "init_ui_thread: this thread already has COM initialized in a different apartment (RPC_E_CHANGED_MODE); exo-webview needs a single-threaded apartment (STA)"
                        .into(),
                )
            } else {
                Err(format!("OleInitialize failed: {e}"))
            }
        }
    }
}

pub fn runtime_version() -> Option<String> {
    let mut version = PWSTR::null();
    // SAFETY: version is a valid out pointer; WebView2 allocates the returned string with CoTaskMemAlloc.
    match unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) } {
        Ok(()) => {
            let s = take_pwstr(version);
            if s.is_empty() { None } else { Some(s) }
        }
        Err(_) => None,
    }
}

pub struct Engine {
    state: Rc<RefCell<State>>,
}

struct State {
    sink: Sink,
    filter: Option<Rc<dyn RequestFilter>>,
    config: EngineConfig,
    env: Option<ICoreWebView2Environment>,
    env_failed: Option<String>,
    next_tab: u64,
    tabs: HashMap<TabId, TabEntry>,
    start_scripts: Vec<String>,
    extensions_loaded: bool,
    /// Where new downloads go, and whether the profile has been told.
    download_folder: Option<PathBuf>,
    download_folder_applied: bool,
    next_download: u64,
    downloads: HashMap<DownloadId, DownloadEntry>,
    next_permission: u64,
    permissions: HashMap<PermissionId, PermissionEntry>,
    next_timer: usize,
    background: [u8; 4],
    /// Cookies added before any page was open; they go in as the first one opens.
    pending_cookies: Vec<crate::Cookie>,
    /// A clear of site data asked for before any page existed: done before the first page loads.
    pending_clear: Option<Option<f64>>,
    /// Clears running: pages wait to load until all are done.
    clearing: u32,
    /// Clears begun so far: a site icon asked for before one is dropped when it comes.
    clear_gen: u64,
    /// Loads held back while a clear runs or the configured extensions go in (see `loads_wait`).
    held_loads: Vec<(ICoreWebView2, String)>,
    /// The configured extensions are being added again (see `loads_wait`).
    adding_extensions: bool,
    /// A clear among those running failed: the last to finish says so.
    clear_failed: bool,
    /// The browser process went away: said once, by the first page to notice.
    lost: bool,
    /// The engine's browser process (its popups are watched), once a page is made.
    browser_pid: u32,
}

impl State {
    /// Pages don't load while a clear runs (the load would come before it), nor while the
    /// configured extensions go in: adding one again reloads it, which leaves a page whose load
    /// is under way blank, and a page loaded before its extensions never gets their scripts.
    fn loads_wait(&self) -> bool { self.clearing > 0 || self.adding_extensions }

    /// Holds a page's load until loads may go; a newer address for the same page replaces the
    /// one held.
    fn hold_load(&mut self, page: ICoreWebView2, url: String) {
        self.held_loads.retain(|(p, _)| p.as_raw() != page.as_raw());
        self.held_loads.push((page, url));
    }
}

struct DownloadEntry {
    native_dialog: Option<TabId>,
    operation: ICoreWebView2DownloadOperation,
    throttle: ProgressThrottle,
}

struct PermissionEntry {
    args: ICoreWebView2PermissionRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    tab: TabId,
    timer_parent: HWND,
    timer_id: usize,
}

/// Keyboard input belongs to a committed, interactive document. A native
/// controller can have focus before one exists; a ready page can still be
/// loading images for seconds. Navigation events may interleave.
#[derive(Default)]
struct Document {
    id: Option<u64>,
    ready: bool,
    // A typed URL may already be shown before NavigationStarting arrives.
    requested: bool,
    pending: Option<u64>,
    background: Option<(Instant, u32, String)>,
}

impl Document {
    fn source_changed(&mut self, requested: &str, shown: &str) {
        if self.requested && exo_url::same_address(requested, shown) { self.requested = false; }
    }

    fn start(&mut self, id: u64) {
        self.requested = false;
        self.background = None;
        self.pending = Some(id);
    }

    fn commit(&mut self, id: u64) {
        if self.pending == Some(id) { self.pending = None; }
        self.id = Some(id);
        self.background = None;
        self.ready = false;
    }

    fn interactive(&mut self, id: u64) {
        if self.id == Some(id) { self.ready = true; }
    }

    fn complete(&mut self, id: u64) {
        // A 204 or download left the old page in place. A late completion
        // from a different navigation cannot lift the newer one's hold.
        if self.pending == Some(id) { self.pending = None; }
        self.interactive(id);
    }

    fn link_source(&self) -> Option<u64> {
        self.id.filter(|&id| id != 0 && !self.requested && self.pending.is_none())
    }

    // The renderer can suggest keeping focus here. It cannot request a
    // tab: only NewWindowRequested with a native user gesture can do that.
    fn background_click(&mut self, frame: u32, encoded: &str) {
        if encoded.is_empty() && self.background.as_ref().is_some_and(|(_, id, _)| *id != frame) { return }
        self.background = None;
        if encoded.is_empty() || encoded.len() > 6 * 32768 || self.link_source().is_none() { return }
        // The bridge receives the JSON string's contents, including any
        // escaped characters such as \u0026 in a query.
        if let Ok(url) = serde_json::from_str::<String>(&format!("\"{encoded}\""))
            && exo_url::previewable(&url)
        {
            self.background = Some((Instant::now(), frame, url));
        }
    }

    fn take_background(&mut self, frame: Option<u32>, url: &str) -> bool {
        self.background.take().is_some_and(|(at, id, address)| {
            Some(id) == frame && at.elapsed() <= Duration::from_secs(1)
                && self.link_source().is_some() && exo_url::same_address(&address, url)
        })
    }

    fn input_target(&self) -> Option<u64> {
        self.id.filter(|_| self.ready && !self.requested && self.pending.is_none())
    }
}

struct TabEntry {
    document: Document,
    parent: HWND,
    url: String,
    visible: Option<bool>,
    creating: bool,
    live: Option<LiveTab>,
    /// A navigation has gone through in it at least once (until then a reload goes to its address).
    loaded: bool,
    /// Nobody watches this page (an agent's): downloads, permissions, dialogs, other apps and
    /// non-web addresses are refused on the spot.
    unattended: bool,
    /// Callbacks share this flag directly, including during re-entrant COM
    /// calls. Opening this page as a tab keeps the live controller.
    preview: Rc<Cell<bool>>,
    /// Mute asked for before the page was live.
    muted: Option<bool>,
    /// A zoom set before the page was made: it starts at it.
    zoom: Option<f64>,
    /// The address the last navigation set out for, and the `data:` address of the document
    /// showing (the engine names no source for a `data:` page; these do).
    started: String,
    committed: String,
}

struct LiveTab {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
    visible: bool,
    root: HWND,
}

impl Engine {
    pub fn new(config: EngineConfig, sink: Sink, filter: Option<Rc<dyn RequestFilter>>) -> Engine {
        let state = Rc::new(RefCell::new(State {
            sink,
            filter,
            config: config.clone(),
            env: None,
            env_failed: None,
            next_tab: 1,
            tabs: HashMap::new(),
            start_scripts: Vec::new(),
            extensions_loaded: false,
            download_folder: None,
            download_folder_applied: false,
            next_download: 1,
            downloads: HashMap::new(),
            next_permission: 1,
            permissions: HashMap::new(),
            next_timer: TIMER_ID_BASE,
            background: DEFAULT_BACKGROUND,
            pending_cookies: Vec::new(),
            pending_clear: None,
            clearing: 0,
            clear_gen: 0,
            held_loads: Vec::new(),
            adding_extensions: false,
            clear_failed: false,
            lost: false,
            browser_pid: 0,
        }));
        let weak = Rc::downgrade(&state);

        let options = environment_options(config.extra_args.as_deref());
        let options_iface: ICoreWebView2EnvironmentOptions = options.into();
        if !config.private && let Ok(options6) = options_iface.cast::<ICoreWebView2EnvironmentOptions6>() {
            // SAFETY: options6 is a live COM interface implemented by this crate's options object.
            let _ = unsafe { options6.SetAreBrowserExtensionsEnabled(true) };
        }

        let user_data = wide(&config.user_data_dir.to_string_lossy());
        let weak_cb = weak.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, environment| {
                match (result, environment) {
                    (Ok(()), Some(env)) => on_environment_ready(&weak_cb, env),
                    (Err(e), _) => fail_environment(&weak_cb, format!("{e}")),
                    (Ok(()), None) => {
                        fail_environment(&weak_cb, "WebView2 returned no environment".into())
                    }
                }
                Ok(())
            },
        ));
        // SAFETY: pointers are valid for the duration of the call; the handler is a live COM callback on the UI thread.
        let started = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(user_data.as_ptr()),
                &options_iface,
                &handler,
            )
        };
        if let Err(e) = started {
            fail_environment(&weak, format!("{e}"));
        }

        Engine { state }
    }

    pub fn promote_preview(&self, tab: TabId) -> bool {
        self.state.try_borrow().is_ok_and(|s| s.tabs.get(&tab).is_some_and(|e| e.preview.replace(false)))
    }

    pub fn create_tab(&self, parent: Hwnd, url: &str, preview: bool) -> TabId {
        paint_black(parent);
        let (tab, failed, start_now) = {
            let mut s = self.state.borrow_mut();
            // Ids are unique across every Engine in the process, so a shell can mix a normal and a
            // private engine's pages in one list.
            let tab = TabId(NEXT_TAB.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            s.next_tab = tab.0 + 1;
            if let Some(error) = s.env_failed.clone() {
                (tab, Some(error), false)
            } else {
                let start_now = s.env.is_some();
                s.tabs.insert(
                    tab,
                    TabEntry {
                        document: Document::default(),
                        parent: hwnd_from(parent),
                        url: url.to_string(),
                        visible: None,
                        creating: false,
                        live: None,
                        loaded: false,
                        unattended: false,
                        preview: Rc::new(Cell::new(preview)),
                        muted: None,
                        zoom: None,
                        started: String::new(),
                        committed: String::new(),
                    },
                );
                (tab, None, start_now)
            }
        };
        if let Some(error) = failed {
            emit_on(&self.state, Event::CreateFailed { tab, error });
            return tab;
        }
        if start_now {
            begin_create(Rc::downgrade(&self.state), tab);
        }
        tab
    }

    pub fn close_tab(&self, tab: TabId) {
        forget_page_keys(tab);
        let entry = self.state.borrow_mut().tabs.remove(&tab);
        if let Some(entry) = entry {
            drop_tab_permissions(&self.state, tab);
            if let Some(live) = entry.live {
                // It no longer waits to load (nor takes the cookies that wait).
                if let Ok(mut s) = self.state.try_borrow_mut() { s.held_loads.retain(|(p, _)| p.as_raw() != live.webview.as_raw()); }
                remove_subclass(tab, entry.parent, live.root);
                let controller = live.controller;
                // SAFETY: controller is a live WebView2 controller on this UI thread; Close releases it.
                let _ = unsafe { controller.Close() };
            }
        }
    }

    pub fn navigate(&self, tab: TabId, url: &str) {
        let webview = {
            let mut s = self.state.borrow_mut();
            match s.tabs.get_mut(&tab) {
                Some(entry) => match &entry.live {
                    Some(live) => Some(live.webview.clone()),
                    None => {
                        entry.url = url.to_string();
                        None
                    }
                },
                None => None,
            }
        };
        if let Some(webview) = webview {
            // The address it is meant to show now (a reload of a page that never loaded goes there),
            // and nothing loads while loads wait (see State::loads_wait).
            let held = match self.state.try_borrow_mut() {
                Ok(mut s) => {
                    if let Some(entry) = s.tabs.get_mut(&tab) {
                        entry.url = url.to_string();
                        entry.document.requested = true;
                        entry.document.background = None;
                    }
                    if s.loads_wait() { s.hold_load(webview.clone(), url.to_string()); true } else { false }
                }
                Err(_) => false,
            };
            if held { return }
            let url_w = wide(url);
            // SAFETY: webview is live on this UI thread; url_w is NUL-terminated and alive during the call.
            if unsafe { webview.Navigate(PCWSTR(url_w.as_ptr())) }.is_err()
                && let Ok(mut s) = self.state.try_borrow_mut() && let Some(entry) = s.tabs.get_mut(&tab)
            {
                entry.document.requested = false;
            }
        }
    }

    pub fn back(&self, tab: TabId) {
        if let Some(webview) = live_webview(&self.state, tab) {
            // SAFETY: webview is live on this UI thread.
            let _ = unsafe { webview.GoBack() };
        }
    }

    pub fn forward(&self, tab: TabId) {
        if let Some(webview) = live_webview(&self.state, tab) {
            // SAFETY: webview is live on this UI thread.
            let _ = unsafe { webview.GoForward() };
        }
    }

    pub fn reload(&self, tab: TabId) {
        let Some(webview) = live_webview(&self.state, tab) else { return };
        // A page whose first load never went through still shows about:blank: reloading that
        // would keep it blank, so it goes to the address its tab is for.
        let unloaded = self.state.try_borrow().ok()
            .and_then(|s| s.tabs.get(&tab).filter(|e| !e.loaded).map(|e| e.url.clone()));
        if let Some(url) = unloaded.filter(|url| goes_instead_of_reload(&get_source(&webview), url)) {
            self.navigate(tab, &url);
            return;
        }
        // SAFETY: webview is live on this UI thread.
        let _ = unsafe { webview.Reload() };
    }

    pub fn stop(&self, tab: TabId) {
        if let Some(webview) = live_webview(&self.state, tab) {
            // SAFETY: webview is live on this UI thread.
            let _ = unsafe { webview.Stop() };
        }
    }

    pub fn set_visible(&self, tab: TabId, visible: bool) {
        let mut leaving = None;
        let controller = {
            let mut s = self.state.borrow_mut();
            match s.tabs.get_mut(&tab) {
                Some(entry) => match &mut entry.live {
                    Some(live) => {
                        if live.visible && !visible { leaving = Some(live.webview.clone()); }
                        if !visible { entry.document.background = None; }
                        live.visible = visible;
                        Some(live.controller.clone())
                    }
                    None => {
                        entry.visible = Some(visible);
                        None
                    }
                },
                None => None,
            }
        };
        // A page being put away may float its playing video. The browser only lets a page do that
        // in answer to the user, so the page's hook runs as if they had clicked it: leaving the tab
        // is their action.
        if let Some(webview) = leaving {
            leave_page_keys(tab);
            evaluate_as_user(&webview, "window.__exoAutoPipLeave && window.__exoAutoPipLeave()");
        }
        if let Some(controller) = controller {
            // SAFETY: controller is live on this UI thread.
            let _ = unsafe { controller.SetIsVisible(visible) };
        }
    }

    pub fn show_native_download(&self, tab: TabId) {
        // Open once when the anchor becomes visible. Respect a dismissed popup.
        let hidden = self.state.borrow().tabs.get(&tab)
            .and_then(|entry| entry.live.as_ref()).is_some_and(|live| !live.visible);
        if hidden {
            self.set_visible(tab, true);
            if let Some(view) = live_webview(&self.state, tab)
                && let Ok(view) = view.cast::<ICoreWebView2_9>()
            {
                // SAFETY: the live WebView belongs to this UI thread.
                let _ = unsafe { view.OpenDefaultDownloadDialog() };
            }
        }
    }

    pub fn has_native_download(&self, tab: TabId) -> bool {
        self.state.borrow().downloads.values().any(|d| d.native_dialog == Some(tab))
    }

    pub fn has_controller(&self, tab: TabId) -> bool { live_controller(&self.state, tab).is_some() }
    pub fn interactive_document(&self, tab: TabId) -> Option<u64> {
        self.state.try_borrow().ok()?.tabs.get(&tab)?.document.input_target()
    }

    pub fn link_document(&self, tab: TabId) -> Option<u64> { link_document(&self.state, tab) }

    pub fn document_id(&self, tab: TabId) -> Option<u64> {
        self.state.try_borrow().ok()?.tabs.get(&tab)?.document.id
    }

    pub fn focus(&self, tab: TabId) {
        if let Some(controller) = live_controller(&self.state, tab) {
            // SAFETY: controller is live on this UI thread.
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    /// Opens the page's own find bar with its box focused: the page takes the keys, then gets
    /// Ctrl+F as if typed there (WebView2's Find API shows the bar but leaves the keys elsewhere).
    /// Only while Exo's window is in front, at most once in 600 ms (the Ctrl+F sent must never
    /// come back as Exo's own), and Ctrl is pressed for it only when it isn't held already.
    pub fn find_bar(&self, tab: TabId) {
        thread_local! { static SENT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) }; }
        if SENT.with(|c| c.get().is_some_and(|at| at.elapsed() < Duration::from_millis(600))) { return }
        let Some(controller) = live_controller(&self.state, tab) else { return };
        // SAFETY: controller is live on this UI thread; the Win32 calls take plain values and a
        // local out parameter; the inputs are plain values.
        unsafe {
            let mut parent = HWND::default();
            if controller.ParentWindow(&mut parent).is_err() || parent.is_invalid() { return }
            if GetForegroundWindow() != GetAncestor(parent, GA_ROOT) { return }
            if controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC).is_err() { return }
            let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
            };
            // The key as it is now, not as this thread's queue last saw it.
            let held = GetAsyncKeyState(i32::from(VK_CONTROL.0)) < 0;
            let mut seq = Vec::with_capacity(4);
            if !held { seq.push(key(VK_CONTROL, false)); }
            seq.push(key(VK_F, false));
            seq.push(key(VK_F, true));
            if !held { seq.push(key(VK_CONTROL, true)); }
            let sent = SendInput(&seq, std::mem::size_of::<INPUT>() as i32) as usize;
            if !held && sent > 0 && sent < seq.len() {
                // Cut short (input blocked): never leave our Ctrl down.
                SendInput(&[key(VK_CONTROL, true)], std::mem::size_of::<INPUT>() as i32);
            }
        }
        SENT.with(|c| c.set(Some(Instant::now())));
    }

    pub fn suspend(&self, tab: TabId) {
        let weak = Rc::downgrade(&self.state);
        let Some(webview) = live_webview(&self.state, tab) else { return };
        let Ok(webview3) = webview.cast::<ICoreWebView2_3>() else {
            emit_on(&self.state, Event::Suspended { tab, ok: false });
            return;
        };
        let weak_cb = weak.clone();
        let handler = TrySuspendCompletedHandler::create(Box::new(move |result, suspended| {
            emit(
                &weak_cb,
                Event::Suspended { tab, ok: result.is_ok() && suspended },
            );
            Ok(())
        }));
        // SAFETY: webview3 is live on this UI thread; handler is a local COM callback.
        if unsafe { webview3.TrySuspend(&handler) }.is_err() {
            emit_on(&self.state, Event::Suspended { tab, ok: false });
        }
    }

    pub fn resume(&self, tab: TabId) {
        if let Some(webview) = live_webview(&self.state, tab)
            && let Ok(webview3) = webview.cast::<ICoreWebView2_3>()
        {
            // SAFETY: webview3 is live on this UI thread.
            let _ = unsafe { webview3.Resume() };
        }
    }

    pub fn set_memory_low(&self, tab: TabId, low: bool) {
        if let Some(webview) = live_webview(&self.state, tab)
            && let Ok(webview19) = webview.cast::<ICoreWebView2_19>()
        {
            let level = if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            // SAFETY: webview19 is live on this UI thread.
            let _ = unsafe { webview19.SetMemoryUsageTargetLevel(level) };
        }
    }

    /// Marks a page nobody watches (see `TabEntry::unattended`); before it goes live.
    pub fn set_unattended(&self, tab: TabId) {
        if let Ok(mut s) = self.state.try_borrow_mut() && let Some(entry) = s.tabs.get_mut(&tab) { entry.unattended = true; }
    }

    pub fn set_muted(&self, tab: TabId, muted: bool) {
        if let Ok(mut s) = self.state.try_borrow_mut() && let Some(entry) = s.tabs.get_mut(&tab) { entry.muted = Some(muted); }
        if let Some(webview) = live_webview(&self.state, tab)
            && let Ok(webview8) = webview.cast::<ICoreWebView2_8>()
        {
            // SAFETY: webview8 is live on this UI thread.
            let _ = unsafe { webview8.SetIsMuted(muted) };
        }
    }

    pub fn set_zoom(&self, tab: TabId, factor: f64) {
        if let Ok(mut s) = self.state.try_borrow_mut() && let Some(entry) = s.tabs.get_mut(&tab) && entry.live.is_none() {
            entry.zoom = Some(factor);
            return;
        }
        if let Some(controller) = live_controller(&self.state, tab) {
            // SAFETY: controller is live on this UI thread.
            let _ = unsafe { controller.SetZoomFactor(factor) };
        }
    }

    pub fn open_devtools(&self, tab: TabId) {
        if let Some(webview) = live_webview(&self.state, tab) {
            // SAFETY: webview is live on this UI thread.
            let _ = unsafe { webview.OpenDevToolsWindow() };
        }
    }

    pub fn exec_script(&self, tab: TabId, js: &str) {
        if let Some(webview) = live_webview(&self.state, tab) {
            let handler = ExecuteScriptCompletedHandler::create(Box::new(|_result, _json| Ok(())));
            let js_w = wide(js);
            // SAFETY: webview is live on this UI thread; js_w is alive during the call; handler is a local callback.
            let _ = unsafe {
                webview.ExecuteScript(PCWSTR(js_w.as_ptr()), &handler)
            };
        }
    }

    pub fn add_start_script(&self, js: &str) {
        let webviews: Vec<ICoreWebView2> = {
            let mut s = self.state.borrow_mut();
            s.start_scripts.push(js.to_string());
            s.tabs
                .values()
                .filter_map(|e| e.live.as_ref().map(|l| l.webview.clone()))
                .collect()
        };
        for webview in webviews {
            add_script_to_webview(&webview, js);
        }
    }

    pub fn clear_browsing_data(&self, since_unix: Option<f64>) -> bool {
        match any_live_webview(&self.state) {
            Some(webview) => { clear_profile(&self.state, &webview, since_unix); false }
            // No page yet: the first one clears before it loads. The widest clear asked wins.
            None => match self.state.try_borrow_mut() {
                Ok(mut s) => {
                    s.pending_clear = Some(match (s.pending_clear, since_unix) {
                        (Some(None), _) | (_, None) => None,
                        (Some(Some(a)), Some(b)) => Some(a.min(b)),
                        (None, Some(b)) => Some(b),
                    });
                    true
                }
                Err(_) => false,
            },
        }
    }

    pub fn cookies_waiting(&self) -> usize { self.state.try_borrow().map_or(0, |s| s.pending_cookies.len()) }

    /// Calls a DevTools method on the page; `done` gets its JSON result, or the error. A page not
    /// made yet (or gone) answers at once with an error.
    pub fn cdp(&self, tab: TabId, method: &str, params: &str, done: Box<dyn FnOnce(Result<String, String>)>, release: bool) -> bool {
        // Nothing reaches a page while site data is being cleared (a load would come before it),
        // but the release of a key or button: input pressed before the clear is never left held.
        let release = release && method.starts_with("Input.dispatch");
        if self.clearing() && !release { done(Err("Exo is clearing browsing data; try again in a moment".into())); return false }
        let webview = self.state.try_borrow().ok()
            .and_then(|s| s.tabs.get(&tab).and_then(|e| e.live.as_ref().map(|l| l.webview.clone())));
        let Some(webview) = webview else { done(Err("the page isn't ready".into())); return false };
        call_devtools(&webview, method, params, done)
    }

    pub fn environment_ready(&self) -> bool {
        self.state.try_borrow().is_ok_and(|s| s.env.is_some() && s.env_failed.is_none())
    }

    /// Whether the page exists (made, not closed or crashed away).
    /// A page whose first load waits (for a clear or the extensions) isn't live yet.
    pub fn is_live(&self, tab: TabId) -> bool {
        self.state.try_borrow().is_ok_and(|s| s.clearing == 0 && s.pending_clear.is_none() && s.tabs.get(&tab).and_then(|e| e.live.as_ref())
            .is_some_and(|l| !s.held_loads.iter().any(|(p, _)| p.as_raw() == l.webview.as_raw())))
    }

    /// While agents run, Ctrl+Shift+X (their stop) is Exo's before any page's.
    pub fn reserve_stop_key(on: bool) { STOP_RESERVED.with(|c| c.set(on)); }

    /// Whether a clear is running or waits for the first page.
    pub fn clearing(&self) -> bool { self.state.try_borrow().map_or(true, |s| s.clearing > 0 || s.pending_clear.is_some()) }

    pub fn forget_cookies(&self) {
        if let Ok(mut s) = self.state.try_borrow_mut() { s.pending_cookies.clear(); }
    }

    pub fn add_cookies(&self, cookies: &[crate::Cookie]) -> Option<usize> {
        // Handed over: counted as added (a page may not exist yet to take them). None: the
        // engine is busy in a callback right now; the caller keeps them and tries again.
        // While a clear runs or waits, they wait for it (it would take them out again).
        if self.clearing() {
            return match self.state.try_borrow_mut() {
                Ok(mut s) => { s.pending_cookies.extend_from_slice(cookies); Some(cookies.len()) }
                Err(_) => None,
            };
        }
        match any_live_webview(&self.state) {
            Some(webview) => Some(put_cookies(&webview, cookies)),
            None => match self.state.try_borrow_mut() {
                Ok(mut s) => { s.pending_cookies.extend_from_slice(cookies); Some(cookies.len()) }
                Err(_) => None,
            },
        }
    }

    pub fn tab_count(&self) -> usize {
        self.state
            .borrow()
            .tabs
            .values()
            .filter(|e| e.live.is_some())
            .count()
    }

    pub fn cancel_download(&self, id: DownloadId) {
        if let Some(operation) = live_download(&self.state, id) {
            // SAFETY: operation is a live WebView2 COM object on this UI thread.
            let _ = unsafe { operation.Cancel() };
        }
    }

    pub fn pause_download(&self, id: DownloadId) {
        if let Some(operation) = live_download(&self.state, id) {
            // SAFETY: operation is a live WebView2 COM object on this UI thread.
            let _ = unsafe { operation.Pause() };
        }
    }

    pub fn resume_download(&self, id: DownloadId) {
        if let Some(operation) = live_download(&self.state, id) {
            // SAFETY: operation is a live WebView2 COM object on this UI thread.
            let _ = unsafe { operation.Resume() };
        }
    }

    pub fn answer_permission(&self, request: PermissionId, allow: bool, remember: bool) {
        let entry = {
            let mut s = match self.state.try_borrow_mut() {
                Ok(s) => s,
                Err(_) => return,
            };
            s.permissions.remove(&request)
        };
        let Some(entry) = entry else { return };
        finish_permission(entry, allow, remember);
    }

    pub fn capture_png(&self, tab: TabId) {
        // Every ask gets its answer, if only an empty one.
        let Some(webview) = live_webview(&self.state, tab) else { emit_on(&self.state, Event::Thumbnail { tab, png: Vec::new() }); return };
        // SAFETY: CreateStreamOnHGlobal with a NULL handle allocates a new stream owned by the returned interface.
        let stream = match unsafe { CreateStreamOnHGlobal(HGLOBAL(std::ptr::null_mut()), true) } {
            Ok(stream) => stream,
            Err(_) => {
                emit_on(&self.state, Event::Thumbnail { tab, png: Vec::new() });
                return;
            }
        };
        let weak = Rc::downgrade(&self.state);
        let stream_cb = stream.clone();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            let png = if result.is_ok() {
                read_stream_from_start(&stream_cb)
            } else {
                Vec::new()
            };
            emit(&weak, Event::Thumbnail { tab, png });
            Ok(())
        }));
        // SAFETY: webview, stream and handler are live on this UI thread.
        let started = unsafe {
            webview.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler)
        };
        if started.is_err() {
            emit_on(&self.state, Event::Thumbnail { tab, png: Vec::new() });
        }
    }

    pub fn grab(&self, tab: TabId) -> Option<(u32, u32, Vec<u8>)> {
        let parent = {
            let s = self.state.try_borrow().ok()?;
            let entry = s.tabs.get(&tab)?;
            if !entry.live.as_ref()?.visible { return None }
            entry.parent
        };
        grab_screen(parent)
    }

    pub fn memory_report(&self) {
        let env = match self.state.try_borrow() {
            Ok(s) => s.env.clone(),
            Err(_) => None,
        };
        let mut processes = Vec::new();
        if let Some(env) = env
            && let Ok(env8) = env.cast::<ICoreWebView2Environment8>()
            // SAFETY: env8 is a live environment interface on the UI thread.
            && let Ok(infos) = unsafe { env8.GetProcessInfos() }
        {
            let mut count = 0u32;
            // SAFETY: infos is live; count is a valid out pointer.
            if unsafe { infos.Count(&mut count) }.is_ok() {
                for index in 0..count {
                    // SAFETY: infos is live and index is below Count.
                    let Ok(info) = (unsafe { infos.GetValueAtIndex(index) }) else {
                        continue;
                    };
                    let mut pid = 0i32;
                    // SAFETY: info is live; pid is a valid out pointer.
                    let _ = unsafe { info.ProcessId(&mut pid) };
                    let mut kind = COREWEBVIEW2_PROCESS_KIND(-1);
                    // SAFETY: info is live; kind is a valid out pointer.
                    let _ = unsafe { info.Kind(&mut kind) };
                    processes.push((pid as u32, process_kind_name(kind).to_string()));
                }
            }
        }
        emit_on(&self.state, Event::Memory { processes });
    }

    pub fn set_download_folder(&self, folder: PathBuf) {
        match self.state.try_borrow_mut() {
            Ok(mut s) if s.download_folder.as_ref() != Some(&folder) => {
                s.download_folder = Some(folder);
                s.download_folder_applied = false;
            }
            _ => return,
        }
        if let Some(webview) = any_live_webview(&self.state) { apply_download_folder(&self.state, &webview); }
    }

    pub fn set_background(&self, rgba: [u8; 4]) {
        let controllers: Vec<ICoreWebView2Controller> = {
            let mut s = match self.state.try_borrow_mut() {
                Ok(s) => s,
                Err(_) => return,
            };
            s.background = rgba;
            s.tabs
                .values()
                .filter_map(|entry| entry.live.as_ref().map(|live| live.controller.clone()))
                .collect()
        };
        for controller in controllers {
            apply_background(&controller, rgba);
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let (entries, permissions, pid): (Vec<(TabId, TabEntry)>, Vec<PermissionEntry>, u32) = {
            let mut s = match self.state.try_borrow_mut() {
                Ok(s) => s,
                Err(_) => return,
            };
            s.env = None;
            let tabs = std::mem::take(&mut s.tabs);
            let permissions = std::mem::take(&mut s.permissions);
            (tabs.into_iter().collect(), permissions.into_values().collect(), s.browser_pid)
        };
        forget_popups(pid);
        for (tab, _) in &entries { forget_page_keys(*tab); }
        for entry in permissions {
            finish_permission(entry, false, false);
        }
        for (tab, entry) in entries {
            if let Some(live) = entry.live {
                remove_subclass(tab, entry.parent, live.root);
                // SAFETY: controller is live on this UI thread; Close releases it and its event handlers.
                let _ = unsafe { live.controller.Close() };
            }
        }
    }
}

fn emit_on(state: &Rc<RefCell<State>>, event: Event) {
    let sink = {
        let s = match state.try_borrow() {
            Ok(s) => s,
            Err(_) => return,
        };
        s.sink.clone()
    };
    sink(event);
}

/// http, https and about:blank (where a page starts): the addresses an unattended page may go to.
fn web_address(url: &str) -> bool {
    url.eq_ignore_ascii_case("about:blank") || exo_url::previewable(url)
}

fn emit(weak: &Weak<RefCell<State>>, event: Event) {
    let Some(state) = weak.upgrade() else { return };
    emit_on(&state, event);
}

/// Whether a window of another program lies over `r` (screen pixels) above `hwnd`'s top-level
/// window: then the screen there isn't the page's. Click-through overlays (drawn by games'
/// and graphics drivers' tools, fully see-through) and windows hidden by DWM don't count.
/// `None` when that can't be told for sure (our own window minimized or hidden by DWM, a walk
/// cut short, a window that wouldn't say where it is): the caller doesn't trust the screen then.
fn overlapped(hwnd: HWND, r: &RECT) -> Option<bool> {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GW_HWNDPREV, GWL_EXSTYLE, GetAncestor, GetWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };
    let me = std::process::id();
    // SAFETY: plain window queries with local out-parameters; a window closing meanwhile only
    // makes a call fail, which counts as not knowing.
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        if root.is_invalid() || IsIconic(root).as_bool() || !IsWindowVisible(root).as_bool() { return None }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(root, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).is_err() || cloaked != 0 { return None }
        let mut next = GetWindow(root, GW_HWNDPREV);
        let mut steps = 0;
        loop {
            let w = match next {
                Ok(w) if !w.is_invalid() => w,
                // The top of the stack (no error), or a walk Windows cut short.
                Ok(_) => break,
                Err(e) => { if e.code().is_ok() { break } return None }
            };
            steps += 1;
            if steps > 4096 { return None }
            next = GetWindow(w, GW_HWNDPREV);
            if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() { continue }
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&mut pid));
            if pid == me { continue }
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
            let see_through = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
            if ex & see_through == see_through { continue }
            let mut cloaked = 0u32;
            if DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).is_ok() && cloaked != 0 { continue }
            let mut o = RECT::default();
            if GetWindowRect(w, &mut o).is_err() { return None }
            if o.left < r.right && r.left < o.right && o.top < r.bottom && r.top < o.bottom { return Some(true) }
        }
    }
    Some(false)
}

/// Copies what the screen shows over a window's rectangle (the page, composed by DWM), without
/// encoding: a full page in a few milliseconds where the engine's own picture takes hundreds.
/// `None` when another program's window lies over it (its pixels aren't the page's to keep).
fn grab_screen(hwnd: HWND) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};
    let mut r = RECT::default();
    // SAFETY: hwnd is a window of this UI thread; r is a local out-parameter.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { GetWindowRect(hwnd, &mut r) }.is_err() { return None }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 || w > 8192 || h > 8192 { return None }
    if overlapped(hwnd, &r) != Some(false) { return None }
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    // SAFETY: each GDI object is checked as it is made, and everything made is selected out and
    // freed before returning; buf holds exactly w*h 32-bit pixels, as the top-down BITMAPINFO
    // describes.
    let lines = unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() { return None }
        let mem = CreateCompatibleDC(Some(screen));
        if mem.is_invalid() { ReleaseDC(None, screen); return None }
        let bmp = CreateCompatibleBitmap(screen, w, h);
        if bmp.is_invalid() { let _ = DeleteDC(mem); ReleaseDC(None, screen); return None }
        let old = SelectObject(mem, bmp.into());
        let selected = !old.is_invalid();
        let copied = selected && BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY).is_ok();
        if selected { SelectObject(mem, old); }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h,
                biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
            },
            ..Default::default()
        };
        let lines = if copied { GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) } else { 0 };
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        lines
    };
    if lines != h { return None }
    // Something may have come over the page while it was copied.
    if overlapped(hwnd, &r) != Some(false) { return None }
    for px in buf.as_chunks_mut::<4>().0 {
        let v = u32::from_le_bytes(*px);
        let rgba = (v & 0x0000_FF00) | ((v & 0x0000_00FF) << 16) | ((v & 0x00FF_0000) >> 16) | 0xFF00_0000;
        *px = rgba.to_le_bytes();
    }
    Some((w as u32, h as u32, buf))
}

/// Adds cookies through a page's profile; returns how many went in. One whose secure, HttpOnly,
/// SameSite or expiry can't be set as asked isn't added at all.
fn put_cookies(webview: &ICoreWebView2, cookies: &[crate::Cookie]) -> usize {
    let Ok(webview2) = webview.cast::<ICoreWebView2_2>() else { return 0 };
    // SAFETY: webview2 is live on the UI thread.
    let Ok(manager) = (unsafe { webview2.CookieManager() }) else { return 0 };
    let mut added = 0;
    for c in cookies {
        let (name, mut value, domain, path) = (wide(&c.name), wide(&c.value), wide(&c.domain), wide(&c.path));
        // SAFETY: the strings are NUL-terminated and outlive the call; manager is live on the UI thread.
        let made = unsafe {
            manager.CreateCookie(PCWSTR(name.as_ptr()), PCWSTR(value.as_ptr()), PCWSTR(domain.as_ptr()), PCWSTR(path.as_ptr()))
        };
        zeroize::Zeroize::zeroize(&mut value);
        let Ok(cookie) = made else { continue };
        let same_site = match c.same_site {
            crate::SameSite::None => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE,
            crate::SameSite::Lax => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX,
            crate::SameSite::Strict => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT,
        };
        // SAFETY: cookie is a live COM object created above, used on the UI thread.
        let ok = unsafe {
            cookie.SetIsSecure(c.secure).is_ok()
                && cookie.SetIsHttpOnly(c.http_only).is_ok()
                && cookie.SetSameSite(same_site).is_ok()
                && c.expires.is_none_or(|at| cookie.SetExpires(at).is_ok())
                && manager.AddOrUpdateCookie(&cookie).is_ok()
        };
        if ok { added += 1; }
    }
    added
}

fn any_live_webview(state: &Rc<RefCell<State>>) -> Option<ICoreWebView2> {
    let s = state.try_borrow().ok()?;
    s.tabs.values().find_map(|e| e.live.as_ref().map(|l| l.webview.clone()))
}

/// Runs `js` in the page through DevTools with a user gesture, for page APIs that only answer
/// the user (floating video). Fire and forget.
fn evaluate_as_user(webview: &ICoreWebView2, js: &str) {
    let params = format!(r#"{{"expression":{},"userGesture":true}}"#, json_string(js));
    let (method, params) = (wide("Runtime.evaluate"), wide(&params));
    let handler = webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_result, _json| Ok(())));
    // SAFETY: webview is live on this UI thread; the strings outlive the call; handler is a local callback.
    let _ = unsafe { webview.CallDevToolsProtocolMethod(PCWSTR(method.as_ptr()), PCWSTR(params.as_ptr()), &handler) };
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn live_webview(state: &Rc<RefCell<State>>, tab: TabId) -> Option<ICoreWebView2> {
    let s = state.try_borrow().ok()?;
    s.tabs.get(&tab)?.live.as_ref().map(|l| l.webview.clone())
}

fn live_webview_weak(weak: &Weak<RefCell<State>>, tab: TabId) -> Option<ICoreWebView2> {
    let state = weak.upgrade()?;
    live_webview(&state, tab)
}

fn live_controller(state: &Rc<RefCell<State>>, tab: TabId) -> Option<ICoreWebView2Controller> {
    let s = state.try_borrow().ok()?;
    s.tabs
        .get(&tab)?
        .live
        .as_ref()
        .map(|l| l.controller.clone())
}

fn live_download(state: &Rc<RefCell<State>>, id: DownloadId) -> Option<ICoreWebView2DownloadOperation> {
    let s = state.try_borrow().ok()?;
    s.downloads.get(&id).map(|entry| entry.operation.clone())
}

/// Applies the user's answer to a deferred permission request and releases the deferral.
fn finish_permission(entry: PermissionEntry, allow: bool, remember: bool) {
    // SAFETY: timer belongs to this UI thread; the window may be gone, in which case KillTimer fails harmlessly.
    let _ = unsafe { KillTimer(Some(entry.timer_parent), entry.timer_id) };
    let state = if allow {
        COREWEBVIEW2_PERMISSION_STATE_ALLOW
    } else {
        COREWEBVIEW2_PERMISSION_STATE_DENY
    };
    // SAFETY: args is a live event args object on the UI thread; SetState only updates its own fields.
    let _ = unsafe { entry.args.SetState(state) };
    if let Ok(args3) = entry.args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
        // SAFETY: args3 is a live COM interface on the UI thread; setter only updates its own field.
        let _ = unsafe { args3.SetSavesInProfile(remember) };
    }
    // SAFETY: deferral is live on the UI thread; Complete resumes WebView2's permission flow.
    let _ = unsafe { entry.deferral.Complete() };
}

/// Denies and clears all pending permission requests belonging to a tab being closed.
fn drop_tab_permissions(state: &Rc<RefCell<State>>, tab: TabId) {
    let entries: Vec<PermissionEntry> = {
        let Ok(mut s) = state.try_borrow_mut() else { return };
        let ids: Vec<PermissionId> = s
            .permissions
            .iter()
            .filter(|(_, entry)| entry.tab == tab)
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .filter_map(|id| s.permissions.remove(&id))
            .collect()
    };
    for entry in entries {
        finish_permission(entry, false, false);
    }
}

fn read_stream_from_start(stream: &IStream) -> Vec<u8> {
    // SAFETY: stream is live; rewinding a stream we own is valid.
    let _ = unsafe { stream.Seek(0, STREAM_SEEK_SET, None) };
    read_stream(stream)
}

fn fail_environment(weak: &Weak<RefCell<State>>, error: String) {
    let Some(state) = weak.upgrade() else { return };
    let queued: Vec<TabId> = {
        let mut s = match state.try_borrow_mut() {
            Ok(s) => s,
            Err(_) => return,
        };
        if s.env_failed.is_some() {
            return;
        }
        s.env_failed = Some(error.clone());
        let ids: Vec<TabId> = s.tabs.keys().copied().collect();
        for id in &ids {
            s.tabs.remove(id);
        }
        ids
    };
    emit_on(&state, Event::EngineFailed { error: error.clone() });
    for tab in queued {
        emit_on(&state, Event::CreateFailed { tab, error: error.clone() });
    }
}

fn fail_tab(weak: &Weak<RefCell<State>>, tab: TabId, error: String) {
    let Some(state) = weak.upgrade() else { return };
    let existed = match state.try_borrow_mut() {
        Ok(mut s) => s.tabs.remove(&tab).is_some(),
        Err(_) => false,
    };
    if existed {
        emit_on(&state, Event::CreateFailed { tab, error });
    }
}

fn on_environment_ready(weak: &Weak<RefCell<State>>, env: ICoreWebView2Environment) {
    let Some(state) = weak.upgrade() else { return };
    let pending: Vec<TabId> = {
        let mut s = match state.try_borrow_mut() {
            Ok(s) => s,
            Err(_) => return,
        };
        if s.env.is_some() {
            return;
        }
        s.env = Some(env);
        s.tabs
            .iter()
            .filter(|(_, e)| e.live.is_none())
            .map(|(id, _)| *id)
            .collect()
    };
    // A blank startup may have no page callbacks to wake the shell.
    emit_on(&state, Event::EngineReady);
    for tab in pending {
        begin_create(weak.clone(), tab);
    }
}

fn begin_create(weak: Weak<RefCell<State>>, tab: TabId) {
    let Some(state) = weak.upgrade() else { return };
    let prepared = {
        let mut s = match state.try_borrow_mut() {
            Ok(s) => s,
            Err(_) => return,
        };
        let Some(env) = s.env.clone() else { return };
        if s.env_failed.is_some() {
            return;
        }
        let profile = s.config.profile.clone();
        let private = s.config.private;
        let Some(entry) = s.tabs.get_mut(&tab) else { return };
        if entry.live.is_some() || entry.creating {
            return;
        }
        entry.creating = true;
        Some((env, entry.parent, profile, private))
    };
    let Some((env, parent, profile, private)) = prepared else { return };
    let env10 = match env.cast::<ICoreWebView2Environment10>() {
        Ok(env10) => env10,
        Err(e) => {
            fail_tab(&weak, tab, format!("WebView2 runtime lacks controller options: {e}"));
            return;
        }
    };
    // SAFETY: env10 is a live environment interface on the UI thread.
    let options = match unsafe { env10.CreateCoreWebView2ControllerOptions() } {
        Ok(options) => options,
        Err(e) => {
            fail_tab(&weak, tab, format!("CreateCoreWebView2ControllerOptions failed: {e}"));
            return;
        }
    };
    if !profile.is_empty() {
        let profile_w = wide(&profile);
        // SAFETY: options is live; profile_w is alive during the call.
        let _ = unsafe { options.SetProfileName(PCWSTR(profile_w.as_ptr())) };
    }
    // SAFETY: options is live and the flag is a plain bool.
    let _ = unsafe { options.SetIsInPrivateModeEnabled(private) };

    let weak_cb = weak.clone();
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
        move |result, controller| {
            on_controller_created(&weak_cb, tab, result, controller);
            Ok(())
        },
    ));
    // SAFETY: parent is the caller's HWND, options and handler are live COM objects on the UI thread.
    if let Err(e) = unsafe {
        env10.CreateCoreWebView2ControllerWithOptions(parent, &options, &handler)
    } {
        fail_tab(&weak, tab, format!("CreateCoreWebView2ControllerWithOptions failed: {e}"));
    }
}

fn on_controller_created(
    weak: &Weak<RefCell<State>>,
    tab: TabId,
    result: windows::core::Result<()>,
    controller: Option<ICoreWebView2Controller>,
) {
    let Some(state) = weak.upgrade() else {
        if let Some(controller) = controller {
            // SAFETY: controller is a valid COM object on the UI thread; Close releases it.
            let _ = unsafe { controller.Close() };
        }
        return;
    };
    let controller = match (result, controller) {
        (Ok(()), Some(controller)) => controller,
        (Err(e), _) => {
            fail_tab(weak, tab, format!("Could not create page: {e}"));
            return;
        }
        (Ok(()), None) => {
            fail_tab(weak, tab, "Could not create page: no controller returned".into());
            return;
        }
    };
    let pending = {
        let s = match state.try_borrow() {
            Ok(s) => s,
            Err(_) => {
                // SAFETY: controller is a valid COM object on the UI thread; Close releases it.
                let _ = unsafe { controller.Close() };
                return;
            }
        };
        match s.tabs.get(&tab) {
            Some(entry) if entry.live.is_none() => {
                Some((entry.parent, entry.url.clone(), entry.visible, s.background, entry.unattended, entry.preview.clone()))
            }
            _ => None,
        }
    };
    let Some((parent, url, visible, background, unattended, preview)) = pending else {
        // SAFETY: controller is a valid COM object on the UI thread; Close releases it.
        let _ = unsafe { controller.Close() };
        return;
    };

    // SAFETY: controller is live on the UI thread; CoreWebView2 returns its page interface.
    let webview = match unsafe { controller.CoreWebView2() } {
        Ok(webview) => webview,
        Err(e) => {
            // SAFETY: controller is live; Close releases it.
            let _ = unsafe { controller.Close() };
            fail_tab(weak, tab, format!("Could not get CoreWebView2: {e}"));
            return;
        }
    };

    // Keep the controller hidden while bounds, background and navigation are wired up.
    // SAFETY: controller is live on the UI thread.
    let _ = unsafe { controller.SetIsVisible(false) };
    let rect = client_rect(parent);
    // SAFETY: controller is live; rect was read from the parent window.
    let _ = unsafe { controller.SetBounds(rect) };
    apply_background(&controller, background);
    configure_settings(&webview);
    // Read once, above: the handlers keep it, so a busy state can never make them let a page
    // nobody watches do something (see `TabEntry::unattended`).
    // A page nobody watches opens only with every guard in place (see register_handlers).
    // SAFETY: CoCreateGuid only writes its local out value. If it fails,
    // keep the native fallback rather than trust an unsigned key message.
    let key_nonce = if unattended { None } else { unsafe { windows::Win32::System::Com::CoCreateGuid() }.ok().map(|g| g.to_u128()) };
    if !register_handlers(weak, tab, &controller, &webview, unattended, &preview, key_nonce) {
        // SAFETY: controller is live; Close releases it.
        let _ = unsafe { controller.Close() };
        fail_tab(weak, tab, "This page needs a newer Microsoft Edge WebView2 runtime.".into());
        return;
    }
    setup_request_filter(weak, tab, &webview);

    let scripts = match state.try_borrow() {
        Ok(s) => s.start_scripts.clone(),
        Err(_) => Vec::new(),
    };
    for js in &scripts {
        if js.contains(KEY_MARKER) {
            if let Some(nonce) = key_nonce { add_script_to_webview(&webview, &js.replace(KEY_MARKER, &nonce.to_string())); }
        } else {
            add_script_to_webview(&webview, js);
        }
    }
    load_extensions_once(&state, &webview);
    apply_download_folder(&state, &webview);

    let root = root_of(parent);
    let (muted, zoom) = state.try_borrow().ok().and_then(|s| s.tabs.get(&tab).map(|e| (e.muted, e.zoom))).unwrap_or_default();
    if let Some(zoom) = zoom {
        // SAFETY: controller is live on this UI thread.
        let _ = unsafe { controller.SetZoomFactor(zoom) };
    }
    if let Some(muted) = muted && let Ok(webview8) = webview.cast::<ICoreWebView2_8>() {
        // SAFETY: webview8 is live on this UI thread.
        let _ = unsafe { webview8.SetIsMuted(muted) };
    }
    if unattended {
        // Alerts and confirms nobody would see are dismissed (a confirm answers no).
        // SAFETY: webview is live on this UI thread; plain setter on its settings.
        let quiet = unsafe { webview.Settings().and_then(|s| s.SetAreDefaultScriptDialogsEnabled(false)) };
        if quiet.is_err() {
            // SAFETY: controller is live; Close releases it.
            let _ = unsafe { controller.Close() };
            fail_tab(weak, tab, "Script dialogs couldn't be turned off for an unattended page".into());
            return;
        }
        // Install both document-start guards before loading any website.
        // WebView2 covers child frames; DevTools gives the top-level
        // listener the same private world as the agent's focus checks.
        let w = weak.clone();
        let (c2, v2) = (controller.clone(), webview.clone());
        protect_unattended(&webview, Box::new(move |ok| {
            if ok { go_live(&w, tab, c2, v2, parent, root, url, visible) } else {
                // SAFETY: controller is live; Close releases it.
                let _ = unsafe { c2.Close() };
                fail_tab(&w, tab, "This page needs protection for unattended input and file pickers.".into());
            }
        }));
        return;
    }
    go_live(weak, tab, controller, webview, parent, root, url, visible);
}

/// Puts a made page in its tab and sends it to its first address.
#[allow(clippy::too_many_arguments)]
fn go_live(
    weak: &Weak<RefCell<State>>,
    tab: TabId,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
    parent: HWND,
    root: HWND,
    url: String,
    visible: Option<bool>,
) {
    let Some(state) = weak.upgrade() else {
        // SAFETY: controller is live on this UI thread; Close releases it.
        let _ = unsafe { controller.Close() };
        return;
    };
    let inserted = match state.try_borrow_mut() {
        Ok(mut s) => match s.tabs.get_mut(&tab) {
            Some(entry) if entry.live.is_none() => {
                entry.live = Some(LiveTab {
                    controller: controller.clone(),
                    webview: webview.clone(),
                    visible: visible.unwrap_or(true),
                    root,
                });
                true
            }
            _ => false,
        },
        Err(_) => false,
    };
    if !inserted {
        // SAFETY: controller is live; Close releases it.
        let _ = unsafe { controller.Close() };
        return;
    }

    add_subclass(weak, tab, parent, root);
    watch_popups(&state, &webview);
    // A clear asked for before any page, then the cookies that waited for a page, go in before
    // its first load.
    let (clear, clearing) = state.try_borrow_mut().map(|mut s| (s.pending_clear.take(), s.clearing)).unwrap_or_default();
    match clear {
        Some(since) => {
            // The first load waits for the clear (and the cookies that waited, taken then).
            if let Ok(mut s) = state.try_borrow_mut() { s.hold_load(webview.clone(), url); }
            clear_profile(&state, &webview, since);
        }
        None if clearing > 0 => if let Ok(mut s) = state.try_borrow_mut() { s.hold_load(webview.clone(), url) },
        None => {
            let waiting = state.try_borrow_mut().map(|mut s| std::mem::take(&mut s.pending_cookies)).unwrap_or_default();
            if !waiting.is_empty() {
                let refused = waiting.len() - put_cookies(&webview, &waiting);
                if refused > 0 { emit_on(&state, Event::CookiesRefused { count: refused }); }
            }
            // While the extensions go in, it waits for them (their end lets it go).
            let held = match state.try_borrow_mut() {
                Ok(mut s) if s.adding_extensions => { s.hold_load(webview.clone(), url.clone()); true }
                _ => false,
            };
            if !held { load_held(vec![(webview.clone(), url)]); }
        }
    }
    // SAFETY: controller is live on the UI thread; restore visibility (default true).
    let _ = unsafe { controller.SetIsVisible(visible.unwrap_or(true)) };
    emit_on(&state, Event::Created { tab });
}

fn apply_background(controller: &ICoreWebView2Controller, rgba: [u8; 4]) {
    if let Ok(controller2) = controller.cast::<ICoreWebView2Controller2>() {
        // SAFETY: controller2 is live on the UI thread; the colour is a plain value.
        let _ = unsafe { controller2.SetDefaultBackgroundColor(core_color(rgba)) };
    }
}

fn configure_settings(webview: &ICoreWebView2) {
    // SAFETY: webview is live on the UI thread; all settings interfaces are obtained from it.
    unsafe {
        if let Ok(settings) = webview.Settings() {
            let _ = settings.SetAreDefaultContextMenusEnabled(true);
            let _ = settings.SetAreDevToolsEnabled(true);
            let _ = settings.SetIsStatusBarEnabled(true);
            let _ = settings.SetIsZoomControlEnabled(true);
            if let Ok(settings3) = settings.cast::<ICoreWebView2Settings3>() {
                let _ = settings3.SetAreBrowserAcceleratorKeysEnabled(true);
            }
            if let Ok(settings4) = settings.cast::<ICoreWebView2Settings4>() {
                let _ = settings4.SetIsPasswordAutosaveEnabled(true);
                let _ = settings4.SetIsGeneralAutofillEnabled(true);
            }
        }
    }
}

macro_rules! listen {
    ($object:expr, $method:ident, $handler:expr) => {{
        let handler = $handler;
        let mut token = 0i64;
        // SAFETY: object is a live WebView2 COM interface on the UI thread; handler is a local COM callback.
        let _ = unsafe { $object.$method(&handler, &mut token) };
    }};
}

/// As `listen!`, saying whether the handler was taken.
macro_rules! listen_ok {
    ($object:expr, $method:ident, $handler:expr) => {{
        let handler = $handler;
        let mut token = 0i64;
        // SAFETY: object is a live WebView2 COM interface on the UI thread; handler is a local COM callback.
        unsafe { $object.$method(&handler, &mut token) }.is_ok()
    }};
}

/// Only input hints are accepted from subframes. A frame talks to
/// the host directly; the embedding document never sees the chord or the
/// ticket, and cannot delay its delivery by blocking its own event loop.
fn watch_key_frame(weak: Weak<RefCell<State>>, tab: TabId, frame: ICoreWebView2Frame, nonce: u128) {
    if let Ok(frame2) = frame.cast::<ICoreWebView2Frame2>() {
        let weak = weak.clone();
        let channel = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        listen!(
            frame2,
            add_WebMessageReceived,
            FrameWebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                if let Some(args) = args {
                    let json = web_message_json(&args);
                    let Some(payload) = key_payload(&json, Some(nonce)) else { return Ok(()) };
                    let frame_id = || {
                        let source = sender.as_ref()?.cast::<ICoreWebView2Frame5>().ok()?;
                        let mut id = 0;
                        // SAFETY: source is live throughout the callback, id is a local out parameter.
                        unsafe { source.FrameId(&mut id) }.ok()?;
                        Some(id)
                    };
                    handle_input_message(&weak, tab, channel, payload, frame_id, |ack| {
                        if let Some(frame) = sender.as_ref().and_then(|s| s.cast::<ICoreWebView2Frame2>().ok()) {
                            // SAFETY: synchronous use of the live sender and a local wide string.
                            let _ = unsafe { frame.PostWebMessageAsString(ack) };
                        }
                    });
                }
                Ok(())
            }))
        );
    }
    if let Ok(frame7) = frame.cast::<ICoreWebView2Frame7>() {
        listen!(
            frame7,
            add_FrameCreated,
            FrameChildFrameCreatedEventHandler::create(Box::new(move |_, args| {
                // SAFETY: the new frame is retrieved during its creation callback.
                if let Some(args) = args && let Ok(child) = unsafe { args.Frame() } {
                    watch_key_frame(weak.clone(), tab, child, nonce);
                }
                Ok(())
            }))
        );
    }
}

/// Adds the page's handlers. False when a page nobody watches would miss one of the guards it
/// needs (navigation, frames, other apps, permissions, downloads, sign-in and certificate
/// prompts): such a page must not open.
fn register_handlers(
    weak: &Weak<RefCell<State>>,
    tab: TabId,
    controller: &ICoreWebView2Controller,
    webview: &ICoreWebView2,
    unattended: bool,
    preview: &Rc<Cell<bool>>,
    key_nonce: Option<u128>,
) -> bool {
    // Every interface the guards use is there (the newest of them implies the others).
    let restricted = unattended || preview.get();
    if restricted && webview.cast::<ICoreWebView2_18>().is_err() { return false }
    let mut sealed = true;
    {
        let weak = weak.clone();
        listen!(
            webview,
            add_SourceChanged,
            SourceChangedEventHandler::create(Box::new(move |sender, args| {
                if let Some(webview) = sender.or_else(|| live_webview_weak(&weak, tab)) {
                    let mut new_doc = BOOL(0);
                    // SAFETY: args is live during the callback; new_doc is a local out value.
                    let known = args.as_ref().is_some_and(|args| unsafe { args.IsNewDocument(&mut new_doc) }.is_ok());
                    if known && new_doc.as_bool() { commit_document(&weak, tab, &webview); }
                    let url = shown_source(&weak, tab, &webview);
                    if known && !new_doc.as_bool() && let Some(state) = weak.upgrade()
                        && let Ok(mut s) = state.try_borrow_mut() && let Some(e) = s.tabs.get_mut(&tab)
                    {
                        e.document.source_changed(&e.url, &url);
                    }
                    emit(&weak, Event::Url { tab, url });
                }
                Ok(())
            }))
        );
    }
    {
        let weak = weak.clone();
        listen!(
            webview,
            add_DocumentTitleChanged,
            DocumentTitleChangedEventHandler::create(Box::new(move |sender, _args| {
                if let Some(webview) = sender.or_else(|| live_webview_weak(&weak, tab)) {
                    let title = get_document_title(&webview);
                    emit(&weak, Event::Title { tab, title });
                }
                Ok(())
            }))
        );
    }
    sealed &= {
        let weak = weak.clone();
        let preview = preview.clone();
        listen_ok!(
            webview,
            add_NavigationStarting,
            NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = &args {
                    let mut uri = PWSTR::null();
                    // SAFETY: args is live; uri is a valid out pointer for a string WebView2 allocates.
                    let url = if unsafe { args.Uri(&mut uri) }.is_ok() { take_pwstr(uri) } else { String::new() };
                    if (unattended && !web_address(&url)) || (preview.get() && !exo_url::previewable(&url)) {
                        // SAFETY: args is live; stops this navigation.
                        let _ = unsafe { args.SetCancel(true) };
                        return Ok(());
                    }
                    let mut id = 0;
                    // SAFETY: args is live in this callback; id is a local out parameter.
                    let _ = unsafe { args.NavigationId(&mut id) };
                    if let Some(state) = weak.upgrade() && let Ok(mut s) = state.try_borrow_mut() && let Some(e) = s.tabs.get_mut(&tab) {
                        e.started = url;
                        e.document.start(id);
                    }
                }
                emit(&weak, Event::Loading { tab, loading: true });
                Ok(())
            }))
        )
    };
    // ContentLoading is the commit point. A download, 204, or cancelled
    // navigation never reaches it and keeps the previous document's state.
    let weak_cl = weak.clone();
    listen!(
        webview,
        add_ContentLoading,
        ContentLoadingEventHandler::create(Box::new(move |sender, args| {
            forget_page_keys(tab);
            let mut id = 0;
            // SAFETY: args is live in this callback; id is a local out parameter.
            if let Some(args) = args { let _ = unsafe { args.NavigationId(&mut id) }; }
            if let Some(state) = weak_cl.upgrade() {
                if let Ok(mut s) = state.try_borrow_mut() && let Some(entry) = s.tabs.get_mut(&tab) {
                    entry.document.commit(id);
                }
                emit_on(&state, Event::Document { tab, id });
                drop_tab_permissions(&state, tab);
            }
            if let Some(webview) = sender.or_else(|| live_webview_weak(&weak_cl, tab)) { commit_document(&weak_cl, tab, &webview); }
            Ok(())
        }))
    );
    if let Ok(webview2) = webview.cast::<ICoreWebView2_2>() {
        let weak = weak.clone();
        listen!(
            webview2,
            add_DOMContentLoaded,
            DOMContentLoadedEventHandler::create(Box::new(move |_sender, args| {
                let mut id = 0;
                // SAFETY: args is live in this callback; id is a local out parameter.
                if let Some(args) = args && unsafe { args.NavigationId(&mut id) }.is_ok()
                    && let Some(state) = weak.upgrade() && let Ok(mut s) = state.try_borrow_mut()
                    && let Some(entry) = s.tabs.get_mut(&tab)
                {
                    entry.document.interactive(id);
                }
                Ok(())
            }))
        );
    }
    if restricted {
        let preview = preview.clone();
        // Frames in a restricted page stay on web addresses too.
        sealed &= listen_ok!(
            webview,
            add_FrameNavigationStarting,
            NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = &args {
                    let mut uri = PWSTR::null();
                    // SAFETY: args is live; uri is a valid out pointer for a string WebView2 allocates.
                    let url = if unsafe { args.Uri(&mut uri) }.is_ok() { take_pwstr(uri) } else { String::new() };
                    if (unattended || preview.get()) && !web_address(&url) && !url.starts_with("about:") && !url.starts_with("data:") && !url.starts_with("blob:") {
                        // SAFETY: args is live; stops this frame's navigation.
                        let _ = unsafe { args.SetCancel(true) };
                    }
                }
                Ok(())
            }))
        );
    }
    if restricted && let Ok(webview18) = webview.cast::<ICoreWebView2_18>() {
        let preview_app = preview.clone();
        sealed &= listen_ok!(
            webview18,
            add_LaunchingExternalUriScheme,
            LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_sender, args| {
                // A preview must not escape to a protocol handler.
                if (unattended || preview_app.get()) && let Some(args) = args {
                    // SAFETY: args is live; refuses the launch without asking.
                    let _ = unsafe { args.SetCancel(true) };
                }
                Ok(())
            }))
        );
        // Save sign-in and certificate prompts for a normal tab.
        let preview_auth = preview.clone();
        let preview_cert = preview.clone();
        sealed &= webview.cast::<ICoreWebView2_10>().is_ok_and(|webview10| listen_ok!(
            webview10,
            add_BasicAuthenticationRequested,
            BasicAuthenticationRequestedEventHandler::create(Box::new(move |_sender, args| {
                if !unattended && !preview_auth.get() { return Ok(()) }
                // SAFETY: args is live on the UI thread; cancels the request without a prompt.
                if let Some(args) = args { let _ = unsafe { args.SetCancel(true) }; }
                Ok(())
            }))
        ));
        sealed &= webview.cast::<ICoreWebView2_5>().is_ok_and(|webview5| listen_ok!(
            webview5,
            add_ClientCertificateRequested,
            ClientCertificateRequestedEventHandler::create(Box::new(move |_sender, args| {
                if !unattended && !preview_cert.get() { return Ok(()) }
                // SAFETY: args is live on the UI thread; cancels the request without a prompt.
                if let Some(args) = args { let _ = unsafe { args.SetCancel(true) }; }
                Ok(())
            }))
        ));
    }
    {
        let weak = weak.clone();
        listen!(
            webview,
            add_NavigationCompleted,
            NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                let ok = args.as_ref().is_some_and(is_success);
                // Only a load that went through: one cut short still counts as not loaded.
                let mut id = 0;
                // SAFETY: args is live in this callback; id is a local out parameter.
                if let Some(args) = args.as_ref() { let _ = unsafe { args.NavigationId(&mut id) }; }
                if let Some(state) = weak.upgrade() && let Ok(mut s) = state.try_borrow_mut() && let Some(e) = s.tabs.get_mut(&tab) {
                    if ok { e.loaded = true; }
                    // Document viewers such as PDFs may not signal DOMContentLoaded.
                    e.document.complete(id);
                }
                emit(&weak, Event::Loading { tab, loading: false });
                let webview = sender.or_else(|| live_webview_weak(&weak, tab));
                let url = webview.as_ref().map(|w| shown_source(&weak, tab, w)).unwrap_or_default();
                emit(&weak, Event::Navigated { tab, url, ok });
                if let Some(webview) = webview {
                    let (can_back, can_forward) = history_state(&webview);
                    emit(&weak, Event::History { tab, can_back, can_forward });
                }
                Ok(())
            }))
        );
    }
    {
        let weak = weak.clone();
        listen!(
            webview,
            add_HistoryChanged,
            HistoryChangedEventHandler::create(Box::new(move |sender, _args| {
                if let Some(webview) = sender.or_else(|| live_webview_weak(&weak, tab)) {
                    let (can_back, can_forward) = history_state(&webview);
                    emit(&weak, Event::History { tab, can_back, can_forward });
                }
                Ok(())
            }))
        );
    }
    {
        let weak = weak.clone();
        sealed &= listen_ok!(
            webview,
            add_NewWindowRequested,
            NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                let Some(url) = new_window_request(&args) else { return Ok(()) };
                let Some(state) = weak.upgrade() else { return Ok(()) };
                let frame = window_frame(&args);
                if let Some(document) = link_document(&state, tab) {
                    let background = state.try_borrow_mut().ok().is_some_and(|mut s| {
                        s.tabs.get_mut(&tab).is_some_and(|e| e.document.take_background(frame, &url))
                    });
                    emit_on(&state, Event::NewWindow { tab, document, url, user_initiated: true, background });
                }
                Ok(())
            }))
        );
    }
    {
        let weak = weak.clone();
        listen!(
            webview,
            add_ContainsFullScreenElementChanged,
            ContainsFullScreenElementChangedEventHandler::create(Box::new(
                move |sender, _args| {
                    if let Some(webview) = sender.or_else(|| live_webview_weak(&weak, tab)) {
                        let on = contains_full_screen_element(&webview);
                        emit(&weak, Event::FullScreen { tab, on });
                    }
                    Ok(())
                }
            ))
        );
    }
    {
        let weak = weak.clone();
        listen!(
            webview,
            add_ProcessFailed,
            ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = args {
                    let kind = process_failed_kind(&args);
                    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                        // Every page of the engine hears it; the engine says it once.
                        let first = weak.upgrade().is_none_or(|st| st.try_borrow_mut().map_or(true, |mut s| !std::mem::replace(&mut s.lost, true)));
                        if first {
                            let pid = weak.upgrade().and_then(|st| st.try_borrow().ok().map(|s| s.browser_pid)).unwrap_or(0);
                            forget_popups(pid);
                            emit(&weak, Event::EngineLost { tab });
                        }
                    } else if let Some(reason) = process_failure_reason(kind) {
                        emit(&weak, Event::Crashed { tab, reason: reason.to_string() });
                    }
                }
                Ok(())
            }))
        );
    }
    if let Some(nonce) = key_nonce && let Ok(view4) = webview.cast::<ICoreWebView2_4>() {
        let weak = weak.clone();
        listen!(
            view4,
            add_FrameCreated,
            FrameCreatedEventHandler::create(Box::new(move |_, args| {
                // SAFETY: args is live for the duration of the callback.
                if let Some(args) = args && let Ok(frame) = unsafe { args.Frame() } {
                    watch_key_frame(weak.clone(), tab, frame, nonce);
                }
                Ok(())
            }))
        );
    }
    {
        let weak = weak.clone();
        listen!(
            webview,
            add_WebMessageReceived,
            WebMessageReceivedEventHandler::create(Box::new(move |sender, args| {
                if let Some(args) = args {
                    let json = web_message_json(&args);
                    if let Some(payload) = key_payload(&json, key_nonce) {
                        match payload {
                            "ready" => { SCRIPTED.with(|s| s.borrow_mut().insert(tab)); }
                            "viewer" => forget_page_keys(tab),
                            _ => {
                                let frame_id = || {
                                    let source = sender.as_ref()?.cast::<ICoreWebView2_20>().ok()?;
                                    let mut id = 0;
                                    // SAFETY: source is live throughout the callback, id is a local out parameter.
                                    unsafe { source.FrameId(&mut id) }.ok()?;
                                    Some(id)
                                };
                                handle_input_message(&weak, tab, 0, payload, frame_id, |ack| {
                                    if let Some(webview) = &sender {
                                        // SAFETY: the sender and the local wide string are live.
                                        let _ = unsafe { webview.PostWebMessageAsString(ack) };
                                    }
                                });
                            }
                        }
                        return Ok(());
                    }
                    emit(&weak, Event::Message { tab, json });
                }
                Ok(())
            }))
        );
    }

    sealed &= {
        let weak = weak.clone();
        let preview = preview.clone();
        listen_ok!(
            webview,
            add_PermissionRequested,
            PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                if unattended || preview.get() {
                    // SAFETY: args is live. Never save this automatic denial to the profile: the
                    // user's own answer for the site stays theirs to give.
                    let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
                    if let Ok(args3) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                        // SAFETY: args3 is live on the UI thread; plain setter.
                        let _ = unsafe { args3.SetSavesInProfile(false) };
                    }
                    return Ok(());
                }
                let origin = permission_origin(&args);
                let kind = permission_kind_of(&args);
                let user_initiated = permission_user_initiated(&args);
                // SAFETY: args is live event args on the UI thread; a deferral keeps the request pending.
                let Ok(deferral) = (unsafe { args.GetDeferral() }) else {
                    // SAFETY: args is live; deny when no deferral is available.
                    let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
                    return Ok(());
                };
                let Some(state) = weak.upgrade() else {
                    // SAFETY: deferral is live; completing releases the pending request.
                    let _ = unsafe { deferral.Complete() };
                    return Ok(());
                };
                let prepared = {
                    let mut s = match state.try_borrow_mut() {
                        Ok(s) => s,
                        Err(_) => {
                            // SAFETY: deferral is live; completing releases the pending request.
                            let _ = unsafe { deferral.Complete() };
                            return Ok(());
                        }
                    };
                    match s.tabs.get(&tab).map(|entry| entry.parent) {
                        Some(parent) => {
                            let id = PermissionId(NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
                            s.next_permission = id.0 + 1;
                            let timer_id = s.next_timer;
                            s.next_timer += 1;
                            s.permissions.insert(
                                id,
                                PermissionEntry {
                                    args: args.clone(),
                                    deferral: deferral.clone(),
                                    tab,
                                    timer_parent: parent,
                                    timer_id,
                                },
                            );
                            Some((id, parent, timer_id))
                        }
                        None => None,
                    }
                };
                let Some((request, parent, timer_id)) = prepared else {
                    // SAFETY: args is live; deny requests that belong to no open page.
                    let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
                    // SAFETY: deferral is live; completing releases the pending request.
                    let _ = unsafe { deferral.Complete() };
                    return Ok(());
                };
                // SAFETY: parent is a live window on this UI thread; the timer posts WM_TIMER to it.
                let timer = unsafe { SetTimer(Some(parent), timer_id, PERMISSION_TIMEOUT_MS, None) };
                if timer == 0 {
                    let entry = match state.try_borrow_mut() {
                        Ok(mut s) => s.permissions.remove(&request),
                        Err(_) => None,
                    };
                    if let Some(entry) = entry {
                        finish_permission(entry, false, false);
                    }
                    return Ok(());
                }
                emit_on(
                    &state,
                    Event::Permission { tab, request, origin, kind, user_initiated },
                );
                Ok(())
            }))
        )
    };

    if let Ok(webview4) = webview.cast::<ICoreWebView2_4>() {
        let weak = weak.clone();
        let preview = preview.clone();
        sealed &= listen_ok!(
            webview4,
            add_DownloadStarting,
            DownloadStartingEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                if unattended || preview.get() {
                    if preview.get() { emit(&weak, Event::PreviewDownload { tab }); }
                    // SAFETY: args is live; cancels the download before any byte is written.
                    let _ = unsafe { args.SetCancel(true) };
                    // SAFETY: as above.
                    let _ = unsafe { args.SetHandled(true) };
                    return Ok(());
                }
                // SAFETY: args is live event args on the UI thread; returns the download operation.
                let Ok(operation) = (unsafe { args.DownloadOperation() }) else { return Ok(()) };
                let (url, mime, path, total_bytes) = download_start_fields(&args, &operation);
                // Only the native dialog can resolve a SmartScreen hold. Handled hides this
                // download without closing another download’s pending Keep/Delete prompt.
                let native = needs_native_download_dialog(&path, &mime);
                if !native {
                    // SAFETY: args is live and the setter only updates this event.
                    let _ = unsafe { args.SetHandled(true) };
                }
                // A download the browser can't list would run hidden, with no way to stop it.
                // SAFETY: args is live; cancels the download before any byte is written.
                let untracked = || { let _ = unsafe { args.SetCancel(true) }; Ok(()) };
                let Some(state) = weak.upgrade() else { return untracked() };
                let id = {
                    let mut s = match state.try_borrow_mut() {
                        Ok(s) => s,
                        Err(_) => return untracked(),
                    };
                    let id = DownloadId(NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
                    s.next_download = id.0 + 1;
                    s.downloads.insert(
                        id,
                        DownloadEntry {
                            native_dialog: native.then_some(tab),
                            operation: operation.clone(),
                            throttle: ProgressThrottle::new(DOWNLOAD_PROGRESS_INTERVAL_MS),
                        },
                    );
                    id
                };
                emit_on(
                    &state,
                    Event::Download { tab, id, url, path, mime, total_bytes },
                );
                {
                    let weak_cb = weak.clone();
                    let fallback = operation.clone();
                    let handler =
                        BytesReceivedChangedEventHandler::create(Box::new(move |sender, _args| {
                            let operation = sender.unwrap_or_else(|| fallback.clone());
                            let Some(state) = weak_cb.upgrade() else { return Ok(()) };
                            let allow = {
                                let mut s = match state.try_borrow_mut() {
                                    Ok(s) => s,
                                    Err(_) => return Ok(()),
                                };
                                match s.downloads.get_mut(&id) {
                                    Some(entry) => entry.throttle.should_emit(monotonic_ms()),
                                    None => false,
                                }
                            };
                            if allow {
                                let (received, total) = download_progress(&operation);
                                emit_on(&state, Event::DownloadProgress { id, received, total });
                            }
                            Ok(())
                        }));
                    let mut token = 0i64;
                    // SAFETY: operation is live on the UI thread; handler is a local COM callback.
                    let _ = unsafe { operation.add_BytesReceivedChanged(&handler, &mut token) };
                }
                {
                    let weak_cb = weak.clone();
                    let fallback = operation.clone();
                    let handler = StateChangedEventHandler::create(Box::new(move |sender, _args| {
                        let operation = sender.unwrap_or_else(|| fallback.clone());
                        let (code, reason) = download_operation_state(&operation);
                        let Some(state) = weak_cb.upgrade() else { return Ok(()) };
                        // Pause and resume keep the operation; the shell shows which.
                        if let Some(paused) = download_paused(code, reason) {
                            let (received, total) = download_progress(&operation);
                            emit_on(&state, Event::DownloadPaused { id, paused, received, total });
                            return Ok(());
                        }
                        let Some(done) = download_done_state(code, reason) else {
                            return Ok(());
                        };
                        let removed = match state.try_borrow_mut() {
                            Ok(mut s) => s.downloads.remove(&id).is_some(),
                            Err(_) => false,
                        };
                        if !removed {
                            return Ok(());
                        }                        let (received, total) = download_progress(&operation);
                        // The final destination can differ from the suggested name at
                        // DownloadStarting, e.g. after a filename collision.
                        let destination = if matches!(done, DownloadState::Completed) {
                            let mut raw = PWSTR::null();
                            // SAFETY: the operation is live and owns this completion event.
                            let result = unsafe { operation.ResultFilePath(&mut raw) };
                            let _owner = webview2_com::CoTaskMemPWSTR::from(raw);
                            // A lossy UTF-16 conversion might name another file.
                            if result.is_ok() && !raw.is_null() {
                                // SAFETY: the operation supplied a NUL-terminated result owned above.
                                unsafe { raw.to_string() }.ok().and_then(crate::download::Pending::start)
                            } else { None }
                        } else { None };
                        emit_on(&state, Event::DownloadDone { id, state: done, destination, received, total });
                        Ok(())
                    }));
                    let mut token = 0i64;
                    // SAFETY: operation is live on the UI thread; handler is a local COM callback.
                    let _ = unsafe { operation.add_StateChanged(&handler, &mut token) };
                }
                Ok(())
            }))
        );
    }

    if let Ok(webview11) = webview.cast::<ICoreWebView2_11>() {
        let weak = weak.clone();
        listen!(
            webview11,
            add_ContextMenuRequested,
            ContextMenuRequestedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args else { return Ok(()) };
                // SAFETY: args is live event args on the UI thread; returns the hit-test target.
                let Ok(target) = (unsafe { args.ContextMenuTarget() }) else { return Ok(()) };
                let Some(url) = context_menu_link(&target).filter(|url| exo_url::previewable(url)) else { return Ok(()) };
                // All three commands belong to the original native hit test.
                let Some(document) = weak.upgrade().and_then(|state| link_document(&state, tab)) else { return Ok(()) };
                let env = {
                    let Some(state) = weak.upgrade() else { return Ok(()) };
                    let Ok(s) = state.try_borrow() else { return Ok(()) };
                    match s.env.clone() {
                        Some(env) => env,
                        None => return Ok(()),
                    }
                };
                let Ok(env9) = env.cast::<ICoreWebView2Environment9>() else { return Ok(()) };
                // SAFETY: args is live; returns the live menu item collection.
                let Ok(items) = (unsafe { args.MenuItems() }) else { return Ok(()) };
                // Prepend in reverse order. Every command carries the same
                // document identity, including a menu held over a navigation.
                let open = |background| Event::NewWindow {
                    tab, document, url: url.clone(), user_initiated: true, background,
                };
                for (label, event) in [
                    ("Preview link", Event::PreviewLink { tab, document, url: url.clone() }),
                    ("Open link in background tab", open(true)),
                    ("Open link in new tab", open(false)),
                ] {
                    let Ok(item) = create_context_menu_item(&env9, label) else { continue };
                    let cb = weak.clone();
                    let handler = CustomItemSelectedEventHandler::create(Box::new(move |_sender, _args| {
                        emit(&cb, event.clone());
                        Ok(())
                    }));
                    let mut token = 0;
                    // SAFETY: the collection and command are live in this callback.
                    unsafe {
                        if item.add_CustomItemSelected(&handler, &mut token).is_ok() {
                            let _ = items.InsertValueAtIndex(0, &item);
                        }
                    }
                }
                Ok(())
            }))
        );
    }

    if let Ok(webview8) = webview.cast::<ICoreWebView2_8>() {
        {
            let weak = weak.clone();
            let source = webview8.clone();
            let state_wv = webview8.clone();
            listen!(
                source,
                add_IsDocumentPlayingAudioChanged,
                IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                    move |_sender, _args| {
                        if let Some((playing, muted)) = audio_state(&state_wv) {
                            emit(&weak, Event::Audio { tab, playing, muted });
                        }
                        Ok(())
                    }
                ))
            );
        }
        {
            let weak = weak.clone();
            let source = webview8.clone();
            let state_wv = webview8.clone();
            listen!(
                source,
                add_IsMutedChanged,
                IsMutedChangedEventHandler::create(Box::new(move |_sender, _args| {
                    if let Some((playing, muted)) = audio_state(&state_wv) {
                        emit(&weak, Event::Audio { tab, playing, muted });
                    }
                    Ok(())
                }))
            );
        }
    }

    if let Ok(webview15) = webview.cast::<ICoreWebView2_15>() {
        let weak_ev = weak.clone();
        let webview_ev = webview15.clone();
        listen!(
            webview15,
            add_FaviconChanged,
            FaviconChangedEventHandler::create(Box::new(move |_sender, _args| {
                let weak_cb = weak_ev.clone();
                // The page the icon belongs to, as it is now: by the time the icon is read the
                // tab may have moved on.
                let url = get_source(&webview_ev);
                let request = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                // Asked before a clear, or during one: dropped (it would put a cleared site's icon
                // back on disk).
                let clears = |weak: &Weak<RefCell<State>>| weak.upgrade().and_then(|s| s.try_borrow().ok().map(|s| (s.clear_gen, s.clearing)));
                let asked = clears(&weak_cb);
                let handler = GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                    let still = clears(&weak_cb).is_some_and(|(g, running)| Some(g) == asked.map(|a| a.0) && running == 0) && asked.is_some_and(|a| a.1 == 0);
                    if still
                        && result.is_ok()
                        && let Some(stream) = stream
                    {
                        let png = read_stream(&stream);
                        if !png.is_empty() {
                            emit(&weak_cb, Event::Favicon { tab, request, png, url: url.clone() });
                        }
                    }
                    Ok(())
                }));
                // SAFETY: webview_ev is live on the UI thread; handler is a local COM callback.
                let _ = unsafe {
                    webview_ev.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &handler)
                };
                Ok(())
            }))
        );
    }

    {
        // A click in the other half of a split makes that half the one in front.
        let weak = weak.clone();
        listen!(
            controller,
            add_GotFocus,
            FocusChangedEventHandler::create(Box::new(move |_sender, _args| {
                PAGE_KEYS.with(|k| k.borrow_mut().focus(Some(tab)));
                emit(&weak, Event::Focused { tab });
                Ok(())
            }))
        );
    }
    {
        listen!(
            controller,
            add_LostFocus,
            FocusChangedEventHandler::create(Box::new(move |_sender, _args| {
                leave_page_keys(tab);
                Ok(())
            }))
        );
    }
    {
        // Zoom from the page's own keys or Ctrl+wheel, so the shell's figure stays true.
        let weak = weak.clone();
        listen!(
            controller,
            add_ZoomFactorChanged,
            ZoomFactorChangedEventHandler::create(Box::new(move |sender, _args| {
                let mut factor = 0.0;
                // SAFETY: sender is the live controller raising this event on the UI thread; factor is a local out value.
                if let Some(c) = sender && unsafe { c.ZoomFactor(&mut factor) }.is_ok() && factor > 0.0 {
                    emit(&weak, Event::Zoomed { tab, factor });
                }
                Ok(())
            }))
        );
    }
    {
        let weak = weak.clone();
        let preview = preview.clone();
        listen!(
            controller,
            add_AcceleratorKeyPressed,
            AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
                if let Some(args) = args
                    && let Some((vk, ctrl, shift, alt, route)) = accelerator_key(&args, &weak, preview.get())
                {
                    // A document keys.js doesn't run in (a PDF, an error page) could never hand a key
                    // back, so there the browser takes it at once.
                    let scripted = SCRIPTED.with(|s| s.borrow().contains(&tab));
                    let stop = vk == 0x58 && ctrl && shift && !alt && STOP_RESERVED.with(|c| c.get());
                    if route == KeyRoute::PageOnly || (scripted && !stop && route == KeyRoute::PageFirst) {
                        // The engine's own use of the key stays off: its Ctrl+J downloads flyout,
                        // opening as Exo hid the page for its Downloads panel, crashed the
                        // browser process (WebView2 159, every time).
                        if let Ok(args2) = args.cast::<ICoreWebView2AcceleratorKeyPressedEventArgs2>() {
                            // SAFETY: args2 is the live event args object on the UI thread.
                            let _ = unsafe { args2.SetIsBrowserAcceleratorKeyEnabled(false) };
                        }
                        if route == KeyRoute::PageOnly { return Ok(()) }
                        PAGE_KEYS.with(|k| k.borrow_mut().press(tab, vk, shift));
                    } else {
                        // SAFETY: args is a live event args object on the UI thread.
                        let _ = unsafe { args.SetHandled(true) };
                        emit(&weak, Event::Key { tab, vk, ctrl, shift, alt, source: KeySource::Native });
                    }
                }
                Ok(())
            }))
        );
    }
    sealed
}

fn setup_request_filter(weak: &Weak<RefCell<State>>, tab: TabId, webview: &ICoreWebView2) {
    let has_filter = match weak.upgrade() {
        Some(state) => match state.try_borrow() {
            Ok(s) => s.filter.is_some(),
            Err(_) => false,
        },
        None => false,
    };
    if !has_filter {
        return;
    }

    let weak_cb = weak.clone();
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
        const BLOCKED_W: &[u16] = &[b'B' as u16, b'l' as u16, b'o' as u16, b'c' as u16, b'k' as u16, b'e' as u16, b'd' as u16, 0];
        const EMPTY_W: &[u16] = &[0];
        let Some(args) = args else { return Ok(()) };
        let kind = resource_kind(resource_context(&args));
        // Never block top-level documents; exit before touching COM Request/Source strings.
        if kind == ResourceKind::Document { return Ok(()) }

        let Some(state) = weak_cb.upgrade() else { return Ok(()) };
        let (filter, env) = {
            let s = match state.try_borrow() {
                Ok(s) => s,
                Err(_) => return Ok(()),
            };
            (s.filter.clone(), s.env.clone())
        };
        let Some(filter) = filter else { return Ok(()) };
        if !filter.is_enabled() { return Ok(()) }

        // SAFETY: args is a live WebView2 event args object on the UI thread.
        let Ok(request) = (unsafe { args.Request() }) else { return Ok(()) };
        let uri = request_uri(&request);
        let page_url = sender
            .or_else(|| live_webview_weak(&weak_cb, tab))
            .map(|webview| get_source(&webview))
            .unwrap_or_default();

        if filter.should_block(&uri, &page_url, kind)
            && let Some(env) = env
        {
            let no_content: Option<&IStream> = None;
            // SAFETY: env and args are live on the UI thread; static strings outlive the call.
            let response = unsafe {
                env.CreateWebResourceResponse(
                    no_content,
                    403,
                    PCWSTR(BLOCKED_W.as_ptr()),
                    PCWSTR(EMPTY_W.as_ptr()),
                )
            };
            if let Ok(response) = response {
                // SAFETY: response is a live COM response object created above.
                let _ = unsafe { args.SetResponse(&response) };
                emit(&weak_cb, Event::Blocked { tab, url: uri });
            }
        }
        Ok(())
    }));
    listen!(webview, add_WebResourceRequested, handler);

    // Filter only network schemes so data:, blob:, file:, about:, and extension resources
    // never pay a cross-process IPC round-trip back to the UI thread.
    let webview22 = webview.cast::<ICoreWebView2_22>().ok();
    for raw in ["http://*", "https://*", "ws://*", "wss://*"] {
        let pattern = wide(raw);
        let mut added = false;
        if let Some(wv22) = &webview22 {
            // SAFETY: wv22 is live on the UI thread; pattern is alive during the call.
            added = unsafe {
                wv22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    PCWSTR(pattern.as_ptr()),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )
            }
            .is_ok();
        }
        if !added {
            // SAFETY: webview is live on the UI thread; pattern is alive during the call.
            let _ = unsafe {
                webview.AddWebResourceRequestedFilter(
                    PCWSTR(pattern.as_ptr()),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                )
            };
        }
    }
}

/// Returns false only when WebView2 rejected the call before dispatch.
fn call_devtools(webview: &ICoreWebView2, method: &str, params: &str, done: Box<dyn FnOnce(Result<String, String>)>) -> bool {
    let done = Rc::new(RefCell::new(Some(done)));
    let answer = done.clone();
    let handler = webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
        if let Some(d) = answer.borrow_mut().take() {
            // A method that fails answers with its error as JSON ({"code","message"}).
            d(match result { Ok(()) => Ok(json), Err(e) => Err(if json.is_empty() { e.message().to_string() } else { json }) });
        }
        Ok(())
    }));
    let (method, params) = (wide(method), wide(params));
    // SAFETY: webview is live on this UI thread; the strings outlive the call; handler is a local callback.
    if let Err(e) = unsafe { webview.CallDevToolsProtocolMethod(PCWSTR(method.as_ptr()), PCWSTR(params.as_ptr()), &handler) }
        && let Some(d) = done.borrow_mut().take()
    {
        d(Err(e.message().to_string()));
        return false;
    }
    true
}

/// A page cannot be opened for an agent unless every guard is installed.
/// There is no window between exposing the controller and navigation.
fn protect_unattended(webview: &ICoreWebView2, done: Box<dyn FnOnce(bool)>) {
    let page = webview.clone();
    add_script_then(webview, include_str!("unattended.js"), Box::new(move |ok| {
        if !ok { return done(false) }
        let target = page.clone();
        call_devtools(&page, "Page.setInterceptFileChooserDialog", r#"{"enabled":true}"#, Box::new(move |result| {
            if result.is_err() { return done(false) }
            // In WebView2 the preload isn't active on navigation unless
            // this DevTools session has enabled Page first.
            let enabled = target.clone();
            call_devtools(&target, "Page.enable", "{}", Box::new(move |result| {
                if result.is_err() { return done(false) }
                let params = serde_json::json!({ "worldName": "exo-agent", "source": include_str!("agent-input.js") });
                call_devtools(&enabled, "Page.addScriptToEvaluateOnNewDocument", &params.to_string(), Box::new(move |result| {
                    let reply = result.ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
                    done(reply.as_ref().and_then(|r| r["identifier"].as_str()).is_some_and(|s| !s.is_empty()));
                }));
            }));
        }));
    }));
}

/// Adds a start script and says whether it went in.
fn add_script_then(webview: &ICoreWebView2, js: &str, then: Box<dyn FnOnce(bool)>) {
    let then = Rc::new(RefCell::new(Some(then)));
    let done = then.clone();
    let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, _id| {
        if let Some(f) = done.borrow_mut().take() { f(result.is_ok()) }
        Ok(())
    }));
    let js_w = wide(js);
    // SAFETY: webview is live on the UI thread; js_w is alive during the call; handler is a local callback.
    if unsafe { webview.AddScriptToExecuteOnDocumentCreated(PCWSTR(js_w.as_ptr()), &handler) }.is_err()
        && let Some(f) = then.borrow_mut().take()
    {
        f(false);
    }
}

fn add_script_to_webview(webview: &ICoreWebView2, js: &str) {
    let handler =
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_result, _id| {
            Ok(())
        }));
    let js_w = wide(js);
    // SAFETY: webview is live on the UI thread; js_w is alive during the call; handler is a local callback.
    let _ = unsafe {
        webview.AddScriptToExecuteOnDocumentCreated(PCWSTR(js_w.as_ptr()), &handler)
    };
}

/// Points the profile's downloads at the chosen folder, once per change.
/// The profile keeps the setting, so a reset sets the default folder back.
fn apply_download_folder(state: &Rc<RefCell<State>>, webview: &ICoreWebView2) {
    let folder = match state.try_borrow_mut() {
        Ok(mut s) if !s.download_folder_applied => match s.download_folder.clone() {
            Some(folder) => { s.download_folder_applied = true; folder }
            None => return,
        },
        _ => return,
    };
    let applied = (|| -> windows::core::Result<()> {
        let webview13 = webview.cast::<ICoreWebView2_13>()?;
        // SAFETY: webview13 is live on the UI thread.
        let profile = unsafe { webview13.Profile() }?;
        let folder = wide(&folder.to_string_lossy());
        // SAFETY: profile is live on the UI thread; folder outlives the call.
        unsafe { profile.SetDefaultDownloadFolderPath(PCWSTR(folder.as_ptr())) }
    })();
    if let Err(e) = applied {
        eprintln!("exo-webview: download folder not set: {e}");
        if let Ok(mut s) = state.try_borrow_mut() { s.download_folder_applied = false; }
    }
}
fn load_extensions_once(state: &Rc<RefCell<State>>, webview: &ICoreWebView2) {
    let paths: (Vec<PathBuf>, PathBuf) = {
        let mut s = match state.try_borrow_mut() {
            Ok(s) => s,
            Err(_) => return,
        };
        if s.extensions_loaded {
            return;
        }
        s.extensions_loaded = true;
        (s.config.extensions.clone(), s.config.user_data_dir.join("exo-extensions.txt"))
    };
    let (paths, record) = paths;
    let Ok(webview13) = webview.cast::<ICoreWebView2_13>() else {
        if !paths.is_empty() { eprintln!("exo-webview: runtime lacks ICoreWebView2_13; extensions not loaded"); }
        return;
    };
    // SAFETY: webview13 is live on the UI thread.
    let profile = match unsafe { webview13.Profile() } {
        Ok(profile) => profile,
        Err(e) => {
            eprintln!("exo-webview: could not get WebView2 profile: {e}");
            return;
        }
    };
    let Ok(profile7) = profile.cast::<ICoreWebView2Profile7>() else {
        if !paths.is_empty() { eprintln!("exo-webview: runtime lacks ICoreWebView2Profile7; extensions not loaded"); }
        return;
    };
    // The profile keeps every extension ever added. Add the configured ones again (an unpacked
    // extension's id follows from its folder, so it is the same one), then remove the rest: an
    // extension taken out of the list is gone at the next start, not kept for ever.
    // Pages wait while they go in (see State::loads_wait); with none configured nothing waits.
    let waits = !paths.is_empty();
    let adder = profile7.clone();
    let weak = Rc::downgrade(state);
    let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |result, list| {
        let mut installed: Vec<(String, ICoreWebView2BrowserExtension)> = Vec::new();
        if let (Ok(()), Some(list)) = (result, list) {
            let mut count = 0u32;
            // SAFETY: list is live on the UI thread; count is a local out pointer.
            if unsafe { list.Count(&mut count) }.is_ok() {
                for i in 0..count {
                    // SAFETY: i < count.
                    let Ok(ext) = (unsafe { list.GetValueAtIndex(i) }) else { continue };
                    let mut id = PWSTR::null();
                    // SAFETY: id is a local out pointer, freed by take_pwstr.
                    if unsafe { ext.Id(&mut id) }.is_ok() { installed.push((take_pwstr(id), ext)); }
                }
            }
        }
        sync_extensions(&adder, paths.clone(), installed, record.clone(), weak.clone());
        Ok(())
    }));
    if waits && let Ok(mut s) = state.try_borrow_mut() { s.adding_extensions = true; }
    // SAFETY: profile7 is live on the UI thread; the handler owns what it uses.
    if let Err(e) = unsafe { profile7.GetBrowserExtensions(&handler) } {
        eprintln!("exo-webview: could not list extensions: {e}");
        extensions_in(state);
    }
}

/// The configured extensions are in (or couldn't go in): the loads held for them go, unless a
/// clear still runs (its end lets them go).
fn extensions_in(state: &Rc<RefCell<State>>) {
    let loads = match state.try_borrow_mut() {
        Ok(mut s) => {
            s.adding_extensions = false;
            if s.clearing > 0 { Vec::new() } else { std::mem::take(&mut s.held_loads) }
        }
        Err(_) => Vec::new(),
    };
    load_held(loads);
}

/// Sends pages to their addresses.
fn load_held(loads: Vec<(ICoreWebView2, String)>) {
    for (page, url) in loads {
        let url_w = wide(&url);
        // SAFETY: page is live on the UI thread; url_w is alive during the call.
        let _ = unsafe { page.Navigate(PCWSTR(url_w.as_ptr())) };
    }
}

/// Adds `paths` to the profile, then removes the `installed` extensions the browser added before
/// (their ids are kept in `record`) that none of them turned out to be. Extensions WebView2 brings
/// itself are never touched.
/// What "clear browsing data" clears: history, downloads' list, site data (cookies, storage) and
/// the cache. Never saved passwords, autofill or site settings.
fn clear_kinds() -> COREWEBVIEW2_BROWSING_DATA_KINDS {
    COREWEBVIEW2_BROWSING_DATA_KINDS(
        COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY.0
            | COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0,
    )
}

/// Clears the profile's data (all of it, or since a time). Pages wait to load meanwhile; when
/// it is done (or couldn't start) they load, cookies that waited for a page go in, and
/// [`Event::DataCleared`] says how it went.
fn clear_profile(state: &Rc<RefCell<State>>, webview: &ICoreWebView2, since_unix: Option<f64>) {
    if let Ok(mut s) = state.try_borrow_mut() { s.clearing += 1; s.clear_gen += 1; }
    let weak = Rc::downgrade(state);
    let finish = move |ok: bool| {
        let Some(state) = weak.upgrade() else { return };
        // Pages wait until the last of the clears running is done.
        let (first, loads, waiting, all_ok) = match state.try_borrow_mut() {
            Ok(mut s) => {
                s.clearing = s.clearing.saturating_sub(1);
                s.clear_failed |= !ok;
                if s.clearing > 0 { return }
                let all_ok = !std::mem::take(&mut s.clear_failed);
                // While the extensions still go in, their end lets the loads go.
                let first = s.held_loads.first().map(|(p, _)| p.clone());
                let loads = if s.adding_extensions { Vec::new() } else { std::mem::take(&mut s.held_loads) };
                (first, loads, std::mem::take(&mut s.pending_cookies), all_ok)
            }
            Err(_) => return,
        };
        // Cookies handed over meanwhile go in before the pages load: into the first waiting page,
        // else any live one, else they wait for the next page as before.
        if !waiting.is_empty() {
            match first.or_else(|| any_live_webview(&state)) {
                Some(page) => {
                    let refused = waiting.len() - put_cookies(&page, &waiting);
                    if refused > 0 { emit(&Rc::downgrade(&state), Event::CookiesRefused { count: refused }); }
                }
                None => if let Ok(mut s) = state.try_borrow_mut() { s.pending_cookies.extend(waiting) },
            }
        }
        load_held(loads);
        // Once, when the last running clear is done: ok only if every one of them went through.
        emit(&Rc::downgrade(&state), Event::DataCleared { ok: all_ok });
    };
    let finish = Rc::new(RefCell::new(Some(finish)));
    let run = { let finish = finish.clone(); move |ok: bool| if let Some(f) = finish.borrow_mut().take() { f(ok) } };
    let started = (|| -> Option<()> {
        let webview13 = webview.cast::<ICoreWebView2_13>().ok()?;
        // SAFETY: webview13 is live on the UI thread.
        let profile = unsafe { webview13.Profile() }.ok()?;
        let profile2 = profile.cast::<ICoreWebView2Profile2>().ok()?;
        let done = run.clone();
        let handler = webview2_com::ClearBrowsingDataCompletedHandler::create(Box::new(move |result| { done(result.is_ok()); Ok(()) }));
        let result = match since_unix {
            // SAFETY: profile2 is live on the UI thread; handler is a local COM callback.
            Some(since) => unsafe {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
                profile2.ClearBrowsingDataInTimeRange(clear_kinds(), since, now + 60.0, &handler)
            },
            // SAFETY: as above.
            None => unsafe { profile2.ClearBrowsingData(clear_kinds(), &handler) },
        };
        if let Err(e) = result { eprintln!("exo-webview: browsing data not cleared: {e}"); return None }
        Some(())
    })();
    if started.is_none() { run(false); }
}

fn sync_extensions(
    profile: &ICoreWebView2Profile7,
    paths: Vec<PathBuf>,
    installed: Vec<(String, ICoreWebView2BrowserExtension)>,
    record: PathBuf,
    state: Weak<RefCell<State>>,
) {
    struct Pending {
        left: usize,
        kept: Vec<String>,
        installed: Vec<(String, ICoreWebView2BrowserExtension)>,
        ours: Vec<String>,
        record: PathBuf,
        state: Weak<RefCell<State>>,
    }
    fn finish(p: &mut Pending) {
        if let Err(e) = std::fs::write(&p.record, p.kept.join("\n")) {
            eprintln!("exo-webview: extension list not saved: {e}");
        }
        // The extensions are in: the loads held for them go.
        if let Some(state) = p.state.upgrade() { extensions_in(&state); }
        for (id, ext) in p.installed.drain(..) {
            if p.kept.contains(&id) || !p.ours.contains(&id) { continue }
            let handler = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |result| {
                if let Err(e) = result { eprintln!("exo-webview: could not remove extension {id}: {e}"); }
                Ok(())
            }));
            // SAFETY: ext is live on the UI thread.
            if let Err(e) = unsafe { ext.Remove(&handler) } { eprintln!("exo-webview: could not remove an extension: {e}"); }
        }
    }
    let ours = std::fs::read_to_string(&record).unwrap_or_default().lines().map(str::to_owned).collect();
    let pending = Rc::new(RefCell::new(Pending { left: paths.len(), kept: Vec::new(), installed, ours, record, state }));
    if paths.is_empty() {
        finish(&mut pending.borrow_mut());
        return;
    }
    for path in paths {
        let path_w = wide(&path.to_string_lossy());
        let log_path = path.clone();
        let done = pending.clone();
        let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, ext| {
            let mut p = done.borrow_mut();
            match (result, ext) {
                (Ok(()), Some(ext)) => {
                    let mut id = PWSTR::null();
                    // SAFETY: id is a local out pointer, freed by take_pwstr.
                    if unsafe { ext.Id(&mut id) }.is_ok() { p.kept.push(take_pwstr(id)); }
                }
                (Err(e), _) => eprintln!("exo-webview: failed to load extension {}: {e}", log_path.display()),
                _ => {}
            }
            p.left = p.left.saturating_sub(1);
            if p.left == 0 { finish(&mut p); }
            Ok(())
        }));
        // SAFETY: profile is live on the UI thread; path_w is alive during the call.
        if let Err(e) = unsafe { profile.AddBrowserExtension(PCWSTR(path_w.as_ptr()), &handler) } {
            eprintln!("exo-webview: failed to load extension {}: {e}", path.display());
            let mut p = pending.borrow_mut();
            p.left = p.left.saturating_sub(1);
            if p.left == 0 { finish(&mut p); }
        }
    }
}

// --- parent window subclassing ---

fn root_of(hwnd: HWND) -> HWND {
    // SAFETY: hwnd is a window handle supplied by the caller; GetAncestor returns NULL on failure.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.0.is_null() { hwnd } else { root }
}

fn add_subclass(weak: &Weak<RefCell<State>>, tab: TabId, parent: HWND, root: HWND) {
    SUBCLASSES.with(|map| {
        if let Ok(mut map) = map.try_borrow_mut() {
            map.insert((parent.0 as isize, tab.0 as usize), weak.clone());
        }
    });
    // SAFETY: parent is a live HWND on this UI thread; the subclass proc is removed on close.
    let _ = unsafe {
        SetWindowSubclass(parent, Some(parent_subclass_proc), SUBCLASS_ID, tab.0 as usize)
    };
    add_root_ref(root, weak);
}

fn remove_subclass(tab: TabId, parent: HWND, root: HWND) {
    SUBCLASSES.with(|map| {
        if let Ok(mut map) = map.try_borrow_mut() {
            map.remove(&(parent.0 as isize, tab.0 as usize));
        }
    });
    // SAFETY: removes the subclass previously installed with the same proc and id; harmless otherwise.
    let _ = unsafe {
        RemoveWindowSubclass(parent, Some(parent_subclass_proc), SUBCLASS_ID)
    };
    remove_root_ref(root);
}

fn add_root_ref(root: HWND, weak: &Weak<RefCell<State>>) {
    ROOTS.with(|roots| {
        let Ok(mut roots) = roots.try_borrow_mut() else { return };
        let entry = roots
            .entry(root.0 as isize)
            .or_insert_with(|| RootEntry { refs: 0, engines: Vec::new() });
        entry.refs += 1;
        let already = entry.engines.iter().any(|existing| {
            match (existing.upgrade(), weak.upgrade()) {
                (Some(a), Some(b)) => Rc::ptr_eq(&a, &b),
                _ => false,
            }
        });
        if !already {
            entry.engines.push(weak.clone());
        }
    });
    // SAFETY: root is a live HWND on this UI thread; the subclass is removed when the last tab in it closes.
    let _ = unsafe {
        SetWindowSubclass(root, Some(root_subclass_proc), ROOT_SUBCLASS_ID, 0)
    };
}

fn remove_root_ref(root: HWND) {
    let last = ROOTS.with(|roots| {
        let Ok(mut roots) = roots.try_borrow_mut() else { return false };
        let key = root.0 as isize;
        match roots.get_mut(&key) {
            Some(entry) if entry.refs > 1 => {
                entry.refs -= 1;
                false
            }
            Some(_) => {
                roots.remove(&key);
                true
            }
            None => false,
        }
    });
    if last {
        // SAFETY: removes the subclass installed with the same proc and id; harmless if already gone.
        let _ = unsafe {
            RemoveWindowSubclass(root, Some(root_subclass_proc), ROOT_SUBCLASS_ID)
        };
    }
}

unsafe extern "system" fn parent_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    refdata: usize,
) -> LRESULT {
    if msg == WM_TIMER {
        let weak = SUBCLASSES.with(|map| {
            map.try_borrow()
                .ok()
                .and_then(|map| map.get(&(hwnd.0 as isize, refdata)).cloned())
        });
        if let Some(weak) = weak
            && let Some(state) = weak.upgrade()
        {
            let expired = match state.try_borrow_mut() {
                Ok(mut s) => {
                    let id = s
                        .permissions
                        .iter()
                        .find(|(_, entry)| entry.timer_id == wparam.0)
                        .map(|(id, _)| *id);
                    id.and_then(|id| s.permissions.remove(&id).map(|entry| (id, entry)))
                }
                Err(_) => None,
            };
            if let Some((request, entry)) = expired {
                // SAFETY: the timer fired on this window on this UI thread; kill the repeating timer.
                let _ = unsafe { KillTimer(Some(hwnd), entry.timer_id) };
                finish_permission(entry, false, false);
                emit_on(&state, Event::PermissionGone { request });
            }
        }
    } else if msg == WM_SIZE || msg == WM_MOVE || msg == WM_WINDOWPOSCHANGED {
        let weak = SUBCLASSES.with(|map| {
            map.try_borrow()
                .ok()
                .and_then(|map| map.get(&(hwnd.0 as isize, refdata)).cloned())
        });
        if let Some(weak) = weak
            && let Some(state) = weak.upgrade()
        {
            let controller = state.try_borrow().ok().and_then(|s| {
                s.tabs
                    .get(&TabId(refdata as u64))?
                    .live
                    .as_ref()
                    .map(|live| live.controller.clone())
            });
            if let Some(controller) = controller {
                match msg {
                    WM_SIZE => {
                        let rect = client_rect(hwnd);
                        // SAFETY: controller is live on this UI thread.
                        let _ = unsafe { controller.SetBounds(rect) };
                        // Its popups (the find bar at its top right) follow the new size: told
                        // only on the move before it, they would stay where the old edge was.
                        // SAFETY: as above.
                        let _ = unsafe { controller.NotifyParentWindowPositionChanged() };
                    }
                    WM_WINDOWPOSCHANGED => {
                        let rect = client_rect(hwnd);
                        if rect.right > rect.left && rect.bottom > rect.top {
                            // SAFETY: controller is live on this UI thread.
                            let _ = unsafe { controller.SetBounds(rect) };
                        }
                        // SAFETY: controller is live on this UI thread.
                        let _ = unsafe { controller.NotifyParentWindowPositionChanged() };
                    }
                    _ => {
                        // SAFETY: controller is live on this UI thread.
                        let _ = unsafe { controller.NotifyParentWindowPositionChanged() };
                    }
                }
            }
        }
    }
    // SAFETY: forwards the message to the next subclass proc or the window's own proc.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn root_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _refdata: usize,
) -> LRESULT {
    // Alt pressed and let go alone in a page: the page hands it up and Windows would put the
    // window in menu mode (it has no menu), where the next key, a shortcut too, is lost. Alt+Space
    // (the window menu) still opens.
    if msg == WM_SYSCOMMAND && (wparam.0 & 0xFFF0) == SC_KEYMENU as usize && lparam.0 == 0 {
        return LRESULT(0);
    }
    if msg == WM_MOVE || msg == WM_WINDOWPOSCHANGED {
        let mut controllers: Vec<ICoreWebView2Controller> = Vec::new();
        ROOTS.with(|roots| {
            let Ok(roots) = roots.try_borrow() else { return };
            let Some(entry) = roots.get(&(hwnd.0 as isize)) else { return };
            for weak in &entry.engines {
                let Some(state) = weak.upgrade() else { continue };
                let Ok(s) = state.try_borrow() else { continue };
                for tab in s.tabs.values() {
                    if let Some(live) = &tab.live
                        && live.root.0 == hwnd.0
                    {
                        controllers.push(live.controller.clone());
                    }
                }
            }
        });
        for controller in controllers {
            // SAFETY: controller is live on this UI thread.
            let _ = unsafe { controller.NotifyParentWindowPositionChanged() };
        }
    }
    // SAFETY: forwards the message to the next subclass proc or the window's own proc.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Ensures a child host window (and its clipping child wrapper, if any) paints solid pure black
/// on erase/paint so no stale GDI/DWM pixels flash before WebView2 presents its first frame.
pub fn paint_black(hwnd: Hwnd) {
    use windows::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetParent, GetWindowLongW, WS_CHILD};
    let target = hwnd_from(hwnd);
    if target.is_invalid() { return }
    unsafe {
        let _ = SetWindowSubclass(target, Some(host_paint_subclass_proc), HOST_PAINT_SUBCLASS_ID, 0);
        let _ = InvalidateRect(Some(target), None, true);
        let _ = UpdateWindow(target);
        if let Ok(clip) = GetParent(target) && !clip.is_invalid() {
            let style = GetWindowLongW(clip, GWL_STYLE) as u32;
            if (style & WS_CHILD.0) != 0 {
                let _ = SetWindowSubclass(clip, Some(host_paint_subclass_proc), HOST_PAINT_SUBCLASS_ID, 0);
                let _ = InvalidateRect(Some(clip), None, true);
                let _ = UpdateWindow(clip);
            }
        }
    }
}

unsafe extern "system" fn host_paint_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _refdata: usize,
) -> LRESULT {
    use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, BeginPaint, EndPaint, FillRect, GetStockObject, HBRUSH, HDC, PAINTSTRUCT};
    use windows::Win32::UI::WindowsAndMessaging::{WM_ERASEBKGND, WM_NCDESTROY, WM_PAINT};
    match msg {
        WM_ERASEBKGND => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let rect = client_rect(hwnd);
            unsafe {
                let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
                FillRect(hdc, &rect, brush);
            }
            return LRESULT(1);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                if !hdc.is_invalid() {
                    let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
                    FillRect(hdc, &ps.rcPaint, brush);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            unsafe { let _ = RemoveWindowSubclass(hwnd, Some(host_paint_subclass_proc), id); }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn client_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: hwnd is a window handle supplied by the user; rect is a valid out pointer.
    if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
        return RECT::default();
    }
    rect
}

// --- COM getter helpers (small unsafe blocks) ---

fn is_data(url: &str) -> bool { url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) }

/// A new document is in the page: with no source named (a `data:` page) it is the one its
/// navigation set out for (typed, or back and forward to it), else the one last asked for.
/// A same-document change, a 204 or a download keeps the one before.
fn commit_document(weak: &Weak<RefCell<State>>, tab: TabId, webview: &ICoreWebView2) {
    let source = get_source(webview);
    let Some(state) = weak.upgrade() else { return };
    let Ok(mut s) = state.try_borrow_mut() else { return };
    let Some(e) = s.tabs.get_mut(&tab) else { return };
    e.committed = if !source.is_empty() { String::new() }
        else if is_data(&e.started) { e.started.clone() }
        else if is_data(&e.url) { e.url.clone() }
        else { String::new() };
}

/// The page's address for the shell: the engine names none for a `data:` page, and then it is
/// the document's own (see commit_document).
fn shown_source(weak: &Weak<RefCell<State>>, tab: TabId, webview: &ICoreWebView2) -> String {
    let url = get_source(webview);
    if !url.is_empty() { return url }
    weak.upgrade().and_then(|state| state.try_borrow().ok().and_then(|s| s.tabs.get(&tab).map(|e| e.committed.clone())))
        .unwrap_or_default()
}

/// Whether a reload of a page showing `shown`, whose tab is for `meant`, goes to `meant` instead:
/// the page is still blank and its tab is for a real address.
fn goes_instead_of_reload(shown: &str, meant: &str) -> bool {
    shown.eq_ignore_ascii_case("about:blank") && !meant.is_empty() && !meant.eq_ignore_ascii_case("about:blank")
}

fn get_source(webview: &ICoreWebView2) -> String {
    let mut uri = PWSTR::null();
    // SAFETY: webview is live; uri is a valid out pointer for a string WebView2 allocates.
    match unsafe { webview.Source(&mut uri) } {
        Ok(()) => take_pwstr(uri),
        Err(_) => String::new(),
    }
}

fn get_document_title(webview: &ICoreWebView2) -> String {
    let mut title = PWSTR::null();
    // SAFETY: webview is live; title is a valid out pointer for a string WebView2 allocates.
    match unsafe { webview.DocumentTitle(&mut title) } {
        Ok(()) => take_pwstr(title),
        Err(_) => String::new(),
    }
}

fn history_state(webview: &ICoreWebView2) -> (bool, bool) {
    let mut back = BOOL(0);
    let mut forward = BOOL(0);
    // SAFETY: webview is live; back and forward are valid out pointers.
    let _ = unsafe { webview.CanGoBack(&mut back) };
    // SAFETY: webview is live; back and forward are valid out pointers.
    let _ = unsafe { webview.CanGoForward(&mut forward) };
    (back.as_bool(), forward.as_bool())
}

fn contains_full_screen_element(webview: &ICoreWebView2) -> bool {
    let mut value = BOOL(0);
    // SAFETY: webview is live; value is a valid out pointer.
    match unsafe { webview.ContainsFullScreenElement(&mut value) } {
        Ok(()) => value.as_bool(),
        Err(_) => false,
    }
}

fn is_success(args: &ICoreWebView2NavigationCompletedEventArgs) -> bool {
    let mut value = BOOL(0);
    // SAFETY: args is live; value is a valid out pointer.
    match unsafe { args.IsSuccess(&mut value) } {
        Ok(()) => value.as_bool(),
        Err(_) => false,
    }
}

/// A frame can suppress a click and another frame can then request the
/// very same URL. Match the native source frame as well as the document.
fn window_frame(args: &ICoreWebView2NewWindowRequestedEventArgs) -> Option<u32> {
    let args = args.cast::<ICoreWebView2NewWindowRequestedEventArgs3>().ok()?;
    // SAFETY: the originating frame info belongs to the live request.
    let info = unsafe { args.OriginalSourceFrameInfo() }.ok()?.cast::<ICoreWebView2FrameInfo2>().ok()?;
    let mut id = 0;
    // SAFETY: the id out parameter lives through this synchronous call.
    unsafe { info.FrameId(&mut id) }.ok()?;
    Some(id)
}

fn new_window_request(args: &ICoreWebView2NewWindowRequestedEventArgs) -> Option<String> {
    // Take responsibility even when the URI or gesture flag can't be read.
    // SAFETY: args is live on the UI thread throughout this callback.
    unsafe { args.SetHandled(true) }.ok()?;
    let mut user_initiated = BOOL(0);
    // SAFETY: user_initiated is a valid out pointer.
    unsafe { args.IsUserInitiated(&mut user_initiated) }.ok()?;
    if !user_initiated.as_bool() { return None }
    let mut uri = PWSTR::null();
    // SAFETY: uri is a valid out pointer for a string WebView2 allocates.
    unsafe { args.Uri(&mut uri) }.ok()?;
    let url = take_pwstr(uri);
    exo_url::previewable(&url).then_some(url)
}

fn link_document(state: &RefCell<State>, tab: TabId) -> Option<u64> {
    let state = state.try_borrow().ok()?;
    let entry = state.tabs.get(&tab)?;
    if !entry.live.as_ref()?.visible { return None }
    entry.document.link_source()
}

fn process_failed_kind(args: &ICoreWebView2ProcessFailedEventArgs) -> COREWEBVIEW2_PROCESS_FAILED_KIND {
    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED;
    // SAFETY: args is live; kind is a valid out pointer.
    match unsafe { args.ProcessFailedKind(&mut kind) } {
        Ok(()) => kind,
        Err(_) => COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED,
    }
}

fn web_message_json(args: &ICoreWebView2WebMessageReceivedEventArgs) -> String {
    let mut json = PWSTR::null();
    // SAFETY: args is live; json is a valid out pointer for a string WebView2 allocates.
    match unsafe { args.WebMessageAsJson(&mut json) } {
        Ok(()) => take_pwstr(json),
        Err(_) => String::new(),
    }
}

fn audio_state(webview8: &ICoreWebView2_8) -> Option<(bool, bool)> {
    let mut playing = BOOL(0);
    let mut muted = BOOL(0);
    // SAFETY: webview8 is live; playing and muted are valid out pointers.
    let played_ok = unsafe { webview8.IsDocumentPlayingAudio(&mut playing) }.is_ok();
    // SAFETY: webview8 is live; playing and muted are valid out pointers.
    let muted_ok = unsafe { webview8.IsMuted(&mut muted) }.is_ok();
    (played_ok && muted_ok).then(|| (playing.as_bool(), muted.as_bool()))
}

fn request_uri(request: &ICoreWebView2WebResourceRequest) -> String {
    let mut uri = PWSTR::null();
    // SAFETY: request is live; uri is a valid out pointer for a string WebView2 allocates.
    match unsafe { request.Uri(&mut uri) } {
        Ok(()) => take_pwstr(uri),
        Err(_) => String::new(),
    }
}

fn resource_context(
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> COREWEBVIEW2_WEB_RESOURCE_CONTEXT {
    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER;
    // SAFETY: args is live; context is a valid out pointer.
    match unsafe { args.ResourceContext(&mut context) } {
        Ok(()) => context,
        Err(_) => COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER,
    }
}

fn environment_options(extra_args: Option<&str>) -> CoreWebView2EnvironmentOptions {
    let options = CoreWebView2EnvironmentOptions::default();
    if let Some(args) = extra_args {
        // SAFETY: options is a fresh local COM object with no outstanding references.
        unsafe { options.set_additional_browser_arguments(args.to_owned()) };
    }
    options
}

fn needs_native_download_dialog(path: &str, mime: &str) -> bool {
    // Chromium components/safe_browsing/content/resources/download_file_types/
    // download_file_types.asciipb v70, across platforms (DANGEROUS, ALLOW_ON_USER_GESTURE
    // and archives), plus installers, disk images, scripts and macro-enabled documents.
    const EXTENSIONS: &[&str] = &[
        "001", "7z", "accda", "accdb", "accde", "accdr", "ace", "action", "ad", "ade",
        "adp", "apk", "app", "appinstaller", "applescript", "application", "appref-ms", "appx", "appxbundle", "arc",
        "arj", "as", "asp", "asx", "atloc", "b64", "balz", "bas", "bash", "bat",
        "bgi", "bhx", "bin", "bz", "bz2", "bzip2", "cab", "caction", "cdr", "cer",
        "cfg", "chi", "chm", "cjs", "class", "cmd", "com", "command", "configprofile", "cpgz",
        "cpi", "cpio", "cpl", "crt", "crx", "csh", "dart", "dc42", "deb", "definition",
        "der", "desktop", "dex", "diagcab", "diagcfg", "diagpkg", "diskcopy42", "dll", "dmg", "dmgpart",
        "dng", "docm", "dotm", "drv", "dvdr", "dylib", "efi", "eml", "exe", "fat",
        "fileloc", "fon", "ftploc", "fxp", "gadget", "grp", "gz", "gzip", "hfs", "hlp",
        "hqx", "hta", "htt", "img", "imgpart", "inetloc", "inf", "ini", "ins", "internetconnect",
        "inx", "iqy", "iso", "isp", "isu", "jar", "jnlp", "job", "js", "jse",
        "ksh", "lha", "library-ms", "lnk", "local", "lpaq1", "lpaq5", "lpaq8", "lzh", "lzma",
        "mad", "maf", "mag", "mam", "manifest", "maq", "mar", "mas", "mat", "mau",
        "mav", "maw", "mda", "mdb", "mde", "mdt", "mdw", "mdz", "mht", "mhtml",
        "mim", "mjs", "mmc", "mobileconfig", "mof", "mpkg", "msc", "msg", "msh", "msh1",
        "msh1xml", "msh2", "msh2xml", "mshxml", "msi", "msix", "msixbundle", "msp", "mst", "msu",
        "ndif", "networkconnect", "ntfs", "ocx", "ops", "osas", "osax", "out", "oxt", "paf",
        "paq8f", "paq8jd", "paq8l", "paq8o", "partial", "pax", "pcd", "pea", "pet", "pif",
        "pkg", "pl", "plg", "pptm", "prf", "prg", "ps1", "ps1xml", "ps2", "ps2xml",
        "psc1", "psc2", "psd1", "psm1", "pst", "pup", "py", "pyc", "pyd", "pyo",
        "pyw", "pyz", "pyzw", "quad", "r00", "r01", "r02", "r03", "r04", "r05",
        "r06", "r07", "r08", "r09", "r10", "r11", "r12", "r13", "r14", "r15",
        "r16", "r17", "r18", "r19", "r20", "r21", "r22", "r23", "r24", "r25",
        "r26", "r27", "r28", "r29", "rar", "rb", "reg", "rels", "rgs", "rpm",
        "run", "scf", "scpt", "scptd", "scr", "sct", "search-ms", "seplugin", "service", "settingcontent-ms",
        "sh", "shar", "shb", "shs", "slk", "slp", "smi", "sparsebundle", "sparseimage", "spl",
        "squashfs", "swf", "swm", "sys", "tar", "taz", "tbz", "tbz2", "tcsh", "tgz",
        "toast", "tpz", "txz", "tz", "u3p", "udf", "udif", "url", "uu", "uue",
        "vb", "vbe", "vbs", "vbscript", "vdx", "vhd", "vhdx", "vmdk", "vsd", "vsdm",
        "vsdx", "vsmacros", "vss", "vssm", "vssx", "vst", "vstm", "vstx", "vsw", "vsx",
        "vtx", "war", "webloc", "website", "wflow", "wim", "workflow", "wrc", "ws", "wsc",
        "wsf", "wsh", "xar", "xbap", "xip", "xlam", "xll", "xlsm", "xml", "xnk",
        "xrm-ms", "xsd", "xsl", "xxe", "xz", "z", "zip", "zipx", "zpaq", "zst",
    ];
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default().trim_end_matches([' ', '.']);
    if name.is_empty() || name.rsplit_once('.').is_some_and(|(_, ext)| {
        EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
    }) {
        return true;
    }

    let mime = mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    matches!(mime.as_str(),
        "application/x-msdownload" | "application/x-msdos-program" | "application/x-dosexec"
        | "application/vnd.microsoft.portable-executable" | "application/x-executable"
        | "application/x-msi" | "application/x-ms-installer" | "application/x-ms-application"
        | "application/msix" | "application/msixbundle" | "application/appx" | "application/appxbundle"
        | "application/java-archive" | "application/vnd.android.package-archive"
        | "application/javascript" | "text/javascript" | "application/x-javascript"
        | "application/x-sh" | "application/x-powershell" | "application/hta"
        | "application/zip" | "application/x-zip-compressed" | "application/x-7z-compressed"
        | "application/vnd.rar" | "application/x-rar-compressed" | "application/x-iso9660-image"
        | "application/x-apple-diskimage"
    )
}

fn download_start_fields(
    args: &ICoreWebView2DownloadStartingEventArgs,
    operation: &ICoreWebView2DownloadOperation,
) -> (String, String, String, i64) {
    let mut path_ptr = PWSTR::null();
    // SAFETY: args is live; path_ptr is a valid out pointer for a string WebView2 allocates.
    let path = match unsafe { args.ResultFilePath(&mut path_ptr) } {
        Ok(()) => take_pwstr(path_ptr),
        Err(_) => String::new(),
    };
    let mut url_ptr = PWSTR::null();
    // SAFETY: operation is live; url_ptr is a valid out pointer for a string WebView2 allocates.
    let url = match unsafe { operation.Uri(&mut url_ptr) } {
        Ok(()) if !url_ptr.is_null() => {
            let _owner = webview2_com::CoTaskMemPWSTR::from(url_ptr);
            // SAFETY: WebView2 supplied a terminated URL owned above.
            let text = unsafe { url_ptr.as_wide() };
            if text.get(..5).is_some_and(|s| s.iter().zip(b"data:")
                .all(|(&ch, b)| u8::try_from(ch).is_ok_and(|c| c.eq_ignore_ascii_case(b)))) {
                "Data page".to_string()
            } else { String::from_utf16_lossy(text) }
        }
        Ok(()) => String::new(),
        Err(_) => String::new(),
    };
    let mut mime_ptr = PWSTR::null();
    // SAFETY: operation is live; mime_ptr is a valid out pointer for a string WebView2 allocates.
    let mime = match unsafe { operation.MimeType(&mut mime_ptr) } {
        Ok(()) => take_pwstr(mime_ptr),
        Err(_) => String::new(),
    };
    let mut total_bytes = 0i64;
    // SAFETY: operation is live; total_bytes is a valid out pointer.
    let _ = unsafe { operation.TotalBytesToReceive(&mut total_bytes) };
    (url, mime, path, total_bytes)
}

fn download_progress(operation: &ICoreWebView2DownloadOperation) -> (i64, i64) {
    let mut received = 0i64;
    // SAFETY: operation is live; received is a valid out pointer.
    let _ = unsafe { operation.BytesReceived(&mut received) };
    let mut total = 0i64;
    // SAFETY: operation is live; total is a valid out pointer.
    let _ = unsafe { operation.TotalBytesToReceive(&mut total) };
    (received, total)
}

fn download_operation_state(
    operation: &ICoreWebView2DownloadOperation,
) -> (COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON) {
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
    // SAFETY: operation is live; state is a valid out pointer.
    let _ = unsafe { operation.State(&mut state) };
    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE;
    // SAFETY: operation is live; reason is a valid out pointer.
    let _ = unsafe { operation.InterruptReason(&mut reason) };
    (state, reason)
}

fn permission_origin(args: &ICoreWebView2PermissionRequestedEventArgs) -> String {
    let mut uri = PWSTR::null();
    // SAFETY: args is live; uri is a valid out pointer for a string WebView2 allocates.
    match unsafe { args.Uri(&mut uri) } {
        Ok(()) => take_pwstr(uri),
        Err(_) => String::new(),
    }
}

fn permission_kind_of(args: &ICoreWebView2PermissionRequestedEventArgs) -> PermissionKind {
    let mut kind = COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION;
    // SAFETY: args is live; kind is a valid out pointer.
    let _ = unsafe { args.PermissionKind(&mut kind) };
    permission_kind(kind)
}

fn permission_user_initiated(args: &ICoreWebView2PermissionRequestedEventArgs) -> bool {
    let mut user_initiated = BOOL(0);
    // SAFETY: args is live; user_initiated is a valid out pointer.
    let _ = unsafe { args.IsUserInitiated(&mut user_initiated) };
    user_initiated.as_bool()
}

fn context_menu_link(target: &ICoreWebView2ContextMenuTarget) -> Option<String> {
    let mut has_link = BOOL(0);
    // SAFETY: target is live; has_link is a valid out pointer.
    let _ = unsafe { target.HasLinkUri(&mut has_link) };
    if !has_link.as_bool() {
        return None;
    }
    let mut uri = PWSTR::null();
    // SAFETY: target is live; uri is a valid out pointer for a string WebView2 allocates.
    let url = match unsafe { target.LinkUri(&mut uri) } {
        Ok(()) => take_pwstr(uri),
        Err(_) => return None,
    };
    (!url.is_empty()).then_some(url)
}

fn create_context_menu_item(
    env9: &ICoreWebView2Environment9,
    label: &str,
) -> windows::core::Result<ICoreWebView2ContextMenuItem> {
    let label_w = wide(label);
    // SAFETY: env9 is live; label_w is alive during the call; no icon stream is supplied.
    unsafe {
        env9.CreateContextMenuItem(
            PCWSTR(label_w.as_ptr()),
            None::<&IStream>,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        )
    }
}

fn accelerator_key(
    args: &ICoreWebView2AcceleratorKeyPressedEventArgs,
    weak: &Weak<RefCell<State>>,
    preview: bool,
) -> Option<(u32, bool, bool, bool, KeyRoute)> {
    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
    const VK_MENU: i32 = 0x12;

    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
    // SAFETY: args is live; kind is a valid out pointer.
    unsafe { args.KeyEventKind(&mut kind) }.ok()?;
    let mut vk = 0u32;
    // SAFETY: args is live; vk is a valid out pointer.
    unsafe { args.VirtualKey(&mut vk) }.ok()?;
    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
        && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
    {
        // Deliver releases in order with Tab presses. No need to handle the
        // modifier itself: the document still receives the key-up.
        if matches!(vk, 0x11 | 0xA2 | 0xA3) { emit(weak, Event::ControlReleased); }
        return None;
    }
    // SAFETY: GetKeyState only queries the calling thread's current keyboard state.
    let ctrl = (unsafe { GetKeyState(VK_CONTROL) } as u16 & 0x8000) != 0;
    // SAFETY: GetKeyState only queries the calling thread's current keyboard state.
    let shift = (unsafe { GetKeyState(VK_SHIFT) } as u16 & 0x8000) != 0;
    // SAFETY: GetKeyState only queries the calling thread's current keyboard state.
    let alt = (unsafe { GetKeyState(VK_MENU) } as u16 & 0x8000) != 0;
    let preview_action = preview && !alt && !shift && ((vk == 0x1B && !ctrl) || (vk == 0x0D && ctrl));
    // Do not intercept Windows shortcuts (for example Win+Ctrl+D).
    // SAFETY: read-only queries of the current thread's key state.
    if unsafe { GetKeyState(0x5B) < 0 || GetKeyState(0x5C) < 0 } { return None }
    let route = if preview_action { KeyRoute::Browser } else { key_route(vk, ctrl, shift, alt) };
    (route != KeyRoute::Native).then_some((vk, ctrl, shift, alt, route))
}

fn read_stream(stream: &IStream) -> Vec<u8> {
    let mut stat = STATSTG::default();
    // SAFETY: stream is live; STATFLAG_NONAME skips allocating a COM name string.
    let cap = if unsafe { stream.Stat(&mut stat, STATFLAG_NONAME) }.is_ok() {
        (stat.cbSize as usize).min(64 * 1024 * 1024)
    } else {
        0
    };
    let mut out = Vec::with_capacity(cap);
    let mut buf = [0u8; 32 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: buf is valid for buf.len() bytes and read points to a live u32.
        let hr = unsafe {
            stream.Read(
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len() as u32,
                Some(&mut read),
            )
        };
        if hr.0 < 0 || read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
    }
    out
}

// --- pure helpers ---

/// Emits at most one progress event per interval. Times are milliseconds from any monotonic clock.
struct ProgressThrottle {
    interval_ms: u64,
    last_ms: Option<u64>,
}

impl ProgressThrottle {
    fn new(interval_ms: u64) -> Self {
        ProgressThrottle { interval_ms, last_ms: None }
    }

    fn should_emit(&mut self, now_ms: u64) -> bool {
        match self.last_ms {
            Some(last) if now_ms >= last && now_ms - last < self.interval_ms => false,
            _ => {
                self.last_ms = Some(now_ms);
                true
            }
        }
    }
}

fn core_color(rgba: [u8; 4]) -> COREWEBVIEW2_COLOR {
    COREWEBVIEW2_COLOR { A: rgba[3], R: rgba[0], G: rgba[1], B: rgba[2] }
}

fn permission_kind(kind: COREWEBVIEW2_PERMISSION_KIND) -> PermissionKind {
    if kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE {
        PermissionKind::Microphone
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_CAMERA {
        PermissionKind::Camera
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION {
        PermissionKind::Geolocation
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS {
        PermissionKind::Notifications
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ {
        PermissionKind::Clipboard
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS {
        PermissionKind::MultipleDownloads
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES {
        PermissionKind::Midi
    } else {
        PermissionKind::Other(permission_kind_label(kind).to_string())
    }
}

fn permission_kind_label(kind: COREWEBVIEW2_PERMISSION_KIND) -> &'static str {
    if kind == COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY {
        "autoplay"
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE {
        "file_read_write"
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS {
        "local_fonts"
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS {
        "other_sensors"
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT {
        "window_management"
    } else if kind == COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION {
        "unknown"
    } else {
        "other"
    }
}

/// Maps a WebView2 download state to the final event state; None while still in progress.
fn download_done_state(
    state: COREWEBVIEW2_DOWNLOAD_STATE,
    reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON,
) -> Option<DownloadState> {
    if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
        Some(DownloadState::Completed)
    } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
        if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED {
            Some(DownloadState::Cancelled)
        } else {
            Some(DownloadState::Interrupted(interrupt_reason_text(reason).to_string()))
        }
    } else {
        None
    }
}

/// Whether a live download is paused (Some(true)) or running again
/// (Some(false)). Pausing reports an interrupted state but keeps the
/// operation resumable; anything else is not a pause.
fn download_paused(
    state: COREWEBVIEW2_DOWNLOAD_STATE,
    reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON,
) -> Option<bool> {
    if state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
        Some(false)
    } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED
        && reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED
    {
        Some(true)
    } else {
        None
    }
}
fn interrupt_reason_text(reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON) -> &'static str {
    if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE {
        "none"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_FAILED {
        "file failed"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_ACCESS_DENIED {
        "access denied"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE {
        "no space"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NAME_TOO_LONG {
        "file name too long"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TOO_LARGE {
        "file too large"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_MALICIOUS {
        "file malicious"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TRANSIENT_ERROR {
        "transient file error"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_BLOCKED_BY_POLICY {
        "blocked by policy"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_SECURITY_CHECK_FAILED {
        "security check failed"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TOO_SHORT {
        "file too short"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_HASH_MISMATCH {
        "hash mismatch"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_FAILED {
        "network failed"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_TIMEOUT {
        "network timeout"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_DISCONNECTED {
        "network disconnected"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_SERVER_DOWN {
        "server down"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_INVALID_REQUEST {
        "invalid network request"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FAILED {
        "server failed"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_NO_RANGE {
        "server no range"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_BAD_CONTENT {
        "bad server content"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_UNAUTHORIZED {
        "server unauthorized"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CERTIFICATE_PROBLEM {
        "server certificate problem"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FORBIDDEN {
        "server forbidden"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_UNEXPECTED_RESPONSE {
        "unexpected server response"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CONTENT_LENGTH_MISMATCH {
        "content length mismatch"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CROSS_ORIGIN_REDIRECT {
        "cross-origin redirect"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED {
        "canceled"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN {
        "shutdown"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED {
        "paused"
    } else if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_DOWNLOAD_PROCESS_CRASHED {
        "download process crashed"
    } else {
        "unknown"
    }
}

fn process_kind_name(kind: COREWEBVIEW2_PROCESS_KIND) -> &'static str {
    if kind == COREWEBVIEW2_PROCESS_KIND_BROWSER {
        "Browser"
    } else if kind == COREWEBVIEW2_PROCESS_KIND_RENDERER {
        "Renderer"
    } else if kind == COREWEBVIEW2_PROCESS_KIND_GPU {
        "Gpu"
    } else if kind == COREWEBVIEW2_PROCESS_KIND_UTILITY {
        "Utility"
    } else if kind == COREWEBVIEW2_PROCESS_KIND_PPAPI_BROKER {
        "PpapiBroker"
    } else if kind == COREWEBVIEW2_PROCESS_KIND_PPAPI_PLUGIN {
        "PpapiPlugin"
    } else if kind == COREWEBVIEW2_PROCESS_KIND_SANDBOX_HELPER {
        "SandboxHelper"
    } else {
        "Unknown"
    }
}

struct PendingPress {
    vk: u32,
    shift: bool,
    at: Instant,
    /// Candidate (frame channel, renderer press id, opaque host ticket)
    /// bindings. The first valid return retires all of them.
    captures: Vec<(u64, u64, u128)>,
}

/// A reply from a page is asynchronous. Focus can have moved to a different
/// pane, the shell or Find by the time it arrives, or even between the reply
/// being enqueued and the shell reading it.
#[derive(Default)]
struct PageKeys {
    owner: Option<TabId>,
    generation: u64,
    pending: std::collections::VecDeque<PendingPress>,
}

impl PageKeys {
    fn focus(&mut self, tab: Option<TabId>) {
        if self.owner != tab {
            self.owner = tab;
            self.generation = self.generation.wrapping_add(1);
            self.pending.clear();
        }
    }

    fn leave(&mut self, tab: TabId) {
        if self.owner == Some(tab) { self.focus(None); }
    }

    fn press(&mut self, tab: TabId, vk: u32, shift: bool) {
        self.focus(Some(tab));
        if self.pending.len() >= 8 { self.pending.pop_front(); }
        self.pending.push_back(PendingPress { vk, shift, at: Instant::now(), captures: Vec::new() });
    }

    fn capture(&mut self, tab: TabId, channel: u64, msg: KeyMessage) -> Option<u128> {
        if msg.ticket.is_some() { return None }
        // Always acknowledge capture, even without a matching accelerator.
        // No frame can probe which keys another frame received, or infer
        // keyboard activity in private tabs from a shared sequence number.
        // SAFETY: CoCreateGuid writes to a local out value and takes no inputs.
        let ticket = unsafe { windows::Win32::System::Com::CoCreateGuid() }.ok()?.to_u128();
        if self.owner == Some(tab) {
            self.prune();
            // A capture may have been delayed through a focus switch. Match
            // only against native presses already present, but don't pick a
            // winner until the editor has had a chance to consume the key.
            // Two legitimate repeats can then redeem two distinct presses
            // even if a late capture arrived before both.
            for key in &mut self.pending {
                if key.vk == msg.vk && key.shift == msg.shift && key.captures.len() < 16 {
                    key.captures.push((channel, msg.press, ticket));
                }
            }
        }
        Some(ticket)
    }

    fn receive(&mut self, tab: TabId, channel: u64, msg: KeyMessage) -> Option<KeySource> {
        if self.owner != Some(tab) { return None }
        self.prune();
        let ticket = msg.ticket?;
        // The older press may be the only match for an earlier capture
        // whose return is still on the way. Prefer the newest eligible one.
        let i = self.pending.iter().rposition(|p| p.vk == msg.vk && p.shift == msg.shift
            && p.captures.contains(&(channel, msg.press, ticket)))?;
        self.pending.remove(i);
        // No receipt can be redeemed twice, even by a repeated message.
        for other in &mut self.pending { other.captures.retain(|c| c.2 != ticket); }
        Some(KeySource::Page(self.generation))
    }

    fn prune(&mut self) {
        self.pending.retain(|p| p.at.elapsed() < Duration::from_millis(1500));
    }
}

thread_local! {
    static PAGE_KEYS: RefCell<PageKeys> = RefCell::new(PageKeys::default());
    /// The document or frame with the keys can acknowledge a Ctrl chord.
    static SCRIPTED: RefCell<std::collections::HashSet<TabId>> = RefCell::new(std::collections::HashSet::new());
    /// Agents are running: their stop key (Ctrl+Shift+X) is Exo's outright.
    static STOP_RESERVED: Cell<bool> = const { Cell::new(false) };
}

/// A late reply from keys.js must never execute a newly assigned command.
pub(super) fn clear_pending_keys() {
    PAGE_KEYS.with(|k| k.borrow_mut().focus(None));
}

fn leave_page_keys(tab: TabId) {
    PAGE_KEYS.with(|k| k.borrow_mut().leave(tab));
}

pub(super) fn current_page_key(tab: TabId, generation: u64) -> bool {
    PAGE_KEYS.with(|k| {
        let k = k.borrow();
        k.owner == Some(tab) && k.generation == generation
    })
}

/// Replaced in the document-start keyboard bridge before it is installed.
/// Only a capture from that bridge can enter the native queue. In particular
/// a nonfocused frame cannot type a guessed chord into WebMessageReceived.
const KEY_MARKER: &str = "__EXO_KEY_NONCE__";

fn key_payload(json: &str, nonce: Option<u128>) -> Option<&str> {
    let msg = json.strip_prefix("\"exo-key:")?.strip_suffix('"')?;
    let (token, payload) = msg.split_once(':')?;
    (token.parse::<u128>().ok()? == nonce?).then_some(payload)
}

/// The host binds a native ticket to a frame's capture. The same frame
/// must echo both identifiers after the editor has finished handling it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyMessage {
    vk: u32,
    shift: bool,
    press: u64,
    ticket: Option<u128>,
}

fn key_message(payload: &str) -> Option<KeyMessage> {
    let mut fields = payload.split(':');
    let phase = fields.next()?;
    let vk = fields.next()?.parse::<u8>().ok()? as u32;
    let shift = match fields.next()? { "1" => true, "0" => false, _ => return None };
    let press = fields.next()?.parse().ok()?;
    let ticket = match phase {
        "down" => None,
        "return" => Some(fields.next()?.parse().ok()?),
        _ => return None,
    };
    fields.next().is_none().then_some(KeyMessage { vk, shift, press, ticket })
}

fn handle_input_message(
    weak: &Weak<RefCell<State>>, tab: TabId, channel: u64, payload: &str,
    frame_id: impl FnOnce() -> Option<u32>, post: impl FnOnce(PCWSTR),
) {
    if let Some(encoded) = payload.strip_prefix("background:") {
        if let Some(frame) = frame_id() && let Some(state) = weak.upgrade() && let Ok(mut s) = state.try_borrow_mut()
            && let Some(entry) = s.tabs.get_mut(&tab) && entry.live.as_ref().is_some_and(|live| live.visible)
        {
            entry.document.background_click(frame, encoded);
        }
        return;
    }
    let Some(msg) = key_message(payload) else { return };
    if msg.ticket.is_none() {
        let ticket = PAGE_KEYS.with(|k| k.borrow_mut().capture(tab, channel, msg));
        if let Some(ticket) = ticket {
            let ack = wide(&format!("exo-key:ack:{}:{ticket}", msg.press));
            post(PCWSTR(ack.as_ptr()));
        }
    } else {
        let source = PAGE_KEYS.with(|k| k.borrow_mut().receive(tab, channel, msg));
        if let Some(source) = source {
            emit(weak, Event::Key { tab, vk: msg.vk, ctrl: true, shift: msg.shift, alt: false, source });
        }
    }
}

fn resource_kind(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> ResourceKind {
    if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
        ResourceKind::Document
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET {
        ResourceKind::Stylesheet
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
        ResourceKind::Image
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
        ResourceKind::Media
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT {
        ResourceKind::Font
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT {
        ResourceKind::Script
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST {
        ResourceKind::XmlHttpRequest
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH {
        ResourceKind::Fetch
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK {
        ResourceKind::TextTrack
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE {
        ResourceKind::EventSource
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET {
        ResourceKind::WebSocket
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MANIFEST {
        ResourceKind::Manifest
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SIGNED_EXCHANGE {
        ResourceKind::SignedExchange
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING {
        ResourceKind::Ping
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT {
        ResourceKind::CspViolationReport
    } else {
        ResourceKind::Other
    }
}

fn process_failure_reason(kind: COREWEBVIEW2_PROCESS_FAILED_KIND) -> Option<&'static str> {
    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
        Some("render process exited")
    } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
        Some("render process unresponsive")
    } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED {
        Some("frame render process exited")
    } else {
        None
    }
}

// ---- The engine's own popups over our windows (its find bar, a select's list) ----
//
// They are top-level windows of the browser process, owned by our window. Keys typed while one
// has the focus never reach AcceleratorKeyPressed, and the find bar keeps the focus after Esc
// hides it, so the page and Exo's shortcuts would get no keys at all until a click.

/// Marks keys typed again by Exo, so its own keyboard hook lets them by.
const REPLAYED_KEY: usize = 0x4578_6f4b; // "ExoK"

/// A shortcut taken from a popup on its way to Exo.
struct TakenKey {
    weak: Weak<RefCell<State>>,
    event: Event,
    popup: isize,
    root: isize,
    controller: ICoreWebView2Controller,
    /// When the page was given the keys back (not yet: None).
    since: Option<Instant>,
}

/// A key held back while a taken shortcut is on its way: vk, scan code, extended, let go.
type HeldKey = (u16, u16, bool, bool);

/// Keys pressed (not let go) held back at most; their releases are always kept.
const HELD_PRESSES: usize = 64;

/// Keys typed after a shortcut are typed again once the shell says it has acted on it (or after
/// this long, if it never says).
const LANDING_WAIT: Duration = Duration::from_millis(600);

/// See [`crate::keys_landed`].
pub fn keys_landed(popup: u64, page: Option<TabId>) {
    match page {
        None => answer(popup, Landing::Shell),
        Some(tab) => { if page_keys_pending(popup, Some(tab)) { keys_dropped(popup); } }
    }
}

/// A just-created page may still be waiting for its controller, its document
/// or the OS focus change. Don't answer for the shell or a different page.
pub fn page_keys_pending(popup: u64, page: Option<TabId>) -> bool {
    let Some(origin) = HELD.with(|h| h.try_borrow().ok().and_then(|held| {
        (held.seq == popup && held.landing.is_none()
            && held.since.is_some_and(|at| at.elapsed() < LANDING_WAIT)).then_some(held.origin)
    })) else { return false };
    // SAFETY: reads the foreground HWND without taking ownership.
    if origin == 0 || unsafe { GetForegroundWindow() }.0 as isize != origin {
        keys_dropped(popup);
        return false;
    }
    if let Some(tab) = page && let Some(id) = focused_document(tab, origin) {
        answer(popup, Landing::Page(tab, id));
        return false;
    }
    true
}

/// See [`crate::keys_dropped`]: with no place to go, only the releases are sent.
pub fn keys_dropped(popup: u64) { answer(popup, Landing::Dropped) }

/// The shell's word on shortcut `popup`, if it is still the last one handed over.
fn answer(popup: u64, landing: Landing) {
    HELD.with(|h| { if let Ok(mut h) = h.try_borrow_mut() && h.seq == popup && h.since.is_some() { h.landing = Some(landing); } });
}

/// Where the shell put the keys after a shortcut from a popup.
#[derive(Clone, Copy)]
enum Landing { Dropped, Shell, Page(TabId, u64) }

/// Keys typed after a taken shortcut, and where they may go.
struct Held {
    keys: Vec<HeldKey>,
    /// When the last shortcut went to the shell (None: nothing waits for its word).
    since: Option<Instant>,
    /// The number of the last shortcut handed to the shell.
    seq: u64,
    /// The shell's word on it (None: none yet).
    landing: Option<Landing>,
    /// The window it came from.
    origin: isize,
}

impl Held {
    /// Keys are held now: some already are, or the shell's word on the last shortcut is awaited.
    fn busy(&self) -> bool { !self.keys.is_empty() || (self.landing.is_none() && self.since.is_some_and(|at| at.elapsed() < LANDING_WAIT)) }
}

thread_local! {
    /// Browser processes whose windows are watched, with their hooks.
    static POPUP_HOOKS: RefCell<HashMap<u32, windows::Win32::UI::Accessibility::HWINEVENTHOOK>> = RefCell::new(HashMap::new());
    /// Engine popups on screen over our windows: (popup, root, browser process).
    static POPUPS: RefCell<Vec<(isize, isize, u32)>> = const { RefCell::new(Vec::new()) };
    /// Shortcuts taken from a popup, in order.
    static TAKEN: RefCell<std::collections::VecDeque<TakenKey>> = const { RefCell::new(std::collections::VecDeque::new()) };
    /// Keys typed after a taken shortcut, held until the shell has acted on it and typed again
    /// then (so a quick Ctrl+L and address never leave the address in the page): the keys, when
    /// the last shortcut went to the shell, whether the shell said it has landed.
    static HELD: RefCell<Held> = const { RefCell::new(Held { keys: Vec::new(), since: None, seq: 0, landing: None, origin: 0 }) };
    /// The timer that moves taken shortcuts along (0: none).
    static POPUP_TIMER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The keyboard hook kept only while such a popup is up.
    static KEY_HOOK: std::cell::Cell<Option<windows::Win32::UI::WindowsAndMessaging::HHOOK>> = const { std::cell::Cell::new(None) };
}

/// Watches the windows of a page's browser process (once per process).
fn watch_popups(state: &RefCell<State>, webview: &ICoreWebView2) {
    use windows::Win32::UI::Accessibility::SetWinEventHook;
    use windows::Win32::UI::WindowsAndMessaging::{EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, WINEVENT_OUTOFCONTEXT};
    let mut pid = 0u32;
    // SAFETY: webview is live on this UI thread; pid is a local out value.
    if unsafe { webview.BrowserProcessId(&mut pid) }.is_err() || pid == 0 { return }
    if let Ok(mut s) = state.try_borrow_mut() { s.browser_pid = pid; }
    POPUP_HOOKS.with(|hooks| {
        let Ok(mut hooks) = hooks.try_borrow_mut() else { return };
        if hooks.contains_key(&pid) { return }
        // SAFETY: an out-of-context hook: popup_event runs on this thread from its message loop.
        let hook = unsafe { SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(popup_event), pid, 0, WINEVENT_OUTOFCONTEXT) };
        if !hook.is_invalid() { hooks.insert(pid, hook); }
    });
}

/// A browser process gone (or its engine dropped): stop watching it and forget its popups.
fn forget_popups(pid: u32) {
    use windows::Win32::UI::Accessibility::UnhookWinEvent;
    if pid == 0 { return }
    if let Some(hook) = POPUP_HOOKS.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.remove(&pid))) {
        // SAFETY: hook was made by SetWinEventHook in watch_popups and not yet removed.
        let _ = unsafe { UnhookWinEvent(hook) };
    }
    POPUPS.with(|p| { if let Ok(mut p) = p.try_borrow_mut() { p.retain(|&(_, _, owner)| owner != pid); } });
    key_hook_if_needed();
}

/// Keys a page's document said it handles, and keys pressed in it, are void (a new document, or
/// the page closed).
fn forget_page_keys(tab: TabId) {
    SCRIPTED.with(|s| { if let Ok(mut s) = s.try_borrow_mut() { s.remove(&tab); } });
    leave_page_keys(tab);
}

/// Whether `hwnd` has the keyboard focus on its thread.
fn has_focus(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId};
    let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: plain window queries with a local out parameter.
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, None);
        thread != 0 && GetGUIThreadInfo(thread, &mut info).is_ok() && info.hwndFocus == hwnd
    }
}

/// The page of browser process `pid` shown in `root` that an engine popup lies over (its middle
/// inside the page), or the only one shown there. None when it can't be told: no guessing.
/// Plain window queries only (no calls into the engine), so it may run in the keyboard hook.
fn page_under(root: HWND, popup: HWND, pid: u32) -> Option<(Weak<RefCell<State>>, TabId, ICoreWebView2Controller)> {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};
    let mut at = RECT::default();
    // SAFETY: popup is a window handle; at is a local out value.
    if unsafe { GetWindowRect(popup, &mut at) }.is_err() { return None }
    let (x, y) = ((at.left + at.right) / 2, (at.top + at.bottom) / 2);
    let mut shown = Vec::new();
    ROOTS.with(|roots| {
        let Ok(roots) = roots.try_borrow() else { return };
        let Some(entry) = roots.get(&(root.0 as isize)) else { return };
        for weak in &entry.engines {
            let Some(state) = weak.upgrade() else { continue };
            let Ok(s) = state.try_borrow() else { continue };
            if s.browser_pid != pid { continue }
            for (tab, e) in &s.tabs {
                if let Some(live) = &e.live && live.visible && live.root == root && !e.unattended {
                    // Rune hides covered page windows while preserving their
                    // controllers. Only the live, visible page can own Find.
                    // SAFETY: a read-only window query on the UI thread.
                    if !unsafe { IsWindowVisible(e.parent) }.as_bool() { continue }
                    let mut r = RECT::default();
                    // SAFETY: parent is our page window; r is a local out value.
                    let over = unsafe { GetWindowRect(e.parent, &mut r) }.is_ok()
                        && x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                    shown.push((weak.clone(), *tab, live.controller.clone(), over));
                }
            }
        }
    });
    let i = match shown.iter().position(|p| p.3) {
        Some(i) => i,
        None if shown.len() == 1 => 0,
        None => return None,
    };
    let (weak, tab, controller, _) = shown.swap_remove(i);
    Some((weak, tab, controller))
}

/// A window of a watched browser process was shown, hidden or closed.
unsafe extern "system" fn popup_event(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    use windows::Win32::UI::WindowsAndMessaging::{CHILDID_SELF, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, GW_OWNER, GetWindow, GetWindowThreadProcessId, OBJID_WINDOW};
    if object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || hwnd.is_invalid() { return }
    let key = hwnd.0 as isize;
    if event == EVENT_OBJECT_SHOW {
        // SAFETY: plain window queries; a window gone meanwhile only makes them fail.
        let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.unwrap_or_default();
        if owner.is_invalid() { return }
        // SAFETY: as above.
        let root = unsafe { GetAncestor(owner, GA_ROOT) };
        if !ROOTS.with(|r| r.try_borrow().is_ok_and(|r| r.contains_key(&(root.0 as isize)))) { return }
        let mut pid = 0u32;
        // SAFETY: as above; pid is a local out value.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        POPUPS.with(|p| {
            if let Ok(mut p) = p.try_borrow_mut() && !p.iter().any(|&(h, ..)| h == key) { p.push((key, root.0 as isize, pid)); }
        });
        key_hook(true);
        return;
    }
    let Some((_, root, pid)) = POPUPS.with(|p| p.try_borrow_mut().ok().and_then(|mut p| {
        let i = p.iter().position(|&(h, ..)| h == key)?;
        Some(p.swap_remove(i))
    })) else { return };
    key_hook_if_needed();
    // Hidden with the focus still in it (the find bar after Esc): the page under it takes it.
    if event == EVENT_OBJECT_HIDE && has_focus(hwnd)
        && let Some((_, _, controller)) = page_under(HWND(root as *mut _), hwnd, pid)
    {
        // SAFETY: controller is live on this UI thread.
        let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
    }
}

/// Lets the keyboard hook go once no popup is up and no taken shortcut or held key is left (a
/// shortcut can hide its popup, the find bar with Ctrl+T, while keys after it are still held:
/// let go early, the next key would pass them, a held Ctrl's release among them).
fn key_hook_if_needed() {
    let needed = POPUPS.with(|p| p.try_borrow().map_or(true, |p| !p.is_empty()))
        || TAKEN.with(|t| t.try_borrow().map_or(true, |t| !t.is_empty()))
        || HELD.with(|h| h.try_borrow().map_or(true, |h| h.busy()));
    if !needed { key_hook(false); }
}

fn key_hook(on: bool) {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL};
    let hook = KEY_HOOK.with(|h| h.get());
    if on && hook.is_none() {
        // SAFETY: a low-level hook whose proc runs on this thread; the module is this exe.
        let made = unsafe { GetModuleHandleW(None).ok().and_then(|m| SetWindowsHookExW(WH_KEYBOARD_LL, Some(popup_keys), Some(m.into()), 0).ok()) };
        KEY_HOOK.with(|h| h.set(made));
    } else if !on && let Some(h) = hook {
        // SAFETY: h was made by SetWindowsHookExW above and not yet removed.
        let _ = unsafe { UnhookWindowsHookEx(h) };
        KEY_HOOK.with(|k| k.set(None));
    }
}

/// While an engine popup over our window has the keys, the browser's shortcuts still reach
/// Exo (as in Chrome, Ctrl+T or Ctrl+L from the find bar); every other key goes to the popup.
/// A system-wide hook: it only looks at windows and queues, never calls into the engine (the
/// timer does that, from the message loop), so it can't hold up the keyboard.
unsafe extern "system" fn popup_keys(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP};
    let msg = wparam.0 as u32;
    let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    if code == HC_ACTION as i32 && (down || msg == WM_KEYUP || msg == WM_SYSKEYUP) {
        // SAFETY: for HC_ACTION, lparam points at the hook's KBDLLHOOKSTRUCT for this call.
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != REPLAYED_KEY {
            // A shortcut on its way, keys held after it, or the shell yet to act on the last one.
            let busy = TAKEN.with(|t| t.try_borrow().map_or(true, |t| !t.is_empty()))
                || HELD.with(|h| h.try_borrow().map_or(true, |h| h.busy()));
            // Held only while our window or its popup is in front: typing in another program
            // goes there at once (and is never typed again into ours).
            if busy && ours_in_front() {
                let key = (k.vkCode as u16, k.scanCode as u16, k.flags.0 & LLKHF_EXTENDED.0 != 0, !down);
                // Past the limit a press is dropped; a release is always kept, so nothing stays
                // held down.
                HELD.with(|h| {
                    if let Ok(mut h) = h.try_borrow_mut() && (!down || h.keys.iter().filter(|k| !k.3).count() < HELD_PRESSES) { h.keys.push(key); }
                });
                return LRESULT(1)
            } else if !busy && down && let Some(taken) = take_shortcut(k.vkCode) {
                let queued = TAKEN.with(|t| t.try_borrow_mut().is_ok_and(|mut t| { t.push_back(taken); true }));
                if queued && popup_timer(true) { return LRESULT(1) }
                TAKEN.with(|t| { if let Ok(mut t) = t.try_borrow_mut() { t.clear(); } });
            }
        }
    }
    // SAFETY: passes the key on to the next hook as the hook chain requires.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Whether the window in front is one of ours with a popup, the popup itself, or the window the
/// last shortcut came from (it may have no page left: Ctrl+W on the last one).
fn ours_in_front() -> bool {
    // SAFETY: a plain query.
    let fg = unsafe { GetForegroundWindow() }.0 as isize;
    fg != 0 && (POPUPS.with(|p| p.try_borrow().is_ok_and(|p| p.iter().any(|&(h, r, _)| fg == h || fg == r)))
        || ROOTS.with(|r| r.try_borrow().is_ok_and(|r| r.contains_key(&fg)))
        || HELD.with(|h| h.try_borrow().is_ok_and(|h| h.origin == fg)))
}

/// Whether the keyboard focus is in `tab`'s page, showing in `root` (from any engine there: a
/// private tab's is another one): a visible window inside `root` whose middle lies within the
/// page's place (the other half of a split lies elsewhere).
fn focused_document(tab: TabId, root: isize) -> Option<u64> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsChild, IsWindowVisible};
    let focus = focus_of(root);
    if focus == 0 || focus == root { return None }
    let engines: Vec<Weak<RefCell<State>>> = ROOTS.with(|r| r.try_borrow().ok().and_then(|r| r.get(&root).map(|e| e.engines.clone())).unwrap_or_default());
    let (controller, parent, document) = engines.iter().filter_map(Weak::upgrade).find_map(|state| {
        let s = state.try_borrow().ok()?;
        let entry = s.tabs.get(&tab)?;
        let live = entry.live.as_ref().filter(|l| l.visible && l.root.0 as isize == root)?;
        Some((live.controller.clone(), entry.parent, entry.document.input_target()?))
    })?;
    let (root_h, focus_h) = (HWND(root as *mut _), HWND(focus as *mut _));
    // SAFETY: plain window queries with local out parameters; controller is live on this thread.
    unsafe {
        if !IsChild(root_h, focus_h).as_bool() || !IsWindowVisible(focus_h).as_bool() { return None }
        let mut b = RECT::default();
        if controller.Bounds(&mut b).is_err() { return None }
        let (mut tl, mut br) = (POINT { x: b.left, y: b.top }, POINT { x: b.right, y: b.bottom });
        if !ClientToScreen(parent, &mut tl).as_bool() || !ClientToScreen(parent, &mut br).as_bool() { return None }
        let mut r = RECT::default();
        if GetWindowRect(focus_h, &mut r).is_err() { return None }
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        (cx >= tl.x && cx < br.x && cy >= tl.y && cy < br.y).then_some(document)
    }
}

/// The window with the keyboard focus on `window`'s thread (0: none known).
fn focus_of(window: isize) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId};
    let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: plain window queries with a local out parameter.
    unsafe {
        let thread = GetWindowThreadProcessId(HWND(window as *mut _), None);
        if thread == 0 || GetGUIThreadInfo(thread, &mut info).is_err() { return 0 }
    }
    info.hwndFocus.0 as isize
}

/// The shortcut `vk` makes with the keys held now, when an engine popup in front of our window
/// has the keys and the page under it is known.
fn take_shortcut(vk: u32) -> Option<TakenKey> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
    let held = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0;
    // Windows' own shortcuts (Win+Ctrl+D) stay Windows'.
    if held(VK_LWIN) || held(VK_RWIN) { return None }
    let (ctrl, shift, alt) = (held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
    if !matches!(key_route(vk, ctrl, shift, alt), KeyRoute::Browser | KeyRoute::PageFirst) { return None }
    // SAFETY: a plain query.
    let fg = unsafe { GetForegroundWindow() }.0 as isize;
    // The popup with the keys, in front itself (it is a top-level window) or over our window in
    // front.
    let (popup, root, pid) = POPUPS.with(|p| p.try_borrow().ok().and_then(|p| {
        p.iter().copied().find(|&(h, r, _)| (fg == h || fg == r) && has_focus(HWND(h as *mut _)))
    }))?;
    // Our window disabled: a dialog of the page's (alert, sign-in) is up, and it keeps the keys.
    // SAFETY: a plain query.
    if !unsafe { IsWindowEnabled(HWND(root as *mut _)) }.as_bool() { return None }
    let (weak, tab, controller) = page_under(HWND(root as *mut _), HWND(popup as *mut _), pid)?;
    Some(TakenKey { weak, event: Event::Key { tab, vk, ctrl, shift, alt, source: KeySource::Native }, popup, root, controller, since: None })
}

/// Starts (or stops) the timer that moves taken shortcuts along; false if it can't run.
fn popup_timer(on: bool) -> bool {
    let id = POPUP_TIMER.with(|t| t.get());
    if on {
        if id != 0 { return true }
        // SAFETY: a thread timer whose proc runs on this thread's message loop.
        let id = unsafe { SetTimer(None, 0, 10, Some(popup_tick)) };
        POPUP_TIMER.with(|t| t.set(id));
        id != 0
    } else {
        if id != 0 {
            // SAFETY: id is the thread timer made above.
            let _ = unsafe { KillTimer(None, id) };
            POPUP_TIMER.with(|t| t.set(0));
        }
        true
    }
}

/// Types `keys` again (marked, so the hook lets them by). Releases the injection lost are sent
/// once more on their own: a Ctrl left down would turn every later key into a shortcut.
fn replay_keys(keys: &[HeldKey]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
    let input = |&(vk, scan, extended, up): &HeldKey| {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if up { flags |= KEYEVENTF_KEYUP; }
        if extended { flags |= KEYEVENTF_EXTENDEDKEY; }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: REPLAYED_KEY } } }
    };
    let inputs: Vec<INPUT> = keys.iter().map(input).collect();
    // SAFETY: inputs is a local array of keyboard inputs.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) } as usize;
    for key in keys.iter().skip(sent).filter(|k| k.3) {
        // SAFETY: as above, one input.
        unsafe { SendInput(&[input(key)], std::mem::size_of::<INPUT>() as i32) };
    }
}

/// Every 10 ms while shortcuts are on their way: the page takes the keys back from the popup
/// (and with it our window the foreground), then the shortcut goes to Exo, so what it does (the
/// address field, a new tab) can take them; then the keys typed meanwhile are typed again.
unsafe extern "system" fn popup_tick(_hwnd: HWND, _msg: u32, _id: usize, _time: u32) {
    loop {
        let Some(step) = TAKEN.with(|t| t.try_borrow_mut().ok().and_then(|mut t| {
            let front = t.front_mut()?;
            match front.since {
                None => { front.since = Some(Instant::now()); Some(Err((front.popup, front.controller.clone()))) }
                Some(since) => {
                    // SAFETY: a plain query.
                    let ours = unsafe { GetForegroundWindow() }.0 as isize == front.root;
                    // Never in front by now (another program took it): the shortcut is dropped.
                    if ours { t.pop_front().map(|k| Ok(Some(k))) }
                    else if since.elapsed() >= Duration::from_millis(250) { t.pop_front(); Some(Ok(None)) }
                    else { None }
                }
            }
        })) else { break };
        match step {
            Err((popup, controller)) => {
                // A later shortcut finds the keys moved on already: it goes straight through.
                if has_focus(HWND(popup as *mut _)) {
                    // SAFETY: controller is live on this UI thread.
                    let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
                    break;
                }
            }
            Ok(Some(mut taken)) => {
                // Numbered, so the shell's word is about this one and not one before it.
                let seq = HELD.with(|h| h.try_borrow_mut().map_or(0, |mut h| {
                    h.seq += 1;
                    h.since = Some(Instant::now());
                    h.landing = None;
                    h.origin = taken.root;
                    h.seq
                }));
                if let Event::Key { source, .. } = &mut taken.event { *source = KeySource::Popup(seq); }
                emit(&taken.weak, taken.event);
            }
            Ok(None) => {}
        }
    }
    if TAKEN.with(|t| t.try_borrow().is_ok_and(|t| !t.is_empty())) { return }
    // Typed again once the shell has acted on the last shortcut (said by keys_landed), into the
    // window it came from, in front, with the keys where the shell put them (its own window when
    // it said so). Otherwise, or with no word by LANDING_WAIT, only the releases go: nothing typed
    // for Exo reaches another program or the wrong place, and nothing stays held down.
    let held = HELD.with(|h| h.try_borrow_mut().ok().and_then(|mut h| {
        if h.landing.is_none() && h.since.is_some_and(|at| at.elapsed() < LANDING_WAIT) { return None }
        h.since = None;
        let landing = h.landing.take();
        Some((std::mem::take(&mut h.keys), landing, h.origin))
    }));
    let Some((mut keys, landing, origin)) = held else { return };
    // SAFETY: a plain query.
    let fg = unsafe { GetForegroundWindow() }.0 as isize;
    let placed = origin != 0 && fg == origin && match landing {
        // The shell's own window holds the focus itself.
        Some(Landing::Shell) => focus_of(fg) == fg,
        // The page the shell named holds it: a window of its showing within its place.
        Some(Landing::Page(tab, id)) => focused_document(tab, fg) == Some(id),
        Some(Landing::Dropped) | None => false,
    };
    if !placed { keys.retain(|k| k.3); }
    if !keys.is_empty() { replay_keys(&keys); }
    popup_timer(false);
    key_hook_if_needed();
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_arguments_are_passed_through_unchanged() {
        for args in [None, Some(""), Some(r#" --lang=en-US --disable-features="Foo,Bar" "#)] {
            let options = environment_options(args);
            // SAFETY: local options remain alive and unmodified during the read.
            assert_eq!(unsafe { options.additional_browser_arguments() }, args.unwrap_or_default());
        }
    }

    #[test]
    fn native_dialog_for_executables_scripts_and_archives() {
        for ext in "EXE msi msix msixbundle appx appxbundle dll sys scr com bat cmd ps1 vbs js jse hta lnk reg cpl jar iso img dmg apk zip rar 7z chm scf xll".split_whitespace() {
            assert!(needs_native_download_dialog(&format!(r"C:\Downloads\file (1).{ext}"), "application/octet-stream"), "{ext}");
        }
        assert!(needs_native_download_dialog("setup.ExE. ", "text/plain"));
        assert!(needs_native_download_dialog("", ""));
        assert!(!needs_native_download_dialog("setup.exe.txt", "text/plain"));
        assert!(!needs_native_download_dialog("data.csv", "application/octet-stream"));
    }

    #[test]
    fn native_dialog_for_executable_mime_even_without_extension() {
        for mime in ["Application/X-MSDownload; charset=binary", "application/x-msdos-program",
            "application/vnd.microsoft.portable-executable", "application/zip"] {
            assert!(needs_native_download_dialog("download", mime));
        }
    }

    #[test]
    fn a_reload_of_a_page_still_blank_goes_to_the_address_its_tab_is_for() {
        assert!(goes_instead_of_reload("about:blank", "https://www.youtube.com/watch?v=-JcoNHlm77A"));
        assert!(goes_instead_of_reload("ABOUT:BLANK", "https://example.com/"));
        assert!(!goes_instead_of_reload("https://example.com/", "https://example.com/"));
        assert!(!goes_instead_of_reload("https://example.com/a", "https://example.com/b"));
        assert!(!goes_instead_of_reload("about:blank", "about:blank"));
        assert!(!goes_instead_of_reload("about:blank", ""));
    }

    #[test]
    fn a_background_hint_is_short_lived_and_bound_to_one_document_and_destination() {
        let mut doc = Document::default();
        let click = r"https://example.test/a?one=1\u0026two=2";
        let url = "https://example.test/a?one=1&two=2";
        doc.background_click(22, click);
        doc.commit(19);
        assert!(!doc.take_background(Some(22), url));
        doc.background_click(22, click);
        assert!(!doc.take_background(Some(23), url));
        doc.background_click(22, click);
        assert!(!doc.take_background(None, url));
        doc.background_click(22, click);
        doc.background_click(23, ""); // cancel from another frame
        assert!(doc.take_background(Some(22), url));
        assert!(!doc.take_background(Some(22), url));
        doc.background_click(22, click);
        assert!(!doc.take_background(Some(22), "https://example.test/other"));
        assert!(!doc.take_background(Some(22), url));
        doc.background_click(22, click);
        doc.background_click(22, "");
        assert!(!doc.take_background(Some(22), url));
        doc.background_click(22, click);
        doc.background.as_mut().unwrap().0 -= Duration::from_secs(2);
        assert!(!doc.take_background(Some(22), url));
        doc.background_click(22, click);
        doc.start(20);
        doc.background_click(22, click);
        doc.complete(20);
        assert!(!doc.take_background(Some(22), url));
        doc.background_click(22, click);
        doc.commit(21);
        assert!(!doc.take_background(Some(22), url));
        for invalid in [r#"https://login@example.test/"#, "file:///C:/notes", r#""malformed"#] {
            doc.background_click(22, invalid);
            assert!(doc.background.is_none());
        }
    }

    #[test]
    fn a_new_window_cannot_follow_a_replaced_or_pending_address() {
        let mut doc = Document::default();
        assert_eq!(doc.link_source(), None);
        doc.commit(40);
        // A real link is already usable while the rest of the page loads.
        assert_eq!(doc.link_source(), Some(40));
        doc.requested = true;
        assert_eq!(doc.link_source(), None);
        doc.start(41);
        assert_eq!(doc.link_source(), None);
        doc.complete(41);
        assert_eq!(doc.link_source(), Some(40));
        doc.start(42);
        doc.commit(42);
        assert_eq!(doc.link_source(), Some(42));
    }

    #[test]
    fn a_pending_address_blocks_the_old_document_and_stale_replay() {
        let mut doc = Document::default();
        doc.start(1);
        doc.commit(1);
        doc.interactive(1);
        let acknowledged = doc.input_target().unwrap();
        doc.requested = true;
        doc.source_changed("https://a.test#two", "https://a.test/#one");
        assert_eq!(doc.input_target(), None);
        doc.source_changed("https://a.test#two", "https://a.test/#two");
        assert_eq!(doc.input_target(), Some(1));
        doc.requested = true;
        assert_eq!(doc.input_target(), None);
        doc.start(2);
        doc.complete(1);
        assert_eq!(doc.input_target(), None);
        doc.start(3);
        doc.complete(2);
        assert_eq!(doc.input_target(), None);
        doc.commit(3);
        doc.interactive(3);
        assert_eq!(doc.input_target(), Some(3));
        assert_ne!(doc.input_target(), Some(acknowledged));
        doc.start(4);
        doc.complete(4); // 204
        assert_eq!(doc.input_target(), Some(3));
    }

    #[test]
    fn only_the_current_document_can_receive_buffered_input() {
        let mut doc = Document::default();
        doc.interactive(1);
        assert!(!doc.ready);
        doc.commit(1);
        assert!(!doc.ready);
        doc.interactive(1);
        assert!(doc.ready);
        doc.commit(2);
        doc.interactive(1);
        assert!(!doc.ready);
        doc.interactive(2);
        assert!(doc.ready);
    }

    #[test]
    fn unattended_pages_recheck_redirects_and_frames_for_logins() {
        assert!(web_address("about:blank"));
        assert!(web_address("https://example.test/a@b"));
        assert!(!web_address("https://user:needle@example.test/"));
        assert!(!web_address("about:settings"));
        assert!(!web_address("file:///C:/Report.pdf"));
    }

    #[test]
    fn webview2_contexts_map_to_resource_kinds() {
        use ResourceKind::*;
        let cases = [
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, Document),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET, Stylesheet),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, Image),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, Media),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, Font),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT, Script),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST, XmlHttpRequest),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH, Fetch),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK, TextTrack),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE, EventSource),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET, WebSocket),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MANIFEST, Manifest),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SIGNED_EXCHANGE, SignedExchange),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING, Ping),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT, CspViolationReport),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER, Other),
            (COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, Other),
        ];
        for (context, expected) in cases {
            assert_eq!(resource_kind(context), expected);
        }
        assert_eq!(
            resource_kind(COREWEBVIEW2_WEB_RESOURCE_CONTEXT(99)),
            ResourceKind::Other
        );
    }

    #[test]
    fn only_render_process_failures_are_crashes() {
        assert_eq!(
            process_failure_reason(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED),
            Some("render process exited")
        );
        assert_eq!(
            process_failure_reason(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE),
            Some("render process unresponsive")
        );
        assert_eq!(
            process_failure_reason(COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED),
            Some("frame render process exited")
        );
        assert_eq!(
            process_failure_reason(COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED),
            None
        );
        assert_eq!(
            process_failure_reason(COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED),
            None
        );
        assert_eq!(
            process_failure_reason(COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED),
            None
        );
    }

    #[test]
    fn wide_appends_nul_terminator() {
        let w = wide("https://example.com");
        assert_eq!(w.last(), Some(&0));
        assert_eq!(w.len(), "https://example.com".len() + 1);
        assert_eq!(wide(""), vec![0]);
    }

    fn capture(keys: &mut PageKeys, tab: TabId, vk: u32, shift: bool, press: u64) -> u128 {
        keys.press(tab, vk, shift);
        keys.capture(tab, 0, KeyMessage { vk, shift, press, ticket: None }).unwrap()
    }

    fn reply(keys: &mut PageKeys, tab: TabId, vk: u32, shift: bool, press: u64) -> Option<KeySource> {
        let ticket = keys.pending.iter().flat_map(|p| &p.captures).find(|&&(c, id, _)| c == 0 && id == press).map(|t| t.2);
        keys.receive(tab, 0, KeyMessage { vk, shift, press, ticket })
    }

    #[test]
    fn the_same_chord_cannot_redeem_a_reply_from_a_previous_focus() {
        let mut keys = PageKeys::default();
        let a = TabId(2);
        let old = capture(&mut keys, a, 66, false, 100);
        let late = KeyMessage { vk: 66, shift: false, press: 100, ticket: Some(old) };
        keys.focus(Some(TabId(3)));
        keys.press(a, 66, false);
        assert_eq!(keys.receive(a, 0, late), None);
        // Even when the entire capture/return pair arrives late, a
        // response carrying the other focus interval's ticket is void.
        let rebound = keys.capture(a, 0, KeyMessage { ticket: None, ..late }).unwrap();
        assert_ne!(old, rebound);
        assert_eq!(keys.receive(a, 0, late), None);
        let fresh = KeyMessage { press: 101, ticket: None, ..late };
        let ticket = keys.capture(a, 9, fresh).unwrap();
        // Blur clears the stale frame's JS record; its delayed original
        // reply cannot use either challenge, no matter which comes first.
        assert_eq!(keys.receive(a, 0, late), None);
        let response = KeyMessage { ticket: Some(ticket), ..fresh };
        assert_eq!(keys.receive(a, 0, response), None); // another frame
        assert_eq!(keys.receive(a, 9, late), None);
        assert!(keys.receive(a, 9, response).is_some());
        assert_eq!(keys.receive(a, 9, response), None);
        assert_eq!(keys.receive(a, 0, KeyMessage { ticket: Some(rebound), ..late }), None);
    }

    #[test]
    fn a_late_capture_cannot_overwrite_the_fresh_frames_pending_reply() {
        let mut keys = PageKeys::default();
        let a = TabId(2);
        let msg = KeyMessage { vk: 76, shift: false, press: 1, ticket: None };
        // Unrelated probes receive indistinguishable, unusable receipts.
        let unused = keys.capture(a, 0, msg).unwrap();
        keys.press(a, 76, false);
        let valid = keys.capture(a, 5, msg).unwrap();
        let delayed = keys.capture(a, 4, msg).unwrap();
        assert_ne!(valid, delayed);
        let echo = |ticket| KeyMessage { ticket: Some(ticket), ..msg };
        assert_eq!(keys.receive(a, 0, echo(unused)), None);
        assert_eq!(keys.receive(a, 4, echo(valid)), None);
        for i in 6..25 { assert!(keys.capture(a, i, msg).is_some()); }
        assert_eq!(keys.pending[0].captures.len(), 16);
        assert!(keys.receive(a, 5, echo(valid)).is_some());
        assert_eq!(keys.receive(a, 4, echo(delayed)), None);
        assert!(keys.pending.is_empty());
    }

    #[test]
    fn staggered_repeats_can_return_in_either_order() {
        for reverse in [false, true] {
            let mut keys = PageKeys::default();
            let tab = TabId(4);
            let first = capture(&mut keys, tab, 76, false, 101);
            let second = capture(&mut keys, tab, 76, false, 102);
            let mut messages = [(101, first), (102, second)];
            if reverse { messages.reverse(); }
            for (press, ticket) in messages {
                let msg = KeyMessage { vk: 76, shift: false, press, ticket: Some(ticket) };
                assert!(keys.receive(tab, 0, msg).is_some());
                assert_eq!(keys.receive(tab, 0, msg), None);
            }
            assert!(keys.pending.is_empty());
        }
    }

    #[test]
    fn two_repeats_still_redeem_distinct_presses_after_a_stale_capture() {
        let mut keys = PageKeys::default();
        let tab = TabId(2);
        keys.press(tab, 76, false);
        keys.focus(None);
        keys.press(tab, 76, false);
        keys.press(tab, 76, false);
        let mut capture = |channel, press| {
            let mut msg = KeyMessage { vk: 76, shift: false, press, ticket: None };
            msg.ticket = keys.capture(tab, channel, msg);
            msg
        };
        let stale = capture(4, 100);
        let first = capture(9, 200);
        let second = capture(9, 201);
        assert!(keys.receive(tab, 9, first).is_some());
        assert_eq!(keys.receive(tab, 9, first), None);
        assert!(keys.receive(tab, 9, second).is_some());
        assert_eq!(keys.receive(tab, 4, stale), None);
        // A later native press cannot be authorized by a receipt issued
        // before it occurred.
        keys.press(tab, 76, false);
        assert_eq!(keys.receive(tab, 9, second), None);
    }

    #[test]
    fn page_replies_cannot_follow_focus_even_after_dispatch_was_queued() {
        let (a, b) = (TabId(1), TabId(2));
        PAGE_KEYS.with(|keys| {
            let mut keys = keys.borrow_mut();
            capture(&mut keys, a, 69, false, 1);
            capture(&mut keys, a, 74, true, 2);
            assert_eq!(reply(&mut keys, b, 69, false, 1), None);
            assert_eq!(reply(&mut keys, a, 69, true, 1), None);
        });
        let queued = PAGE_KEYS.with(|keys| reply(&mut keys.borrow_mut(), a, 69, false, 1).unwrap());
        assert!(queued.current(a));
        assert!(!queued.current(b));
        leave_page_keys(b); // a late LostFocus from the previous pane
        assert!(queued.current(a));
        PAGE_KEYS.with(|keys| {
            let mut keys = keys.borrow_mut();
            assert_eq!(reply(&mut keys, a, 69, false, 1), None);
            keys.focus(Some(b));
            assert_eq!(reply(&mut keys, a, 74, true, 2), None);
            keys.focus(Some(a));
        });
        assert!(!queued.current(a));
        let press = || PAGE_KEYS.with(|keys| {
            let mut keys = keys.borrow_mut();
            capture(&mut keys, a, 69, false, 1);
            reply(&mut keys, a, 69, false, 1).unwrap()
        });
        let queued = press();
        leave_page_keys(a); // focus went to the shell
        assert!(!queued.current(a));
        let queued = press();
        forget_page_keys(a); // commit, close, or a viewer took focus
        assert!(!queued.current(a));
        let queued = press();
        clear_pending_keys(); // new bindings
        assert!(!queued.current(a));
        assert!(KeySource::Native.current(a));
        assert!(KeySource::Popup(7).current(a));
    }

    #[test]
    fn only_the_focused_frame_can_offer_browser_keys_to_the_page() {
        assert_eq!(key_payload(r#""exo-key:72:ready""#, Some(72)), Some("ready"));
        assert_eq!(key_payload(r#""exo-key:72:viewer""#, Some(72)), Some("viewer"));
        assert_eq!(key_payload(r#""exo-key:72:down:76:0:3""#, Some(73)), None);
        assert_eq!(key_payload(r#""exo-key:down:76:0:3""#, Some(72)), None);
        assert_eq!(key_payload(r#""exo-key:72:ready""#, None), None);
        assert_eq!(key_payload(r#"{"type":"exo-keys-ready"}"#, Some(72)), None);
        let mut keys = PageKeys::default();
        capture(&mut keys, TabId(6), 66, false, 42);
        keys.pending[0].at -= Duration::from_secs(2);
        assert_eq!(reply(&mut keys, TabId(6), 66, false, 42), None);
        for vk in 0..16 { capture(&mut keys, TabId(6), vk, false, u64::from(vk)); }
        assert_eq!(keys.pending.len(), 8);
        assert_eq!(reply(&mut keys, TabId(6), 1, false, 1), None);
        assert!(reply(&mut keys, TabId(6), 9, false, 9).is_some());
    }

    #[test]
    fn key_messages_parse_from_the_page() {
        assert_eq!(key_message("down:75:0:21"),
            Some(KeyMessage { vk: 75, shift: false, press: 21, ticket: None }));
        assert_eq!(key_message("return:80:1:42:10"),
            Some(KeyMessage { vk: 80, shift: true, press: 42, ticket: Some(10) }));
        for bad in ["ready", "return:80:0", "return:80:1:21", "return:80:1:21:0:1", "down:256:0:1", "down:66:2:1"] {
            assert_eq!(key_message(bad), None);
        }
    }

    #[test]
    fn progress_throttle_allows_first_then_every_interval() {
        let mut throttle = ProgressThrottle::new(250);
        assert!(throttle.should_emit(1000));
        assert!(!throttle.should_emit(1001));
        assert!(!throttle.should_emit(1249));
        assert!(throttle.should_emit(1250));
        assert!(!throttle.should_emit(1499));
        assert!(throttle.should_emit(1500));
        // A backwards clock does not wedge the throttle.
        assert!(throttle.should_emit(100));
        assert!(!throttle.should_emit(101));
        assert!(throttle.should_emit(350));
    }

    #[test]
    fn permission_kinds_map_to_semantic_names() {
        use PermissionKind::*;
        assert_eq!(permission_kind(COREWEBVIEW2_PERMISSION_KIND_MICROPHONE), Microphone);
        assert_eq!(permission_kind(COREWEBVIEW2_PERMISSION_KIND_CAMERA), Camera);
        assert_eq!(permission_kind(COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION), Geolocation);
        assert_eq!(permission_kind(COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS), Notifications);
        assert_eq!(permission_kind(COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ), Clipboard);
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS),
            MultipleDownloads
        );
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES),
            Midi
        );
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY),
            Other("autoplay".into())
        );
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE),
            Other("file_read_write".into())
        );
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS),
            Other("local_fonts".into())
        );
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS),
            Other("other_sensors".into())
        );
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT),
            Other("window_management".into())
        );
        assert_eq!(
            permission_kind(COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION),
            Other("unknown".into())
        );
        assert_eq!(permission_kind(COREWEBVIEW2_PERMISSION_KIND(99)), Other("other".into()));
    }

    #[test]
    fn download_states_map_to_done_states() {
        use DownloadState::*;
        let none = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE;
        assert_eq!(
            download_done_state(COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS, none),
            None
        );
        assert_eq!(
            download_done_state(COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED, none),
            Some(Completed)
        );
        assert_eq!(
            download_done_state(
                COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
                COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED
            ),
            Some(Cancelled)
        );
        assert_eq!(
            download_done_state(
                COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
                COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE
            ),
            Some(Interrupted("no space".into()))
        );
        assert_eq!(
            download_done_state(
                COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
                COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED
            ),
            Some(Interrupted("paused".into()))
        );
        assert_eq!(download_paused(COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED, none), None);
        assert_eq!(download_paused(COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS, none), Some(false));
        assert_eq!(
            download_paused(COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED),
            Some(true)
        );
        assert_eq!(
            download_paused(COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED),
            None
        );
        assert_eq!(
            interrupt_reason_text(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_DISCONNECTED),
            "network disconnected"
        );
        assert_eq!(
            interrupt_reason_text(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_DOWNLOAD_PROCESS_CRASHED),
            "download process crashed"
        );
        assert_eq!(
            interrupt_reason_text(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON(999)),
            "unknown"
        );
    }

    #[test]
    fn rgba_maps_to_webview2_color() {
        let c = core_color([0x16, 0x16, 0x18, 0xFF]);
        assert_eq!((c.R, c.G, c.B, c.A), (0x16, 0x16, 0x18, 0xFF));
        let c = core_color([1, 2, 3, 4]);
        assert_eq!((c.R, c.G, c.B, c.A), (1, 2, 3, 4));
        assert_eq!(DEFAULT_BACKGROUND, [0x16, 0x16, 0x18, 0xFF]);
    }

    #[test]
    fn process_kinds_map_to_names() {
        assert_eq!(process_kind_name(COREWEBVIEW2_PROCESS_KIND_BROWSER), "Browser");
        assert_eq!(process_kind_name(COREWEBVIEW2_PROCESS_KIND_RENDERER), "Renderer");
        assert_eq!(process_kind_name(COREWEBVIEW2_PROCESS_KIND_GPU), "Gpu");
        assert_eq!(process_kind_name(COREWEBVIEW2_PROCESS_KIND_UTILITY), "Utility");
        assert_eq!(process_kind_name(COREWEBVIEW2_PROCESS_KIND_PPAPI_BROKER), "PpapiBroker");
        assert_eq!(process_kind_name(COREWEBVIEW2_PROCESS_KIND_PPAPI_PLUGIN), "PpapiPlugin");
        assert_eq!(
            process_kind_name(COREWEBVIEW2_PROCESS_KIND_SANDBOX_HELPER),
            "SandboxHelper"
        );
        assert_eq!(process_kind_name(COREWEBVIEW2_PROCESS_KIND(-1)), "Unknown");
    }
}
