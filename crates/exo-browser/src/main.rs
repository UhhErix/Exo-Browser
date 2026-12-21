//! Exo Browser: a small, quiet browser for Windows. Rune draws the window; each tab's page is a
//! WebView2 child hosted in a Rune `NativeView`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod address;
mod agent;
mod clock;
mod history;
mod icons;
mod importer;
mod intro;
mod keys;
mod menus;
mod model;
mod palette;
mod panels;
mod platform;
mod preview;
mod session;
mod settings;
mod shortcuts;
mod shield;
mod start;
mod update;
mod urls;
mod view;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exo_webview::{Engine, EngineConfig, Event};
use keys::Shortcut;
use model::{Panel, State};
use rune::{AppSpec, KeyEvent, LaunchArgs, Tx, Waker};

/// Session writes wait this long after a change, so a burst of title updates is one write.
const SAVE_AFTER: Duration = Duration::from_millis(1200);

thread_local! {
    static WAKER: std::cell::RefCell<Option<Waker>> = const { std::cell::RefCell::new(None) };
}

/// Shield disk payload read on a background thread during `init()` while Rune creates the GPU & window.
static PRELOAD_SHIELD: std::sync::Mutex<Option<std::thread::JoinHandle<exo_shield::Preload>>> =
    std::sync::Mutex::new(None);

/// Wakes the UI thread from anywhere, once the window is up.
pub fn waker() -> Option<Waker> { WAKER.with(|w| w.borrow().clone()) }

/// The one timer poll keeps: each poll asks again for what is still due, so only the earliest
/// matters (Rune replaces the deadline kept under this key).
const POLL_WAKE: rune::WakeKey = rune::WakeKey::new(0x6578_6f77);

/// Notes a wake wanted after `after`, keeping the earliest.
fn wake_later(next: &mut Option<Duration>, after: Duration) {
    *next = Some(next.map_or(after, |n| n.min(after)));
}

/// Writes the session now (closing, relaunching).
pub fn save_now(s: &mut State) {
    s.dirty = None;
    if let Err(e) = session::save(&s.to_session()) { eprintln!("exo-browser: session not saved: {e}"); }
}

/// Installs the waiting update now: the session is written first, then Setup closes Exo Browser
/// and opens the new version in its place.
pub fn install_update_now(s: &mut State) {
    save_now(s);
    if !update::install_now(platform::own_window()) { s.say("The update couldn't start now. It installs when you close Exo Browser."); }
}

/// Starts the engine for the profile's pages: at launch, and again when its browser process
/// went away (see `State::engine_lost`).
pub fn start_engine(s: &mut State) {
    let Some(sink) = s.sink.clone() else { return };
    let config = EngineConfig {
        user_data_dir: session::data_dir().join("Engine"), profile: "Default".into(), private: false,
        extra_args: None, extensions: s.settings.extensions.clone(),
    };
    let filter = s.shield.clone().map(|b| Rc::new(shield::Filter(b)) as Rc<dyn exo_webview::RequestFilter>);
    let engine = Engine::new(config, sink, filter);
    engine.set_background([0, 0, 0, 255]);
    s.apply_download_folder();
    engine.set_download_folder(s.download_dir.clone());
    engine.add_start_script(exo_scripts::LOOK_JS);
    // A video keeps playing in a small window when its tab is left (unless turned off).
    engine.add_start_script(exo_scripts::AUTO_PIP_JS);
    engine.add_start_script(exo_scripts::KEYS_JS);
    engine.add_start_script(&exo_scripts::auto_pip_flag_js(s.settings.float_video_on_leave));
    // A clear asked for and not done yet (a quit, or the last engine going away, cut it short):
    // asked again before any page of this engine can load.
    // A clear owed from before is asked again; one done whose count wasn't written yet tries that.
    if let Some(since) = importer::clear_at_start(&session::data_dir()) { engine.clear_browsing_data(since.map(|t| t as f64)); }
    s.engine = Some(Rc::new(engine));
}

