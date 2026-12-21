//! Coding agents using Exo. A paired agent (see `pipe`) gets pages of its own, made in an
//! off-screen window with the user's signed-in profile, and drives them through DevTools step by
//! step on a worker thread (see `run`). The UI thread only does what needs it: making and closing
//! those pages, passing DevTools calls, and asking the user.
//!
//! An agent's pages never show in the column, the session, history, Reopen Closed or ambient
//! pictures; their downloads and permission requests are refused; their popups stay theirs. The
//! user can watch them live in the Agent panel (see `watch`).

pub mod pipe;
pub mod run;
pub mod watch;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use exo_webview::{Event, TabId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::State;

/// The library a page runs in the agent's own isolated world (refs, outline, pointing).
pub const PAGE_JS: &str = include_str!("page.js");

/// One action's target, shared only by its own DevTools calls. Capture
/// WebView2's committed navigation ID at the first target check on the UI
/// thread. Input must still be for that interactive document at dispatch.
#[derive(Clone, Default)]
pub struct InputDocument(Arc<InputTarget>);

#[derive(Default)]
struct InputTarget {
    document: OnceLock<(TabId, u64)>,
    /// Set on the UI thread only for an accepted down event or insert.
    dispatched: OnceLock<&'static str>,
    /// Claimed by the UI thread just before calling WebView2 for keyUp
    /// or mouseReleased. After this point a missing answer is ambiguous.
    release_started: AtomicBool,
    /// Per-action nonce, never an integration token or a page-world secret.
    abort_key: OnceLock<String>,
    retired: AtomicBool,
}

impl InputDocument {
    fn read(&self) -> CdpMode { CdpMode::Inspect(self.clone()) }
    fn action(&self) -> CdpMode { CdpMode::Target(self.clone()) }

    fn release_started(&self) -> bool { self.0.release_started.load(Ordering::Acquire) }

    fn retired(&self) -> bool { self.0.retired.load(Ordering::Acquire) }

    fn dispatched_tab(&self) -> Option<TabId> {
        self.0.dispatched.get()?;
        Some(self.0.document.get()?.0)
    }
}

/// Stop may abandon a read. A mutation holds the agent's turn until
/// acknowledgement. An up event bypasses Stop but stays on its document.
#[derive(Clone)]
pub enum CdpMode {
    Read, Action, Inspect(InputDocument), Target(InputDocument),
    Down(InputDocument), Up(InputDocument), Insert(InputDocument),
    Finish(InputDocument), ReleaseObject,
}

impl CdpMode {
    fn cleanup(&self) -> bool { matches!(self, Self::Up(_) | Self::Finish(_) | Self::ReleaseObject) }

    fn dispatched(&self, method: &'static str) {
        if let Self::Down(doc) | Self::Insert(doc) = self { let _ = doc.0.dispatched.set(method); }
    }

    fn permits(&self, tab: TabId, method: &str, document: impl FnOnce() -> Option<u64>) -> bool {
        let input = method.starts_with("Input.");
        let doc = match self {
            Self::ReleaseObject => return method == "Runtime.releaseObject",
            Self::Read | Self::Action => return !input,
            Self::Inspect(doc) | Self::Target(doc) | Self::Down(doc) | Self::Up(doc) | Self::Insert(doc) | Self::Finish(doc) => doc,
        };
        if doc.retired() { return false }
        let Some(id) = document().filter(|&n| n != 0) else { return false };
        if matches!(self, Self::Finish(_)) {
            return method == "Runtime.evaluate" && doc.0.document.get() == Some(&(tab, id));
        }
        if !input {
            return matches!(self, Self::Inspect(_) | Self::Target(_)) && method == "Runtime.evaluate"
                && *doc.0.document.get_or_init(|| (tab, id)) == (tab, id);
        }
        // Input cannot create its own authorization. A missing callback
        // after dispatch leaves enough information for RunEnded to clean up.
        if doc.0.document.get() != Some(&(tab, id)) { return false }
        match self {
            Self::Target(_) => method == "Input.dispatchMouseEvent",
            Self::Insert(_) => doc.0.dispatched.get().is_none() && method == "Input.insertText",
            Self::Down(_) => doc.0.dispatched.get().is_none() && matches!(method, "Input.dispatchKeyEvent" | "Input.dispatchMouseEvent"),
            // Only the matching release on the same document can claim it.
            Self::Up(_) => matches!(method, "Input.dispatchKeyEvent" | "Input.dispatchMouseEvent") && doc.0.dispatched.get() == Some(&method)
                && !doc.0.release_started.swap(true, Ordering::AcqRel),
            _ => false,
        }
    }
}

/// What only the UI thread can do, asked by a run on a worker thread.
pub enum Ask {
    Open { client: String, url: String },
    Close { client: String, tab: TabId },
    Cdp { client: String, tab: TabId, method: &'static str, params: String, mode: CdpMode },
    Live { client: String, tab: TabId },
    Tabs { client: String },
    Pair { name: String, closed: Arc<AtomicBool> },
    ConfirmPair { name: String, hash: String },
    RunStarted { id: u64, client: String, cancel: Arc<AtomicBool> },
    RunAt { id: u64, tab: TabId },
    RunEnded { id: u64, unfinished: Option<InputDocument> },
}

pub struct Job {
    pub ask: Ask,
    pub reply: mpsc::Sender<Result<Value, String>>,
    /// Not done after this (the run stopped waiting): dropped, not done late.
    pub until: Instant,
    /// The run's Stop: a stopped run's jobs aren't done.
    pub cancel: Option<Arc<AtomicBool>>,
    /// The pairing (its token's hash) the call came in on; checked again before the job is done.
    pub pairing: Option<String>,
    /// The server (see `Agents::generation`) the call came in on: one from before agents were
    /// turned off and on again isn't done.
    pub generation: u64,
}

/// How a worker thread reaches the UI thread.
#[derive(Clone)]
pub struct Queue {
    jobs: Arc<Mutex<VecDeque<Job>>>,
    wake: rune::Waker,
    pairing: Option<String>,
    generation: u64,
    /// Whole listener went away: its pages are being destroyed. Unlike
    /// Stop on a live page, no action or release callback can be required.
    shutdown: Arc<AtomicBool>,
}

impl Queue {
    /// This queue for calls made with a pairing whose token hashes to `hash`.
    pub fn for_pairing(&self, hash: String) -> Queue { Queue { pairing: Some(hash), ..self.clone() } }

    /// Asks the UI thread and waits (at most `wait`) for its answer.
    pub fn ask(&self, ask: Ask, wait: Duration) -> Result<Value, String> { self.ask_for(ask, wait, None) }

    /// As [`ask`](Self::ask), for a run that may be stopped meanwhile.
    pub fn ask_for(&self, ask: Ask, wait: Duration, cancel: Option<Arc<AtomicBool>>) -> Result<Value, String> {
        let until = Instant::now() + wait;
        let interruptible = matches!(&ask, Ask::Cdp { mode: CdpMode::Read | CdpMode::Inspect(_), .. });
        let input = match &ask {
            Ask::Cdp { mode: CdpMode::Down(doc) | CdpMode::Up(doc) | CdpMode::Finish(doc), .. } => Some(doc.clone()),
            _ => None,
        };
        let rx = self.submit(ask, until, cancel.clone());
        wait_for_reply(rx, until, if interruptible { cancel.as_deref() } else { None }, &self.shutdown, input.as_ref())
    }

    fn submit(&self, ask: Ask, until: Instant, cancel: Option<Arc<AtomicBool>>) -> mpsc::Receiver<Result<Value, String>> {
        let (tx, rx) = mpsc::channel();
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).push_back(Job {
            ask, reply: tx, until, cancel, pairing: self.pairing.clone(), generation: self.generation,
        });
        (self.wake)();
        rx
    }
}

fn wait_for_reply(
    rx: mpsc::Receiver<Result<Value, String>>, until: Instant, cancel: Option<&AtomicBool>, shutdown: &AtomicBool, input: Option<&InputDocument>,
) -> Result<Value, String> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if shutdown.load(Ordering::Acquire) { return Err("agents are off in Exo".into()) }
        let result = rx.recv_timeout(left.min(Duration::from_millis(40)));
        if input.is_some_and(InputDocument::retired) { return Err("keyboard routing interrupted".into()) }
        if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) { return Err("stopped by the user".into()) }
        match result {
            Ok(value) => return value,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < until => {}
            Err(_) => return Err("Exo didn't answer in time".into()),
        }
    }
}

/// A page an agent made.
pub struct AgentPage {
    pub client: String,
    pub url: String,
    pub title: String,
    /// Last asked about by its agent; pages left alone close after [`IDLE_PAGE`].
    pub used: Instant,
    /// Its own child of the off-screen window.
    pub window: isize,
    /// Its renderer died; calls say so until the agent closes it.
    pub crashed: bool,
    // A stale message must not reach the page's next action.
    key_input: std::sync::Weak<InputTarget>,
}

