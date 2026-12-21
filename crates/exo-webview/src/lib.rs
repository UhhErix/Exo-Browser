//! WebView2 pages for Exo Browser. One [`Engine`] per profile owns the WebView2 environment;
//! each tab is a page hosted as a child of a parent `HWND` (Rune's `NativeView` container) that
//! follows the parent's client rect by itself. Everything runs on the UI thread (COM STA);
//! results arrive as [`Event`]s through the sink given to [`Engine::new`].

use std::path::PathBuf;
use std::rc::Rc;

pub mod download;

/// A raw `HWND`, as an integer so this API needs no Windows types.
pub type Hwnd = isize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DownloadId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PermissionId(pub u64);

/// Final outcome of a download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadState {
    Completed,
    Interrupted(String),
    Cancelled,
}

/// Permission kinds a page can request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionKind {
    Microphone,
    Camera,
    Geolocation,
    Notifications,
    Clipboard,
    MultipleDownloads,
    Midi,
    Other(String),
}

#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// WebView2 user data folder (cookies, cache, history of the engine itself).
    pub user_data_dir: PathBuf,
    /// Profile name inside the user data folder; each has its own sign-ins.
    pub profile: String,
    /// InPrivate: nothing written to disk.
    pub private: bool,
    /// Optional Chromium arguments passed unchanged to WebView2.
    pub extra_args: Option<String>,
    /// Folders of unpacked Chrome extensions to load at start.
    pub extensions: Vec<PathBuf>,
}

/// A cookie to add to the engine's profile.
#[derive(Clone, PartialEq)]
pub struct Cookie {
    /// A leading dot makes it a domain cookie; otherwise it is for the host only.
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

/// A cookie's value is a secret (a session): never printed.
/// Its value is wiped from memory when it goes.
impl Drop for Cookie {
    fn drop(&mut self) { zeroize::Zeroize::zeroize(&mut self.value) }
}

impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cookie").field("domain", &self.domain).field("name", &self.name).field("value", &"…").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite { None, Lax, Strict }

/// What kind of resource a request is for, as WebView2 reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Document, Stylesheet, Image, Media, Font, Script, XmlHttpRequest, Fetch, TextTrack,
    EventSource, WebSocket, Manifest, SignedExchange, Ping, CspViolationReport, Other,
}

/// Decides, before a request leaves, whether to block it. Called on the UI thread for every
/// sub-resource; keep it fast.
pub trait RequestFilter {
    /// Quick check so the engine can skip reading COM request/URL strings when filtering is off.
    fn is_enabled(&self) -> bool { true }
    fn should_block(&self, url: &str, page_url: &str, kind: ResourceKind) -> bool;
}

/// A native accelerator, a shortcut taken from Find, or a key that a web
/// editor declined. Only the last may still be waiting on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    Native,
    /// Answer with [`keys_landed`] or [`keys_dropped`].
    Popup(u64),
    /// Check [`KeySource::current`] at dispatch, even after the reply arrived.
    Page(u64),
}