fn setup(s: &mut State, waker: Waker) {
    WAKER.with(|w| *w.borrow_mut() = Some(waker.clone()));
    let wake = waker.clone();
    exo_webview::download::set_waker(move || wake());
    s.settings.shortcuts.install();
    s.read_pairings();
    if let Err(e) = exo_webview::init_ui_thread() { s.engine_error = Some(e); return }
    s.engine_version = exo_webview::runtime_version().unwrap_or_else(|| "not installed".into());
    let inbox = s.inbox.clone();
    let wake: Arc<dyn Fn() + Send + Sync> = waker;
    let sink: exo_webview::Sink = Rc::new(move |event| {
        inbox.borrow_mut().push_back(event);
        wake();
    });
    s.sink = Some(sink.clone());
    // Passwords an import left waiting go into the engine's store before it opens it.
    match importer::apply_pending_logins(&session::data_dir(), &session::data_dir().join("Engine"), "Default") {
        importer::PendingLogins::None => {}
        importer::PendingLogins::Added(n) => s.say(format!("{n} imported passwords are ready.")),
        // A new profile: the store appears once a page loads, and a restart then brings them in.
        importer::PendingLogins::NotReady => s.logins_wait_store = true,
        importer::PendingLogins::Failed(e) => {
            eprintln!("exo-browser: imported passwords not added: {e}");
            s.say(format!("The imported passwords couldn't go in: {e}"));
        }
    }
    // Cookies an import hadn't finished adding before the last quit: only ones kept since the
    // last clear (an owed clear runs before they go in).
    let waiting = importer::pending_cookies(&session::data_dir());
    if !waiting.is_empty() { s.cookies_on_disk = true; s.cookie_queue.extend(waiting); }
    let shield_dir = shield::dir();
    let preloaded = PRELOAD_SHIELD.lock().ok().and_then(|mut g| g.take()).and_then(|h| h.join().ok());
    s.shield = Some(Rc::new(std::cell::RefCell::new(match preloaded {
        Some(preload) => exo_shield::Shield::from_preload(preload, &shield_dir),
        None => exo_shield::Shield::load(&shield_dir),
    })));
    start_engine(s);
    // Only against the extensions list as saved, read back whole just now: lost settings would
    // make every copy look removed. Run disk cleanup off the UI thread.
    if let Some(kept) = settings::saved_extensions() {
        let data = session::data_dir();
        let _ = std::thread::Builder::new().name("exo-ext-sweep".into())
            .spawn(move || importer::forget_removed_extensions(&data, kept));
    }
    match history::open(&session::data_dir()) {
        Ok(store) => s.store = Some(store),
        Err(e) => {
            eprintln!("exo-browser: history unavailable: {e}");
            s.say("History and bookmarks are unavailable. Restart to retry.");
        }
    }
    // A first start's empty page offers the browser used last: looked for off this thread.
    let empty = s.store.as_ref().is_some_and(|st| st.first_bookmarks(1).is_empty() && st.history("", 1, None).is_empty());
    if s.settings.offer_import && empty { s.import.detect_soon(crate::waker()); }
    s.default_browser = platform::is_default();
    let wake = crate::waker();
    shield::update_in_background(s.lists_ready.clone(), move || if let Some(w) = &wake { w() });
}

/// A shortcut from WebView2's Find box can select a page that doesn't have
/// a controller yet. Capture its destination before processing another event.
/// Never redirect the held input to another selection, even in the same poll.
#[derive(Clone, Copy)]
pub struct KeyLanding {
    popup: u64,
    key: u64,
    visit: u64,
    page: Option<exo_webview::TabId>,
    preview_document: Option<u64>,
    field: Option<&'static str>,
    panel: Option<Panel>,
}

impl KeyLanding {
    fn new(s: &State, popup: u64) -> Option<Self> {
        // Zoom and reading mode leave the preview in front of its source.
        // Bind the next keystrokes to that specific preview and document.
        let (tab, preview_document, field) = if s.preview.is_some() {
            let t = s.preview_target()?;
            (t, Some(t.document?), None)
        } else {
            (s.active_tab()?, None, s.focus_key.or(s.focus_address.then_some("address")))
        };
        Some(Self {
            popup, key: tab.key, visit: tab.chosen, page: tab.page, panel: s.panel,
            preview_document, field,
        })
    }