impl AgentPage {
    /// A guard can abort a dispatched key after repeated frame redirects.
    /// Never wait for a keyUp receipt from a renderer that is replacing
    /// and refocusing children in a loop.
    fn interrupted_key(&self, tab: TabId, json: &str) -> bool {
        let Some(value) = json.strip_prefix("\"exo-abort-key:").and_then(|s| s.strip_suffix('"')) else { return false };
        let Some(input) = self.key_input.upgrade() else { return false };
        if input.document.get().map(|d| d.0) != Some(tab) || input.dispatched.get() != Some(&"Input.dispatchKeyEvent")
            || input.abort_key.get().map(String::as_str) != Some(value) { return false }
        input.retired.store(true, Ordering::Release);
        true
    }
}

/// Pages an agent may have open at once.
const MAX_PAGES: usize = 12;
/// An agent's page nobody used for this long closes.
const IDLE_PAGE: Duration = Duration::from_secs(30 * 60);
/// How long the user has to answer a pairing.
pub const PAIR_WAIT: Duration = Duration::from_secs(300);

/// A run going on now (shown on the island, with Stop).
pub struct Run {
    pub id: u64,
    pub client: String,
    pub tab: Option<TabId>,
    pub cancel: Arc<AtomicBool>,
}

/// An agent asking to be let in, waiting for the user.
pub struct PairAsk {
    closed: Arc<AtomicBool>,
    pub ticket: u64,
    pub name: String,
    pub until: Instant,
    pub reply: mpsc::Sender<Result<Value, String>>,
}

impl PairAsk {
    fn pending(&self) -> bool { Instant::now() < self.until && !self.closed.load(Ordering::Acquire) }
}

/// A short-lived offer after Allow. It grants no access by itself.
struct PairOffer { hash: String, until: Instant }

/// An agent the user let in: its name, and its token's SHA-256 (the token itself is only the
/// agent's).
#[derive(Clone, Serialize, Deserialize)]
pub struct Paired {
    pub name: String,
    pub hash: String,
    pub added: i64,
}

/// Legacy grants with the same normalized label must never gain access to
/// one another's pages. They can be replaced or revoked as one in Settings.
fn unique_pairing<'a>(list: &'a [Paired], name: &str) -> Option<&'a Paired> {
    if !pipe::valid_pair_name(name) { return None }
    let mut matching = list.iter().filter(|p| p.name == name);
    let first = matching.next()?;
    matching.next().is_none().then_some(first)
}

#[derive(Default)]
pub struct Agents {
    pub jobs: Arc<Mutex<VecDeque<Job>>>,
    /// The off-screen window agent pages live in, and its hidden owner.
    pub host: Option<(isize, isize)>,
    /// Agents' pages that closed, and when: events still arriving about them stay here (for a
    /// while; see `TOMBSTONE`).
    pub gone: HashMap<TabId, Instant>,
    pub pages: HashMap<TabId, AgentPage>,
    pub runs: Vec<Run>,
    pub asks: Vec<PairAsk>,
    /// The Agent panel's live picture.
    pub watch: watch::Watch,
    offers: HashMap<String, PairOffer>,
    next_ticket: u64,
    pub paired: Arc<Mutex<Vec<Paired>>>,
    /// Dropping this stops only this generation's listener and outstanding pipe I/O.
    serving: Option<pipe::Listener>,
    /// Listening failed; not tried again until agents are turned off and on.
    pub listen_failed: bool,
    pub pairing_error: bool,
    /// Pairings taken back this session (token hashes): refused even if the list on disk still
    /// holds them because it couldn't be written.
    pub revoked: HashSet<String>,
    /// Counts the servers started; jobs carry the one they came in on.
    pub generation: u64,
}

/// How long a closed agent page's late events are still caught.
const TOMBSTONE: Duration = Duration::from_secs(120);

/// A missing file means there are no entries. A locked file or invalid
/// contents must never turn a failed read into a grant or a fresh list.
fn optional_text(file: &std::path::Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

struct PairFiles {
    list: std::path::PathBuf,
    revoked: std::path::PathBuf,
}

impl PairFiles {
    fn at(dir: &std::path::Path) -> Self {
        Self { list: dir.join("agents.json"), revoked: dir.join("agents-revoked.txt") }
    }

    fn profile() -> Self { Self::at(&crate::session::data_dir()) }

    fn revocations(&self) -> std::io::Result<std::collections::BTreeSet<String>> {
        let Some(text) = optional_text(&self.revoked)? else { return Ok(Default::default()) };
        if text.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "empty agent revocation record"));
        }
        let mut set = std::collections::BTreeSet::new();
        for hash in text.lines() {
            if !valid_hash(hash) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "damaged agent revocation record"));
            }
            set.insert(hash.to_string());
        }
        Ok(set)
    }

    fn load(&self) -> std::io::Result<Vec<Paired>> {
        let revoked = self.revocations()?;
        let Some(text) = optional_text(&self.list)? else { return Ok(Vec::new()) };
        let list: Vec<Paired> = serde_json::from_str(&text).map_err(std::io::Error::other)?;
        Ok(list.into_iter().filter(|p| !revoked.contains(&p.hash)).map(|mut p| {
            p.name = exo_agent::canonical_name(&p.name);
            p
        }).collect())
    }

    /// Make each write a complete replacement. Appending to a partial
    /// final line could otherwise join two hashes and revive both grants.
    fn keep_revoked(&self, hashes: &[String]) -> std::io::Result<()> {
        if hashes.is_empty() { return Ok(()) }
        let mut revoked = self.revocations()?;
        for hash in hashes {
            if !valid_hash(hash) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid agent token hash"));
            }
            revoked.insert(hash.clone());
        }
        let mut text = String::new();
        for hash in revoked {
            text.push_str(&hash);
            text.push('\n');
        }
        Self::replace(&self.revoked, &text)
    }

    /// Settings can outlive an unavailable access list. Flush its queued
    /// removals before starting a listener, even after a browser restart.
    fn restore(&self, pending: &std::collections::BTreeMap<String, String>) -> std::io::Result<Vec<Paired>> {
        self.keep_revoked(&pending.keys().cloned().collect::<Vec<_>>())?;
        self.load()
    }

    fn save(&self, list: &[Paired]) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(list).map_err(std::io::Error::other)?;
        Self::replace(&self.list, &text)
    }

    fn replace(path: &std::path::Path, text: &str) -> std::io::Result<()> {
        use std::io::Write;
        let temp = path.with_added_extension("new");
        let mut f = std::fs::File::create(&temp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&temp, path)
    }
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn hash_token(token: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 random bytes as hex, from the system's generator.
pub fn new_token() -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut bytes = [0u8; 32];
    // SAFETY: bytes is a local buffer of the length passed; no algorithm handle with this flag.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    (status == 0).then(|| bytes.iter().map(|b| format!("{b:02x}")).collect())
}

const CLASS: &str = "ExoAgentHost\0";
const PAGE_W: i32 = 1280;
const PAGE_H: i32 = 900;

/// The off-screen window agent pages are made in, and its hidden owner: shown (pages draw and lay
/// out as on screen) but far outside every monitor, never activated, not on the taskbar.
fn make_host() -> Option<(isize, isize)> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, WNDCLASSW, WS_CLIPCHILDREN,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    let class: Vec<u16> = CLASS.encode_utf16().collect();
    let title: Vec<u16> = "Exo agent pages\0".encode_utf16().collect();
    // SAFETY: plain Win32 window creation on the UI thread; the strings outlive the calls.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(DefWindowProcW), cbClsExtra: 0, cbWndExtra: 0, hInstance: instance,
            hIcon: std::ptr::null_mut(), hCursor: std::ptr::null_mut(), hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(), lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        // A hidden owner: an owned window is never taken for the app's main window (by
        // Process.MainWindowHandle and tools like it), so nothing maximises or fronts it.
        let owner = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), title.as_ptr(), WS_POPUP, -32000, -32000, 1, 1,
            std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
        if owner.is_null() { return None }
        let hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), title.as_ptr(), WS_POPUP | WS_CLIPCHILDREN,
            -32000, -32000, PAGE_W, PAGE_H, owner, std::ptr::null_mut(), instance, std::ptr::null());
        if hwnd.is_null() { destroy_window(owner as isize); return None }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Some((hwnd as isize, owner as isize))
    }
}

/// A page's own child of the host (each page its own parent, so closing one leaves the others'
/// window hooks alone).
fn make_page_window(host: isize) -> isize {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_CHILD, WS_CLIPCHILDREN, WS_VISIBLE};
    let class: Vec<u16> = CLASS.encode_utf16().collect();
    // SAFETY: the class was registered by make_host; host is our live window; UI thread.
    unsafe {
        CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, PAGE_W, PAGE_H,
            host as _, std::ptr::null_mut(), GetModuleHandleW(std::ptr::null()), std::ptr::null()) as isize
    }
}