impl KeySource {
    pub fn current(self, tab: TabId) -> bool {
        match self {
            Self::Native | Self::Popup(_) => true,
            #[cfg(windows)]
            Self::Page(generation) => imp::current_page_key(tab, generation),
            #[cfg(not(windows))]
            Self::Page(_) => { let _ = tab; false }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The page exists and has started its first navigation.
    Created { tab: TabId },
    /// A top-level document replaced the previous one (even on a reload).
    Document { tab: TabId, id: u64 },
    CreateFailed { tab: TabId, error: String },
    /// Wake the shell even when there is no page to create yet.
    EngineReady,
    /// The engine itself could not start (no WebView2 runtime, bad folder...).
    EngineFailed { error: String },
    Url { tab: TabId, url: String },
    Title { tab: TabId, title: String },
    /// Icon bytes, the source page and a process-wide request order.
    Favicon { tab: TabId, request: u64, png: Vec<u8>, url: String },
    Loading { tab: TabId, loading: bool },
    History { tab: TabId, can_back: bool, can_forward: bool },
    /// A navigation finished; `ok` false means an error page.
    Navigated { tab: TabId, url: String, ok: bool },
    /// A new-window request intercepted by the engine, or one of our link
    /// menu commands. Recheck the original document before opening a tab.
    NewWindow { tab: TabId, document: u64, url: String, user_initiated: bool, background: bool },
    Audio { tab: TabId, playing: bool, muted: bool },
    FullScreen { tab: TabId, on: bool },
    /// The page's renderer crashed or was killed.
    Crashed { tab: TabId, reason: String },
    /// The engine's browser process went away (it crashed, or was ended) and took every page of
    /// that engine with it: a new engine is needed. Each page says so; `tab` tells which engine.
    EngineLost { tab: TabId },
    /// A request was stopped by the filter.
    Blocked { tab: TabId, url: String },
    /// `window.chrome.webview.postMessage(...)` from a page script, as JSON.
    Message { tab: TabId, json: String },
    /// An accelerator owned by the browser or returned by the page.
    Key { tab: TabId, vk: u32, ctrl: bool, shift: bool, alt: bool, source: KeySource },
    /// TrySuspend finished.
    Suspended { tab: TabId, ok: bool },
    /// A download started. The default WebView2 download UI is suppressed.
    Download {
        tab: TabId,
        id: DownloadId,
        url: String,
        path: String,
        mime: String,
        total_bytes: i64,
    },
    /// Progress of a download; emitted at most once every 250 ms per download.
    DownloadProgress { id: DownloadId, received: i64, total: i64 },
    /// A download was paused (by the user) or runs again.
    DownloadPaused { id: DownloadId, paused: bool, received: i64, total: i64 },
    /// A download finished, was cancelled or was interrupted. Never sent for a pause.
    DownloadDone { id: DownloadId, state: DownloadState, destination: Option<download::Pending>, received: i64, total: i64 },
    /// A permission request was settled without an answer from the shell (60 s passed, so it
    /// was denied): take its question away.
    PermissionGone { request: PermissionId },
    /// A clear of site data finished (`ok` false: the engine refused it).
    DataCleared { ok: bool },
    /// Cookies handed over before any page existed went in with the first one, and the engine
    /// refused this many of them.
    CookiesRefused { count: usize },
    /// The page's zoom changed (also by the page's own Ctrl+Plus/Minus or Ctrl+wheel).
    Zoomed { tab: TabId, factor: f64 },
    /// The page took the keyboard focus (a click in it, say).
    Focused { tab: TabId },
    /// A Ctrl release seen by a page ends the shell's recent-tab cycle, even
    /// if that page is no longer in front when the event is processed.
    ControlReleased,
    /// A page asked for a permission. Answer with [`Engine::answer_permission`]; requests
    /// not answered within 60 s are denied (and [`Event::PermissionGone`] follows).
    Permission {
        tab: TabId,
        request: PermissionId,
        origin: String,
        kind: PermissionKind,
        user_initiated: bool,
    },
    /// PNG bytes of the page as it currently looks, answering [`Engine::capture_png`].
    Thumbnail { tab: TabId, png: Vec<u8> },
    /// A native menu choice on a link in this particular document.
    PreviewLink { tab: TabId, document: u64, url: String },
    /// The preview led to a download; no file was written.
    PreviewDownload { tab: TabId },
    /// Live WebView2 processes and their roles (pid, kind).
    Memory { processes: Vec<(u32, String)> },
}

impl Event {
    /// The page an event is about, when it is about one.
    pub fn tab(&self) -> Option<TabId> {
        use Event::*;
        match self {
            Created { tab } | Document { tab, .. } | CreateFailed { tab, .. } | Url { tab, .. } | Title { tab, .. } | Favicon { tab, .. }
            | Loading { tab, .. } | History { tab, .. } | Navigated { tab, .. } | NewWindow { tab, .. } | Audio { tab, .. }
            | FullScreen { tab, .. } | Crashed { tab, .. } | EngineLost { tab } | Blocked { tab, .. } | Message { tab, .. }
            | Key { tab, .. } | Suspended { tab, .. } | Download { tab, .. } | Zoomed { tab, .. } | Permission { tab, .. }
            | Focused { tab } | Thumbnail { tab, .. }
            | PreviewLink { tab, .. } | PreviewDownload { tab } => Some(*tab),
            EngineReady | EngineFailed { .. } | DownloadProgress { .. } | DownloadPaused { .. } | DownloadDone { .. } | PermissionGone { .. } | DataCleared { .. }
            | CookiesRefused { .. } | Memory { .. } | ControlReleased => None,
        }
    }
}

pub type Sink = Rc<dyn Fn(Event)>;

/// Call once on the UI thread before anything else (initialises COM as STA / OLE).
pub fn init_ui_thread() -> Result<(), String> { imp::init_ui_thread() }

/// The installed WebView2 runtime version, or None when it is missing.
pub fn runtime_version() -> Option<String> { imp::runtime_version() }
/// Paints a native page host window pure black until WebView2 presents its first frame,
/// so stale pixels from behind the window never flash while a page is loading.
pub fn paint_black(hwnd: Hwnd) { imp::paint_black(hwnd) }

/// A page normally handles its own keys. Shortcuts the shell assigned can be
/// taken immediately, or after the site had a chance to prevent the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRoute {
    Native,
    Browser,
    PageFirst,
    /// A former browser shortcut. Leave it to the site, without invoking
    /// the runtime's equivalent shortcut (e.g. its own downloads flyout).
    PageOnly,
}

thread_local! {
    static KEY_ROUTES: std::cell::RefCell<[[KeyRoute; 256]; 4]> =
        const { std::cell::RefCell::new([[KeyRoute::Native; 256]; 4]) };
}

/// Install the shell's key map on the UI thread. Compute it here, outside
/// WebView2 callbacks and the low-level keyboard hook. Alt stays native.
pub fn set_key_routes(route: impl Fn(u32, bool, bool) -> KeyRoute) {
    let routes = std::array::from_fn(|mods|
        std::array::from_fn(|vk| route(vk as u32, mods & 1 != 0, mods & 2 != 0)));
    KEY_ROUTES.with(|keys| keys.replace(routes));
    #[cfg(windows)]
    imp::clear_pending_keys();
}

#[cfg(any(windows, test))]
fn key_route(vk: u32, ctrl: bool, shift: bool, alt: bool) -> KeyRoute {
    if alt || vk > 255 { return KeyRoute::Native }
    let mods = usize::from(ctrl) + 2 * usize::from(shift);
    KEY_ROUTES.with(|keys| keys.try_borrow().map_or(KeyRoute::Native, |map| map[mods][vk as usize]))
}

#[cfg(test)]
#[test]
fn shortcuts_are_replaced_atomically_and_never_own_altgr() {
    set_key_routes(|vk, ctrl, shift| match (vk, ctrl, shift) {
        (0x4b, true, true) => KeyRoute::Browser,
        (0x4b, true, false) => KeyRoute::PageFirst,
        (0x4a, true, false) => KeyRoute::PageOnly,
        _ => KeyRoute::Native,
    });
    assert_eq!(key_route(0x4b, true, true, false), KeyRoute::Browser);
    assert_eq!(key_route(0x4b, true, false, false), KeyRoute::PageFirst);
    assert_eq!(key_route(0x4a, true, false, false), KeyRoute::PageOnly);
    assert_eq!(key_route(0x4b, true, false, true), KeyRoute::Native);
    assert_eq!(key_route(0x4b, false, false, false), KeyRoute::Native);
    assert_eq!(key_route(0x14b, true, false, false), KeyRoute::Native);
    set_key_routes(|_, _, _| KeyRoute::Native);
    assert_eq!(key_route(0x4b, true, true, false), KeyRoute::Native);
}

/// The shell has acted on shortcut `popup` (see [`Event::Key`]) and put the keys where they go:
/// `page` None, its own window (the address field say); else that page. Keys typed meanwhile,
/// held back, are typed again now if the focus really is there; else only their releases go.
/// A word on an older shortcut than the last is ignored.
pub fn keys_landed(popup: u64, page: Option<TabId>) { imp::keys_landed(popup, page) }

/// The shell dropped shortcut `popup` (its page gone or out of view): keys typed meanwhile are
/// let go (only their releases are sent).
pub fn keys_dropped(popup: u64) { imp::keys_dropped(popup) }

/// Waits for a specific page to own focus before acknowledging keys from Find.
/// None: its first layout or navigation hasn't finished. False: stop waiting.
pub fn page_keys_pending(popup: u64, page: Option<TabId>) -> bool { imp::page_keys_pending(popup, page) }

pub struct Engine { inner: imp::Engine }

impl Engine {
    /// Starts creating the environment (asynchronous). Tabs created before it is ready are
    /// queued and created once it is.
    pub fn new(config: EngineConfig, sink: Sink, filter: Option<Rc<dyn RequestFilter>>) -> Engine {
        Engine { inner: imp::Engine::new(config, sink, filter) }
    }
    /// Creates a page inside `parent` and navigates it to `url`. The page fills the parent's
    /// client area and follows its size.
    pub fn create_tab(&self, parent: Hwnd, url: &str) -> TabId { self.inner.create_tab(parent, url, false) }
    /// Keep previews on the web and refuse downloads, app launches and
    /// permission prompts until the user explicitly opens the page as a tab.
    pub fn create_preview(&self, parent: Hwnd, url: &str) -> Option<TabId> {
        exo_url::previewable(url).then(|| self.inner.create_tab(parent, url, true))
    }
    pub fn promote_preview(&self, tab: TabId) -> bool { self.inner.promote_preview(tab) }
    pub fn close_tab(&self, tab: TabId) { self.inner.close_tab(tab) }
    pub fn navigate(&self, tab: TabId, url: &str) { self.inner.navigate(tab, url) }
    pub fn back(&self, tab: TabId) { self.inner.back(tab) }
    pub fn forward(&self, tab: TabId) { self.inner.forward(tab) }
    pub fn reload(&self, tab: TabId) { self.inner.reload(tab) }
    pub fn stop(&self, tab: TabId) { self.inner.stop(tab) }
    /// Shows or hides the page; hidden pages throttle and may be suspended.
    pub fn set_visible(&self, tab: TabId, visible: bool) { self.inner.set_visible(tab, visible) }
    /// A page nobody watches (an agent's): downloads, permissions, dialogs, other apps and
    /// non-web addresses are refused on the spot. Call right after `create_tab`.
    pub fn set_unattended(&self, tab: TabId) { self.inner.set_unattended(tab) }
    /// Moves keyboard focus into the page.
    pub fn focus(&self, tab: TabId) { self.inner.focus(tab) }
    /// Show the native download popup when Start has mounted its anchor.
    pub fn show_native_download(&self, tab: TabId) { self.inner.show_native_download(tab) }
    pub fn has_native_download(&self, tab: TabId) -> bool { self.inner.has_native_download(tab) }
    /// A controller can take focus even while a data clear holds new loads.
    pub fn has_controller(&self, tab: TabId) -> bool { self.inner.has_controller(tab) }
    /// The committed top-level document, even before the shell drains its events.
    pub fn document_id(&self, tab: TabId) -> Option<u64> { self.inner.document_id(tab) }
    /// The visible document a link belongs to, unless a new navigation is already pending.
    pub fn link_document(&self, tab: TabId) -> Option<u64> { self.inner.link_document(tab) }
    /// Interactive, with no newer navigation waiting to commit.
    pub fn interactive_document(&self, tab: TabId) -> Option<u64> { self.inner.interactive_document(tab) }
    /// Opens the page's find bar, its box focused (Ctrl+F from outside the page).
    pub fn find_bar(&self, tab: TabId) { self.inner.find_bar(tab) }
    /// Asks a hidden page to suspend (frees memory, keeps its place). Answers with `Suspended`.
    pub fn suspend(&self, tab: TabId) { self.inner.suspend(tab) }
    pub fn resume(&self, tab: TabId) { self.inner.resume(tab) }
    /// Low memory target for background pages.
    pub fn set_memory_low(&self, tab: TabId, low: bool) { self.inner.set_memory_low(tab, low) }
    pub fn set_muted(&self, tab: TabId, muted: bool) { self.inner.set_muted(tab, muted) }
    pub fn set_zoom(&self, tab: TabId, factor: f64) { self.inner.set_zoom(tab, factor) }
    pub fn open_devtools(&self, tab: TabId) { self.inner.open_devtools(tab) }
    /// Runs `js` in the page's main frame now.
    pub fn exec_script(&self, tab: TabId, js: &str) { self.inner.exec_script(tab, js) }
    /// Adds a script that runs at document start in every page created after this call and in
    /// every later navigation of existing pages (all frames).
    pub fn add_start_script(&self, js: &str) { self.inner.add_start_script(js) }
    /// Clears cookies, cache, storage and the engine's own history for this engine's profile:
    /// everything since `since_unix` (seconds), or everything when None. Needs one live page.
    /// Clears history, site data (cookies, storage) and the cache, all of it or since a time;
    /// never saved passwords or settings. [`Event::DataCleared`] follows. With no page yet, it
    /// waits for the first one (which loads only after it); true then.
    pub fn clear_browsing_data(&self, since_unix: Option<f64>) -> bool { self.inner.clear_browsing_data(since_unix) }
    /// Adds cookies to this engine's profile (sign-ins brought over from another browser). Needs
    /// one live page; returns how many the engine took.
    /// Adds cookies to the profile; returns how many it took. With no page open yet they wait
    /// and go in as the first page opens, before it loads (counted as taken). `None`: the engine
    /// couldn't take them this moment (it is inside one of its own callbacks); try again later.
    pub fn add_cookies(&self, cookies: &[Cookie]) -> Option<usize> { self.inner.add_cookies(cookies) }
    /// Cookies handed over before any page existed, not yet added (they go in with the first page).
    pub fn cookies_waiting(&self) -> usize { self.inner.cookies_waiting() }
    /// Calls a DevTools method on the page (`params` a JSON object); `done` gets the JSON result
    /// or the error, on the UI thread. A false return means it was rejected
    /// before dispatch (for example, while clearing site data).
    pub fn cdp(&self, tab: TabId, method: &str, params: &str, done: Box<dyn FnOnce(Result<String, String>)>) -> bool { self.inner.cdp(tab, method, params, done, false) }
    /// As [`Engine::cdp`] for the release of a key or button pressed before (an `Input.dispatch*`
    /// call): it goes through even while site data is being cleared, so nothing stays held.
    pub fn cdp_release(&self, tab: TabId, method: &str, params: &str, done: Box<dyn FnOnce(Result<String, String>)>) { self.inner.cdp(tab, method, params, done, true); }
    /// The asynchronous WebView2 environment is available for new pages.
    pub fn environment_ready(&self) -> bool { self.inner.environment_ready() }
    /// Whether the page has been made and is still there.
    pub fn is_live(&self, tab: TabId) -> bool { self.inner.is_live(tab) }
    /// Whether a clear of site data is running or waits for the first page.
    pub fn clearing(&self) -> bool { self.inner.clearing() }
    /// While agents run, their stop key (Ctrl+Shift+X) is Exo's before any page's.
    pub fn reserve_stop_key(on: bool) { imp::Engine::reserve_stop_key(on) }
    /// Drops the cookies waiting for the first page (site data is being cleared).
    pub fn forget_cookies(&self) { self.inner.forget_cookies() }
    /// Number of live pages.
    pub fn tab_count(&self) -> usize { self.inner.tab_count() }