    fn same_selection(&self, s: &State) -> bool {
        if let Some(id) = self.preview_document {
            return s.preview_target().is_some_and(|t|
                t.key == self.key && t.page == self.page && t.document == Some(id));
        }
        s.preview.is_none() && s.panel == self.panel && s.active_tab().is_some_and(|t| t.key == self.key && t.chosen == self.visit)
    }

    /// The engine owns the timeout and checks the foreground again at replay.
    fn pending(&mut self, s: &State, tx: &Tx) -> bool {
        if !self.same_selection(s) {
            exo_webview::keys_dropped(self.popup);
            return false;
        }
        if let Some(id) = self.preview_document {
            if self.page.and_then(|page| s.page_engine(page)?.document_id(page)) != Some(id) {
                exo_webview::keys_dropped(self.popup);
                return false;
            }
            return exo_webview::page_keys_pending(self.popup, self.page);
        }
        if let Some(field) = self.field {
            if tx.focused() == Some(field) {
                exo_webview::keys_landed(self.popup, None);
                return false;
            }
            return exo_webview::page_keys_pending(self.popup, None);
        }
        let Some(tab) = s.active_tab().filter(|t| t.failed.is_none() && !t.is_blank()
            && !s.pages_covered && !s.address_focused && !s.editing_address && s.panel.is_none()
            && s.menu.is_none() && s.renaming.is_none() && (self.page.is_none() || self.page == t.page))
        else {
            exo_webview::keys_dropped(self.popup);
            return false;
        };
        self.page = tab.page;
        // WebView2 checks the document's readiness and keyboard focus at
        // acknowledgement and at replay. Images can still be loading.
        let ready = s.focus_when_made != Some(self.key);
        exo_webview::page_keys_pending(self.popup, self.page.filter(|_| ready))
    }
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = intro::tick(s, now, tx)
        | s.tend_downloads()
        | s.tend_agent_server()
        | s.tend_preview()
        | s.tend_pages()
        | s.refresh_picks()
        | s.refresh_start_picks()
        | s.take_import()
        | s.take_pictures()
        | s.tend_agents()
        | s.tend_agent_watch()
        | s.start.take_art();
    let mut next: Option<Duration> = None;
    if let Some(wait) = s.tend_ambient() { wake_later(&mut next, wait + Duration::from_millis(10)); }
    let events: Vec<Event> = s.inbox.borrow_mut().drain(..).collect();
    let mut popup_key = None;
    for event in events {
        let popup = if let Event::Key { source: exo_webview::KeySource::Popup(id), .. } = &event { *id } else { 0 };
        if popup != 0 { popup_key = Some(popup); s.key_landing = None; }
        // A lost engine's page or download: whatever it still had queued is dropped.
        if event.tab().is_some_and(|t| s.lost_pages.contains(&t)) { continue }
        if let Event::DownloadProgress { id, .. } | Event::DownloadPaused { id, .. } | Event::DownloadDone { id, .. } = &event && s.lost_downloads.contains(id) { continue }
        // An agent's page: its events stay with the agent.
        if s.agent_event(&event) { changed = true; continue }
        // Closing a page can leave its events in this batch. A stale URL,
        // popup or fullscreen event no longer has a live destination.
        if !s.accepts_page_event(&event) { continue }
        match &event {
            Event::FullScreen { tab, on } if s.preview.is_some() => {
                if *on && let Some(e) = s.page_engine(*tab) {
                    e.exec_script(*tab, "if(document.fullscreenElement)document.exitFullscreen()");
                }
                continue;
            }
            Event::FullScreen { tab, on } => {
                if *on {
                    s.page_fullscreen = true;
                    s.fullscreen_page = Some(*tab);
                    tx.set_full_screen(true);
                } else if s.fullscreen_page.is_none_or(|p| p == *tab) {
                    // A video leaving full screen leaves the window as F11 had it (another page's
                    // late word changes nothing).
                    s.page_fullscreen = false;
                    s.fullscreen_page = None;
                    tx.set_full_screen(s.full_screen);
                }
            }
            Event::Url { tab, url } | Event::Navigated { tab, url, .. } => s.dress_page(*tab, url),
            Event::Message { json, .. } => {
                if let Some((false, _)) = exo_scripts::reader_ok(json) {
                    s.say("This page has no article to read.");
                }
            }
            _ => {}
        }
        if let Some(shortcut) = s.apply(event) {
            run(s, shortcut, tx);
            if popup != 0 { s.key_landing = KeyLanding::new(s, popup); }
        }
        changed = true;
    }
    // Apply imports and page events before drawing the next panel snapshot.
    changed |= s.refresh_panel();
    s.pages.align_search(tx);
    s.saved_downloads.align_search(tx);
    if matches!(s.panel, Some(Panel::History | Panel::Downloads)) {
        // Pick up external edits and file changes, including at the end of a list.
        wake_later(&mut next, Duration::from_secs(1));
    }
    changed |= s.tend_picker();
    if let Some(wait) = s.picker_wait() { wake_later(&mut next, wait + Duration::from_millis(5)); }
    // Native pages receive modifier releases themselves, even if a different
    // page saw the first Tab. Track Ctrl only during a recent-tab cycle.
    if s.tab_cycle.is_some() {
        if platform::control_held() { wake_later(&mut next, Duration::from_millis(16)); }
        else { s.tab_cycle = None; }
    }
    // A video in full screen whose page went out of view (another tab, a panel) leaves it, as in Chrome.
    if s.page_fullscreen {
        // Only the page in front: from a split, picking the other half leaves it too (full
        // screen shows the one page alone).
        let shown = s.panel.is_none() && s.fullscreen_page.is_some_and(|p| s.active_page() == Some(p));
        if !shown { s.end_page_fullscreen(); }
    }
    if std::mem::take(&mut s.window_mode_stale) { tx.set_full_screen(s.full_screen || s.page_fullscreen); }
    // A tab in the back goes to sleep on time even when nothing else wakes the window (after the
    // events: a tab that just stopped playing counts).
    if let Some(left) = s.sleep_due() { wake_later(&mut next, left + Duration::from_secs(1)); }
    // While agents run, their stop key is Exo's before any page's.
    exo_webview::Engine::reserve_stop_key(!s.agents.runs.is_empty());
    // After the page's events: a shortcut from the page (Ctrl+L there) may want the column.
    if s.preview.is_none() && (s.quiet_now() || s.peek.is_some()) {
        // A native page owns pointer moves. Share the frame timer with the rest
        // of the window, including after a quick off/on or a lost foreground.
        let pointer = platform::pointer();
        changed |= s.tend_quiet(pointer, view::column_reach(s));
        wake_later(&mut next, Duration::from_millis(if pointer.is_some() { 65 } else { 350 }));
    }
    if s.preview.is_none() { changed |= s.tend_fly(); }
    if let Some(since) = s.fly && since.elapsed() < model::FLY_GRACE {
        wake_later(&mut next, model::FLY_GRACE.saturating_sub(since.elapsed()) + Duration::from_millis(10));
    }
    if s.menu.is_some() || s.peek.is_some() || s.fly.is_some() || s.preview.is_some() {
        changed |= s.cover_pages();
        if !s.pages_covered { wake_later(&mut next, Duration::from_millis(60)); }
    }
    // Ctrl+F from under a fly-out, peek or menu, or from the address field: the page's find bar
    // once the page is back in the window and the field has let the keys go (not in the frame that
    // asked: the view isn't mounted again until it is drawn).
    if let Some((asked, tab)) = s.find_when_shown {
        // For the page that asked: another tab in front by now drops it.
        let moved = s.active_tab().map(|t| t.key) != Some(tab);
        if moved || s.panel.is_some() || s.menu.is_some() || asked.elapsed() > Duration::from_secs(3) {
            s.find_when_shown = None;
        } else if asked.elapsed() >= Duration::from_millis(80) && !s.pages_covered && s.fly.is_none() && s.peek.is_none() && !s.address_focused {
            s.find_when_shown = None;
            s.with_page(|e, t| e.find_bar(t));
        } else {
            wake_later(&mut next, Duration::from_millis(40));
        }
    }
    s.prune_shots();
    let working = s.import_working();
    if s.tend_cookies() { wake_later(&mut next, Duration::from_millis(16)); }
    // The restart button wakes up when the import's last work is done.
    if working != s.import_working() { changed = true; }
    if std::mem::replace(&mut *s.lists_ready.lock().unwrap_or_else(|e| e.into_inner()), false)
        && let Some(blocker) = &s.shield
    {
        *blocker.borrow_mut() = exo_shield::Shield::load(&shield::dir());
    }
    changed |= s.refresh_palette(tx);
    view::reveal_selected(s, tx);
    if std::mem::take(&mut s.focus_address) {
        s.select_address();
        // The field may only show with this change (a folded column flying out).
        tx.focus_when_shown("address", false);
        changed = true;
    }
    if let Some(key) = s.focus_key.take() { tx.focus_when_shown(key, false); changed = true; }
    if let Some(popup) = popup_key && s.key_landing.is_none() { exo_webview::keys_dropped(popup); }
    if let Some(mut landing) = s.key_landing.take() && landing.pending(s, tx) {
        s.key_landing = Some(landing);
        wake_later(&mut next, Duration::from_millis(16));
    }
    if let Some(since) = s.dirty {
        if since.elapsed() >= SAVE_AFTER {
            save_now(s);
        } else {
            wake_later(&mut next, SAVE_AFTER.saturating_sub(since.elapsed()) + Duration::from_millis(20));
        }
    }
    if s.notice.is_some() || s.downloads.iter().any(|d| d.ended.is_some()) { wake_later(&mut next, Duration::from_secs(2)); }
    if let Some(left) = s.agent_due() { wake_later(&mut next, left); }
    match next {
        Some(after) => tx.wake_after_key(POLL_WAKE, after),
        None => tx.cancel_wake(POLL_WAKE),
    }
    changed
}