fn destroy_window(hwnd: isize) {
    // SAFETY: a window this thread made; destroying an already-destroyed handle just fails.
    if hwnd != 0 { unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd as _) }; }
}

/// An address an agent's page may open.
pub fn web_address(url: &str) -> bool {
    exo_url::previewable(url)
}

/// The agent a job is for (None for the user's own questions).
fn ask_client(ask: &Ask) -> Option<&str> {
    match ask {
        Ask::Open { client, .. } | Ask::Close { client, .. } | Ask::Cdp { client, .. } | Ask::Live { client, .. } | Ask::Tabs { client }
        | Ask::RunStarted { client, .. } => Some(client),
        Ask::Pair { .. } | Ask::ConfirmPair { .. } | Ask::RunAt { .. } | Ask::RunEnded { .. } => None,
    }
}

fn cdp_error(text: String) -> String {
    serde_json::from_str::<Value>(&text).ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
        .unwrap_or(text)
}

impl State {
    pub fn agent_listening(&self) -> bool {
        self.agents.serving.as_ref().is_some_and(pipe::Listener::ready)
    }

    /// The poll that changes listener state must also redraw Settings.
    pub fn tend_agent_server(&mut self) -> bool {
        let want = self.settings.agents && !self.settings.unavailable && self.regular_engine_ready();
        if !self.settings.agents { self.agents.listen_failed = false; }
        match self.agents.serving.as_mut().and_then(pipe::Listener::change) {
            Some(Err(why)) => {
                self.agents.serving = None;
                self.finish_agent_server();
                if want {
                    self.agents.listen_failed = true;
                    self.say(format!("Agents paused: {why}."));
                }
                return true;
            }
            Some(Ok(())) if want => return true,
            _ => {}
        }
        match (&self.agents.serving, want) {
            (None, true) if !self.agents.listen_failed => {
                let Some(wake) = crate::waker() else { return false };
                if !self.read_pairings() { self.agents.listen_failed = true; return true }
                self.agents.generation += 1;
                let queue = Queue { jobs: self.agents.jobs.clone(), wake, pairing: None, generation: self.agents.generation, shutdown: Default::default() };
                self.agents.serving = Some(pipe::serve(exo_agent::pipe_name(&crate::session::data_dir()), queue, self.agents.paired.clone()));
                true
            }
            (Some(_), false) => {
                self.agents.serving = None;
                self.finish_agent_server();
                true
            }
            _ => false,
        }
    }

    fn finish_agent_server(&mut self) {
        self.stop_agent_runs();
        // A worker that missed its RunStarted reply cannot send RunEnded.
        // No indicator or emergency key reservation survives this generation.
        self.agents.runs.clear();
        self.agents.offers.clear();
        self.drop_all_agent_pages();
        if let Some((host, owner)) = self.agents.host.take() { destroy_window(host); destroy_window(owner); }
        for ask in self.agents.asks.drain(..) { let _ = ask.reply.send(Err("agents are off in Exo".into())); }
    }

    /// Wake at the first actual deadline. A thirty-minute idle page
    /// shouldn't keep polling or leave an expired prompt on screen.
    pub fn agent_due(&self) -> Option<Duration> {
        let pages = self.agents.pages.values().map(|p| p.used + IDLE_PAGE);
        let asks = self.agents.asks.iter().map(|a| a.until);
        let offers = self.agents.offers.values().map(|o| o.until);
        let due = pages.chain(asks).chain(offers).min().map(|until| until.saturating_duration_since(Instant::now()));
        match (due, self.watch_due()) { (Some(a), Some(b)) => Some(a.min(b)), (a, b) => a.or(b) }
    }