    /// Cancels a download.
    pub fn cancel_download(&self, id: DownloadId) { self.inner.cancel_download(id) }
    /// Pauses a download; it reports `DownloadPaused` and stays resumable.
    pub fn pause_download(&self, id: DownloadId) { self.inner.pause_download(id) }
    /// Resumes a paused or interrupted download.
    pub fn resume_download(&self, id: DownloadId) { self.inner.resume_download(id) }
    /// Answers a permission request from the `Permission` event. `remember` stores the choice
    /// in the profile. Unknown or stale ids are ignored.
    pub fn answer_permission(&self, request: PermissionId, allow: bool, remember: bool) {
        self.inner.answer_permission(request, allow, remember)
    }
    /// Captures the page as PNG; the answer arrives as `Event::Thumbnail`.
    pub fn capture_png(&self, tab: TabId) { self.inner.capture_png(tab) }
    /// The page's pixels as they are on screen now (RGBA, width, height), at once: what a menu
    /// passing over the page shows in its place. None when the page isn't on screen.
    pub fn grab(&self, tab: TabId) -> Option<(u32, u32, Vec<u8>)> { self.inner.grab(tab) }
    /// Asks for the list of WebView2 processes; the answer arrives as `Event::Memory`.
    pub fn memory_report(&self) { self.inner.memory_report() }
    /// Sets the page background colour (RGBA) of every live and future page. Until called, new
    /// pages use opaque `[0x16, 0x16, 0x18, 0xFF]` instead of WebView2's white.
    pub fn set_background(&self, rgba: [u8; 4]) { self.inner.set_background(rgba) }
    /// Where this engine's new downloads are saved (kept by the profile).
    pub fn set_download_folder(&self, folder: std::path::PathBuf) { self.inner.set_download_folder(folder) }
}

#[cfg(windows)]
#[path = "windows.rs"]
mod imp;

#[cfg(not(windows))]
#[path = "stub.rs"]
mod imp;