fn on_key(s: &mut State, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if ev.key == rune::Key::Escape && s.picker.is_some() { s.cancel_picker(); return true }
    if ev.key == rune::Key::Escape && s.menu.is_some() { s.close_menu(); return true }
    if ev.key == rune::Key::Escape && s.panel.is_some() { s.close_panel(); return true }
    if ev.key == rune::Key::Escape && s.fly.is_some() { s.end_fly(); s.with_page(|e, t| e.focus(t)); return true }
    if ev.key == rune::Key::Escape && s.peek.is_some() && !s.editing_address { s.end_peek(); return true }
    false
}

/// The browser's shortcuts, heard before whatever has focus: they work in the address field and
/// the panels' search too (as in Chrome), and a field never reads one as typing (Ctrl+H as a
/// backspace).
fn on_key_capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.intro.holds_input() {
        s.intro_skip = true;
        return true;
    }
    if s.shortcut_key(ev, tx) || s.preview_key(ev) || s.palette_key(ev, tx) { return true }
    match s.settings.shortcuts.rune_key(ev) {
        Some(shortcut) => { run(s, shortcut, tx); true }
        None => false,
    }
}

pub fn run(s: &mut State, shortcut: Shortcut, tx: &mut Tx) {
    if s.preview_shortcut(shortcut) { return }
    let before = s.active_tab().map(|t| (t.key, t.page));
    match shortcut {
        Shortcut::RecentTab | Shortcut::ReverseRecent | Shortcut::NextTab | Shortcut::PrevTab
            if s.space().tabs.len() < 2 => return,
        Shortcut::Nth(n) if n != 9 && n as usize > s.space().tabs.len() => return,
        Shortcut::SwitchTab | Shortcut::Commands => {}
        _ if s.palette_open() && !matches!(shortcut, Shortcut::Nth(_)) && !palette::available(s, shortcut) => return,
        _ if s.palette_open() => { s.close_menu(); tx.blur(); }
        _ => {}
    }
    match shortcut {
        Shortcut::NewTab => s.new_tab(),
        Shortcut::NewPrivateTab => s.new_private_tab(),
        Shortcut::CloseTab => { let i = s.space().active; s.close(i) }
        Shortcut::ReopenClosed => s.reopen_closed(),
        Shortcut::FocusAddress => {
            s.cancel_picker();
            s.end_page_fullscreen();
            s.dismiss_panel();
            s.start_peek();
            s.focus_address = true;
        }
        Shortcut::SwitchTab | Shortcut::Commands => { s.open_palette(shortcut == Shortcut::Commands); return }
        Shortcut::Import => s.open_panel(Panel::Import),
        Shortcut::RecentTab => s.cycle_recent(1),
        Shortcut::ReverseRecent => s.cycle_recent(-1),
        Shortcut::NextTab => s.cycle(1),
        Shortcut::PrevTab => s.cycle(-1),
        Shortcut::Nth(n) => {
            let len = s.space().tabs.len();
            let i = if n == 9 { len.saturating_sub(1) } else { n as usize - 1 };
            if i >= len { return }
            s.select(i);
        }
        Shortcut::Back => s.with_page(|e, t| e.back(t)),
        Shortcut::Forward => s.with_page(|e, t| e.forward(t)),
        Shortcut::Reload => s.with_page(|e, t| e.reload(t)),
        Shortcut::FoldSidebar => { s.folded = !s.folded; s.end_fly(); s.touch() }
        Shortcut::TogglePin => { let i = s.space().active; s.toggle_pin(i) }
        Shortcut::Duplicate => { let i = s.space().active; s.duplicate(i) }
        Shortcut::Bookmark => s.toggle_bookmark(),
        Shortcut::FullScreen => if s.page_fullscreen {
            // F11 over a video in full screen ends the video's, as Esc does.
            s.end_page_fullscreen();
            s.window_mode_stale = false;
            tx.set_full_screen(s.full_screen);
        } else {
            s.full_screen = !s.full_screen;
            tx.set_full_screen(s.full_screen);
            s.end_peek();
        },
        Shortcut::DevTools => s.with_page(|e, t| e.open_devtools(t)),
        Shortcut::Reader => s.with_page(|e, t| e.exec_script(t, exo_scripts::READER_JS)),
        Shortcut::FloatVideo => s.with_page(|e, t| e.exec_script(t, exo_scripts::PIP_JS)),
        Shortcut::HideElement => s.pick_element(),
        Shortcut::NewSpace => s.new_space(),
        Shortcut::History => s.open_panel(Panel::History),
        Shortcut::Downloads => s.open_panel(Panel::Downloads),
        Shortcut::Bookmarks => s.open_panel(Panel::Bookmarks),
        Shortcut::Settings => s.open_panel(Panel::Settings),
        Shortcut::Shortcuts => s.open_panel(Panel::Shortcuts),
        Shortcut::ClearData => {
            // Settings with no search, so the Clear row shows.
            s.settings_section = crate::model::SettingsSection::Privacy;
            if s.panel != Some(Panel::Settings) { s.open_panel(Panel::Settings) } else { s.find = rune::TextEdit::default() }
            tx.scroll_into_view("clear-data");
        }
        Shortcut::Quiet => s.toggle_quiet(),
        Shortcut::StopAgents => s.stop_agent_runs(),
        // Only over a page there is (on a blank tab the address being typed stays).
        Shortcut::Find => if s.panel.is_none() && s.active_page().is_some() && s.active_tab().is_some_and(|t| !t.is_blank()) {
            s.close_menu();
            s.end_editing();
            s.end_fly();
            s.end_peek();
            // From anywhere in the shell, let the page mount and take focus
            // before opening its Find box. Sending Ctrl+F during the original
            // key press can arrive back at the shell or miss its Ctrl release.
            if s.address_focused || s.focus_address { s.cancel_editing(); }
            s.leave_address();
            tx.blur();
            s.with_page(|e, t| e.focus(t));
            s.find_when_shown = s.active_tab().map(|t| (std::time::Instant::now(), t.key));
        },
        Shortcut::Print => s.with_page(|e, t| e.exec_script(t, "window.print()")),
        Shortcut::ZoomIn => s.zoom(Some(1.1)),
        Shortcut::ZoomOut => s.zoom(Some(1.0 / 1.1)),
        Shortcut::ZoomReset => s.zoom(None),
    }
    if before != s.active_tab().map(|t| (t.key, t.page))
        || matches!(shortcut, Shortcut::RecentTab | Shortcut::ReverseRecent | Shortcut::NextTab | Shortcut::PrevTab | Shortcut::Nth(_))
    {
        s.focus_selection(tx);
        return;
    }
    // Find gives the page the keys itself (then its find box takes them).
    let keeps_focus = matches!(shortcut, Shortcut::FocusAddress | Shortcut::NewTab | Shortcut::NewPrivateTab | Shortcut::Import
        | Shortcut::History | Shortcut::Downloads | Shortcut::Bookmarks | Shortcut::Settings | Shortcut::Shortcuts | Shortcut::ClearData | Shortcut::Find);
    if !keeps_focus && s.panel.is_none() {
        // Keys typed into the shell leave the caret in the page they act on.
        s.with_page(|e, t| e.focus(t));
    }
    // A panel opened from the keyboard takes the keys in its search.
    if matches!(shortcut, Shortcut::History | Shortcut::Bookmarks | Shortcut::Settings | Shortcut::Shortcuts | Shortcut::Downloads) && s.panel.is_some() { s.focus_key = Some("panel-find"); }
}