    /// Does what agents' runs asked of the UI thread. True when something on screen changed.
    pub fn tend_agents(&mut self) -> bool {
        let jobs: Vec<Job> = self.agents.jobs.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
        let mut changed = false;
        // Questions nobody answered in time, and pages their agents left.
        let asked = self.agents.asks.len();
        self.agents.asks.retain(PairAsk::pending);
        changed |= asked != self.agents.asks.len();
        let offered = self.agents.offers.len();
        self.agents.offers.retain(|_, o| Instant::now() < o.until);
        if offered != self.agents.offers.len() {
            self.say("An agent didn’t finish pairing. Access is unchanged.");
            changed = true;
        }
        let idle: Vec<TabId> = self.agents.pages.iter().filter(|(_, p)| p.used.elapsed() >= IDLE_PAGE).map(|(t, _)| *t).collect();
        changed |= !idle.is_empty();
        for t in idle { self.drop_agent_page(t); }
        self.agents.gone.retain(|_, at| at.elapsed() < TOMBSTONE);
        for job in jobs {
            let reply = job.reply;
            // Always remove a finished run from the top bar, even after Stop.
            let bookkeeping = matches!(job.ask, Ask::RunEnded { .. });
            // Late (its run stopped waiting) or stopped: not done at all.
            if !bookkeeping && Instant::now() > job.until { continue }
            if !bookkeeping && job.cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst)) { let _ = reply.send(Err("stopped by the user".into())); continue }
            if !bookkeeping && (!self.agent_listening() || job.generation != self.agents.generation) { let _ = reply.send(Err("agents are off in Exo".into())); continue }
            // Agents turned off, or this pairing taken back or replaced, since the call came in.
            if let Some(client) = ask_client(&job.ask) && !self.lets_in(client, job.pairing.as_deref()) {
                let _ = reply.send(Err("not paired".into()));
                continue;
            }
            match job.ask {
                Ask::Open { client, url } => {
                    let Some(engine) = self.engine.clone() else { let _ = reply.send(Err("Exo's engine isn't running".into())); continue };
                    if self.agents.pages.values().filter(|p| p.client == client).count() >= MAX_PAGES {
                        let _ = reply.send(Err(format!("{MAX_PAGES} pages open already; close some (exo-agent close <tab>)")));
                        continue;
                    }
                    if !web_address(&url) { let _ = reply.send(Err("agents open http and https addresses only".into())); continue }
                    match self.open_agent_page(&engine, client, url) {
                        Some(page) => { changed = true; let _ = reply.send(Ok(json!({ "tab": page.0 }))); }
                        None => { let _ = reply.send(Err("Exo couldn't make a window for agent pages".into())); }
                    }
                }
                Ask::Close { client, tab } => {
                    if !self.owns(&client, tab) { let _ = reply.send(Err(format!("tab {} isn't this agent's", tab.0))); continue }
                    self.drop_agent_page(tab);
                    changed = true;
                    let _ = reply.send(Ok(Value::Null));
                }
                Ask::Live { client, tab } => {
                    if let Some(e) = self.crashed(tab) { let _ = reply.send(Err(e)); continue }
                    let ok = self.owns(&client, tab);
                    let _ = reply.send(if ok { Ok(Value::Bool(self.engine.as_ref().is_some_and(|e| e.is_live(tab)))) } else { Err(format!("tab {} isn't this agent's", tab.0)) });
                }
                Ask::Cdp { client, tab, method, params, mode } => {
                    if !self.owns(&client, tab) { let _ = reply.send(Err(format!("tab {} isn't this agent's", tab.0))); continue }
                    if let Some(e) = self.crashed(tab) { let _ = reply.send(Err(e)); continue }
                    if let Some(p) = self.agents.pages.get_mut(&tab) { p.used = Instant::now(); }
                    let Some(engine) = &self.engine else { let _ = reply.send(Err("Exo's engine isn't running".into())); continue };
                    // A pending navigation holds new input, but the old
                    // document can still receive its matching release.
                    let document = || if mode.cleanup() { engine.document_id(tab) } else { engine.interactive_document(tab) };
                    if !mode.permits(tab, method, document) {
                        let _ = reply.send(Err("the document changed or isn't ready for input; wait for it and snapshot again".into()));
                        continue;
                    }
                    // The answer's text goes back as it is: the run parses it on its own thread.
                    let done: Box<dyn FnOnce(Result<String, String>)> = Box::new(move |result| {
                        let _ = reply.send(result.map_err(cdp_error).map(Value::String));
                    });
                    if mode.cleanup() {
                        engine.cdp_release(tab, method, &params, done);
                    } else if engine.cdp(tab, method, &params, done) {
                        mode.dispatched(method);
                        if method == "Input.dispatchKeyEvent" && let CdpMode::Down(doc) = &mode
                            && let Some(page) = self.agents.pages.get_mut(&tab)
                        {
                            page.key_input = Arc::downgrade(&doc.0);
                        }
                    }
                }
                Ask::Tabs { client } => {
                    let mut list: Vec<Value> = self.agents.pages.iter().filter(|(_, p)| p.client == client)
                        .map(|(t, p)| json!({ "tab": t.0, "url": p.url, "title": p.title })).collect();
                    list.sort_by_key(|v| v["tab"].as_u64());
                    let _ = reply.send(Ok(Value::Array(list)));
                }
                Ask::Pair { name, closed } => {
                    if closed.load(Ordering::Acquire) { continue }
                    if self.agents.offers.contains_key(&name) {
                        let _ = reply.send(Err("another pairing is being saved; try again in a moment".into()));
                        continue;
                    }
                    // One question per name at a time; a second asker is told, not swapped in.
                    if self.agents.asks.iter().any(|a| a.name == name) {
                        let _ = reply.send(Err(format!("Exo is already asking the user about \"{name}\"")));
                        continue;
                    }
                    self.agents.next_ticket = self.agents.next_ticket.wrapping_add(1);
                    self.agents.asks.push(PairAsk { closed, ticket: self.agents.next_ticket, name, until: job.until, reply });
                    changed = true;
                }
                Ask::ConfirmPair { name, hash } => {
                    let result = self.confirm_pair(&name, &hash, &PairFiles::profile());
                    changed = true;
                    let _ = reply.send(result);
                }
                Ask::RunStarted { id, client, cancel } => { self.agents.runs.push(Run { id, client, tab: None, cancel }); changed = true; let _ = reply.send(Ok(Value::Null)); }
                Ask::RunAt { id, tab } => {
                    let result = match self.agents.runs.iter().find(|r| r.id == id) {
                        Some(run) if self.owns(&run.client, tab) && self.lets_in(&run.client, job.pairing.as_deref()) => {
                            if let Some(run) = self.agents.runs.iter_mut().find(|r| r.id == id) {
                                changed |= run.tab != Some(tab);
                                run.tab = Some(tab);
                            }
                            Ok(Value::Null)
                        }
                        _ => Err(format!("tab {} isn't this agent's", tab.0)),
                    };
                    let _ = reply.send(result);
                }
                Ask::RunEnded { id, unfinished } => {
                    // A lost input reply or a replacement document leaves
                    // an action unresolved. Retire only this agent's page,
                    // before another turn, without replaying either event.
                    let retired = if job.generation == self.agents.generation
                        && let Some(input) = unfinished && let Some(tab) = input.dispatched_tab()
                        && let Some(run) = self.agents.runs.iter().find(|r| r.id == id)
                        && run.tab == Some(tab) && (input.retired() || self.owns(&run.client, tab))
                    {
                        if !input.retired() { self.drop_agent_page(tab); }
                        true
                    } else { false };
                    self.agents.runs.retain(|r| r.id != id);
                    changed = true;
                    let _ = reply.send(Ok(Value::Bool(retired)));
                }
            }
        }
        changed
    }

    /// A page of the agent's own in the off-screen window: shown (so it lays out and runs as on
    /// screen) and muted.
    fn open_agent_page(&mut self, engine: &exo_webview::Engine, client: String, url: String) -> Option<TabId> {
        if !web_address(&url) { return None }
        if self.agents.host.is_none() { self.agents.host = make_host(); }
        let (host, _) = self.agents.host?;
        let window = make_page_window(host);
        if window == 0 { return None }
        let page = engine.create_tab(window, &url);
        engine.set_unattended(page);
        engine.set_visible(page, true);
        engine.set_muted(page, true);
        self.agents.pages.insert(page, AgentPage {
            client, url: run::short(&exo_url::without_userinfo(&url), 2048).into_owned(), title: String::new(),
            used: Instant::now(), window, crashed: false, key_input: Default::default(),
        });
        Some(page)
    }

    /// Closes an agent's page and everything kept for it; later events about it are dropped.
    fn drop_agent_page(&mut self, tab: TabId) {
        let Some(page) = self.agents.pages.remove(&tab) else { return };
        if let Some(e) = &self.engine { e.close_tab(tab); }
        destroy_window(page.window);
        self.agents.gone.insert(tab, Instant::now());
        run::forget_tab(tab);
        self.forget_watched(tab);
    }

    /// Closes every agent's page (their engine went away).
    pub fn drop_all_agent_pages(&mut self) {
        let pages: Vec<TabId> = self.agents.pages.keys().copied().collect();
        for p in pages { self.drop_agent_page(p); }
    }

    fn crashed(&self, tab: TabId) -> Option<String> {
        self.agents.pages.get(&tab).filter(|p| p.crashed).map(|_| format!("tab {} crashed; close it and open the page again", tab.0))
    }

    /// Agents are on and the call came in on this agent's current pairing.
    fn lets_in(&self, client: &str, pairing: Option<&str>) -> bool {
        let Some(hash) = pairing else { return false };
        self.settings.agents && !self.settings.unavailable && self.agent_listening()
            && !self.agents.revoked.contains(hash)
            && unique_pairing(&self.agents.paired.lock().unwrap_or_else(|e| e.into_inner()), client).is_some_and(|p| p.hash == hash)
    }

    /// A pairing change couldn't be written: agents go off (and stay off at the next start if
    /// the setting can be saved), so an old token can't come back.
    fn agents_off_after(&mut self, what: &str, e: std::io::Error) {
        self.agents.pairing_error = true;
        self.settings.agents = false;
        let kept = crate::settings::save(&self.settings);
        let tail = match kept { Ok(()) => "agents are off for now".to_string(), Err(s) => format!("agents are off until Exo restarts (settings not saved either: {s})") };
        self.say(format!("Couldn't save {what} ({e}); {tail}."));
    }

    fn owns(&self, client: &str, tab: TabId) -> bool { self.agents.pages.get(&tab).is_some_and(|p| p.client == client) }

    /// Takes an event about an agent's page; false when it is about some other page.
    pub fn agent_event(&mut self, event: &Event) -> bool {
        // An engine loss is shared with the shell and resets the whole engine.
        if matches!(event, Event::EngineLost { .. }) { return false }
        let Some(tab) = event.tab() else { return false };
        if self.agents.gone.contains_key(&tab) {
            // A closed page's last words: still refused, never handed to the user's tabs.
            match event {
                Event::Download { id, .. } => if let Some(e) = &self.engine { e.cancel_download(*id) },
                Event::Permission { request, .. } => if let Some(e) = &self.engine { e.answer_permission(*request, false, false) },
                _ => {}
            }
            return true;
        }
        let Some(page) = self.agents.pages.get_mut(&tab) else { return false };
        match event {
            Event::CreateFailed { .. } => self.drop_agent_page(tab),
            Event::Message { json, .. } if page.interrupted_key(tab, json) => self.drop_agent_page(tab),
            Event::Crashed { .. } => page.crashed = true,
            // Page-given text is kept short: `tabs` answers with every page's.
            Event::Url { url, .. } | Event::Navigated { url, .. } => page.url = run::short(&exo_url::without_userinfo(url), 2048).into_owned(),
            Event::Title { title, .. } => page.title = run::short(&exo_url::clean_title(title), 300).into_owned(),
            // Only an explicit action in a still-live document can create
            // another page. The child stays with this agent's own grant.
            Event::NewWindow { document, url, user_initiated: true, .. } if !page.crashed => {
                let client = page.client.clone();
                if let Some(engine) = self.engine.clone()
                    && engine.link_document(tab) == Some(*document)
                    && self.agents.pages.values().filter(|p| p.client == client).count() < MAX_PAGES
                    && web_address(url)
                {
                    self.open_agent_page(&engine, client, url.clone());
                }
            }
            // Agents don't download or get permissions (yet): refused at once.
            Event::Download { id, .. } => if let Some(e) = &self.engine { e.cancel_download(*id) },
            Event::Permission { request, .. } => if let Some(e) = &self.engine { e.answer_permission(*request, false, false) },
            Event::Thumbnail { png, .. } => self.agent_picture(tab, png),
            _ => {}
        }
        true
    }

    /// Answer only the request the button belonged to, even when the same
    /// name asks again or a previous request timed out while on screen.
    pub fn answer_pair(&mut self, ticket: u64, allow: bool) {
        if self.agents.asks.first().is_none_or(|a| a.ticket != ticket) { return }
        let ask = self.agents.asks.remove(0);
        let name = ask.name.as_str();
        if !ask.pending() || !self.settings.agents || !self.agent_listening() {
            let _ = ask.reply.send(Err("the pairing request expired".into()));
            return;
        }
        if !allow { let _ = ask.reply.send(Err(format!("the user said no to \"{name}\""))); return }
        let Some(token) = new_token() else { let _ = ask.reply.send(Err("no token could be made".into())); return };
        // Allow offers a new token. Only a client that actually received
        // and saved it can confirm. A lost reply leaves the old grant alone.
        let offer = PairOffer { hash: hash_token(&token), until: Instant::now() + Duration::from_secs(30) };
        if ask.reply.send(Ok(json!({ "offer": token }))).is_ok() {
            self.agents.offers.insert(ask.name, offer);
        }
    }

    fn confirm_pair(&mut self, name: &str, hash: &str, files: &PairFiles) -> Result<Value, String> {
        if !self.settings.agents || self.settings.unavailable || !self.agent_listening()
            || !self.agents.offers.get(name).is_some_and(|offer| offer.until > Instant::now()
                && pipe::same(offer.hash.as_bytes(), hash.as_bytes())) {
            return Err("the pairing offer is missing or expired; request pair again".into());
        }
        self.agents.offers.remove(name);
        let mut paired = self.agents.paired.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = paired.clone();
        next.retain(|p| p.name != name);
        next.push(Paired { name: name.to_string(), hash: hash.to_string(), added: crate::model::now_unix() });
        // Publish the replacement only after a complete atomic save. Until
        // then jobs and the Settings row still belong to the previous grant.
        if let Err(e) = files.save(&next) {
            drop(paired);
            self.say(format!("Couldn't save {name}'s pairing. Access is unchanged."));
            return Err(format!("Exo couldn't keep the pairing: {e}"));
        }
        self.agents.revoked.extend(paired.iter().filter(|p| p.name == name).map(|p| p.hash.clone()));
        *paired = next;
        drop(paired);
        self.end_agent(name);
        self.say(format!("{name} can use Exo now. Settings › Agents takes it back."));
        Ok(Value::Null)
    }

    fn queue_revocation(&mut self, name: &str, hashes: &[String]) {
        for hash in hashes {
            self.settings.pending_agent_revocations.insert(hash.clone(), name.to_string());
        }
    }

    /// Refresh the remembered pairings once, outside the view. They can be
    /// revoked even with the server disabled, without briefly enabling it.
    pub fn read_pairings(&mut self) -> bool {
        self.read_pairings_in(&crate::session::data_dir())
    }

    pub(crate) fn read_pairings_in(&mut self, dir: &std::path::Path) -> bool {
        let settings_file = dir.join("settings.json");
        let Ok(mut list) = PairFiles::at(dir).restore(&self.settings.pending_agent_revocations) else {
            self.agents.pairing_error = true;
            // Retry may just have recovered the settings file and merged
            // removals made while it was unreadable. Save that queue even
            // if the access store is still unavailable.
            if !self.settings.pending_agent_revocations.is_empty() {
                self.settings.agents = false;
                if let Err(e) = crate::settings::save_to(&settings_file, &self.settings) {
                    self.say(format!("Revocation isn’t saved. Retry before restarting Exo: {e}"));
                    return false;
                }
            }
            self.say("Couldn’t read agent access. Agents are paused. Retry in Settings › Agents.");
            return false;
        };
        if !self.settings.pending_agent_revocations.is_empty() {
            self.settings.pending_agent_revocations.clear();
            // The journal is already durable. Retrying an old entry is harmless.
            let _ = crate::settings::save_to(&settings_file, &self.settings);
        }
        list.retain(|p| !self.agents.revoked.contains(&p.hash));
        *self.agents.paired.lock().unwrap_or_else(|e| e.into_inner()) = list;
        self.agents.pairing_error = false;
        true
    }

    /// Bring the controls for the running agent straight into view.
    pub fn open_agent_settings(&mut self) {
        use crate::model::Panel;
        self.settings_section = crate::model::SettingsSection::Extensions;
        if self.panel != Some(Panel::Settings) { self.open_panel(Panel::Settings); }
        self.find = rune::TextEdit::new("Agents");
        self.focus_key = Some("panel-find");
    }

    /// Stop just this integration's work and release its off-screen pages.
    /// A row retained across a re-pairing cannot act on the replacement.
    pub fn close_agent_pages(&mut self, pairing: &Paired) {
        if self.lets_in(&pairing.name, Some(&pairing.hash)) { self.end_agent(&pairing.name); }
    }

    /// Forgets a paired agent: its token stops working and its pages close.
    pub fn unpair(&mut self, pairing: &Paired) {
        if let Err(e) = self.unpair_with(pairing, &PairFiles::profile()) { self.agents_off_after("the change", e); }
    }

    fn unpair_with(&mut self, pairing: &Paired, files: &PairFiles) -> std::io::Result<()> {
        let name = pairing.name.as_str();
        let mut paired = self.agents.paired.lock().unwrap_or_else(|e| e.into_inner());
        if !paired.iter().any(|p| p.name == name && p.hash == pairing.hash) { return Ok(()) }
        // The row identifies an exact grant. If an offline reread fails,
        // retain the cache and journal the revocation without overwriting
        // an unreadable file with a stale or empty list.
        let mut readable = true;
        if self.agents.serving.is_none() {
            match files.load() {
                Ok(list) => {
                    *paired = list;
                    if !paired.iter().any(|p| p.name == name && p.hash == pairing.hash) { return Ok(()) }
                }
                Err(_) => readable = false,
            }
        }
        let gone: Vec<String> = paired.iter().filter(|p| p.name == name).map(|p| p.hash.clone()).collect();
        paired.retain(|p| p.name != name);
        let saved = if readable && files.save(&paired).is_ok() { Ok(()) } else { files.keep_revoked(&gone) };
        drop(paired);
        if saved.is_err() { self.queue_revocation(name, &gone); }
        self.agents.revoked.extend(gone);
        self.agents.offers.remove(name);
        self.agents.asks.retain(|a| a.name != name);
        self.end_agent(name);
        saved
    }

    /// Stops an agent's runs and closes its pages.
    fn end_agent(&mut self, name: &str) {
        for r in self.agents.runs.iter().filter(|r| r.client == name) { r.cancel.store(true, Ordering::SeqCst); }
        let pages: Vec<TabId> = self.agents.pages.iter().filter(|(_, p)| p.client == name).map(|(t, _)| *t).collect();
        for t in pages { self.drop_agent_page(t); }
    }

    /// Stops every run going on (the island's Stop).
    pub fn stop_agent_runs(&mut self) {
        for r in &self.agents.runs { r.cancel.store(true, Ordering::SeqCst); }
    }

    /// Agents the user let in, for Settings.
    pub fn paired_agents(&self) -> Vec<Paired> {
        let list = self.agents.paired.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut seen = HashSet::new();
        list.into_iter().filter(|p| !self.agents.revoked.contains(&p.hash) && seen.insert(p.name.clone())).collect()
    }

    pub fn needs_repair(&self, name: &str) -> bool {
        unique_pairing(&self.agents.paired.lock().unwrap_or_else(|e| e.into_inner()), name).is_none()
    }

    /// The newest run's agent, the host of its page, and how many runs are going, for the island.
    pub fn agent_run_label(&self) -> Option<(String, String, usize)> {
        let run = self.agents.runs.last()?;
        let host = run.tab.and_then(|t| self.agents.pages.get(&t)).map(|p| crate::urls::host_label(&p.url)).unwrap_or_default();
        Some((run.client.clone(), host, self.agents.runs.len()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        let mut s = State::from_session(None, Default::default());
        s.settings.agents = true;
        s.agents.serving = Some(pipe::Listener::test(Ok(())));
        s
    }

    #[test]
    fn paused_revocation_survives_an_unreadable_access_list_without_losing_other_grants() {
        let scratch = std::env::temp_dir().join(format!("exo-agent-access-{}-{}", std::process::id(), new_token().unwrap()));
        std::fs::create_dir(&scratch).unwrap();
        let files = PairFiles::at(&scratch);
        let mut s = state();
        s.settings.agents = false;
        s.agents.serving = None;
        assert!(files.load().unwrap().is_empty());
        let a = Paired { name: "Test".into(), hash: hash_token("old"), added: 1 };
        let b = Paired { name: "Other".into(), hash: hash_token("other"), added: 2 };
        files.save(&[a.clone(), b.clone()]).unwrap();
        *s.agents.paired.lock().unwrap() = files.load().unwrap();
        let stored = std::fs::read(&files.list).unwrap();
        std::fs::write(&files.list, b"broken").unwrap();
        assert!(files.load().is_err());
        s.unpair_with(&a, &files).unwrap();
        assert_eq!(std::fs::read(&files.list).unwrap(), b"broken");
        assert!(s.agents.revoked.contains(&a.hash));
        assert_eq!(s.paired_agents().len(), 1);
        std::fs::write(&files.list, stored).unwrap();
        let list = files.load().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Other");
        // The revocation file unreadable must not make an old grant valid.
        std::fs::write(&files.revoked, [0xff]).unwrap();
        assert!(files.load().is_err());
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn a_damaged_journal_never_joins_two_hashes_or_grants_access() {
        let dir = std::env::temp_dir().join(format!("exo-agent-journal-{}", new_token().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let files = PairFiles::at(&dir);
        let a = hash_token("one");
        let b = hash_token("two");
        for invalid in ["", &a[..63], &format!("{a}{b}"), &" ".repeat(64), &"x".repeat(64)] {
            std::fs::write(&files.revoked, invalid).unwrap();
            assert!(files.load().is_err());
            assert!(files.keep_revoked(std::slice::from_ref(&b)).is_err());
        }
        std::fs::write(&files.revoked, &a).unwrap(); // complete record, missing newline
        files.keep_revoked(std::slice::from_ref(&b)).unwrap();
        let revoked = files.revocations().unwrap();
        assert_eq!(revoked.len(), 2);
        assert!(revoked.contains(&a) && revoked.contains(&b));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_revocation_blocks_restart_until_it_can_be_saved() {
        let dir = std::env::temp_dir().join(format!("exo-agent-retry-{}", new_token().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let files = PairFiles::at(&dir);
        let a = Paired { name: "Test".into(), hash: hash_token("first"), added: 1 };
        files.save(std::slice::from_ref(&a)).unwrap();
        let mut s = state();
        s.agents.serving = None;
        s.agents.paired.lock().unwrap().push(a.clone());
        // Local test directories deny both replacements, with the old list intact.
        std::fs::create_dir(files.list.with_added_extension("new")).unwrap();
        std::fs::create_dir(files.revoked.with_added_extension("new")).unwrap();
        assert!(s.unpair_with(&a, &files).is_err());
        assert!(s.agents.revoked.contains(&a.hash));
        assert_eq!(s.settings.pending_agent_revocations[&a.hash], "Test");
        let settings: crate::settings::Settings = serde_json::from_str(&serde_json::to_string(&s.settings).unwrap()).unwrap();
        assert!(files.restore(&settings.pending_agent_revocations).is_err());
        std::fs::remove_dir(files.revoked.with_added_extension("new")).unwrap();
        assert!(files.restore(&settings.pending_agent_revocations).unwrap().is_empty());
        assert!(files.load().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retrying_settings_saves_offline_revocations_even_if_the_journal_is_still_locked() {
        let dir = std::env::temp_dir().join(format!("exo-agent-recover-{}", new_token().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let files = PairFiles::at(&dir);
        let settings = dir.join("settings.json");
        let grant = Paired { name: "Editor".into(), hash: hash_token("paused"), added: 1 };
        let other = Paired { name: "Other".into(), hash: hash_token("other"), added: 2 };
        files.save(&[grant.clone(), other.clone()]).unwrap();
        let mut s = state();
        s.agents.serving = None;
        s.settings.unavailable = true;
        s.settings.agents = false;
        assert!(s.read_pairings_in(&dir));
        std::fs::create_dir(files.list.with_added_extension("new")).unwrap();
        std::fs::create_dir(files.revoked.with_added_extension("new")).unwrap();
        assert!(s.unpair_with(&grant, &files).is_err());

        let mut restored = crate::settings::Settings { agents: true, ..Default::default() };
        restored.pending_agent_revocations.insert(hash_token("prior"), "Prior".into());
        crate::settings::save_to(&settings, &restored).unwrap();
        std::fs::create_dir(settings.with_extension("json.tmp")).unwrap();
        s.restore_settings(restored, &dir);
        assert!(s.notice.as_ref().unwrap().0.contains("isn’t saved"));
        assert!(!s.settings.agents);
        std::fs::remove_dir(settings.with_extension("json.tmp")).unwrap();
        assert!(!s.read_pairings_in(&dir));
        let disk = serde_json::from_slice::<crate::settings::Settings>(&std::fs::read(&settings).unwrap()).unwrap();
        assert!(!disk.agents);
        assert_eq!(disk.pending_agent_revocations.len(), 2);
        assert_eq!(disk.pending_agent_revocations[&grant.hash], "Editor");

        std::fs::remove_dir(files.revoked.with_added_extension("new")).unwrap();
        let mut restarted = State::from_session(None, disk);
        assert!(restarted.read_pairings_in(&dir));
        assert!(restarted.settings.pending_agent_revocations.is_empty());
        assert_eq!(restarted.paired_agents().len(), 1);
        assert_eq!(restarted.paired_agents()[0].hash, other.hash);
        assert_eq!(files.revocations().unwrap().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_legacy_grants_with_one_label_must_pair_again() {
        let mut s = state();
        let mut list = s.agents.paired.lock().unwrap();
        for (i, name) in ["Café Agent", "Cafe\u{301}\u{a0}Agent"].into_iter().enumerate() {
            list.push(Paired { name: exo_agent::canonical_name(name), hash: format!("hash-{i}"), added: i as i64 });
        }
        drop(list);
        assert_eq!(s.paired_agents().len(), 1);
        assert!(!s.lets_in("Café Agent", Some("hash-0")));
        assert!(!s.lets_in("Café Agent", Some("hash-1")));
        assert!(s.needs_repair("Café Agent"));
        s.agents.paired.lock().unwrap().remove(0);
        assert!(s.lets_in("Café Agent", Some("hash-1")));
        s.settings.agents = false;
        assert!(!s.lets_in("Café Agent", Some("hash-1")));
    }

    #[test]
    fn unavailable_engine_does_not_offer_access_or_discard_saved_grants() {
        let mut s = state();
        s.agents.serving = None;
        s.agents.paired.lock().unwrap().push(Paired { name: "Offline".into(), hash: hash_token("test"), added: 1 });
        s.apply(Event::EngineFailed { error: "environment unavailable".to_string() });
        s.tend_agent_server();
        assert!(!s.regular_engine_ready());
        assert!(s.agents.serving.is_none());
        assert_eq!(s.paired_agents()[0].name, "Offline");
    }

    #[test]
    fn a_stale_pair_button_cannot_authorize_a_fresh_or_expired_request() {
        let mut s = state();
        let (reply, rx) = mpsc::channel();
        s.agents.asks.push(PairAsk { closed: Default::default(), ticket: 2, name: "Test".into(), until: Instant::now() + PAIR_WAIT, reply });
        s.answer_pair(1, true);
        assert!(rx.try_recv().is_err());
        assert_eq!(s.agents.asks.len(), 1);
        s.agents.asks[0].until = Instant::now();
        s.answer_pair(2, true);
        assert!(rx.try_recv().unwrap().unwrap_err().contains("expired"));
        assert!(s.paired_agents().is_empty());
    }

    #[test]
    fn only_a_delivered_and_confirmed_offer_can_replace_an_agent() {
        let dir = std::env::temp_dir().join(format!("exo-confirm-{}", new_token().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let files = PairFiles::at(&dir);
        let mut s = state();
        let old = Paired { name: "Editor".into(), hash: hash_token("old"), added: 1 };
        s.agents.paired.lock().unwrap().push(old.clone());
        files.save(&s.paired_agents()).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        s.agents.runs.push(Run { id: 13, client: old.name.clone(), tab: None, cancel: cancel.clone() });
        let request = |s: &mut State| {
            let (reply, rx) = mpsc::channel();
            s.agents.asks.push(PairAsk { closed: Default::default(), ticket: 3, name: old.name.clone(), until: Instant::now() + PAIR_WAIT, reply });
            rx
        };
        let approve = |s: &mut State| {
            let rx = request(s);
            s.answer_pair(3, true);
            hash_token(rx.recv().unwrap().unwrap()["offer"].as_str().unwrap())
        };

        drop(request(&mut s));
        s.answer_pair(3, true);
        assert!(s.agents.offers.is_empty());
        let lost = approve(&mut s);
        assert!(s.confirm_pair("Editor", "wrong", &files).is_err());
        assert!(s.confirm_pair("Other", &lost, &files).is_err());
        assert!(s.lets_in("Editor", Some(&old.hash)));
        assert!(!s.lets_in("Editor", Some(&lost)));
        assert_eq!(files.load().unwrap()[0].hash, old.hash);
        s.agents.offers.get_mut("Editor").unwrap().until = Instant::now();
        assert!(s.tend_agents());
        assert!(s.confirm_pair("Editor", &lost, &files).is_err());

        let failed = approve(&mut s);
        assert!(s.confirm_pair("Editor", &failed, &PairFiles::at(&dir.join("missing"))).is_err());
        assert!(s.lets_in("Editor", Some(&old.hash)));
        assert!(!cancel.load(Ordering::Acquire));
        let hash = approve(&mut s);
        assert!(s.confirm_pair("Editor", &hash, &files).is_ok());
        assert!(cancel.load(Ordering::Acquire));
        assert!(!s.lets_in("Editor", Some(&old.hash)));
        assert!(s.lets_in("Editor", Some(&hash)));
        assert!(s.confirm_pair("Editor", &hash, &files).is_err());
        assert_eq!(files.load().unwrap()[0].hash, hash);

        let after_revoke = approve(&mut s);
        s.unpair_with(&s.paired_agents()[0], &files).unwrap();
        assert!(s.confirm_pair("Editor", &after_revoke, &files).is_err());
        assert!(files.load().unwrap().is_empty());
        let after_restart = approve(&mut s);
        s.finish_agent_server();
        assert!(s.confirm_pair("Editor", &after_restart, &files).is_err());
        assert!(s.paired_agents().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stop_and_close_targets_only_the_current_pairing_and_retains_access() {
        let mut s = state();
        let paired = Paired { name: "Test".into(), hash: "current".into(), added: 0 };
        s.agents.paired.lock().unwrap().push(paired.clone());
        let run = |id, name: &str| Run { id, client: name.into(), tab: None, cancel: Arc::new(AtomicBool::new(false)) };
        s.agents.runs.extend([run(1, "Test"), run(2, "Other")]);
        s.close_agent_pages(&Paired { hash: "old".into(), ..paired.clone() });
        assert!(!s.agents.runs[0].cancel.load(Ordering::SeqCst));
        s.close_agent_pages(&paired);
        assert!(s.agents.runs[0].cancel.load(Ordering::SeqCst));
        assert!(!s.agents.runs[1].cancel.load(Ordering::SeqCst));
        assert!(s.lets_in("Test", Some("current")));
        s.open_agent_settings();
        s.open_agent_settings();
        assert_eq!(s.panel, Some(crate::model::Panel::Settings));
        assert_eq!(s.find.text, "Agents");
    }

    #[test]
    fn native_input_must_stay_with_the_inspected_interactive_document() {
        let doc = InputDocument::default();
        let tab = TabId(7);
        let input = "Input.dispatchMouseEvent";
        let inspect = "Runtime.evaluate";
        assert!(!CdpMode::Action.permits(tab, input, || Some(10)));
        assert!(!doc.action().permits(tab, input, || Some(10)));
        assert!(!doc.read().permits(tab, inspect, || None));
        assert!(!doc.read().permits(tab, inspect, || Some(0)));
        assert!(doc.action().permits(tab, inspect, || Some(11)));
        assert!(doc.read().permits(tab, inspect, || Some(11)));
        assert!(!doc.read().permits(tab, input, || Some(11)));
        assert!(!doc.action().permits(tab, "Input.dispatchKeyEvent", || Some(11)));
        assert!(doc.action().permits(tab, input, || Some(11)));
        assert!(!doc.action().permits(tab, input, || None)); // navigation pending
        assert!(!doc.action().permits(TabId(8), input, || Some(11)));
        assert!(!doc.action().permits(tab, input, || Some(12)));
        // A repeated evaluation cannot rebind a click, fill or key.
        assert!(!doc.action().permits(tab, inspect, || Some(12)));
        assert!(!CdpMode::ReleaseObject.permits(tab, input, || None));
        let next = InputDocument::default();
        assert!(next.read().permits(tab, inspect, || Some(12)));
        assert!(next.action().permits(tab, input, || Some(12)));
    }

    #[test]
    fn a_replacement_and_its_cleanup_are_bound_to_the_checked_document() {
        let tab = TabId(19);
        let doc = InputDocument::default();
        let insert = CdpMode::Insert(doc.clone());
        let finish = CdpMode::Finish(doc.clone());
        assert!(finish.cleanup() && !insert.cleanup());
        assert!(!finish.permits(tab, "Runtime.evaluate", || Some(4)));
        assert!(!insert.permits(tab, "Input.insertText", || Some(4)));
        assert!(doc.read().permits(tab, "Runtime.evaluate", || Some(4)));
        assert!(!doc.action().permits(tab, "Input.insertText", || Some(4)));
        assert!(insert.permits(tab, "Input.insertText", || Some(4)));
        assert!(!finish.permits(tab, "Input.insertText", || Some(4)));
        assert!(!insert.permits(tab, "Input.insertText", || Some(5)));
        assert!(doc.dispatched_tab().is_none());
        insert.dispatched("Input.insertText");
        assert_eq!(doc.dispatched_tab(), Some(tab));
        assert!(!insert.permits(tab, "Input.insertText", || Some(4)));
        assert!(!CdpMode::Up(doc).permits(tab, "Input.insertText", || Some(4)));
        assert!(finish.permits(tab, "Runtime.evaluate", || Some(4)));
        assert!(!finish.permits(tab, "Runtime.evaluate", || Some(5)));
        assert!(!finish.permits(TabId(20), "Runtime.evaluate", || Some(4)));
    }

    #[test]
    fn release_bypasses_stop_but_cannot_reach_a_new_document() {
        let tab = TabId(9);
        let method = "Input.dispatchKeyEvent";
        let doc = InputDocument::default();
        let down = CdpMode::Down(doc.clone());
        let up = CdpMode::Up(doc.clone());
        assert!(!down.cleanup() && up.cleanup());
        assert!(!down.permits(tab, method, || Some(7)));
        assert!(doc.read().permits(tab, "Runtime.evaluate", || Some(7)));
        assert!(!up.permits(tab, method, || Some(7)));
        assert!(!down.permits(tab, method, || None));
        assert!(doc.dispatched_tab().is_none());
        assert!(down.permits(tab, method, || Some(7)));
        // A clear can still refuse the method before WebView2 accepts it.
        assert!(doc.dispatched_tab().is_none());
        assert!(!up.permits(tab, method, || Some(7)));
        down.dispatched(method);
        assert!(!down.permits(tab, method, || Some(7)));
        assert_eq!(doc.dispatched_tab(), Some(tab));
        assert!(!up.permits(tab, method, || Some(8)));
        assert!(!up.permits(tab, method, || None));
        assert!(!up.permits(tab, "Input.dispatchMouseEvent", || Some(7)));
        assert!(!doc.release_started());
        assert!(up.permits(tab, method, || Some(7)));
        assert!(doc.release_started());
        assert!(!up.permits(tab, method, || Some(7)));
        assert!(!CdpMode::ReleaseObject.permits(tab, method, || Some(7)));
    }

    #[test]
    fn a_stalled_key_can_only_retire_its_own_dispatched_page() {
        let mut s = state();
        let tab = TabId(15);
        let peer = TabId(16);
        let doc = InputDocument::default();
        doc.0.abort_key.set("once".into()).unwrap();
        assert!(doc.read().permits(tab, "Runtime.evaluate", || Some(2)));
        for id in [tab, peer] {
            s.agents.pages.insert(id, AgentPage { client: "Test".into(), url: String::new(), title: String::new(),
                used: Instant::now(), window: 0, crashed: false, key_input: Arc::downgrade(&doc.0) });
        }
        let signal = |tab, key| Event::Message { tab, json: format!("\"exo-abort-key:{key}\"") };
        assert!(s.agent_event(&signal(tab, "once"))); // before dispatch
        let down = CdpMode::Down(doc.clone());
        assert!(down.permits(tab, "Input.dispatchKeyEvent", || Some(2)));
        down.dispatched("Input.dispatchKeyEvent");
        assert!(s.agent_event(&signal(tab, "previous")));
        assert!(s.agent_event(&signal(peer, "once")));
        assert!(!doc.retired() && s.agents.pages.len() == 2);
        assert!(s.agent_event(&signal(tab, "once")));
        assert!(doc.retired() && !s.agents.pages.contains_key(&tab));
        assert!(s.agents.pages.contains_key(&peer));
        assert!(!CdpMode::Up(doc.clone()).permits(tab, "Input.dispatchKeyEvent", || Some(2)));
        // No WebView2 callback is needed to end the wait or explain why the page disappeared.
        let (_held, rx) = mpsc::channel();
        let end = Instant::now() + Duration::from_secs(1);
        assert_eq!(wait_for_reply(rx, end, None, &AtomicBool::new(false), Some(&doc)).unwrap_err(), "keyboard routing interrupted");
        s.agents.runs.push(Run { id: 24, client: "Test".into(), tab: Some(tab), cancel: Default::default() });
        let (reply, result) = mpsc::channel();
        s.agents.jobs.lock().unwrap().push_back(Job {
            ask: Ask::RunEnded { id: 24, unfinished: Some(doc) }, reply, until: Instant::now(),
            cancel: None, pairing: None, generation: s.agents.generation,
        });
        assert!(s.tend_agents());
        assert_eq!(result.try_recv().unwrap().unwrap(), true);
        assert!(s.agents.pages.contains_key(&peer) && s.agents.runs.is_empty());
    }

    #[test]
    fn a_lost_button_reply_retires_only_the_dispatched_page_before_the_next_run() {
        for sent in [false, true] {
            let mut s = state();
            let tab = TabId(12);
            let doc = InputDocument::default();
            assert!(doc.action().permits(tab, "Runtime.evaluate", || Some(58)));
            let cancel = Arc::new(AtomicBool::new(true));
            s.agents.runs.push(Run { id: 17, client: "Test".into(), tab: Some(tab), cancel: cancel.clone() });
            for id in [tab, TabId(13)] {
                s.agents.pages.insert(id, AgentPage { client: "Test".into(), url: String::new(), title: String::new(),
                    used: Instant::now(), window: 0, crashed: false, key_input: Default::default() });
            }
            let (reply, result) = mpsc::channel();
            s.agents.jobs.lock().unwrap().push_back(Job {
                ask: Ask::RunEnded { id: 17, unfinished: Some(doc.clone()) }, reply, until: Instant::now(),
                cancel: Some(cancel), pairing: None, generation: s.agents.generation,
            });
            // The run can time out just as the UI accepts the down event.
            let down = CdpMode::Down(doc);
            assert!(down.permits(tab, "Input.dispatchMouseEvent", || Some(58)));
            if sent { down.dispatched("Input.dispatchMouseEvent"); }
            assert!(s.tend_agents());
            assert_eq!(result.try_recv().unwrap().unwrap(), sent);
            assert_eq!(s.agents.pages.contains_key(&tab), !sent);
            assert!(s.agents.pages.contains_key(&TabId(13)));
            assert!(s.agents.runs.is_empty());
        }
    }

    #[test]
    fn stop_interrupts_an_unanswered_renderer_request_but_finishes_input_and_bookkeeping() {
        let jobs = Arc::new(Mutex::new(VecDeque::<Job>::new()));
        let cancel = Arc::new(AtomicBool::new(false));
        let waiting = jobs.clone();
        let stop = cancel.clone();
        let wake = Arc::new(move || {
            let jobs = waiting.lock().unwrap();
            let job = jobs.back().unwrap();
            stop.store(true, Ordering::SeqCst);
            // A read that hangs stays queued here with its sender alive.
            if matches!(&job.ask, Ask::Cdp { mode: CdpMode::Read | CdpMode::Inspect(_), .. }) { return }
            job.reply.send(Ok(json!("done"))).unwrap();
        });
        let queue = Queue { jobs, wake, pairing: None, generation: 0, shutdown: Default::default() };
        let call = |method: &'static str, mode| Ask::Cdp {
            client: "Test".into(), tab: TabId(3), method, params: String::new(), mode,
        };
        let timeout = Duration::from_secs(2);
        for mode in [CdpMode::Read, InputDocument::default().read()] {
            cancel.store(false, Ordering::SeqCst);
            let stopped = queue.ask_for(call("Runtime.evaluate", mode), timeout, Some(cancel.clone()));
            assert_eq!(stopped.unwrap_err(), "stopped by the user");
        }
        for method in ["Input.dispatchKeyEvent", "Input.dispatchMouseEvent", "Input.insertText", "Page.navigate", "Runtime.evaluate"] {
            cancel.store(false, Ordering::SeqCst);
            assert_eq!(queue.ask_for(call(method, CdpMode::Action), timeout, Some(cancel.clone())).unwrap(), "done");
            if method.starts_with("Input.dispatch") {
                assert_eq!(queue.ask(call(method, CdpMode::Up(InputDocument::default())), timeout).unwrap(), "done");
            }
        }
        assert_eq!(queue.ask(Ask::RunEnded { id: 1, unfinished: None }, timeout).unwrap(), "done");
        let (_tx, rx) = mpsc::channel();
        assert_eq!(wait_for_reply(rx, Instant::now(), None, &queue.shutdown, None).unwrap_err(), "Exo didn't answer in time");
    }

    #[test]
    fn a_lost_start_reply_clears_only_its_own_working_indicator() {
        let mut s = state();
        let jobs = s.agents.jobs.clone();
        let recorded = Arc::new(Mutex::new(None));
        let started = recorded.clone();
        let wake = Arc::new(move || {
            let mut jobs = jobs.lock().unwrap();
            if matches!(jobs.front().map(|j| &j.ask), Some(Ask::RunStarted { .. })) {
                // Register the run but lose its reply just like a timeout.
                let job = jobs.pop_front().unwrap();
                if let Ask::RunStarted { id, client, cancel } = job.ask {
                    *started.lock().unwrap() = Some(Run { id, client, tab: None, cancel });
                }
            }
        });
        let queue = Queue { jobs: s.agents.jobs.clone(), wake, pairing: None, generation: 0, shutdown: Default::default() };
        let reply = run::run(&queue, "Lost", &json!([]));
        assert_eq!(reply["ok"], false);
        s.agents.runs.push(recorded.lock().unwrap().take().unwrap());
        s.agents.runs.push(Run { id: u64::MAX, client: "Other".into(), tab: None, cancel: Default::default() });
        assert!(s.tend_agents());
        assert_eq!(s.agents.runs.len(), 1);
        assert_eq!(s.agents.runs[0].client, "Other");
    }

    #[test]
    fn switching_off_interrupts_a_lost_action_or_release_reply() {
        for mode in [CdpMode::Action, CdpMode::Down(InputDocument::default()), CdpMode::Up(InputDocument::default())] {
            let jobs = Arc::new(Mutex::new(VecDeque::<Job>::new()));
            let shutdown = Arc::new(AtomicBool::new(false));
            let (posted, pending) = mpsc::channel();
            let wake = Arc::new(move || { posted.send(()).unwrap(); });
            let queue = Queue { jobs: jobs.clone(), wake, pairing: None, generation: 0, shutdown: shutdown.clone() };
            let (finished, result) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let request = Ask::Cdp { client: "Test".into(), tab: TabId(1), method: "Input.dispatchKeyEvent", params: String::new(), mode };
                let _ = finished.send(queue.ask(request, Duration::from_secs(20)));
            });
            pending.recv_timeout(Duration::from_secs(2)).unwrap();
            // Keep the sender alive as an unresponsive renderer would.
            assert!(result.recv_timeout(Duration::from_millis(80)).is_err());
            shutdown.store(true, Ordering::Release);
            assert_eq!(result.recv_timeout(Duration::from_secs(2)).unwrap().unwrap_err(), "agents are off in Exo");
            assert_eq!(jobs.lock().unwrap().len(), 1);
            worker.join().unwrap();
        }
    }

    #[test]
    fn listener_and_idle_page_changes_refresh_settings_once() {
        let mut s = state();
        let page = |used| AgentPage { client: "Test".into(), url: "https://example.test/".into(),
            title: String::new(), used, window: 0, crashed: false, key_input: Default::default() };
        assert_eq!(s.agent_due(), None);
        s.agents.pages.insert(TabId(3), page(Instant::now() - IDLE_PAGE - Duration::from_secs(1)));
        s.agents.pages.insert(TabId(4), page(Instant::now()));
        assert_eq!(s.agent_due(), Some(Duration::ZERO));
        assert!(s.tend_agents());
        assert!(s.agent_due().unwrap() > PAIR_WAIT);
        assert_eq!(s.agents.pages.len(), 1);
        assert!(!s.tend_agents());

        let (reply, rx) = mpsc::channel();
        s.agents.asks.push(PairAsk { closed: Default::default(), ticket: 1, name: "Test".into(), until: Instant::now() + PAIR_WAIT, reply });
        assert!(s.agent_due().unwrap() <= PAIR_WAIT);
        let cancel = Arc::new(AtomicBool::new(false));
        s.agents.runs.push(Run { id: 17, client: "Test".into(), tab: None, cancel: cancel.clone() });
        s.agents.serving = Some(pipe::Listener::test(Err("unavailable")));
        assert!(s.tend_agent_server());
        assert_eq!(s.agent_due(), None);
        assert!(s.agents.pages.is_empty() && s.agents.asks.is_empty());
        assert!(cancel.load(Ordering::Acquire));
        assert!(s.agents.runs.is_empty());
        assert!(rx.try_recv().unwrap().is_err());
        assert!(!s.tend_agent_server());
    }

    #[test]
    fn status_cannot_name_another_agents_page_and_skips_repeated_updates() {
        let mut s = state();
        s.agents.paired.lock().unwrap().push(Paired { name: "Test".into(), hash: "known".into(), added: 0 });
        s.agents.runs.push(Run { id: 6, client: "Test".into(), tab: None, cancel: Arc::new(AtomicBool::new(false)) });
        let page = |name: &str| AgentPage { client: name.into(), url: "https://example.test/".into(), title: String::new(),
            used: Instant::now(), window: 0, crashed: false, key_input: Default::default() };
        s.agents.pages.insert(TabId(3), page("Test"));
        s.agents.pages.insert(TabId(4), page("Other"));
        let update = |s: &mut State, tab, hash: &str| {
            let (reply, rx) = mpsc::channel();
            s.agents.jobs.lock().unwrap().push_back(Job {
                ask: Ask::RunAt { id: 6, tab: TabId(tab) }, reply, until: Instant::now() + PAIR_WAIT,
                cancel: None, pairing: Some(hash.into()), generation: s.agents.generation,
            });
            (s.tend_agents(), rx.try_recv().unwrap().is_ok())
        };
        assert_eq!(update(&mut s, 4, "known"), (false, false));
        assert_eq!(update(&mut s, 3, "expired"), (false, false));
        assert!(s.agents.runs[0].tab.is_none());
        assert_eq!(update(&mut s, 3, "known"), (true, true));
        assert_eq!(update(&mut s, 3, "known"), (false, true));
        assert_eq!(s.agents.runs[0].tab, Some(TabId(3)));
    }
}