/// Links another launch handed over (a click in another app, the Start menu) open as tabs here.
fn on_open_args(s: &mut State, args: LaunchArgs, tx: &mut Tx) {
    let launch = platform::parse_args(args.args.iter().map(|a| a.to_string_lossy().into_owned()));
    if launch.private || !launch.urls.is_empty() { tx.blur(); }
    open_launch(s, launch);
}

fn open_launch(s: &mut State, launch: platform::Launch) {
    if launch.urls.is_empty() {
        if launch.private { s.new_private_tab(); s.focus_tab(); }
        return;
    }
    for url in launch.urls {
        let url = urls::resolve_with(&url, s.settings.search);
        // A blank active tab takes the first link, as it would a typed address.
        if s.active_tab().is_some_and(|t| t.is_blank() && !t.private) && !launch.private { s.go(&url); }
        else { s.open_tab_with(&url, false, launch.private); }
    }
    // A new tab restored at startup may still be waiting to focus the
    // address field. Give the last requested page the keys instead.
    s.focus_tab();
}

fn on_close(s: &mut State, _tx: &mut Tx) {
    // A file check that hasn't landed yet still gets its record.
    s.settle_downloads(Duration::from_secs(2));
    save_now(s);
    // Let pending writes and clears finish without waiting for artwork
    // meant for a window that is now closing.
    s.cancel_icon_restore();
    icons::finish(Duration::from_secs(2));
    // A browser an import closed for a moment is opened again before this one goes.
    exo_import::held::wait_for_reopen(Duration::from_secs(60));
    // Quitting before a cleared import's result was taken: its cookies stay off the disk.
    if s.import.busy.is_some() && s.import.cleared.load(std::sync::atomic::Ordering::SeqCst) {
        importer::forget_pending_cookies(&session::data_dir());
    }
    if s.private_engine.take().is_some() {
        // Its pages are gone with the window; what it kept on disk goes too.
        let _ = std::fs::remove_dir_all(session::data_dir().join("Private"));
    }
    // Last: Rune ends the process once the close is done, so nothing after app.run() runs.
    update::install_on_exit();
}

fn init() -> State {
    // Read the adblock files in parallel with Rune's GPU and window initialization.
    let shield_dir = shield::dir();
    if let Ok(handle) = std::thread::Builder::new().name("exo-shield-load".into())
        .spawn(move || exo_shield::Preload::read(&shield_dir))
        && let Ok(mut slot) = PRELOAD_SHIELD.lock()
    {
        *slot = Some(handle);
    }
    // What a private tab kept last time, if quitting couldn't remove it (its engine still held it).
    let _ = std::fs::remove_dir_all(session::data_dir().join("Private"));
    let mut s = State::from_session(session::load(), settings::load());
    let skip_intro = std::env::var_os("EXO_NO_INTRO").is_some_and(|v| v == "1")
        || std::env::var_os("EXO_SKIP_INTRO").is_some_and(|v| v == "1");
    if s.settings.play_intro && !s.settings.reduce_motion && !skip_intro {
        s.intro = exo_kit::intro::IntroPhase::Waiting(0);
        intro::warm();
    }
    let launch = platform::parse_args(std::env::args().skip(1));
    open_launch(&mut s, launch);
    update::start();
    s
}

#[cfg(test)]
use {libmimalloc_sys as _, mimalloc as _};

#[cfg(not(test))]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(not(test))]
fn configure_mimalloc() {
    const MI_OPTION_ARENA_EAGER_COMMIT: libmimalloc_sys::mi_option_t = 4;
    const MI_OPTION_PURGE_DECOMMITS: libmimalloc_sys::mi_option_t = 5;
    const MI_OPTION_PURGE_DELAY: libmimalloc_sys::mi_option_t = 15;
    const MI_OPTION_ARENA_PURGE_MULT: libmimalloc_sys::mi_option_t = 24;
    const MI_OPTION_PAGE_COMMIT_ON_DEMAND: libmimalloc_sys::mi_option_t = 40;
    // SAFETY: valid mimalloc option constants called before spawning worker threads.
    unsafe {
        libmimalloc_sys::mi_option_set(MI_OPTION_ARENA_EAGER_COMMIT, 0);
        libmimalloc_sys::mi_option_set(MI_OPTION_PURGE_DECOMMITS, 1);
        libmimalloc_sys::mi_option_set(MI_OPTION_PURGE_DELAY, 0);
        libmimalloc_sys::mi_option_set(MI_OPTION_ARENA_PURGE_MULT, 1);
        libmimalloc_sys::mi_option_set(MI_OPTION_PAGE_COMMIT_ON_DEMAND, 1);
    }
}

fn main() {
    #[cfg(not(test))]
    configure_mimalloc();
    let launch = platform::parse_args(std::env::args().skip(1));
    if launch.register || launch.unregister {
        let result = match (launch.register, std::env::current_exe()) {
            (true, Ok(exe)) => platform::register(&exe),
            (true, Err(e)) => Err(e.to_string()),
            (false, _) => platform::unregister(),
        };
        if let Err(e) = result { eprintln!("exo-browser: {e}"); std::process::exit(1) }
        return;
    }
    if !rune::single_instance(&platform::instance_id(&session::data_dir())) { return }
    if update::open_after_update() { return }
    rune::set_app_icon_resource(1);
    let spec = AppSpec::<State> {
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        min_size: Some((640.0, 420.0)),
        fonts: exo_kit::FONTS,
        families: exo_kit::FONT_FAMILIES,
        scenes: &[("folded", |s| s.folded = true)],
        ..AppSpec::new("Exo Browser", (1280.0, 800.0), init, view::view)
    };
    let app = rune::App::new(spec).titlebar(exo_kit::exo_titlebar())
        .on_open_args(on_open_args)
        .on_key_capture(on_key_capture)
        .on_modifiers(|s, mods, tx| {
            if !mods.ctrl { s.tab_cycle = None; }
            tx.live_only();
        })
        .on_frame_drawn(|_| exo_handover::ready(update::APP))
        .on_close(on_close);
    app.run();
}