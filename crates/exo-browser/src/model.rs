//! The browser's state: spaces of tabs, pins, split pairs, private tabs, panels, and how pages
//! are tended.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use exo_webview::{Engine, Event, TabId};
use rune::{NativeView, TextEdit};

use crate::session::{SavedSpace, SavedTab, Session};
use crate::settings::Settings;
use crate::urls;

mod restore_icons;
use restore_icons::RestoreIcons;

/// Hues for new spaces, in order (OKLCH degrees).
pub const HUES: [f32; 6] = [255.0, 150.0, 25.0, 300.0, 75.0, 200.0];
/// Names for the hues above, as the space menu shows them.
pub const HUE_NAMES: [&str; 6] = ["Blue", "Green", "Red", "Violet", "Amber", "Teal"];

/// A page can change address while WebView2 is still fetching its icon.
/// Keep the source with the image so a second site cannot inherit it.
struct SiteIcon {
    site: Box<str>,
    request: u64,
    image: rune::Pixels,
    dark: Option<rune::Pixels>,
}

impl SiteIcon {
    fn site(url: &str) -> std::borrow::Cow<'_, str> { crate::icons::origin(url).unwrap_or_else(|| url.into()) }

    fn new(url: &str, request: u64, image: rune::Pixels) -> Rc<Self> {
        let dark = crate::icons::dark_copy(&image);
        Rc::new(Self { site: Self::site(url).into(), request, image, dark })
    }
}

pub struct Tab {
    pub key: u64,
    view: OnceCell<NativeView>,
    pub page: Option<TabId>,
    pub url: String,
    pub title: String,
    pub pinned: bool,
    /// A private tab: its own cookie jar, nothing saved, gone when closed.
    pub private: bool,
    /// Where a pin goes back to when it is closed.
    pub home_url: String,
    /// Keep the pin's own icon when its page visits a different site.
    home_icon: Option<Rc<SiteIcon>>,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub last_seen: Instant,
    /// In-memory recency of explicit selection, independent of sleep and split visibility.
    pub chosen: u64,
    /// Pending links stay together until shown or explicitly moved.
    opener: Option<u64>,
    pub asleep: bool,
    pub failed: Option<String>,
    /// Shown at least once since launch, so its page should exist. Restored tabs cost nothing
    /// until they are picked.
    pub wanted: bool,
    pub playing: bool,
    pub muted: bool,
    /// The site's icon, once the page has sent one, and a dark copy of it when it is a light
    /// mark (a white logo would vanish on the selected row's white pill).
    icon: Option<Rc<SiteIcon>>,
    /// The page's zoom, from the menu or the page's own keys and Ctrl+wheel (the engine reports it).
    pub zoom: f64,
    /// A small picture of the page: its colour carries into the window around it.
    pub ambient: Option<rune::Pixels>,
    /// The address the page itself last reported. `url` runs ahead of it while a typed address
    /// loads, and goes back to it when that address turns out to be a download.
    pub page_url: String,
    /// WebView2 identity of the committed document. Only replacement changes it.
    pub document: Option<u64>,
    /// Invalidate pictures at either end of a navigation, including a 204.
    pub doc: u32,
}

impl Tab {
    pub fn new(key: u64, url: &str, title: &str) -> Tab {
        let url = exo_url::without_userinfo(url);
        let title = exo_url::clean_title(title);
        Tab {
            key, view: OnceCell::new(), page: None, url: url.to_string(), title: title.into_owned(),
            pinned: false, private: false, home_url: url.into_owned(), home_icon: None, loading: false, can_back: false,
            can_forward: false, last_seen: Instant::now(), chosen: 0, opener: None, asleep: false, failed: None, wanted: false,
            playing: false, muted: false, icon: None, zoom: 1.0, ambient: None, page_url: String::new(), document: None, doc: 0,
        }
    }

    /// A Rune slot allocates two child windows on Windows. A saved tab,
    /// background link or blank page needs neither until it is drawn.
    pub(crate) fn native_view(&self) -> &NativeView {
        self.view.get_or_init(|| {
            let nv = NativeView::new();
            if let Ok(h) = raw_window_handle::HasWindowHandle::window_handle(&nv)
                && let raw_window_handle::RawWindowHandle::Win32(w) = h.as_raw()
            {
                exo_webview::paint_black(w.hwnd.get());
            }
            nv
        })
    }

    /// Polling must never create a slot. WebView2 can use it only after
    /// Rune has attached the container to the window.
    pub(crate) fn mounted_hwnd(&self) -> Option<isize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let view = self.view.get().filter(|v| v.in_window())?;
        match view.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }

    fn current_icon(&self) -> Option<&Rc<SiteIcon>> {
        self.icon.as_ref().filter(|icon| icon.site.as_ref() == SiteIcon::site(&self.url))
            .or_else(|| self.home_icon.as_ref().filter(|_| self.home_url == self.url))
    }

    pub fn favicon(&self, selected: bool) -> Option<&rune::Pixels> {
        let icon = self.current_icon()?;
        Some(if selected { icon.dark.as_ref().unwrap_or(&icon.image) } else { &icon.image })
    }

    /// A late home icon can still belong to the pin without replacing
    /// the icon on the page that is now in front. Return whether to
    /// update the shared origin cache with this reply.
    pub(crate) fn accept_icon(&mut self, source: &str, request: u64, png: &[u8]) -> bool {
        // A fragment or pushState can precede the first icon. A disk
        // placeholder (request 0) gives way to the first live site reply.
        let site = SiteIcon::site(source);
        let current = match self.current_icon() {
            Some(old) if old.request != 0 => self.url == source && request > old.request,
            _ => SiteIcon::site(&self.url) == site,
        };
        let home = self.pinned && match &self.home_icon {
            Some(old) if old.request != 0 => self.home_url == source && request > old.request,
            _ => SiteIcon::site(&self.home_url) == site,
        };
        if !home && !current { return false }
        let Some(image) = crate::icons::decode_png(png) else { return false };
        let icon = SiteIcon::new(source, request, image);
        if home { self.home_icon = Some(icon.clone()); }
        if current { self.icon = Some(icon); }
        current || SiteIcon::site(&self.url) != site
    }

    /// A pin is a shortcut to its home page. Closing it discards the
    /// controller and every property of the last document in that slot.
    fn reset_pin(&mut self) -> Tab {
        let mut home = Tab::new(self.key, &self.home_url, "");
        home.pinned = true;
        home.chosen = self.chosen;
        home.muted = self.muted;
        home.zoom = self.zoom;
        home.home_icon = self.home_icon.take();
        home.icon = home.home_icon.clone();
        std::mem::replace(self, home)
    }

    pub fn label(&self) -> String {
        let (name, host) = self.label_parts();
        if let Some(host) = host { format!("{name} · {host}") } else { name }
    }

    /// Keep an unloaded link's site independent of its optional path.
    /// A long path can then elide without hiding the destination.
    fn label_parts(&self) -> (String, Option<String>) {
        if !self.title.trim().is_empty() { return (self.title.clone(), None) }
        if self.is_blank() { return ((if self.private { "Private tab" } else { "Start" }).into(), None) }
        if !self.wanted && self.page.is_none() && let Some((name, host)) = urls::unloaded_label(&self.url) {
            return (name, Some(host))
        }
        (urls::display(&self.url), None)
    }

    /// One letter standing for the site, for pins and the folded column.
    pub fn letter(&self) -> String {
        let host = urls::display(&self.url);
        let source = if host.is_empty() { self.label() } else { host };
        source.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into())
    }

    pub fn is_blank(&self) -> bool { self.url.is_empty() || self.url == "about:blank" }
}

/// A gesture may be cancelled after a space switch, a close or an import.
/// Remember the source and its neighbours, not just a position on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabDrag {
    pub(crate) key: u64,
    space: u64,
    start: usize,
    before: Option<u64>,
    after: Option<u64>,
    opener: Option<u64>,
}

pub struct Space {
    pub id: u64,
    pub name: String,
    pub hue: f32,
    pub tabs: Vec<Tab>,
    pub(crate) order: u64,
    pub active: usize,
    /// The tab shown beside the active one (its key), when the space is split.
    pub split: Option<u64>,
    /// Left pane fraction in split view (0.2..=0.8, default 0.5).
    pub split_ratio: f32,
    /// Whether the split pair's left and right sides are swapped relative to tab order.
    pub split_swapped: bool,
}

impl Space {
    pub fn index_of(&self, key: u64) -> Option<usize> { self.tabs.iter().position(|t| t.key == key) }
    pub fn pins(&self) -> usize { self.tabs.partition_point(|t| t.pinned) }

    /// Use this for insertions, removals and reorders. A previous Rune
    /// tree must never pair its old keys with labels from the new order.
    pub(crate) fn edit_tabs(&mut self) -> &mut Vec<Tab> {
        self.order = self.order.wrapping_add(1);
        &mut self.tabs
    }

    fn saved(&self) -> SavedSpace {
        // A private selection leaves the last selected regular tab in
        // front on restart. Closed pins are only opened when chosen.
        let selected = self.tabs.get(self.active).filter(|t| !t.private)
            .or_else(|| self.tabs.iter().filter(|t| !t.private && (!t.pinned || t.wanted))
                .min_by_key(|t| std::cmp::Reverse(t.chosen)))
            .map(|t| t.key);
        let mut saved = SavedSpace {
            name: exo_url::clean_title(&self.name).into_owned(), hue: self.hue,
            active: 0, tabs: Vec::new(),
        };
        for t in self.tabs.iter().filter(|t| !t.private) {
            let active = selected == Some(t.key);
            if active { saved.active = saved.tabs.len(); }
            if !t.pinned && t.is_blank() {
                // Preserve the selected new tab without any document data.
                if active { saved.tabs.push(SavedTab::default()); }
                continue;
            }
            saved.tabs.push(SavedTab {
                url: t.url.clone(), title: t.title.clone(), pinned: t.pinned,
                home_url: if t.pinned { t.home_url.clone() } else { String::new() },
            });
        }
        // A private tab could be the only one left beside dormant pins.
        if selected.is_none() && !saved.tabs.is_empty() {
            saved.active = saved.tabs.len();
            saved.tabs.push(SavedTab::default());
        }
        saved
    }
}

pub struct Closed { pub space: u64, pub url: String, pub title: String }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel { Settings, Shortcuts, History, Bookmarks, Downloads, Import, Agent }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SettingsSection { #[default] General, Appearance, Tabs, Privacy, Extensions, About }

impl SettingsSection {
    pub const ALL: [SettingsSection; 6] = [
        Self::General, Self::Appearance, Self::Tabs, Self::Privacy, Self::Extensions, Self::About,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Tabs => "Tabs and media",
            Self::Privacy => "Privacy",
            Self::Extensions => "Extensions and agents",
            Self::About => "About",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::General => "settings-nav-general",
            Self::Appearance => "settings-nav-appearance",
            Self::Tabs => "settings-nav-tabs",
            Self::Privacy => "settings-nav-privacy",
            Self::Extensions => "settings-nav-extensions",
            Self::About => "settings-nav-about",
        }
    }
}

impl Panel {
    pub fn title(self) -> &'static str {
        match self {
            Panel::Settings => "Settings",
            Panel::Shortcuts => "Keyboard shortcuts",
            Panel::History => "History",
            Panel::Bookmarks => "Bookmarks",
            Panel::Downloads => "Downloads",
            Panel::Import => "Import",
            Panel::Agent => "Agent",
        }
    }
}

/// Which glass menu is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind { Main, Palette, Shortcut(crate::shortcuts::Edit), Tab(u64), Space(u64), ClearHistory }

pub struct OpenMenu {
    pub kind: MenuKind,
    /// Where it was asked for (a right-click), or None to hang under its button.
    pub at: Option<(f32, f32)>,
    /// The row (by key) whose submenu is open.
    pub submenu: Option<String>,
    pub since: Instant,
}

/// One line under the address field.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// An open tab, anywhere.
    Tab { space: usize, key: u64, title: String, url: String },
    /// A page from history or bookmarks.
    Page { url: String, title: String, bookmark: bool },
    /// Search for what was typed.
    Search { query: String, url: String },
    /// Open what was typed as an address.
    Go { url: String },
}

impl Pick {
    pub fn url(&self) -> &str {
        match self { Pick::Tab { url, .. } | Pick::Page { url, .. } | Pick::Search { url, .. } | Pick::Go { url } => url }
    }
}

/// A completed transfer waiting for its file identity.
pub struct DownloadCheck {
    id: exo_webview::DownloadId,
    private: bool,
    entry: exo_store::DownloadEntry,
    pending: exo_webview::download::Pending,
}

pub struct Download {
    pub id: exo_webview::DownloadId,
    pub private: bool,
    pub url: String,
    pub path: String,
    pub file_id: Option<Vec<u8>>,
    pub received: i64,
    pub total: i64,
    pub done: Option<exo_webview::DownloadState>,
    /// Paused by the user: still live and resumable.
    pub paused: bool,
    /// When it finished: the top bar shows it a moment longer.
    pub ended: Option<Instant>,
}

/// Closed tabs Reopen Closed remembers.
const MAX_CLOSED: usize = 100;

/// How long a finished download stays on the top bar.
pub const JUST_ENDED: Duration = Duration::from_secs(6);

impl Download {
    pub fn name(&self) -> String { file_name(&self.path, &self.url) }
    pub fn just_ended(&self) -> bool { self.ended.is_some_and(|at| at.elapsed() < JUST_ENDED) }
}

pub fn file_name(path: &str, url: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| crate::urls::display(url))
}

pub struct Prompt {
    pub page: TabId,
    pub private: bool,
    pub id: exo_webview::PermissionId,
    pub origin: String,
    pub kind: exo_webview::PermissionKind,
}

impl Prompt {
    pub fn what(&self) -> String {
        use exo_webview::PermissionKind::*;
        match &self.kind {
            Microphone => "use your microphone".into(),
            Camera => "use your camera".into(),
            Geolocation => "know your location".into(),
            Notifications => "show notifications".into(),
            Clipboard => "read your clipboard".into(),
            MultipleDownloads => "download several files".into(),
            Midi => "use MIDI devices".into(),
            Other(k) => format!("use {k}"),
        }
    }
}

/// A page's picture decoded off the UI thread: the page, the document it showed (`Tab::doc`), the
/// full picture and the ambient's.
pub type Picture = (exo_webview::TabId, u32, rune::Pixels, Option<rune::Pixels>);

/// How long a flown-out column waits, once nothing wants it, before it goes (the address field
/// takes the keyboard in that time).
pub const FLY_GRACE: Duration = Duration::from_millis(300);

pub struct State {
    pub spaces: Vec<Space>,
    pub current: usize,
    pub next_key: u64,
    pub address: TextEdit,
    pub sidebar_selection: Option<crate::view::SidebarSelection>,
    visit_number: u64,
    pub tab_cycle: Option<(Vec<u64>, u64)>,
    pub editing_address: bool,
    pub palette: crate::palette::Palette,
    pub picks: Vec<Pick>,
    /// The highlighted line under the address field.
    pub pick: Option<usize>,
    /// What was typed (without an inline completion) when the picks were made.
    pub picked_for: String,
    pub folded: bool,
    pub closed: Vec<Closed>,
    pub engine: Option<Rc<Engine>>,
    /// Private tabs' engine, made with the first private tab.
    pub private_engine: Option<Rc<Engine>>,
    pub sink: Option<exo_webview::Sink>,
    pub inbox: Rc<RefCell<std::collections::VecDeque<Event>>>,
    pub blocked: u64,
    pub engine_error: Option<String>,
    pub dirty: Option<Instant>,
    restore_icons: RestoreIcons,
    /// Ask the view to put the caret in the address field on the next turn.
    pub focus_address: bool,
    /// The page asked for full screen (a video): the column steps aside.
    pub page_fullscreen: bool,
    pub shield: Option<Rc<RefCell<exo_shield::Shield>>>,
    pub picker: Option<crate::shield::Picker>,
    pub preview: Option<crate::preview::Preview>,
    /// Set by the list updater when a rebuilt blocker is on disk.
    pub lists_ready: std::sync::Arc<std::sync::Mutex<bool>>,
    pub store: Option<exo_store::Store>,
    pub settings: Settings,
    pub downloads: Vec<Download>,
    /// Sites asking for the camera, location and so on, oldest first.
    pub prompts: Vec<Prompt>,
    pub panel: Option<Panel>,
    pub settings_section: SettingsSection,
    pub find: TextEdit,
    pub(crate) panel_query: String,
    pub(crate) panel_dirty: bool,
    pub(crate) pages: crate::panels::PageList,
    pub(crate) saved_downloads: crate::panels::DownloadList,
    pub download_checks: Vec<DownloadCheck>,
    /// An Explorer selection still being made.
    pub(crate) revealing: Option<crate::platform::download::Revealed>,
    /// The folder dialog, while it is open.
    picking_folder: Option<crate::platform::download::Picked>,
    /// Where new downloads go: the chosen folder while it exists, else Downloads.
    pub download_dir: std::path::PathBuf,
    pub import: crate::importer::Importer,
    /// A space being renamed in place, and the name so far.
    pub renaming: Option<(u64, TextEdit)>,
    pub(crate) dragging: Option<TabDrag>,
    /// Starting ratio of a live split-divider drag.
    pub(crate) split_drag_start: Option<f32>,
    /// Measured width of the split page area (for divider drag math).
    pub(crate) page_area_w: f32,
    /// The tab row under the pointer (its close button shows).
    pub hovered_tab: Option<u64>,
    /// The panel row under the pointer (its remove button shows).
    pub hovered_row: Option<String>,
    /// A short line the column shows for a few seconds ("Imported 312 bookmarks").
    pub notice: Option<(String, Instant)>,
    /// Settings changed something that loads at launch.
    pub restart_needed: bool,
    /// Each extension folder's own name, read from its manifest (Settings lists them by it).
    pub extension_names: std::collections::HashMap<std::path::PathBuf, String>,
    /// Settings' "Everything" was pressed once and asks before signing out of every site.
    pub confirm_clear: bool,
    /// Pages zoomed under a menu: their next picture replaces the one on screen.
    pub recapture: Vec<u64>,
    /// Pages zoomed again while their picture was on its way: asked again when it comes.
    pub ask_again: Vec<TabId>,
    /// Every private page this run made: events that arrive after its tab closed still count
    /// as private.
    pub private_pages: std::collections::HashSet<TabId>,
    /// Pages and downloads of an engine whose browser process went away: their late events are
    /// dropped (a private page's must never reach history or a normal tab).
    pub lost_pages: std::collections::HashSet<TabId>,
    pub lost_downloads: std::collections::HashSet<exo_webview::DownloadId>,
    /// The page holding the screen for a video, and a window mode to set again (its engine went).
    pub fullscreen_page: Option<TabId>,
    pub window_mode_stale: bool,
    /// Ctrl+F asked while something covered the page or held the keys: the find bar opens once
    /// the page shows and has them (asked when).
    pub find_when_shown: Option<(Instant, u64)>,
    /// The exact destination of a shortcut taken from a WebView2 popup.
    pub key_landing: Option<crate::KeyLanding>,

    /// Coding agents' pages, runs and pairing questions.
    pub agents: crate::agent::Agents,
    /// Imported cookies are kept on disk until all of them are in the engine.
    pub cookies_on_disk: bool,
    /// Imported passwords wait for the engine to make its password store (a new profile).
    pub logins_wait_store: bool,
    /// An element to focus on the next turn, once it is on screen.
    pub focus_key: Option<&'static str>,
    pub default_browser: bool,
    pub engine_version: String,
    /// The blank tab a new tab page was read for (0: read it again).
    pub start_key: u64,
    /// The rest of what a blank tab shows (the day, bookmarks, site colours).
    pub start: crate::start::Start,
    /// The glass menu that is open, if any.
    pub menu: Option<OpenMenu>,
    /// The latest picture of each page on screen and when it was taken, shown in its place while a
    /// menu covers it: a page is a window of its own, and Rune draws nothing over one.
    pub shots: std::collections::HashMap<u64, (Instant, rune::Pixels)>,
    /// Pictures decoded off the UI thread: the tab's page, the full picture and the ambient's.
    pub pictures: std::sync::Arc<std::sync::Mutex<Vec<Picture>>>,
    /// The pages on screen are hidden behind their pictures.
    pub pages_covered: bool,
    /// The column, folded, flies out over the page while something needs it whole: the address
    /// field (a new tab, Ctrl+L) or a site's question.
    pub fly: Option<Instant>,
    /// The address field has the keyboard.
    pub address_focused: bool,
    /// Imported cookies still to add to the engine.
    pub cookie_queue: std::collections::VecDeque<exo_webview::Cookie>,
    /// Imported cookies the engine wouldn't take, told once the queue is through.
    pub cookies_refused: usize,
    /// How many of the sites' questions were up when the flown-out column was put away; only a
    /// new one brings it back.
    pub prompts_seen: Vec<exo_webview::PermissionId>,
    /// When to picture a tab's page again for the ambient (after a load, and once more when late
    /// content has arrived).
    pub ambient_due: Vec<(u64, Instant)>,
    /// Pictures asked of the engine: the page, and which of its documents was showing.
    pub pictures_asked: std::collections::HashMap<TabId, (u32, Instant)>,
    /// Pictures kept on screen while covered though their page has moved on: gone on uncover.
    pub stale_shots: Vec<u64>,
    /// The tab whose missing picture was last asked for, so it is asked once.
    pub ambient_asked: Option<u64>,
    /// The window's height, for the ambient's shading.
    pub win_h: f32,
    /// Quiet: the column and top bar step aside and the page fills the window.
    pub quiet: bool,
    /// F11: the window fills the screen and the chrome steps aside as in Quiet (not kept).
    pub full_screen: bool,
    /// In Quiet, the chrome back over a picture of the page (the pointer touched an edge).
    pub peek: Option<Peek>,
    pub(crate) wait_off_edge: bool,
    /// A tab sent somewhere from the address field before its page existed: the page takes the
    /// keys once it is made (as an existing one does at once).
    pub focus_when_made: Option<u64>,
    /// Launch opening animation phase (Exo's shared `exo_kit::intro` score).
    pub intro: exo_kit::intro::IntroPhase,
    pub intro_ready_since: Option<f64>,
    pub intro_wake: Option<f64>,
    pub intro_skip: bool,
    pub intro_held: bool,
    pub system_reduced_motion: std::cell::Cell<bool>,
}

pub struct Peek {
    pub since: Instant,
    /// The top edge reveals just the bar; the left edge or address field also needs the column.
    pub column: bool,
    /// The tab it was opened over; picking another one puts the chrome away.
    pub key: Option<u64>,
}

impl State {
    pub fn from_session(session: Option<Session>, settings: Settings) -> State {
        let mut s = State {
            spaces: Vec::new(), current: 0, next_key: 1, address: TextEdit::default(), editing_address: false,
            restore_icons: Default::default(),
            sidebar_selection: None, visit_number: 0, tab_cycle: None, palette: Default::default(), picks: Vec::new(), pick: None, picked_for: String::new(),
            folded: false, closed: Vec::new(), engine: None, private_engine: None, sink: None,
            inbox: Default::default(), blocked: 0, engine_error: None, dirty: None, focus_address: false,
            page_fullscreen: false, full_screen: false, shield: None, picker: None, preview: None, lists_ready: Default::default(), store: None, settings,
            downloads: Vec::new(), prompts: Vec::new(), panel: None, settings_section: SettingsSection::General, find: TextEdit::default(),
            panel_query: String::new(), panel_dirty: true, pages: Default::default(), saved_downloads: Default::default(), download_checks: Vec::new(), revealing: None, picking_folder: None, download_dir: crate::platform::downloads_dir(),
            import: Default::default(), renaming: None, dragging: None, split_drag_start: None, page_area_w: 1000.0, notice: None, restart_needed: false, cookies_on_disk: false, logins_wait_store: false,
            focus_key: None, default_browser: false, engine_version: String::new(), start_key: 0, start: Default::default(),
            menu: None, shots: Default::default(), pictures: Default::default(), pages_covered: false, fly: None, address_focused: false, prompts_seen: Vec::new(), cookie_queue: Default::default(), cookies_refused: 0,
            ambient_due: Vec::new(), pictures_asked: Default::default(), stale_shots: Vec::new(), ambient_asked: None, win_h: 800.0, quiet: false, peek: None, wait_off_edge: false, focus_when_made: None,
            lost_pages: Default::default(), lost_downloads: Default::default(), fullscreen_page: None, window_mode_stale: false,
            find_when_shown: None,
            key_landing: None,
            extension_names: Default::default(), confirm_clear: false, recapture: Vec::new(), ask_again: Vec::new(), private_pages: Default::default(), agents: Default::default(), hovered_tab: None, hovered_row: None,
            intro: exo_kit::intro::IntroPhase::Done, intro_ready_since: None, intro_wake: None, intro_skip: false, intro_held: false, system_reduced_motion: std::cell::Cell::new(false),
        };
        s.name_extensions();
        if let Some(session) = session {
            s.folded = session.folded;
            s.quiet = session.quiet;
            let restore = s.settings.restore_session;
            for saved in session.spaces {
                let id = s.take_key();
                let mut tabs = Vec::new();
                for t in saved.tabs {
                    // Without restoring, a space keeps its pins and starts with no other tabs.
                    if !restore && !t.pinned { continue }
                    let key = s.take_key();
                    let url = if t.pinned && !restore { &t.home_url } else { &t.url };
                    let mut tab = Tab::new(key, url, if url == &t.url { &t.title } else { "" });
                    tab.pinned = t.pinned;
                    if t.pinned { tab.home_url = exo_url::visible_url(t.home_url); }
                    s.restore_icons.remember(&tab);
                    tabs.push(tab);
                }
                let mut active = if restore { saved.active.min(tabs.len().saturating_sub(1)) } else { 0 };
                // Re-establish the pin boundary even for an old or hand-edited
                // session. Preserve both groups' order and the chosen page.
                if !tabs.is_sorted_by_key(|t| !t.pinned) {
                    let selected = tabs[active].key;
                    tabs.sort_by_key(|t| !t.pinned);
                    active = tabs.iter().position(|t| t.key == selected).unwrap_or(0);
                }
                s.spaces.push(Space { id, name: exo_url::visible_title(saved.name), hue: saved.hue, tabs, order: 0, active, split: None, split_ratio: 0.5, split_swapped: false });
            }
            s.current = session.current.min(s.spaces.len().saturating_sub(1));
        }
        if s.spaces.is_empty() { s.add_space("Home"); }
        if s.space().tabs.is_empty() { s.new_tab(); }
        let active = s.space().active;
        s.select(active);
        s.focus_address = s.active_tab().is_some_and(Tab::is_blank);
        s
    }

    pub fn to_session(&self) -> Session {
        Session {
            folded: self.folded,
            quiet: self.quiet,
            current: self.current,
            spaces: self.spaces.iter().map(Space::saved).collect(),
        }
    }

    pub(crate) fn take_key(&mut self) -> u64 { self.next_key += 1; self.next_key }

    pub fn touch(&mut self) {
        self.dirty = Some(Instant::now());
        self.invalidate_palette();
    }

    pub fn say(&mut self, line: impl Into<String>) { self.notice = Some((line.into(), Instant::now())); }

    pub fn space(&self) -> &Space { &self.spaces[self.current] }
    pub fn space_mut(&mut self) -> &mut Space { &mut self.spaces[self.current] }
    pub fn active_tab(&self) -> Option<&Tab> { let sp = self.space(); sp.tabs.get(sp.active) }
    pub fn active_page(&self) -> Option<TabId> { self.active_tab().and_then(|t| t.page) }

    /// The tab shown beside the active one, if the space is split.
    pub fn split_tab(&self) -> Option<&Tab> {
        let sp = self.space();
        let key = sp.split?;
        sp.tabs.iter().find(|t| t.key == key && Some(t.key) != sp.tabs.get(sp.active).map(|a| a.key))
    }

    pub fn regular_engine_ready(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| e.environment_ready())
    }

    pub fn engine_for(&self, private: bool) -> Option<Rc<Engine>> {
        if private { self.private_engine.clone() } else { self.engine.clone() }
    }

    pub(crate) fn page_engine(&self, page: TabId) -> Option<Rc<Engine>> {
        self.engine_for(self.is_private_page(page))
    }

    pub fn accepts_page_event(&self, event: &Event) -> bool {
        // Downloads already accepted by a regular page can outlive it.
        if matches!(event, Event::EngineLost { .. } | Event::Blocked { .. } | Event::Download { .. }) { return true }
        event.tab().is_none_or(|page| self.preview_page() == Some(page) || self.find_page(page).is_some())
    }

    /// Runs `f` on the active tab's page with the engine that owns it.
    pub fn with_page(&self, f: impl FnOnce(&Engine, TabId)) {
        let Some(tab) = self.active_tab() else { return };
        if let (Some(e), Some(p)) = (self.engine_for(tab.private), tab.page) { f(&e, p) }
    }

    /// Runs `f` on every live page with its engine.
    pub fn each_page(&self, mut f: impl FnMut(&Engine, TabId)) {
        for t in self.spaces.iter().flat_map(|sp| &sp.tabs) {
            if let (Some(e), Some(p)) = (self.engine_for(t.private), t.page) { f(&e, p) }
        }
    }

    fn private_engine(&mut self) -> Option<Rc<Engine>> {
        if self.private_engine.is_none() {
            let sink = self.sink.clone()?;
            let dir = crate::session::data_dir().join("Private");
            let _ = std::fs::remove_dir_all(&dir);
            let config = exo_webview::EngineConfig {
                user_data_dir: dir, profile: "Private".into(), private: true, extra_args: None, extensions: Vec::new(),
            };
            let filter = self.shield.clone().map(|b| Rc::new(crate::shield::Filter(b)) as Rc<dyn exo_webview::RequestFilter>);
            let engine = Engine::new(config, sink, filter);
            engine.set_background([0, 0, 0, 255]);
            engine.set_download_folder(self.download_dir.clone());
            engine.add_start_script(exo_scripts::LOOK_JS);
            engine.add_start_script(exo_scripts::AUTO_PIP_JS);
            engine.add_start_script(exo_scripts::KEYS_JS);
            engine.add_start_script(&exo_scripts::auto_pip_flag_js(self.settings.float_video_on_leave));
            self.private_engine = Some(Rc::new(engine));
        }
        self.private_engine.clone()
    }

    pub fn add_space(&mut self, name: &str) {
        let id = self.take_key();
        let hue = HUES[self.spaces.len() % HUES.len()];
        self.spaces.push(Space { id, name: name.to_string(), hue, tabs: Vec::new(), order: 0, active: 0, split: None, split_ratio: 0.5, split_swapped: false });
        self.touch();
    }

    pub fn new_space(&mut self) {
        let n = self.spaces.len() + 1;
        self.add_space(&format!("Space {n}"));
        self.switch_space(self.spaces.len() - 1);
    }

    pub fn delete_space(&mut self, index: usize) {
        if self.spaces.len() < 2 || index >= self.spaces.len() { return }
        let replacing = self.current == index;
        if replacing { self.show_pages(false); }
        let sp = self.spaces.remove(index);
        if self.current > index || self.current >= self.spaces.len() { self.current = self.current.saturating_sub(1); }
        if self.renaming.as_ref().is_some_and(|(id, _)| *id == sp.id) {
            self.renaming = None;
            if self.focus_key == Some("rename-space") { self.focus_key = None; }
        }
        let name = sp.name.clone();
        let mut remembered = 0usize;
        for t in sp.tabs {
            self.close_page(&t);
            if !t.is_blank() && !t.private {
                self.remember_closed(Closed { space: sp.id, url: t.url, title: t.title });
                remembered += 1;
            }
        }
        if replacing {
            let active = self.space().active;
            if self.space().tabs.is_empty() { self.replacement_blank(); } else { self.select_forced(active); }
        }
        if remembered > 0 {
            let hint = self.settings.shortcuts.hint(crate::keys::Shortcut::ReopenClosed);
            self.say(format!("Deleted \"{name}\" · {hint} to reopen tabs"));
        }
        self.touch();
    }

    pub fn switch_space(&mut self, index: usize) {
        if index >= self.spaces.len() || index == self.current { return }
        self.show_pages(false);
        self.current = index;
        if self.space().tabs.is_empty() { self.new_tab(); return }
        let active = self.space().active;
        self.select_forced(active);
        self.touch();
    }

    /// Shows or hides the pages on screen: the active tab's and its split partner's.
    pub fn show_pages(&self, on: bool) {
        let on = on && self.panel.is_none() && !self.intro.covers();
        for tab in self.active_tab().into_iter().chain(self.split_tab()) {
            if let (Some(e), Some(p)) = (self.engine_for(tab.private), tab.page) { e.set_visible(p, on && !tab.is_blank()); }
        }
    }

    /// Opens an empty tab and puts the caret in the address field, as a new tab does.
    pub fn new_tab(&mut self) {
        self.open_tab("", false);
        self.focus_address = true;
    }

    pub fn new_private_tab(&mut self) {
        self.open_tab_with("", false, true);
        self.focus_address = true;
    }

    pub fn open_tab(&mut self, url: &str, background: bool) { self.open_tab_with(url, background, false) }

    pub fn open_tab_with(&mut self, url: &str, background: bool, private: bool) {
        self.open_at(url, private, background.then_some(self.space().active));
    }

    /// A link can come from either half of a split. Keep the active
    /// pane selected and put repeated background opens in reading order.
    pub(crate) fn open_at(&mut self, url: &str, private: bool, behind: Option<usize>) {
        let mut tab = Tab::new(self.take_key(), url, "");
        tab.private = private;
        self.insert_tab(tab, behind);
    }

    pub(crate) fn insert_tab(&mut self, mut tab: Tab, behind: Option<usize>) {
        tab.wanted = !tab.is_blank() && behind.is_none();
        let sp = self.space_mut();
        let source = behind.unwrap_or(sp.active).min(sp.tabs.len());
        let mut at = (source + 1).min(sp.tabs.len()).max(sp.pins());
        if behind.is_some() && let Some(parent) = sp.tabs.get(source).filter(|t| t.private == tab.private) {
            tab.opener = Some(parent.key);
            // Reuse artwork already in memory, only within this profile and origin.
            if let Some(site) = crate::icons::origin(&tab.url) {
                tab.icon = parent.current_icon().filter(|icon| icon.site.as_ref() == site).cloned();
            }
            at += sp.tabs[at..].iter().take_while(|t| t.opener == tab.opener && t.private == tab.private).count();
        }
        sp.edit_tabs().insert(at, tab);
        if behind.is_some() {
            if at <= sp.active && sp.tabs.len() > 1 { sp.active += 1; }
        } else {
            self.select(at);
        }
        self.touch();
    }

    pub fn select(&mut self, index: usize) {
        if index >= self.space().tabs.len() { return }
        if self.space().active == index && self.panel.is_none() && self.active_tab().is_some_and(|t| t.page.is_some()) {
            self.select_forced(index);
            return;
        }
        // Picking a tab outside the split pair ends the split.
        let key = self.space().tabs[index].key;
        let in_pair = self.space().split == Some(key) || self.space().tabs.get(self.space().active).is_some_and(|t| t.key == key);
        // Focus moving within a split shown already hides neither page (hiding one would float its
        // video).
        if !in_pair || self.panel.is_some() { self.show_pages(false); }
        if !in_pair { self.space_mut().split = None; }
        else if let Some(split) = self.space().split && split == key {
            // Focus moves within the pair: the other becomes the partner.
            let old = self.space().tabs.get(self.space().active).map(|t| t.key);
            self.space_mut().split = old;
        }
        self.panel = None;
        self.select_forced(index);
    }

    /// Makes `index` the active tab and shows it, whatever was shown before.
    fn select_forced(&mut self, index: usize) {
        if index >= self.space().tabs.len() { return }
        self.close_preview();
        if matches!(self.menu.as_ref().map(|m| m.kind), Some(MenuKind::Shortcut(_))) { self.close_menu(); }
        if self.focus_when_made != Some(self.space().tabs[index].key) { self.focus_when_made = None; }
        self.tab_cycle = None;
        self.cancel_picker();
        self.visit_number += 1;
        self.space_mut().active = index;
        let tab = &mut self.spaces[self.current].tabs[index];
        tab.chosen = self.visit_number;
        tab.last_seen = Instant::now();
        tab.wanted = !tab.is_blank();
        let url = tab.url.clone();
        self.wake_shown();
        self.show_pages(true);
        self.address = crate::address::address_field(url);
        self.editing_address = false;
        self.picks.clear();
        self.touch();
    }

    /// Resumes shown pages that were put to sleep.
    pub fn wake_shown(&mut self) {
        let keys = [self.active_tab().map(|t| t.key), self.split_tab().map(|t| t.key)];
        let (engine, private_engine) = (self.engine.clone(), self.private_engine.clone());
        for tab in self.spaces[self.current].tabs.iter_mut().filter(|t| keys.contains(&Some(t.key))) {
            tab.last_seen = Instant::now();
            tab.opener = None;
            tab.wanted = !tab.is_blank();
            let e = if tab.private { &private_engine } else { &engine };
            if let (Some(e), Some(page), true) = (e, tab.page, tab.asleep) {
                e.resume(page);
                e.set_memory_low(page, false);
                tab.asleep = false;
            }
        }
    }

    /// Ctrl+Tab walks one snapshot per hold of Ctrl. Restore the previous
    /// rank of any tab we pass over: only the final choice moves to the front.
    /// Use keys so pinning, dragging or closing a tab can't retarget a step.
    pub fn cycle_recent(&mut self, step: isize) {
        if self.space().tabs.len() < 2 { return }
        let Some(current) = self.active_tab().map(|t| t.key) else { return };
        let order = if let Some((keys, previous)) = self.tab_cycle.take() {
            // select_forced ends a cycle whenever any other action changes tabs.
            let i = self.space().active;
            self.space_mut().tabs[i].chosen = previous;
            keys
        } else {
            let mut tabs: Vec<_> = self.space().tabs.iter().collect();
            // Never-shown tabs follow visited ones, in column order.
            tabs.rotate_left(self.space().active);
            tabs.sort_by_key(|t| (t.key != current, std::cmp::Reverse(t.chosen)));
            tabs.into_iter().map(|t| t.key).collect()
        };
        let Some(at) = order.iter().position(|key| *key == current) else { return };
        let n = order.len() as isize;
        for offset in 1..=n {
            let k = (at as isize + offset * step).rem_euclid(n);
            if let Some(i) = self.space().index_of(order[k as usize]) {
                let old = self.space().tabs[i].chosen;
                self.select(i);
                self.tab_cycle = Some((order, old));
                return;
            }
        }
    }

    // A foreground page supersedes the inline rename and any queued
    // field focus, including while its controller is still being made.
    fn leave_fields(&mut self) {
        self.renaming = None;
        self.focus_key = None;
        self.end_editing();
        self.leave_address();
    }

    /// A click in the shell can change the foreground page before the new
    /// WebView exists. Use the same focus handoff as keyboard tab commands.
    /// Closing or moving a background tab must leave the current field alone.
    pub fn tab_action(&mut self, tx: &mut rune::Tx, action: impl FnOnce(&mut Self)) {
        let visit = self.visit_number;
        action(self);
        if self.visit_number != visit { self.focus_selection(tx); }
    }

    pub fn focus_selection(&mut self, tx: &mut rune::Tx) {
        if self.panel.is_some() {
            // Panel search belongs to the panel. The address field belongs
            // to the old page, possibly in a different browsing mode.
            if tx.focused() == Some("address") { tx.blur(); }
            self.leave_address();
            self.end_editing();
        } else {
            tx.blur();
            self.focus_tab();
        }
    }

    /// Selection moves the caret with the tab, even for a restored
    /// page with no controller yet, or a new tab reached from a folded column.
    pub fn focus_tab(&mut self) {
        if self.panel.is_some() { return }
        self.leave_fields();
        self.close_menu();
        self.end_peek();
        let Some(t) = self.active_tab() else { return };
        if t.is_blank() {
            self.focus_address = true;
        } else if let Some(e) = self.engine_for(t.private) && let Some(page) = t.page && e.has_controller(page) {
            self.focus_when_made = None;
            e.focus(page);
        } else {
            self.focus_when_made = Some(t.key);
        }
    }

    pub fn cycle(&mut self, step: isize) {
        let n = self.space().tabs.len() as isize;
        if n == 0 { return }
        let next = (self.space().active as isize + step).rem_euclid(n) as usize;
        self.select(next);
    }

    pub fn close(&mut self, index: usize) {
        let space_id = self.space().id;
        let Some(t) = self.space_mut().tabs.get_mut(index) else { return };
        let tab = if t.pinned { t.reset_pin() } else { self.space_mut().edit_tabs().remove(index) };
        self.close_page(&tab);
        let (key, kept_pin) = (tab.key, tab.pinned);
        if !kept_pin && !tab.private && !tab.is_blank() {
            self.remember_closed(Closed { space: space_id, url: tab.url, title: tab.title });
        }
        self.after_removal(index, key, kept_pin, tab.private);
    }

    /// Reopen Closed goes back this far; older ones are let go, so a long day of closing tabs
    /// doesn't keep growing.
    fn remember_closed(&mut self, closed: Closed) {
        if self.closed.len() >= MAX_CLOSED { self.closed.remove(0); }
        self.closed.push(closed);
    }

    /// Closing a page also retires work addressed to its old controller
    /// or tab key. A closed pin will use the same key again.
    fn close_page(&mut self, tab: &Tab) {
        let key = tab.key;
        if self.focus_when_made == Some(key) { self.focus_when_made = None; }
        if self.find_when_shown.is_some_and(|(_, k)| k == key) { self.find_when_shown = None; }
        if self.dragging.is_some_and(|d| d.key == key) { self.dragging = None; }
        if self.ambient_asked == Some(key) { self.ambient_asked = None; }
        self.ambient_due.retain(|(k, _)| *k != key);
        self.recapture.retain(|&k| k != key);
        self.stale_shots.retain(|&k| k != key);
        self.shots.remove(&key);
        if let Some(page) = tab.page {
            if self.fullscreen_page == Some(page) { self.end_page_fullscreen(); }
            self.prompts.retain(|p| p.page != page);
            self.pictures_asked.remove(&page);
            self.ask_again.retain(|&p| p != page);
            if let Some(e) = self.engine_for(tab.private) { e.close_tab(page); }
        }
    }

    /// Closing the last page behind a panel leaves the panel and its
    /// search in place. A regular blank is ready when the panel closes.
    fn replacement_blank(&mut self) {
        if self.panel.is_none() { self.new_tab(); return }
        let blank = Tab::new(self.take_key(), "", "");
        let sp = self.space_mut();
        let at = sp.active.min(sp.tabs.len()).max(sp.pins());
        sp.edit_tabs().insert(at, blank);
        self.select_forced(at);
    }

    /// A split always ends on removal of either pane, even when a pin
    /// keeps its slot or the live page moves to another space.
    fn after_removal(&mut self, index: usize, key: u64, kept_pin: bool, private: bool) {
        if self.space().split == Some(key) { self.space_mut().split = None; }
        let active = self.space().active;
        if index == active {
            let partner = self.space_mut().split.take().and_then(|k| self.space().index_of(k));
            let tabs = &self.space().tabs;
            // Follow the neighbouring tab in the same mode. Only return
            // to regular tabs after the last private tab has closed.
            let neighbour = |private| {
                let eligible = |t: &Tab| !t.pinned && t.private == private;
                tabs.iter().enumerate().skip(index).find_map(|(i, t)| eligible(t).then_some(i))
                    .or_else(|| tabs.iter().rposition(eligible))
            };
            let next = partner.or_else(|| neighbour(private))
                .or_else(|| if private { neighbour(false) } else { None });
            if let Some(next) = next { self.select_forced(next); } else { self.replacement_blank(); }
        } else if !kept_pin && index < active {
            self.space_mut().active -= 1;
        }
        self.touch();
    }

    pub fn close_others(&mut self, index: usize) {
        let Some(keep) = self.space().tabs.get(index).map(|t| t.key) else { return };
        self.select(index);
        let doomed: Vec<u64> = self.space().tabs.iter().filter(|t| !t.pinned && t.key != keep).map(|t| t.key).collect();
        let count = doomed.len();
        for key in doomed { if let Some(i) = self.space().index_of(key) { self.close(i); } }
        if count > 0 {
            let hint = self.settings.shortcuts.hint(crate::keys::Shortcut::ReopenClosed);
            self.say(format!("Closed {count} {} · {hint} to reopen", if count == 1 { "tab" } else { "tabs" }));
        }
    }

    pub fn close_below(&mut self, index: usize) {
        let doomed: Vec<u64> = self.space().tabs.iter().skip(index + 1).filter(|t| !t.pinned).map(|t| t.key).collect();
        let count = doomed.len();
        for key in doomed { if let Some(i) = self.space().index_of(key) { self.close(i); } }
        if count > 0 {
            let hint = self.settings.shortcuts.hint(crate::keys::Shortcut::ReopenClosed);
            self.say(format!("Closed {count} {} · {hint} to reopen", if count == 1 { "tab" } else { "tabs" }));
        }
    }

    pub fn reopen_closed(&mut self) {
        let Some(c) = self.closed.pop() else { return };
        if let Some(i) = self.spaces.iter().position(|sp| sp.id == c.space) { self.switch_space(i); }
        self.open_tab(&c.url, false);
        let sp = self.space_mut();
        let active = sp.active;
        sp.tabs[active].title = c.title;
    }

    pub fn duplicate(&mut self, index: usize) {
        let Some(t) = self.space().tabs.get(index) else { return };
        let (url, private) = (t.url.clone(), t.private);
        if index != self.space().active { self.select(index); }
        self.open_tab_with(&url, false, private);
    }

    pub fn toggle_pin(&mut self, index: usize) {
        let sp = self.space_mut();
        if index >= sp.tabs.len() || sp.tabs[index].private { return }
        let active_key = sp.tabs.get(sp.active).map(|t| t.key);
        let mut tab = sp.edit_tabs().remove(index);
        tab.opener = None;
        tab.pinned = !tab.pinned;
        if tab.pinned {
            tab.home_url = tab.url.clone();
            tab.home_icon = tab.current_icon().cloned();
        } else {
            tab.home_icon = None;
        }
        // Pins sit first; a tab joins them at their end, and an unpinned tab heads the rest.
        let at = sp.pins();
        sp.tabs.insert(at, tab);
        if let Some(k) = active_key { sp.active = sp.index_of(k).unwrap_or(0); }
        if sp.active == at { self.sidebar_selection = None; }
        self.touch();
    }

    pub fn begin_tab_drag(&mut self, key: u64) {
        let sp = self.space();
        let pins = sp.pins();
        self.dragging = sp.index_of(key).filter(|&i| i >= pins).map(|i| TabDrag {
            key, start: i - pins, space: sp.id, opener: sp.tabs[i].opener,
            before: (i > pins).then(|| sp.tabs[i - 1].key),
            after: sp.tabs.get(i + 1).map(|t| t.key),
        });
    }

    pub fn drag_tab_by(&mut self, key: u64, rows: isize) {
        let Some(d) = self.dragging.filter(|d| d.key == key && d.space == self.space().id) else { return };
        if let Some(i) = self.space().index_of(key) && !self.space().tabs[i].pinned {
            self.move_tab(i, self.space().pins() + d.start.saturating_add_signed(rows));
        }
    }

    pub fn finish_tab_drag(&mut self, key: u64, cancelled: bool) {
        let Some(d) = self.dragging.take_if(|d| d.key == key) else { return };
        if !cancelled { return }
        let Some((si, i)) = self.locate(key) else { return };
        let sp = &self.spaces[si];
        if sp.id != d.space || sp.tabs[i].pinned { return }
        // Pinning a neighbour removes it from the original group. Only
        // follow surviving ordinary tabs, accounting for removing this one.
        let pins = sp.pins();
        let neighbour = |k| sp.index_of(k).filter(|&j| j >= pins);
        let target = d.after.and_then(neighbour).map(|j| j - usize::from(i < j))
            .or_else(|| d.before.and_then(neighbour).map(|j| j + usize::from(i > j)))
            .unwrap_or(pins + d.start);
        self.move_tab_in(si, i, target);
        let sp = &mut self.spaces[si];
        if let Some(i) = sp.index_of(key) && !sp.tabs[i].wanted {
            sp.tabs[i].opener = d.opener.filter(|&k| sp.index_of(k).is_some());
        }
    }

    /// Moves the tab at `from` to `to` within its group (pins among pins, tabs among tabs).
    pub fn move_tab(&mut self, from: usize, to: usize) {
        self.move_tab_in(self.current, from, to);
    }

    fn move_tab_in(&mut self, space: usize, from: usize, to: usize) {
        let sp = &mut self.spaces[space];
        if from >= sp.tabs.len() { return }
        let pins = sp.pins();
        let (lo, hi) = if sp.tabs[from].pinned { (0, pins.saturating_sub(1)) } else { (pins, sp.tabs.len() - 1) };
        let to = to.clamp(lo, hi);
        if to == from { return }
        let active_key = sp.tabs.get(sp.active).map(|t| t.key);
        let mut tab = sp.edit_tabs().remove(from);
        tab.opener = None;
        sp.tabs.insert(to, tab);
        if let Some(k) = active_key { sp.active = sp.index_of(k).unwrap_or(0); }
        if space == self.current && sp.active == to { self.sidebar_selection = None; }
        self.touch();
    }

    /// Sends a tab to another space (its page comes along).
    pub fn move_to_space(&mut self, index: usize, target: usize) {
        if target >= self.spaces.len() || target == self.current || index >= self.space().tabs.len() { return }
        let mut tab = self.space_mut().edit_tabs().remove(index);
        let (key, private) = (tab.key, tab.private);
        if let Some(page) = tab.page {
            if self.fullscreen_page == Some(page) { self.end_page_fullscreen(); }
            if let Some(e) = self.engine_for(tab.private) { e.set_visible(page, false); }
        }
        tab.pinned = false;
        tab.opener = None;
        tab.home_icon = None;
        // Selection recency belongs to the space where it happened.
        tab.chosen = 0;
        let dest = &mut self.spaces[target];
        let at = dest.tabs.len();
        dest.edit_tabs().push(tab);
        if dest.tabs.len() == 1 { dest.active = at; }
        self.after_removal(index, key, false, private);
    }

    /// Shows the tab at `index` beside the active one.
    pub fn split_with(&mut self, index: usize) {
        let sp = self.space();
        if index >= sp.tabs.len() || index == sp.active { return }
        let key = sp.tabs[index].key;
        self.show_pages(false);
        let sp = self.space_mut();
        sp.split = Some(key);
        sp.split_swapped = false;
        self.panel = None;
        let active = self.space().active;
        self.select_forced(active);
    }

    /// Swaps the left and right panes of the active split view.
    pub fn swap_split(&mut self) {
        if self.split_tab().is_none() { return }
        let sp = self.space_mut();
        sp.split_swapped = !sp.split_swapped;
        sp.split_ratio = (1.0 - sp.split_ratio).clamp(0.2, 0.8);
        self.touch();
    }

    /// Sets the left pane width fraction for split view, clamped to `[0.2, 0.8]`.
    pub fn set_split_ratio(&mut self, ratio: f32) {
        if self.split_tab().is_none() || !ratio.is_finite() { return }
        self.space_mut().split_ratio = ratio.clamp(0.2, 0.8);
    }

    pub fn unsplit(&mut self) {
        if let Some(t) = self.split_tab() && let (Some(e), Some(p)) = (self.engine_for(t.private), t.page) { e.set_visible(p, false); }
        let sp = self.space_mut();
        sp.split = None;
        sp.split_swapped = false;
        sp.split_ratio = 0.5;
        self.split_drag_start = None;
        self.touch();
    }

    pub fn toggle_mute(&mut self, index: usize) {
        if let Some(key) = self.space().tabs.get(index).map(|t| t.key) { self.toggle_mute_tab(key) }
    }

    /// Mutes or unmutes a tab in any space.
    pub fn toggle_mute_tab(&mut self, key: u64) {
        let Some((si, i)) = self.locate(key) else { return };
        let t = &self.spaces[si].tabs[i];
        let (muted, private, page) = (!t.muted, t.private, t.page);
        if let (Some(e), Some(p)) = (self.engine_for(private), page) { e.set_muted(p, muted); }
        self.spaces[si].tabs[i].muted = muted;
    }

    /// Where a tab is: its space, and its place in that space.
    pub fn locate(&self, key: u64) -> Option<(usize, usize)> {
        self.spaces.iter().enumerate().find_map(|(si, sp)| sp.index_of(key).map(|i| (si, i)))
    }

    /// Brings a tab to the screen, from whichever space it is in.
    pub fn show_tab(&mut self, key: u64) {
        let Some((si, i)) = self.locate(key) else { return };
        if si != self.current {
            self.show_pages(false);
            self.current = si;
        }
        self.select(i);
    }

    /// A tab playing sound that isn't on screen, for the top bar's island; muted ones count, so
    /// the island still offers to unmute.
    pub fn heard_elsewhere(&self) -> Option<&Tab> {
        let sp = self.space();
        let on_screen = |t: &Tab| self.panel.is_none() && (sp.tabs.get(sp.active).is_some_and(|a| a.key == t.key) || self.split_tab().is_some_and(|o| o.key == t.key));
        self.spaces.iter().flat_map(|sp| sp.tabs.iter()).find(|t| t.playing && !on_screen(t))
    }

    /// Whether what a tab or download does may be named here: a private one only while a private
    /// tab is in front.
    pub fn may_name(&self, private: bool) -> bool { !private || self.active_tab().is_some_and(|t| t.private) }

    pub fn column_parts(&self, tab: &Tab) -> (String, Option<String>) {
        if self.may_name(tab.private) { tab.label_parts() } else { ("Private tab".into(), None) }
    }

    pub fn column_label(&self, tab: &Tab) -> String {
        if self.may_name(tab.private) { tab.label() } else { "Private tab".into() }
    }

    /// A tab whose page failed gets a fresh page.
    pub fn retry(&mut self, key: u64) {
        let Some(i) = self.space().index_of(key) else { return };
        let tab = &mut self.spaces[self.current].tabs[i];
        tab.failed = None;
        tab.wanted = true;
        if let Some(page) = tab.page {
            let private = tab.private;
            if let Some(e) = self.engine_for(private) { e.reload(page); }
        }
    }

    pub fn zoom(&mut self, factor: Option<f64>) {
        let Some(i) = self.space().tabs.get(self.space().active).map(|_| self.space().active) else { return };
        let tab = &mut self.spaces[self.current].tabs[i];
        tab.zoom = match factor { Some(f) => zoom_step(tab.zoom, f > 1.0), None => 1.0 };
        let (zoom, private, page, key, doc) = (tab.zoom, tab.private, tab.page, tab.key, tab.doc);
        let Some(p) = page else { return };
        if let Some(e) = self.engine_for(private) { e.set_zoom(p, zoom); }
        // Under a menu the page shows as a picture: a new one shows the new size. One picture is
        // asked of a page at a time; with one on its way, another is asked when it comes.
        if self.pages_covered {
            if self.picture_pending(p) {
                if !self.ask_again.contains(&p) { self.ask_again.push(p); }
            } else if let Some(e) = self.engine_for(private) {
                e.capture_png(p);
                self.pictures_asked.insert(p, (doc, Instant::now()));
            }
            if !self.recapture.contains(&key) { self.recapture.push(key); }
        }
        // The menu's zoom row shows the size itself.
        if self.menu.is_none() { self.say(format!("Zoom {:.0}%", zoom * 100.0)); }
    }

    pub fn toggle_shield(&mut self) {
        let Some(b) = &self.shield else { return };
        let mut b = b.borrow_mut();
        let on = !b.prefs().enabled;
        b.set_enabled(on);
        if let Err(e) = b.save_prefs(&crate::shield::dir()) { eprintln!("exo-browser: blocking setting not saved: {e}"); }
        drop(b);
        self.say(if on { "Blocking is on. Reload pages to apply." } else { "Blocking is off. Reload pages to apply." });
    }

    pub fn toggle_allow(&mut self, host: &str) {
        let Some(b) = &self.shield else { return };
        let mut b = b.borrow_mut();
        let allowed = !b.prefs().allowed_sites.contains(host);
        b.allow_site(host, allowed);
        if let Err(e) = b.save_prefs(&crate::shield::dir()) { eprintln!("exo-browser: site setting not saved: {e}"); }
        drop(b);
        if self.active_tab().and_then(|t| exo_shield::site_of(&t.url)).as_deref() == Some(host) {
            self.with_page(|e, t| e.reload(t));
        }
    }

    pub fn unhide_site(&mut self, host: &str) {
        let Some(b) = &self.shield else { return };
        let mut b = b.borrow_mut();
        b.unhide_all_on_site(host);
        if let Err(e) = b.save_prefs(&crate::shield::dir()) { eprintln!("exo-browser: site setting not saved: {e}"); }
        drop(b);
        if self.active_tab().and_then(|t| exo_shield::site_of(&t.url)).as_deref() == Some(host) {
            self.with_page(|e, t| e.reload(t));
        }
        self.say(format!("Everything you hid on {host} is back."));
    }

    /// Adds a bookmark directly from a user-typed URL (e.g. Start page quick-add).
    pub fn add_bookmark_direct(&mut self, raw_url: &str, raw_title: &str, folder: &[String]) -> bool {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() { return false }
        let url = if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };
        let url = exo_url::without_userinfo(&url);
        let title = raw_title.trim();
        let title = if title.is_empty() { crate::urls::host_label(&url) } else { title.to_string() };
        let Some(store) = &mut self.store else { return false };
        if store.add_bookmark(&url, &title, folder) == 0 {
            self.say("Enter a valid web address (e.g. github.com).");
            return false;
        }
        self.panel_dirty = true;
        self.start_key = 0;
        self.say(format!("Bookmarked {title}."));
        true
    }

    /// A line in a panel was picked: the page opens in the blank active tab, else a new one.
    pub fn open_from_panel(&mut self, url: &str) {
        let private = self.active_tab().is_some_and(|t| t.private);
        if self.active_tab().is_some_and(|t| t.is_blank()) { self.go(url); }
        else {
            self.open_tab_with(url, false, private);
            self.focus_tab();
        }
    }

    pub fn forget_page(&mut self, url: &str) {
        if !self.store.as_mut().is_some_and(|store| store.forget_url(url).is_ok()) {
            self.say("Couldn't remove this page from history. Try again.");
            return;
        }
        self.panel_dirty = true;
        self.start_key = 0;
    }

    pub fn remove_bookmark(&mut self, id: i64) {
        if !self.store.as_mut().is_some_and(|store| store.remove_bookmark(id)) {
            self.say("Couldn't remove this bookmark. Try again.");
            return;
        }
        self.panel_dirty = true;
        self.start_key = 0;
    }

    /// List controls can survive until the next layout, including after
    /// an edit of the query. A matching number alone cannot identify a row.
    pub(crate) fn displayed_download(&self, row: &Rc<exo_store::StoredDownload>) -> bool {
        self.panel == Some(Panel::Downloads) && !self.panel_dirty && self.panel_query == self.find.text.trim()
            && self.saved_downloads.contains(row)
    }

    pub fn forget_download(&mut self, row: &Rc<exo_store::StoredDownload>) -> bool {
        if !self.displayed_download(row) { return false }
        let removed = self.store.as_mut().is_some_and(|store| matches!(store.forget_matching_download(row), Ok(true)));
        if !removed { self.say("Couldn't remove this download. Check the list and try again."); }
        self.panel_dirty = true;
        removed
    }

    pub fn reveal_download(&mut self, row: &Rc<exo_store::StoredDownload>) {
        if row.entry.state != exo_store::DownloadState::Completed || !self.displayed_download(row) { return }
        let current = self.store.as_ref().and_then(|s| s.download(row.entry.id).ok().flatten());
        if current.as_ref() != Some(row.as_ref()) {
            self.panel_dirty = true;
            self.say("This download changed. Check the list and try again.");
            return;
        }
        self.reveal_file(row.entry.path.clone(), row.file_id.clone());
    }

    /// Opens the folder dialog (once; a second press while it is open does nothing).
    pub fn choose_download_folder(&mut self) {
        if self.picking_folder.is_none() {
            self.picking_folder = Some(crate::platform::download::pick_folder(self.download_dir.clone()));
        }
    }

    /// The chosen folder if it is still there, else Downloads. Both engines save there.
    pub fn apply_download_folder(&mut self) {
        self.download_dir = self.settings.download_folder.clone().filter(|p| p.is_dir())
            .unwrap_or_else(crate::platform::downloads_dir);
        for e in [&self.engine, &self.private_engine].into_iter().flatten() { e.set_download_folder(self.download_dir.clone()); }
    }

    /// One selection at a time; a second press while Explorer is still
    /// answering the first changes nothing.
    fn reveal_file(&mut self, path: String, original: Option<Vec<u8>>) {
        if self.revealing.is_none() {
            self.revealing = Some(crate::platform::download::reveal_in_background(path, original));
        }
    }

    fn record_finished(&mut self, entry: &exo_store::DownloadEntry, file_id: Option<&[u8]>) {
        let Some(store) = &mut self.store else { return };
        let saved = match file_id {
            Some(tag) => store.record_download_file(entry, tag).is_ok(),
            None => store.record_download(entry) != 0,
        };
        if !saved { self.say("Couldn't save this download to the list."); }
    }

    /// A completion's file identity landed (or never will): show its
    /// folder action and record it. Without an identity, keep only the
    /// file's name, never a path Explorer could be sent to.
    fn land_download(&mut self, check: DownloadCheck, file: Option<exo_webview::download::Destination>) {
        let DownloadCheck { id, private, mut entry, .. } = check;
        let file_id = file.and_then(|f| f.file_id);
        if file_id.is_none() {
            entry.path = std::path::Path::new(&entry.path).file_name()
                .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            d.file_id = file_id.clone();
            d.path = entry.path.clone();
        }
        if !private { self.record_finished(&entry, file_id.as_deref()); }
        if self.panel == Some(Panel::Downloads) { self.panel_dirty = true; }
    }

    /// Completions whose file check has finished since the last poll.
    pub fn tend_downloads(&mut self) -> bool {
        let mut changed = false;
        if let Some(revealed) = &self.revealing {
            let answer = match revealed.try_recv() {
                Ok(answer) => Some(answer),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("Couldn’t show this file in its folder.")),
            };
            if let Some(answer) = answer {
                self.revealing = None;
                if let Err(reason) = answer {
                    self.panel_dirty = true;
                    self.say(reason);
                }
                changed = true;
            }
        }
        if let Some(picking) = &self.picking_folder {
            let answer = match picking.try_recv() {
                Ok(answer) => Some(answer),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
            };
            if let Some(answer) = answer {
                self.picking_folder = None;
                if let Some(folder) = answer && self.settings.download_folder.as_ref() != Some(&folder) {
                    let mut next = self.settings.clone();
                    next.download_folder = Some(folder);
                    self.set_settings(next);
                }
                changed = true;
            }
        }
        let mut i = 0;
        while i < self.download_checks.len() {
            let Some(file) = self.download_checks[i].pending.ready() else { i += 1; continue };
            let check = self.download_checks.remove(i);
            self.land_download(check, Some(file));
            changed = true;
        }
        changed
    }

    /// Closing: give outstanding checks a bounded wait, then record the
    /// rest without an identity rather than lose them.
    pub fn settle_downloads(&mut self, limit: Duration) {
        let until = Instant::now() + limit;
        for check in std::mem::take(&mut self.download_checks) {
            let file = check.pending.wait(until.saturating_duration_since(Instant::now()));
            self.land_download(check, file);
        }
    }

    /// Only the completion shown on the bar can reveal a file. Another
    /// transfer could have started or finished while the pointer was down.
    pub fn recent_download(&self) -> Option<&Download> {
        if self.downloads.iter().any(|d| d.done.is_none()) { return None }
        self.downloads.iter()
            .filter(|d| d.just_ended() && !matches!(d.done, Some(exo_webview::DownloadState::Cancelled)))
            .max_by_key(|d| d.ended)
    }

    fn recent_download_target(&self, id: exo_webview::DownloadId) -> Option<(&str, &[u8])> {
        let d = self.recent_download()?;
        (d.id == id && matches!(d.done, Some(exo_webview::DownloadState::Completed)) && self.may_name(d.private))
            .then_some((d.path.as_str(), d.file_id.as_deref()?))
    }

    pub fn reveal_recent_download(&mut self, id: exo_webview::DownloadId) {
        if let Some((path, tag)) = self.recent_download_target(id) {
            let (path, tag) = (path.to_owned(), tag.to_vec());
            self.reveal_file(path, Some(tag));
        }
    }

    pub fn rename_space(&mut self, id: u64, name: &str) {
        let name = name.trim();
        if let Some(sp) = self.spaces.iter_mut().find(|sp| sp.id == id) && !name.is_empty() { sp.name = name.to_string(); }
        self.renaming = None;
        self.touch();
    }

    pub fn go(&mut self, input: &str) {
        self.close_preview();
        self.cancel_picker();
        self.end_peek();
        let url = urls::resolve_with(input, self.settings.search);
        let Some(index) = self.space().tabs.get(self.space().active).map(|_| self.space().active) else { return };
        let private = self.space().tabs[index].private;
        let engine = self.engine_for(private);
        self.dismiss_panel();
        let tab = &mut self.spaces[self.current].tabs[index];
        tab.url = url.clone();
        tab.wanted = !tab.is_blank();
        if !tab.wanted { tab.title.clear(); tab.loading = false; }
        tab.failed = None;
        if let (Some(e), Some(page)) = (&engine, tab.page) {
            e.navigate(page, &url);
            e.set_visible(page, tab.wanted);
            if tab.wanted { e.focus(page); }
        }
        // A page not made, or not live yet, takes the keys when it is.
        self.focus_when_made = (tab.wanted && !tab.page.zip(engine.as_ref()).is_some_and(|(p, e)| e.has_controller(p)))
            .then_some(tab.key);
        if !private && let Some(store) = &mut self.store { store.mark_typed(&url); }
        self.address = crate::address::address_field(url);
        self.leave_fields();
        self.touch();
    }

    /// Done with the address (it went somewhere): the field no longer wants the column, and a
    /// flown-out one goes at once, so a page not made yet can mount and load.
    pub fn leave_address(&mut self) {
        self.address_focused = false;
        self.focus_address = false;
        if self.fly.take().is_some() {
            self.prompts_seen = self.visible_prompts().map(|p| p.id).collect();
            if self.menu.is_none() && self.peek.is_none() { self.uncover(); }
        }
    }

    /// Takes the line picked under the address field.
    pub fn take_pick(&mut self, pick: Pick) {
        match pick {
            Pick::Tab { key, .. } => {
                // A space can move or disappear while suggestions are visible.
                // Resolve the tab's identity at selection, never the old index.
                self.show_tab(key);
                self.focus_tab();
            }
            other => self.go(other.url()),
        }
    }

    pub fn end_editing(&mut self) {
        self.editing_address = false;
        self.picks.clear();
        self.pick = None;
        self.picked_for.clear();
    }

    /// Esc in the address field: the page's address comes back.
    pub fn cancel_editing(&mut self) {
        self.end_editing();
        let url = self.active_tab().map(|t| t.url.clone()).unwrap_or_default();
        self.address = crate::address::address_field(url);
    }

    /// Opens a glass menu. Pages on screen are hidden behind their pictures while it is open, so the
    /// menu can pass over them.
    pub fn open_menu(&mut self, kind: MenuKind, at: Option<(f32, f32)>) {
        self.close_preview();
        self.cancel_picker();
        if self.menu.as_ref().is_some_and(|m| m.kind == kind && at.is_none()) { self.close_menu(); return }
        if self.palette_open() { self.close_menu(); }
        self.menu = Some(OpenMenu { kind, at, submenu: None, since: Instant::now() });
        self.picture_pages();
    }

    pub fn close_menu(&mut self) {
        if self.palette_open() {
            self.palette = Default::default();
            self.focus_key = None;
        }
        self.menu = None;
        if self.peek.is_none() && self.fly.is_none() { self.uncover(); }
    }

    /// Only the pages on screen keep a picture (each is a full window's worth of pixels).
    pub fn prune_shots(&mut self) {
        if self.pages_covered || self.shots.is_empty() { return }
        let on_screen = [self.active_tab().map(|t| t.key), self.split_tab().map(|t| t.key)];
        self.shots.retain(|&k, _| on_screen.contains(&Some(k)));
    }

    /// Whether the column shows whole: unfolded, or flown out over the page.
    pub fn full_column(&self) -> bool { !self.folded || self.fly.is_some() }

    /// Flies the folded column out over a picture of the page.
    pub fn start_fly(&mut self) {
        if !self.folded || self.fly.is_some() { return }
        self.fly = Some(Instant::now());
        self.picture_pages();
    }

    /// Puts the flown-out column away.
    pub fn end_fly(&mut self) {
        if self.fly.take().is_none() { return }
        self.prompts_seen = self.visible_prompts().map(|p| p.id).collect();
        if self.address_focused || self.editing_address { self.cancel_editing(); }
        if self.menu.is_none() && self.peek.is_none() { self.uncover(); }
    }

    /// The column flies out while the address field or a site's question needs it, and goes away
    /// once neither does. Never over a page filling the screen (nothing would show over it). True
    /// when that changed.
    pub fn tend_fly(&mut self) -> bool {
        // A question is put away by name: a new one arriving as another goes still flies out.
        let unseen = if self.prompts.is_empty() && self.prompts_seen.is_empty() {
            false
        } else {
            let open: Vec<_> = self.visible_prompts().map(|p| p.id).collect();
            self.prompts_seen.retain(|id| open.contains(id));
            open.iter().any(|id| !self.prompts_seen.contains(id))
        };
        let wanted = self.focus_address || self.address_focused || self.editing_address || unseen;
        let can = self.folded && !self.page_fullscreen;
        match self.fly {
            None if can && wanted => { self.start_fly(); true }
            Some(_) if self.page_fullscreen => { self.end_fly(); true }
            // A moment's grace while the field takes the keyboard.
            Some(since) if (!wanted || !can) && since.elapsed() > FLY_GRACE => {
                self.fly = None;
                if self.menu.is_none() && self.peek.is_none() { self.uncover(); }
                true
            }
            _ => false,
        }
    }

    /// Pictures each page on screen as it is now (a copy of the screen, at once), else asks the
    /// engine for one; then covers them if every one is pictured.
    pub(crate) fn picture_pages(&mut self) {
        if self.pages_covered || self.panel.is_some() { return }
        let mut grabbed = Vec::new();
        let mut asked = Vec::new();
        for tab in self.active_tab().into_iter().chain(self.split_tab()) {
            let (Some(e), Some(p)) = (self.engine_for(tab.private), tab.page) else { continue };
            match e.grab(p) {
                Some((w, h, rgba)) => grabbed.push((tab.key, rune::Pixels::from_rgba(w, h, rgba))),
                // One picture asked of a page at a time, so each answer is known to be of its document.
                None if !self.picture_pending(p) => { e.capture_png(p); asked.push((p, (tab.doc, Instant::now()))); }
                None => {}
            }
        }
        self.pictures_asked.extend(asked);
        let now = Instant::now();
        for (key, px) in grabbed { self.shots.insert(key, (now, px)); }
        self.cover_pages();
    }

    /// Whether a picture asked of this page is still on its way (one that took over 3 s is
    /// given up on).
    fn picture_pending(&self, page: TabId) -> bool {
        self.pictures_asked.get(&page).is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(3))
    }

    /// Takes the pictures decoded since the last poll; true when one arrived.
    pub fn take_pictures(&mut self) -> bool {
        let done: Vec<_> = std::mem::take(&mut *self.pictures.lock().unwrap_or_else(|e| e.into_inner()));
        if done.is_empty() { return false }
        let on_screen = [self.active_tab().map(|t| t.key), self.split_tab().map(|t| t.key)];
        for (page, doc, full, small) in done {
            let Some((si, ti)) = self.find_page(page) else { continue };
            let t = &mut self.spaces[si].tabs[ti];
            // Taken of a document the page has since left.
            if t.doc != doc { continue }
            if let Some(small) = small { t.ambient = Some(small); }
            // While covered, the picture on screen stays as it is, unless the page was zoomed
            // under the menu and this shows it at its new size.
            let key = t.key;
            let fresh = self.recapture.contains(&key);
            // Kept for the last picture asked after a zoom.
            if fresh && !self.pictures_asked.contains_key(&page) { self.recapture.retain(|k| *k != key); }
            let t = &mut self.spaces[si].tabs[ti];
            if !self.pages_covered || fresh || !self.shots.contains_key(&t.key) { self.shots.insert(t.key, (Instant::now(), full)); }
        }
        // Only pages on screen keep a picture (each is a full window's worth of pixels).
        self.shots.retain(|&k, _| on_screen.contains(&Some(k)));
        true
    }

    /// Stops covering the pages. Their windows come back as they were (they never stopped
    /// drawing), over the same picture, so nothing flashes.
    pub(crate) fn uncover(&mut self) {
        if self.preview.is_some() { return }
        self.pages_covered = false;
        self.recapture.clear();
        self.ask_again.clear();
        for key in std::mem::take(&mut self.stale_shots) { self.shots.remove(&key); }
    }

    /// Whether the open menu can show: every page under it has a recent picture (or long enough
    /// passed that it can't get one).
    pub fn menu_ready(&self) -> bool { self.menu.as_ref().is_some_and(|m| self.cover_ready(m.since)) }

    fn cover_ready(&self, since: Instant) -> bool {
        if self.pages_covered || self.panel.is_some() { return true }
        let waiting = self.active_tab().into_iter().chain(self.split_tab())
            .any(|t| t.page.is_some() && !t.is_blank() && t.failed.is_none()
                && self.shots.get(&t.key).is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(4)));
        !waiting || since.elapsed() > Duration::from_millis(1500)
    }

    /// Covers the pages once what passes over them (a menu, Quiet's chrome) can show; true when
    /// that changed something. Rune puts a page's window away when its picture takes its place.
    pub fn cover_pages(&mut self) -> bool {
        if self.pages_covered { return false }
        let ready = self.menu_ready() || self.peek.as_ref().is_some_and(|p| self.cover_ready(p.since))
            || self.fly.is_some_and(|since| self.cover_ready(since))
            || self.preview.as_ref().is_some_and(|p| self.cover_ready(p.since));
        if !ready { return false }
        self.pages_covered = true;
        true
    }

    /// Quiet holds for a page; a blank tab, a panel or a page that failed keeps the chrome.
    pub fn quiet_now(&self) -> bool {
        (self.quiet || self.full_screen) && self.panel.is_none() && !self.page_fullscreen
            && self.active_tab().is_some_and(|t| !t.is_blank() && t.failed.is_none())
    }

    pub fn toggle_quiet(&mut self) {
        self.quiet = !self.quiet;
        self.end_peek();
        self.touch();
    }

    /// In Quiet, brings the top bar and the column back over a picture of the page.
    pub fn start_peek(&mut self) {
        self.reveal(true);
    }

    fn reveal(&mut self, column: bool) {
        if !self.quiet_now() { return }
        if let Some(peek) = &mut self.peek {
            if column && !peek.column {
                peek.column = true;
                peek.since = Instant::now();
            }
            return;
        }
        self.peek = Some(Peek { since: Instant::now(), column, key: self.active_tab().map(|t| t.key) });
        self.picture_pages();
    }

    pub fn end_peek(&mut self) {
        if self.peek.take().is_none() { return }
        // Dismissing with the keyboard must stick even with the pointer at
        // the same edge. A new visit to either edge reveals the controls.
        self.wait_off_edge = true;
        if self.menu.is_none() && self.fly.is_none() { self.uncover(); }
    }

    /// Quiet's edges: the pointer at the window's left or top edge brings the chrome back, and
    /// moving off it (or picking another tab) puts it away. `reach` is how far the column goes.
    /// True when that changed something.
    pub fn tend_quiet(&mut self, pointer: Option<crate::platform::Pointer>, reach: f32) -> bool {
        if self.hide_prompt().is_some() {
            let changed = self.peek.is_some();
            self.end_peek();
            return changed;
        }
        if let Some(p) = pointer && !p.at_left && !p.at_top { self.wait_off_edge = false; }
        let Some(peek) = &self.peek else {
            if self.find_when_shown.is_some() {
                self.wait_off_edge = true;
                return false;
            }
            if !self.wait_off_edge && self.quiet_now() && let Some(p) = pointer && (p.at_left || p.at_top) {
                self.reveal(p.at_left);
                return true
            }
            return false
        };
        if !self.quiet_now() || self.active_tab().map(|t| t.key) != peek.key { self.end_peek(); return true }
        if !peek.column && (pointer.is_some_and(|p| p.at_left) || self.focus_address || self.fly.is_some()) {
            self.reveal(true);
            return true;
        }
        let busy = self.menu.is_some() || self.editing_address || self.address_focused || self.focus_address
            || self.dragging.is_some() || self.renaming.is_some();
        if busy || peek.since.elapsed() < Duration::from_millis(250) { return false }
        let away = pointer.is_none_or(|p| !p.inside || ((!peek.column || p.x > reach) && p.y > exo_kit::TOP_BAR_H + 12.0));
        if away { self.end_peek(); self.wait_off_edge = false; return true }
        false
    }

    /// Pictures the page on screen when its ambient is due or missing; returns how long until the
    /// next one is due.
    pub fn tend_ambient(&mut self) -> Option<Duration> {
        let live_key = |t: &Tab| (t.page.is_some() && !t.is_blank() && t.failed.is_none()).then_some(t.key);
        let on_screen = [self.active_tab().and_then(live_key), self.split_tab().and_then(live_key)];
        // Off-screen tabs are pictured when they next show.
        if !self.ambient_due.is_empty() {
            self.ambient_due.retain(|(k, _)| on_screen.contains(&Some(*k)));
        }
        if self.panel.is_some() || self.pages_covered || self.page_fullscreen { return None }
        let now = Instant::now();
        let mut ask: [Option<u64>; 2] = [None; 2];
        let mut push_ask = |key: u64| {
            if ask[0] == Some(key) || ask[1] == Some(key) { return }
            if ask[0].is_none() { ask[0] = Some(key); } else if ask[1].is_none() { ask[1] = Some(key); }
        };
        if !self.ambient_due.is_empty() {
            self.ambient_due.retain(|(k, at)| if *at <= now { push_ask(*k); false } else { true });
        }
        if let Some(key) = on_screen[0]
            && self.ambient_asked != Some(key)
            && self.active_tab().is_some_and(|t| t.ambient.is_none() && !t.loading)
        {
            self.ambient_asked = Some(key);
            push_ask(key);
        }
        for key in ask.into_iter().flatten() {
            let Some(t) = self.active_tab().into_iter().chain(self.split_tab()).find(|t| t.key == key) else { continue };
            let (private, page, doc) = (t.private, t.page, t.doc);
            if let (Some(e), Some(p)) = (self.engine_for(private), page) && !self.picture_pending(p) {
                e.capture_png(p);
                self.pictures_asked.insert(p, (doc, Instant::now()));
            }
        }
        self.ambient_due.iter().map(|(_, at)| at.saturating_duration_since(now)).min()
    }

    pub fn open_panel(&mut self, panel: Panel) {
        self.close_preview();
        self.cancel_picker();
        self.close_menu();
        if self.panel == Some(panel) { self.close_panel(); return }
        self.picture_pages();
        self.show_pages(false);
        self.panel = Some(panel);
        self.pages.clear();
        self.saved_downloads.clear();
        self.hovered_row = None;
        self.confirm_clear = false;
        self.panel_dirty = true;
        self.panel_query.clear();
        self.find = TextEdit::default();
        if panel == Panel::Import { self.import.detect_soon(crate::waker()); }
    }

    /// An engine's browser process went away and took its pages: a new engine starts, and the
    /// pages open again from their addresses (the ones in view at once, the others when picked).
    fn engine_lost(&mut self, page: TabId) {
        // The engine says it once, from whichever page heard first (even one closed since).
        let private = self.is_private_page(page);
        if let Some(id) = self.preview_page() && self.is_private_page(id) == private {
            self.lost_pages.insert(id);
            self.close_preview();
        }
        let current = self.current;
        let mut lost = Vec::new();
        for (si, sp) in self.spaces.iter_mut().enumerate() {
            let (active, split) = (sp.active, sp.split);
            for (i, t) in sp.tabs.iter_mut().enumerate() {
                if t.private != private { continue }
                let Some(p) = t.page.take() else { continue };
                lost.push(p);
                t.loading = false;
                t.asleep = false;
                t.playing = false;
                t.wanted = si == current && (i == active || split == Some(t.key)) && !t.is_blank();
            }
        }
        if !private { lost.extend(self.agents.pages.keys().copied()); }
        // A video in full screen on a lost page can't say it left: the window goes back as F11 had it.
        if self.page_fullscreen && self.fullscreen_page.is_none_or(|p| lost.contains(&p)) {
            self.page_fullscreen = false;
            self.fullscreen_page = None;
            self.window_mode_stale = true;
        }
        // Its questions can't be answered any more.
        self.prompts.retain(|p| !lost.contains(&p.page));
        let open: Vec<_> = self.prompts.iter().map(|p| p.id).collect();
        self.prompts_seen.retain(|id| open.contains(id));
        // Its downloads stopped where they were.
        for d in self.downloads.iter_mut().filter(|d| d.done.is_none() && d.private == private) {
            d.done = Some(exo_webview::DownloadState::Interrupted("the engine stopped".into()));
            d.ended = Some(Instant::now());
            self.lost_downloads.insert(d.id);
            if !d.private && let Some(store) = &mut self.store {
                store.record_download(&exo_store::DownloadEntry {
                    id: 0, url: d.url.clone(), path: d.path.clone(), mime: String::new(), total_bytes: d.total,
                    received_bytes: d.received, started_unix: now_unix(), state: exo_store::DownloadState::Interrupted,
                });
            }
        }
        self.panel_dirty = true;
        self.lost_pages.extend(lost);
        if private {
            // Its pages stay known as private: a late event from one must never count as normal.
            self.private_engine = None;
        } else {
            self.stop_agent_runs();
            self.drop_all_agent_pages();
            // Imported cookies the engine had taken but not yet set go to the new one; only ones
            // kept since the last clear (see importer::pending_cookies).
            let data = crate::session::data_dir();
            let waiting = self.engine.as_ref().is_some_and(|e| e.cookies_waiting() > 0);
            if waiting {
                let pending = crate::importer::pending_cookies(&data);
                if !pending.is_empty() { self.cookies_on_disk = true; self.cookie_queue = pending.into(); self.cookies_refused = 0; }
            }
            self.engine = None;
            crate::start_engine(self);
        }
        self.say("The page engine stopped; Exo started it again.");
    }

    /// A panel hides both sides of a split. Restore both even if the new
    /// destination will take focus or replace only one of the pages.
    pub fn dismiss_panel(&mut self) {
        if self.panel.take().is_some() {
            self.wake_shown();
            self.show_pages(true);
        }
    }

    pub fn close_panel(&mut self) {
        if self.panel.is_none() { return }
        self.dismiss_panel();
        // The page underneath may have changed while covered and may
        // still be waiting for its native controller to mount.
        self.focus_tab();
    }

    fn find_page(&self, page: TabId) -> Option<(usize, usize)> {
        for (si, sp) in self.spaces.iter().enumerate() {
            if let Some(ti) = sp.tabs.iter().position(|t| t.page == Some(page)) { return Some((si, ti)) }
        }
        None
    }

    fn tab_of(&mut self, page: TabId) -> Option<&mut Tab> {
        let (si, ti) = self.find_page(page)?;
        Some(&mut self.spaces[si].tabs[ti])
    }

    fn sync_page_address(&mut self, page: TabId, url: String) {
        if (url.is_empty() || url == "about:blank") && let Some(t) = self.tab_of(page) {
            t.title.clear();
            t.loading = false;
            t.wanted = false;
            let (key, private) = (t.key, t.private);
            if self.focus_when_made == Some(key) { self.focus_when_made = None; }
            if let Some(e) = self.engine_for(private) { e.set_visible(page, false); }
        } else if self.active_tab().into_iter().chain(self.split_tab()).any(|t| t.page == Some(page) && !t.wanted)
            && let Some(t) = self.tab_of(page)
        {
            t.wanted = true;
            self.show_pages(!self.pages_covered);
        }
        if self.active_page() == Some(page) { self.sync_address(url); }
        self.touch();
    }

    fn is_private_page(&self, page: TabId) -> bool {
        self.private_pages.contains(&page) || self.find_page(page).is_some_and(|(si, ti)| self.spaces[si].tabs[ti].private)
    }

    /// A prompt belongs to its own page. Changing tabs can't leave another
    /// site's hostname or approval buttons in the column.
    pub fn visible_prompts(&self) -> impl Iterator<Item = &Prompt> {
        let active = self.active_tab().and_then(|t| t.page.map(|p| (p, t.private)));
        self.prompts.iter().filter(move |p| self.panel.is_none() && self.preview.is_none()
            && self.menu.is_none() && active == Some((p.page, p.private)))
    }

    pub fn answer_prompt(&mut self, id: exo_webview::PermissionId, allow: bool) {
        if !self.visible_prompts().any(|p| p.id == id) { return }
        let Some(index) = self.prompts.iter().position(|p| p.id == id) else { return };
        let prompt = self.prompts.remove(index);
        if let Some(engine) = self.engine_for(prompt.private) { engine.answer_permission(prompt.id, allow, !prompt.private); }
    }

    pub fn pause_download(&mut self, id: exo_webview::DownloadId) {
        if let Some(d) = self.downloads.iter().find(|d| d.id == id && d.done.is_none() && !d.paused) && let Some(e) = self.engine_for(d.private) { e.pause_download(id); }
    }

    pub fn resume_download(&mut self, id: exo_webview::DownloadId) {
        if let Some(d) = self.downloads.iter().find(|d| d.id == id && d.done.is_none() && d.paused) && let Some(e) = self.engine_for(d.private) { e.resume_download(id); }
    }

    pub fn cancel_download(&mut self, id: exo_webview::DownloadId) {
        if let Some(d) = self.downloads.iter().find(|d| d.id == id) && let Some(e) = self.engine_for(d.private) { e.cancel_download(id); }
    }

    /// Hides what the blocker and the user hid on this site, and darkens the page if asked.
    pub fn dress_page(&self, page: TabId, url: &str) {
        let Some(engine) = self.page_engine(page) else { return };
        if let Some(blocker) = &self.shield {
            let css = blocker.borrow().page_css(url);
            if !css.is_empty() { engine.exec_script(page, &exo_shield::Shield::inject_css_js(&css)); }
        }
        if self.settings.darken_pages { engine.exec_script(page, &exo_scripts::darken_js(true)); }
    }

    /// Applies one engine event. Returns a shortcut the page passed up, if any.
    pub fn apply(&mut self, event: Event) -> Option<crate::keys::Shortcut> {
        if let Event::Key { tab, source: source @ exo_webview::KeySource::Page(_), .. } = &event {
            // A page-first reply can take time. It cannot choose a split pane,
            // promote a covered page or interrupt a new address edit.
            if !source.current(*tab) || self.preview_page().or_else(|| self.active_page()) != Some(*tab)
                || self.editing_address || self.menu.is_some() || self.panel.is_some()
            { return None }
        }
        if self.preview_page().is_some_and(|page| Some(page) == event.tab()) && !matches!(event, Event::EngineLost { .. } | Event::NewWindow { .. }) {
            return self.preview_event(event);
        }
        if matches!(event, Event::History { .. } | Event::Navigated { .. } | Event::Created { .. } | Event::CreateFailed { .. }) {
            self.invalidate_palette();
        }
        match event {
            Event::Created { tab: page } => {
                // The keys go to it only if it is still the tab in front and nothing else took them.
                if let Some(key) = self.focus_when_made
                    && let Some(t) = self.active_tab()
                    && t.page == Some(page)
                {
                    if t.key == key && self.panel.is_none() && self.menu.is_none() && self.renaming.is_none() && !self.editing_address
                        && !self.address_focused && !self.focus_address && !self.pages_covered
                    {
                        self.with_page(|e, p| e.focus(p));
                    }
                    self.focus_when_made = None;
                }
            }
            Event::Document { tab, id } => {
                // The native side already denied pending deferrals at commit,
                // including clicks still in the queue for the old prompt.
                self.prompts.retain(|p| p.page != tab);
                if let Some(t) = self.tab_of(tab) { t.document = Some(id); }
            }
            // A page that couldn't sleep stays awake and is tried again after another while.
            Event::Suspended { tab, ok: false } => {
                if let Some(e) = self.page_engine(tab) { e.set_memory_low(tab, false); }
                if let Some(t) = self.tab_of(tab) { t.asleep = false; t.last_seen = Instant::now(); }
            }
            Event::Suspended { .. } | Event::Message { .. } | Event::FullScreen { .. } => {}
            Event::PermissionGone { request } => self.prompts.retain(|p| p.id != request),
            Event::DataCleared { ok } => {
                // Forgotten only once every clear asked for is done; a failed one is tried again
                // at the next start.
                if ok && !self.engine.as_ref().is_some_and(|e| e.clearing()) {
                    crate::importer::clear_done(&crate::session::data_dir());
                    if self.store.is_some() && !crate::icons::clear_blocked() { self.say("Browsing data cleared."); }
                }
                if !ok { self.say("The engine couldn't clear site data. Try again."); }
            }
            Event::Favicon { tab, png, url, request } => {
                let url = exo_url::without_userinfo(&url);
                let private = self.is_private_page(tab);
                if let Some(t) = self.tab_of(tab) && t.accept_icon(&url, request, &png) && !private {
                    crate::icons::remember(&url, request, &png);
                    self.start.refresh_site(&url);
                }
            }
            Event::CookiesRefused { count } => { self.cookies_refused += count; self.tell_refused_cookies(); }
            Event::Zoomed { tab, factor } => if let Some(t) = self.tab_of(tab) { t.zoom = factor },
            // A click in the other half of a split: that half comes in front.
            Event::Focused { tab } => if self.preview.is_none() && self.panel.is_none() && self.active_page() != Some(tab) {
                let sp = self.space();
                if let Some(i) = sp.split.and_then(|k| sp.index_of(k)).filter(|&i| sp.tabs[i].page == Some(tab)) { self.select(i); }
            },
            Event::ControlReleased => self.tab_cycle = None,
            Event::Key { tab, vk, ctrl, shift, alt, .. } => {
                // A key arriving late from a page a panel now covers is void.
                if self.panel.is_some() || self.preview.is_some() { return None }
                if self.active_page() != Some(tab) {
                    // From the other half of a split: that half takes the key and comes in front.
                    // From a page not on screen (closed, switched away from): dropped.
                    let sp = self.space();
                    let partner = sp.split.and_then(|k| sp.index_of(k)).filter(|&i| sp.tabs[i].page == Some(tab));
                    self.select(partner?);
                }
                return self.settings.shortcuts.page_key(vk, ctrl, shift, alt);
            }
            Event::CreateFailed { tab, error } => {
                if self.fullscreen_page == Some(tab) { self.end_page_fullscreen(); }
                if let Some(t) = self.tab_of(tab) { t.failed = Some(error); t.page = None }
            }
            Event::EngineReady => {
                if self.regular_engine_ready() { self.engine_error = None; }
            }
            Event::EngineFailed { error } => self.engine_error = Some(error),
            Event::Url { tab, url } => {
                let url = exo_url::visible_url(url);
                if let Some(t) = self.tab_of(tab) {
                    t.url = url.clone();
                    t.page_url = url.clone();
                    self.sync_page_address(tab, url);
                }
            }
            Event::Title { tab, title } => {
                let title = exo_url::visible_title(title);
                let private = self.is_private_page(tab);
                let mut url = None;
                if let Some(t) = self.tab_of(tab) && !t.is_blank() { t.title = title.clone(); url = Some(t.url.clone()); }
                if !private && let (Some(store), Some(url)) = (&mut self.store, url) {
                    store.set_title(&url, &title);
                    if self.panel == Some(Panel::History) { self.panel_dirty = true; }
                }
                self.touch();
            }
            Event::Loading { tab, loading } => if let Some(t) = self.tab_of(tab) {
                t.loading = loading;
                // A new document is on its way: pictures from now on may be of either.
                if loading { t.doc = t.doc.wrapping_add(1); }
            },
            Event::History { tab, can_back, can_forward } => if let Some(t) = self.tab_of(tab) {
                t.can_back = can_back;
                t.can_forward = can_forward;
            },
            Event::Navigated { tab, ok, url } => {
                let url = exo_url::visible_url(url);
                let private = self.is_private_page(tab);
                let mut title = String::new();
                let mut picture = None;
                let mut moved = None;
                let mut shown = None;
                if let Some(t) = self.tab_of(tab) {
                    t.loading = false;
                    t.doc = t.doc.wrapping_add(1);
                    moved = Some(t.key);
                    // A navigation that left the document as it was (a 204, a cancelled one): the
                    // tab names the document it shows, not where it set out for.
                    if !url.is_empty() && t.url != url {
                        t.url = url.clone();
                        t.page_url = url.clone();
                        shown = Some(url.clone());
                    }
                    if ok { t.failed = None; }
                    title = t.title.clone();
                    if ok { picture = Some(t.key); }
                }
                if let Some(u) = shown { self.sync_page_address(tab, u); }
                // The old page's picture no longer stands for it; while covered it stays on
                // screen until the cover lifts.
                if let Some(key) = moved {
                    if self.pages_covered { if self.shots.contains_key(&key) { self.stale_shots.push(key); } } else { self.shots.remove(&key); }
                }
                if let Some(key) = picture {
                    let now = Instant::now();
                    self.ambient_due.retain(|(k, _)| *k != key);
                    self.ambient_due.extend([(key, now + Duration::from_millis(350)), (key, now + Duration::from_millis(2500))]);
                }
                if ok && !private && url.starts_with("http") && let Some(store) = &mut self.store {
                    store.record_visit(&url, &title, now_unix());
                    if self.panel == Some(Panel::History) { self.panel_dirty = true; }
                    self.start_key = 0;
                }
                // The engine has made its password store now that a page loaded: a restart
                // brings the imported passwords in.
                if self.logins_wait_store && crate::importer::login_store(&crate::session::data_dir()).is_file() {
                    self.logins_wait_store = false;
                    self.restart_needed = true;
                    self.say("Restart to finish: the imported passwords go in then.");
                }
            }
            Event::PreviewLink { tab, document, url } => self.preview_link(tab, document, url),
            Event::PreviewDownload { .. } => {}
            Event::Thumbnail { tab, png } => {
                // A full window's picture takes a while to decode: off the UI thread.
                let asked = self.pictures_asked.remove(&tab);
                let (si, ti) = self.find_page(tab)?;
                let (doc, private) = (self.spaces[si].tabs[ti].doc, self.spaces[si].tabs[ti].private);
                // Zoomed again while this was on its way: one more, of the page as it is now.
                if let Some(i) = self.ask_again.iter().position(|p| *p == tab) {
                    self.ask_again.swap_remove(i);
                    if self.pages_covered && let Some(e) = self.engine_for(private) {
                        e.capture_png(tab);
                        self.pictures_asked.insert(tab, (doc, Instant::now()));
                    }
                }
                // Empty, not asked for, or of a document the page has since left.
                if png.is_empty() || asked.map(|a| a.0) != Some(doc) { return None }
                let done = self.pictures.clone();
                let wake = crate::waker();
                crate::icons::run_decode_job(move || {
                    let Some(full) = crate::icons::decode(&png, 8192) else { return };
                    let small = crate::icons::shrink(&full, 128);
                    done.lock().unwrap_or_else(|e| e.into_inner()).push((tab, doc, full, small));
                    if let Some(w) = wake { w(); }
                });
            }
            Event::Memory { .. } => {}
            Event::Download { tab, id, url, path, total_bytes, .. } => {
                let url = exo_url::download_source(&url).into_owned();
                let private = self.is_private_page(tab);
                // A typed address that was a file: the page stays where it was, and so does its address.
                if let Some(t) = self.tab_of(tab) && t.url != t.page_url {
                    t.url = t.page_url.clone();
                    t.loading = false;
                    let back = t.url.clone();
                    self.sync_page_address(tab, back);
                }
                self.downloads.insert(0, Download { id, private, url, path, file_id: None, received: 0, total: total_bytes, done: None, paused: false, ended: None });
            }
            Event::DownloadProgress { id, received, total } => if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                d.received = received;
                d.total = total;
            },
            Event::DownloadPaused { id, paused, received, total } => if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id && d.done.is_none()) {
                d.paused = paused;
                d.received = received.max(d.received);
                if total > 0 { d.total = total; }
            },
            Event::DownloadDone { id, state, destination, received, total } => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    d.paused = false;
                    d.received = received.max(d.received);
                    if total > 0 { d.total = total; }
                    let completed = matches!(state, exo_webview::DownloadState::Completed);
                    let pending = destination.filter(|_| completed);
                    if completed {
                        d.received = d.total.max(d.received);
                        // Never show the pre-collision suggestion in Explorer.
                        d.path = pending.as_ref().map(|p| p.path().to_owned()).unwrap_or_default();
                    }
                    let stored = match state {
                        exo_webview::DownloadState::Completed => exo_store::DownloadState::Completed,
                        exo_webview::DownloadState::Cancelled => exo_store::DownloadState::Cancelled,
                        exo_webview::DownloadState::Interrupted(_) => exo_store::DownloadState::Interrupted,
                    };
                    d.done = Some(state);
                    d.ended = Some(Instant::now());
                    let entry = exo_store::DownloadEntry {
                        id: 0, url: d.url.clone(), path: d.path.clone(), mime: String::new(), total_bytes: d.total,
                        received_bytes: d.received, started_unix: now_unix(), state: stored,
                    };
                    let private = d.private;
                    // The file is checked off the UI thread; record it when the answer lands.
                    match pending {
                        Some(pending) => self.download_checks.push(DownloadCheck { id, private, entry, pending }),
                        None => if !private { self.record_finished(&entry, None) },
                    }
                }
                // Every running one stays; of the finished, the three newest (the panel keeps them all).
                let mut finished = 0;
                self.downloads.retain(|d| d.done.is_none() || { finished += 1; finished <= 3 });
                if self.panel == Some(Panel::Downloads) { self.panel_dirty = true; }
            }
            Event::Permission { tab, request, origin, kind, .. } => {
                let private = self.is_private_page(tab);
                self.prompts.push(Prompt { page: tab, private, id: request, origin, kind });
            }
            Event::NewWindow { tab, document, url, user_initiated, background } => {
                if user_initiated { self.open_page_link(tab, document, &url, background); }
            }
            Event::Audio { tab, playing, muted } => if let Some(t) = self.tab_of(tab) { t.playing = playing; t.muted = muted },
            Event::Crashed { tab, reason } => {
                if self.fullscreen_page == Some(tab) { self.end_page_fullscreen(); }
                if let Some(t) = self.tab_of(tab) { t.failed = Some(format!("The page stopped ({reason}). Reload to try again.")); }
            }
            Event::EngineLost { tab } => self.engine_lost(tab),
            Event::Blocked { .. } => self.blocked += 1,
        }
        None
    }

    /// How long until the next tab in the back is due to sleep.
    pub fn sleep_due(&self) -> Option<Duration> {
        let after = match self.settings.sleep_minutes { 0 => return None, m => Duration::from_secs(m as u64 * 60) };
        let mut next: Option<Duration> = None;
        for (si, sp) in self.spaces.iter().enumerate() {
            for (i, t) in sp.tabs.iter().enumerate() {
                let front = si == self.current && (i == sp.active || sp.split == Some(t.key));
                if front || t.asleep || t.playing || t.page.is_none() { continue }
                let left = after.saturating_sub(t.last_seen.elapsed());
                next = Some(next.map_or(left, |n| n.min(left)));
            }
        }
        next
    }

    /// A page's video leaves full screen: asked of the page that has it, and the window goes back
    /// as F11 had it at once (a page closed or crashed can't say it left).
    pub fn end_page_fullscreen(&mut self) {
        if !self.page_fullscreen { return }
        if let Some(p) = self.fullscreen_page && let Some(e) = self.engine_for(self.private_pages.contains(&p)) {
            e.exec_script(p, "document.exitFullscreen && document.exitFullscreen().catch(() => {})");
        }
        self.page_fullscreen = false;
        self.fullscreen_page = None;
        self.window_mode_stale = true;
    }

    /// Stop outstanding artwork before a clear or shutdown. A worker
    /// holding only the weak handle can no longer deliver a batch.
    pub fn cancel_icon_restore(&mut self) { self.restore_icons = RestoreIcons::default(); }

    /// Creates pages for tabs that were picked and whose container reached the window, and puts
    /// idle hidden ones to sleep.
    pub fn tend_pages(&mut self) -> bool {
        let mut changed = self.restore_icons.poll(&mut self.spaces, self.current);
        let current = self.current;
        let sleep_after = match self.settings.sleep_minutes { 0 => None, m => Some(Duration::from_secs(m as u64 * 60)) };
        let panel_open = self.panel.is_some() || self.intro.covers();
        let needs_private = self.spaces.iter().flat_map(|sp| &sp.tabs).any(|t| t.private && t.page.is_none() && t.wanted);
        if needs_private { self.private_engine(); }
        let (engine, private_engine) = (self.engine.clone(), self.private_engine.clone());
        for (si, sp) in self.spaces.iter_mut().enumerate() {
            let active = sp.active;
            let split = sp.split;
            for (i, tab) in sp.tabs.iter_mut().enumerate() {
                let Some(engine) = (if tab.private { &private_engine } else { &engine }) else { continue };
                // The tab in front (hidden only while a panel covers it) never sleeps: it is the one
                // being read, and closing the panel shows it as it was.
                let front = si == current && (i == active || split == Some(tab.key));
                let shown = front && !panel_open;
                if front { tab.last_seen = Instant::now(); }
                // Start hides the old document. Wait for its popup anchor to mount before
                // showing a native download prompt, regardless of navigation event order.
                if shown && !self.pages_covered && tab.is_blank() && let Some(page) = tab.page
                    && tab.mounted_hwnd().is_some() && engine.has_native_download(page)
                {
                    engine.show_native_download(page);
                }
                if tab.page.is_none() && tab.wanted && !tab.is_blank() && tab.failed.is_none()
                    && let Some(hwnd) = tab.mounted_hwnd()
                {
                    let page = engine.create_tab(hwnd, &tab.url);
                    if tab.private { self.private_pages.insert(page); }
                    engine.set_visible(page, shown);
                    if tab.muted { engine.set_muted(page, true); }
                    // A page made again (after sleep's end or a lost engine) keeps the tab's size.
                    if (tab.zoom - 1.0).abs() > 0.001 { engine.set_zoom(page, tab.zoom); }
                    tab.page = Some(page);
                    tab.loading = true;
                    changed = true;
                }
                if let Some(after) = sleep_after
                    && !front && !tab.asleep && !tab.playing && tab.last_seen.elapsed() > after
                    && let Some(page) = tab.page
                {
                    engine.set_memory_low(page, true);
                    engine.suspend(page);
                    tab.asleep = true;
                    changed = true;
                }
            }
        }
        if let Some((_, at)) = &self.notice && at.elapsed() > Duration::from_secs(6) { self.notice = None; changed = true; }
        // A finished download's moment on the top bar is over.
        for d in &mut self.downloads {
            if d.ended.is_some() && !d.just_ended() { d.ended = None; changed = true; }
        }
        changed
    }

    /// Fills the open panel's lists when what they show changed.
    pub fn refresh_panel(&mut self) -> bool {
        let mut changed = false;
        // A blank tab on screen (either half of a split): its page, read when it comes in front
        // or after what it shows changed.
        let blank = self.active_tab().into_iter().chain(self.split_tab()).find(|t| t.is_blank() && !t.private).map(|t| t.key);
        if let Some(key) = blank && key != self.start_key {
            self.start_key = key;
            if let Some(store) = &self.store { self.start.fill(store); }
            changed = true;
        }
        if self.pages.discard_if_closed(self.panel) { self.hovered_row = None; }
        if self.panel != Some(Panel::Downloads) { self.saved_downloads.clear(); }
        let Some(panel) = self.panel else { return changed };
        let query = self.find.text.trim();
        let Some(store) = &self.store else { return changed };
        if !self.panel_dirty && self.panel_query == query && !self.pages.history_changed(store) {
            if panel != Panel::Downloads { return changed }
            if !self.saved_downloads.changed(store) { return self.saved_downloads.poll() || changed }
        }
        match panel {
            Panel::History | Panel::Bookmarks => self.pages.refresh(panel, store, query, &self.panel_query, self.panel_dirty),
            Panel::Downloads => self.saved_downloads.refresh(store, query, self.panel_query != query),
            Panel::Settings | Panel::Shortcuts | Panel::Import | Panel::Agent => {}
        }
        query.clone_into(&mut self.panel_query);
        self.panel_dirty = false;
        true
    }

    /// Forgets history and site data since `since` (unix seconds), or all of it.
    pub fn clear_data(&mut self, since: Option<i64>) {
        let data = crate::session::data_dir();
        let history = crate::history::clear(&data, &mut self.store, since);
        // Counted first: imported cookies kept on disk before now are stale from here on.
        let count = crate::importer::count_clear(&data);
        // Discard cached rows and any inline completion at the same time
        // as the store, including when a second pane shows a new tab.
        self.pages.clear();
        self.hovered_row = None;
        if self.editing_address { self.cancel_editing(); }
        self.start.forget();
        self.cancel_icon_restore();
        let owed = crate::importer::owed_clear(&data);
        crate::importer::remember_clear(&data, since, count);
        if let Some(e) = &self.engine {
            // Cookies an import hasn't finished adding would bring the cleared sign-ins back.
            e.forget_cookies();
            // Remembered until the engine says it's done (with no page yet it waits for the
            // first), so a quit before then doesn't lose it. A wider one still owed (it failed)
            // goes with it: this one's success then settles both.
            let range = crate::importer::wider(owed, since);
            e.clear_browsing_data(range.map(|t| t as f64));
        }
        self.cookie_queue.clear();
        self.cookies_refused = 0;
        // A completed callback may already be waiting in the shell's inbox.
        self.inbox.borrow_mut().retain(|event| !matches!(event, Event::Favicon { .. }));
        let icons_cleared = crate::icons::forget_all();
        if self.import.busy.is_some() { self.import.cleared.store(true, std::sync::atomic::Ordering::SeqCst); }
        self.cookies_on_disk = !crate::importer::forget_pending_cookies(&data);
        self.closed.clear();
        self.panel_dirty = true;
        self.start_key = 0;
        self.say(match history {
            crate::history::Clear::Done if !icons_cleared => "History cleared, but site icons couldn't be cleared. Try again.",
            crate::history::Clear::Done => "History cleared. Site data queued for clearing.",
            crate::history::Clear::Queued => "History is unavailable. Clearing will retry on restart.",
            crate::history::Clear::Failed => "History couldn't be cleared. Please try again.",
        });
    }

    pub fn toggle_bookmark(&mut self) {
        let Some(tab) = self.active_tab() else { return };
        if tab.is_blank() || tab.private { return }
        let (url, title) = (tab.url.clone(), tab.label());
        let Some(store) = &mut self.store else { return };
        if store.is_bookmarked(&url) {
            let removed = store.remove_bookmarks_for(&url);
            self.say(if removed { "Bookmark removed." } else { "Couldn't remove the bookmark." });
        } else {
            let saved = store.add_bookmark(&url, &title, &[]) > 0;
            self.say(if saved { "Bookmarked." } else { "Couldn't bookmark this page." });
        }
        self.panel_dirty = true;
        self.start_key = 0;
    }

    pub fn is_bookmarked(&self) -> bool {
        match (self.active_tab(), &self.store) {
            (Some(t), Some(store)) if !t.private && !t.is_blank() => store.is_bookmarked(&t.url),
            _ => false,
        }
    }

    /// Reads the names of extensions not yet named (a few small files, only when the list changes).
    pub fn name_extensions(&mut self) {
        self.extension_names.retain(|dir, _| self.settings.extensions.contains(dir));
        for dir in &self.settings.extensions {
            if self.extension_names.contains_key(dir) { continue }
            let name = exo_import::signins::extension_name(dir)
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            self.extension_names.insert(dir.clone(), name);
        }
    }

    pub fn retry_settings(&mut self) {
        if !self.settings.unavailable { return }
        match crate::settings::retry() {
            Ok(restored) => self.restore_settings(restored, &crate::session::data_dir()),
            Err(e) => self.say(format!("Couldn’t read settings: {e}")),
        }
    }

    pub(crate) fn restore_settings(&mut self, mut restored: Settings, dir: &std::path::Path) {
        // Keep removals made during the outage, including when only the
        // settings file is writable again.
        restored.pending_agent_revocations.extend(std::mem::take(&mut self.settings.pending_agent_revocations));
        self.apply_settings(restored);
        if self.read_pairings_in(dir) { self.agents.listen_failed = false; }
    }

    pub fn set_settings(&mut self, settings: Settings) {
        if self.settings.unavailable {
            self.say("Settings couldn’t be read. Retry in Settings before making changes.");
            return;
        }
        self.apply_settings(settings);
        if let Err(e) = crate::settings::save(&self.settings) { self.say(format!("Settings not saved: {e}")); }
    }

    fn apply_settings(&mut self, settings: Settings) {
        let old = std::mem::replace(&mut self.settings, settings);
        if old.shortcuts != self.settings.shortcuts { self.settings.shortcuts.install(); }
        if old.float_video_on_leave != self.settings.float_video_on_leave {
            let flag = exo_scripts::auto_pip_flag_js(self.settings.float_video_on_leave);
            for e in [&self.engine, &self.private_engine].into_iter().flatten() { e.add_start_script(&flag); }
            self.each_page(|e, p| e.exec_script(p, &flag));
        }
        if old.darken_pages != self.settings.darken_pages {
            let js = exo_scripts::darken_js(self.settings.darken_pages);
            self.each_page(|e, p| e.exec_script(p, &js));
        }
        if old.extensions != self.settings.extensions { self.restart_needed = true; self.name_extensions(); }
        if old.download_folder != self.settings.download_folder { self.apply_download_folder(); }
    }
}

/// The sizes zoom steps through, as other browsers do.
const ZOOMS: [f64; 17] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

/// The next size up (or down) from `now`, which may sit between steps (a page zoomed by the
/// wheel).
pub(crate) fn zoom_step(now: f64, up: bool) -> f64 {
    let next = if up { ZOOMS.iter().find(|z| **z > now + 0.005) } else { ZOOMS.iter().rev().find(|z| **z < now - 0.005) };
    next.copied().unwrap_or(if up { ZOOMS[ZOOMS.len() - 1] } else { ZOOMS[0] })
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    #[test]
    fn zoom_steps_through_the_usual_sizes() {
        assert_eq!(super::zoom_step(1.0, true), 1.1);
        assert_eq!(super::zoom_step(1.1, true), 1.25);
        assert_eq!(super::zoom_step(1.0, false), 0.9);
        // Between steps (Ctrl+wheel), the next one each way.
        assert_eq!(super::zoom_step(1.2, true), 1.25);
        assert_eq!(super::zoom_step(1.2, false), 1.1);
        assert_eq!(super::zoom_step(5.0, true), 5.0);
        assert_eq!(super::zoom_step(0.25, false), 0.25);
    }

    use super::*;

    fn state(urls: &[&str]) -> State {
        let mut s = State::from_session(None, Settings::default());
        s.spaces[0].tabs.clear();
        for u in urls { let k = s.take_key(); s.spaces[0].tabs.push(Tab::new(k, u, "")); }
        s.spaces[0].active = 0;
        s
    }

    fn urls(s: &State) -> Vec<String> { s.space().tabs.iter().map(|t| t.url.clone()).collect() }

    #[test]
    fn pending_links_stay_in_click_order_with_their_own_site_and_page_names() {
        let mut s = state(&["https://rust-lang.org/", "https://other.test/"]);
        let mark = rune::Pixels::from_rgba(1, 1, vec![220, 80, 20, 255]);
        s.space_mut().tabs[0].icon = Some(SiteIcon::new("https://rust-lang.org/", 10, mark));
        let first = "https://rust-lang.org/learn";
        let second = "https://rust-lang.org/tools/install?token=secret#private";
        let third = "http://rust-lang.org/tools";
        let owner = s.active_tab().unwrap().key;
        for address in [first, second, third] { s.open_tab(address, true); }
        assert_eq!(urls(&s), ["https://rust-lang.org/", first, second, third, "https://other.test/"]);
        assert_eq!(s.active_tab().unwrap().key, owner);
        let tabs = &s.space().tabs;
        assert!(tabs[1..4].iter().all(|t| !t.wanted && t.page.is_none() && t.title.is_empty()));
        assert_eq!(s.column_label(&tabs[1]), "Learn · rust-lang.org");
        assert_eq!(s.column_label(&tabs[2]), "Install · rust-lang.org");
        assert!(Rc::ptr_eq(tabs[0].current_icon().unwrap(), tabs[2].current_icon().unwrap()));
        assert!(tabs[3].current_icon().is_none(), "different origin");
        assert!(s.to_session().spaces[0].tabs[1].title.is_empty());
        s.close(2);
        s.open_tab("https://rust-lang.org/governance", true);
        assert_eq!(s.space().tabs[3].url, "https://rust-lang.org/governance");
        s.select(1);
        assert!(s.active_tab().unwrap().wanted);
        s.space_mut().tabs[1].title = "Learn Rust".into();
        assert_eq!(s.column_label(s.active_tab().unwrap()), "Learn Rust");
        s.select(0);
        s.open_tab(second, true);
        assert_eq!(s.space().tabs[1].url, second, "visiting a child ends its group");
    }

    #[test]
    fn background_links_do_not_leak_between_private_and_regular_tabs_or_displace_pins() {
        let mut s = state(&["https://rust-lang.org/", "https://docs.test/", "https://last.test/"]);
        s.toggle_pin(0);
        s.toggle_pin(1);
        let mark = rune::Pixels::from_rgba(1, 1, vec![220, 80, 20, 255]);
        s.space_mut().tabs[0].icon = Some(SiteIcon::new("https://rust-lang.org/", 10, mark));
        s.open_tab("https://rust-lang.org/learn", true);
        s.open_tab("https://rust-lang.org/install", true);
        assert_eq!(s.space().pins(), 2);
        assert_eq!(s.space().active, 0);
        assert_eq!(s.space().tabs[2].url, "https://rust-lang.org/learn");
        assert_eq!(s.space().tabs[3].url, "https://rust-lang.org/install");
        s.open_tab_with("https://rust-lang.org/hidden", true, true);
        let hidden = s.space().tabs.iter().find(|t| t.private).unwrap();
        assert!(hidden.current_icon().is_none());
        assert_eq!(s.column_label(hidden), "Private tab");
        assert!(!serde_json::to_string(&s.to_session()).unwrap().contains("hidden"));
        assert!(s.space().tabs[..2].iter().all(|t| t.pinned));
    }

    #[test]
    fn unloaded_labels_omit_queries_fragments_opaque_identifiers_and_embedded_logins() {
        for (url, expected) in [
            ("https://u:pass@docs.test/guide/quick-start/?access=secret#needle", "Quick start · docs.test"),
            ("https://docs.test:8443/en/docs/Web/API/URL", "URL · docs.test:8443"),
            ("https://docs.test/?q=private#page", "docs.test"),
            ("https://docs.test/x/ce612cfab73058aa8033a52c64e2a690", "docs.test"),
            ("https://docs.test/reset/ZWZB73f2TY4HS4C5jcp83", "docs.test"),
            ("https://docs.test/a%40mail.test", "docs.test"),
            ("https://docs.test/mail@example.com", "docs.test"),
            ("https://docs.test/terms-of-use.html", "Terms of use · docs.test"),
            ("https://docs.test/a/\u{202e}spoof", "docs.test"),
            ("file:///C:/folder/example.html", "example.html"),
            ("data:text/html,inline", "Data page"),
        ] {
            let s = state(&[url]);
            assert_eq!(s.column_label(s.active_tab().unwrap()), expected, "{url}");
        }
    }

    #[test]
    fn following_a_panel_link_or_address_restores_the_other_pane() {
        for panel in [Panel::Bookmarks, Panel::History, Panel::Settings] {
            let mut s = state(&["", "https://beside.example/"]);
            s.split_with(1);
            s.open_panel(panel);
            let partner = s.split_tab().unwrap().key;
            s.space_mut().tabs[1].wanted = false; // The hidden page needs its controller back.
            let url = "https://chosen.example/";
            if panel == Panel::Settings {
                s.go(url);
            } else {
                s.open_from_panel(url);
            }
            assert!(s.panel.is_none());
            assert_eq!(s.active_tab().unwrap().url, url);
            assert_eq!(s.split_tab().unwrap().key, partner);
            assert!(s.split_tab().unwrap().wanted);
        }
    }

    #[test]
    fn embedded_logins_stay_out_of_tabs_session_and_the_address_field() {
        let raw = "https://user:needle@example.test/docs";
        let safe = "https://example.test/docs";
        let mut s = state(&[raw]);
        s.select(0);
        assert_eq!(s.address.text, safe);
        s.go(raw);
        assert_eq!(s.address.text, safe);
        let tab = exo_webview::TabId(7);
        s.spaces[0].tabs[0].page = Some(tab);
        s.apply(Event::Url { tab, url: raw.into() });
        s.apply(Event::Title { tab, title: format!("Read {raw}") });
        s.apply(Event::Navigated { tab, ok: true, url: raw.into() });
        assert_eq!(s.active_tab().unwrap().label(), format!("Read {safe}"));
        assert_eq!(s.active_tab().unwrap().page_url, safe);
        s.toggle_pin(0);
        let mut saved = s.to_session();
        assert!(!serde_json::to_string(&saved).unwrap().contains("needle"));
        // An older session also gets cleaned before a pin can navigate.
        let pin = &mut saved.spaces[0].tabs[0];
        pin.title = raw.into();
        pin.url = raw.into();
        pin.home_url = raw.into();
        let restored = State::from_session(Some(saved), Settings::default());
        assert_eq!(restored.address.text, safe);
        assert!(!serde_json::to_string(&restored.to_session()).unwrap().contains("needle"));
    }

    #[test]
    fn the_bookmark_star_ignores_regular_bookmarks_in_private_tabs() {
        let url = "https://example.test/";
        let mut s = state(&[url]);
        let mut store = exo_store::Store::open_in_memory();
        store.add_bookmark(url, "Docs", &[]);
        store.add_bookmark(url, "Copy", &["Folder".into()]);
        s.store = Some(store);
        assert!(s.is_bookmarked());
        s.open_tab_with(url, false, true);
        assert!(!s.is_bookmarked());
        s.toggle_bookmark();
        s.select(0);
        assert!(s.is_bookmarked());
        s.toggle_bookmark();
        assert!(!s.is_bookmarked());
    }

    #[test]
    fn download_identity_uses_the_final_path_once_and_stays_private() {
        use exo_webview::{DownloadId, DownloadState};
        let real = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let final_path = real.to_str().unwrap();
        let result = exo_webview::download::Destination::at_completion(final_path.into()).unwrap();
        let tag = result.file_id.clone().unwrap();
        let mut s = state(&["https://files.test/"]);
        s.store = Some(exo_store::Store::open_in_memory());
        for (n, private) in [(1, false), (2, true)] {
            let tab = TabId(n);
            if private { s.private_pages.insert(tab); }
            let id = DownloadId(n + 100);
            s.apply(Event::Download {
                id, tab, path: "start.txt".into(), url: "https://me:secret@files.test/document".into(),
                mime: "text/plain".into(), total_bytes: -1,
            });
            s.apply(Event::DownloadDone {
                id, state: DownloadState::Completed, received: 53, total: -1,
                destination: exo_webview::download::Pending::start(final_path.into()),
            });
            assert!(s.recent_download_target(id).is_none());
            s.settle_downloads(Duration::from_secs(10));
            let d = s.recent_download().unwrap();
            assert_eq!(d.file_id.as_ref(), Some(&tag));
            assert_eq!(d.path, final_path);
            assert_eq!(d.received, 53);
            assert_eq!(s.recent_download_target(id).is_none(), private);
            let saved = s.store.as_ref().unwrap().stored_downloads(5).unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].entry.url, "https://files.test/document");
            assert_eq!(saved[0].entry.path, final_path);
            assert_eq!(saved[0].file_id.as_ref(), Some(&tag));
        }
    }

    #[test]
    fn a_file_replaced_while_the_completion_event_is_queued_is_not_trusted() {
        use exo_webview::{DownloadId, DownloadState, download::{Pending, Status, status}};
        let root = std::env::current_exe().unwrap().parent().unwrap().join(format!("queued-download-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("received.txt");
        let saved = root.join("first.txt");
        std::fs::write(&path, b"original").unwrap();
        let mut s = state(&["https://files.test/"]);
        s.store = Some(exo_store::Store::open_in_memory());
        let id = DownloadId(933);
        s.apply(Event::Download {
            id, tab: TabId(99), path: "start.txt".into(), url: "https://files.test/document".into(),
            mime: "text/plain".into(), total_bytes: 8,
        });
        // The capture runs at completion; the event is drained later.
        let pending = Pending::start(path.to_string_lossy().into_owned()).unwrap();
        assert!(pending.wait(Duration::from_secs(10)).unwrap().file_id.is_some());
        let done = Event::DownloadDone { id, state: DownloadState::Completed, received: 8, total: 8, destination: Some(pending) };
        std::fs::rename(&path, &saved).unwrap();
        std::fs::write(&path, b"replaced").unwrap();
        s.apply(done);
        assert!(s.tend_downloads());
        let (name, tag) = s.recent_download_target(id).unwrap();
        assert_eq!(status(name, Some(tag)), Status::Changed);
        let rows = s.store.as_ref().unwrap().stored_downloads(1).unwrap();
        assert_eq!(status(&rows[0].entry.path, rows[0].file_id.as_deref()), Status::Changed);
        s.reveal_recent_download(id);
        let start = Instant::now();
        while s.notice.is_none() { s.tend_downloads(); assert!(start.elapsed() < Duration::from_secs(10)); std::thread::yield_now(); }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(saved).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn a_download_completion_survives_restart_but_a_failed_identity_write_never_downgrades() {
        use exo_webview::{DownloadId, DownloadState, download::{Pending, Status, status}};
        let dir = std::env::current_exe().unwrap().parent().unwrap().join(format!("download-store-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("document.txt");
        std::fs::write(&path, b"document").unwrap();
        let name = path.to_str().unwrap();
        let mut s = state(&["https://files.test/"]);
        s.store = Some(exo_store::Store::open(&dir).unwrap());
        let finish = |s: &mut State, id: DownloadId| {
            s.apply(Event::Download {
                id, tab: TabId(9), path: "start.txt".into(), url: "https://files.test/document".into(),
                mime: "text/plain".into(), total_bytes: 8,
            });
            s.apply(Event::DownloadDone {
                id, state: DownloadState::Completed, destination: Pending::start(name.into()),
                received: 8, total: 8,
            });
            s.settle_downloads(Duration::from_secs(10));
        };
        finish(&mut s, DownloadId(10));
        drop(s.store.take());
        s.store = Some(exo_store::Store::open(&dir).unwrap());
        let rows = s.store.as_ref().unwrap().stored_downloads(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(status(name, rows[0].file_id.as_deref()), Status::Available);
        let db = rusqlite::Connection::open(dir.join("exo.sqlite")).unwrap();
        db.execute_batch("CREATE TRIGGER busy BEFORE INSERT ON download_files BEGIN SELECT RAISE(ABORT, 'busy'); END;").unwrap();
        drop(db);
        finish(&mut s, DownloadId(11));
        assert_eq!(s.store.as_ref().unwrap().stored_downloads(10).unwrap(), rows);
        assert!(s.notice.as_ref().unwrap().0.contains("Couldn't save"));
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_completion_whose_file_cannot_be_verified_keeps_only_its_name() {
        use exo_webview::{DownloadId, DownloadState, download::{Pending, Status, status}};
        let missing = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("never-downloaded.bin");
        let mut s = state(&["https://files.test/"]);
        s.store = Some(exo_store::Store::open_in_memory());
        let id = DownloadId(944);
        s.apply(Event::Download {
            id, tab: TabId(9), path: "start.bin".into(), url: "https://files.test/x".into(), mime: String::new(), total_bytes: 3,
        });
        s.apply(Event::DownloadDone {
            id, state: DownloadState::Completed, destination: Pending::start(missing.to_string_lossy().into_owned()),
            received: 3, total: 3,
        });
        // Nothing is recorded or revealable until the check lands.
        assert!(s.recent_download_target(id).is_none());
        let start = Instant::now();
        while !s.tend_downloads() { assert!(start.elapsed() < Duration::from_secs(10)); std::thread::yield_now(); }
        assert!(s.recent_download_target(id).is_none());
        let rows = s.store.as_ref().unwrap().stored_downloads(1).unwrap();
        assert_eq!(rows[0].entry.path, "never-downloaded.bin");
        assert_eq!(status(&rows[0].entry.path, None), Status::Unavailable);
    }

    #[test]
    fn the_download_folder_follows_the_setting_and_falls_back_when_it_is_gone() {
        let dir = std::env::current_exe().unwrap().parent().unwrap().join(format!("download-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = state(&["https://files.test/"]);
        let default = crate::platform::downloads_dir();
        assert_eq!(s.download_dir, default);
        let mut next = s.settings.clone();
        next.download_folder = Some(dir.clone());
        s.apply_settings(next);
        assert_eq!(s.download_dir, dir);
        // Not written when unset; kept when set.
        assert!(!serde_json::to_string(&crate::settings::Settings::default()).unwrap().contains("download_folder"));
        let saved: crate::settings::Settings = serde_json::from_str(&serde_json::to_string(&s.settings).unwrap()).unwrap();
        assert_eq!(saved.download_folder.as_ref(), Some(&dir));
        // A folder removed since it was chosen: downloads go to Downloads, the choice stays.
        std::fs::remove_dir(&dir).unwrap();
        s.apply_download_folder();
        assert_eq!(s.download_dir, default);
        assert_eq!(s.settings.download_folder.as_ref(), Some(&dir));
        let mut next = s.settings.clone();
        next.download_folder = None;
        s.apply_settings(next);
        assert_eq!(s.download_dir, default);
    }

    #[test]
    fn a_suggested_name_is_not_a_completed_download_identity() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let mut s = state(&["https://files.test/"]);
        let id = exo_webview::DownloadId(901);
        s.store = Some(exo_store::Store::open_in_memory());
        s.apply(Event::Download {
            id, tab: TabId(99), path: path.to_string_lossy().into_owned(), url: "https://files.test/a".into(),
            mime: String::new(), total_bytes: 100,
        });
        s.apply(Event::DownloadDone {
            id, state: exo_webview::DownloadState::Completed, destination: None, received: 100, total: 100,
        });
        assert!(s.recent_download_target(id).is_none());
        let saved = s.store.as_ref().unwrap().stored_downloads(1).unwrap();
        assert_eq!(saved.len(), 1);
        assert!(saved[0].entry.path.is_empty());
    }

    #[test]
    fn a_recent_download_action_rechecks_privacy_completion_and_expiry() {
        use exo_webview::{DownloadId, DownloadState};
        let mut s = State::from_session(None, Default::default());
        let id = DownloadId(791);
        let regular = s.space().active;
        s.open_tab_with("https://private.test/", false, true);
        s.downloads.push(Download {
            id, private: true, file_id: Some(vec![1]), path: "private.txt".into(), url: "https://private.test/file".into(),
            received: 200, total: 200, done: Some(DownloadState::Completed), paused: false, ended: Some(Instant::now()),
        });
        assert_eq!(s.recent_download_target(id).map(|(path, _)| path), Some("private.txt"));
        s.select(regular);
        assert_eq!(s.recent_download_target(id).map(|(path, _)| path), None);
        s.downloads[0].private = false;
        assert_eq!(s.recent_download_target(id).map(|(path, _)| path), Some("private.txt"));
        s.downloads.push(Download {
            id: DownloadId(792), private: false, file_id: None, path: "another.txt".into(), url: "https://files.test/another".into(),
            received: 0, total: 500, done: None, paused: false, ended: None,
        });
        assert_eq!(s.recent_download_target(id).map(|(path, _)| path), None);
        s.downloads[1].done = Some(DownloadState::Completed);
        s.downloads[1].ended = Some(Instant::now());
        assert_eq!(s.recent_download_target(id).map(|(path, _)| path), None);
        s.downloads.pop();
        s.downloads[0].done = Some(DownloadState::Interrupted("stopped".into()));
        assert_eq!(s.recent_download_target(id).map(|(path, _)| path), None);
        s.downloads[0].done = Some(DownloadState::Completed);
        s.downloads[0].ended = Some(Instant::now() - JUST_ENDED);
        assert_eq!(s.recent_download_target(id).map(|(path, _)| path), None);
    }

    #[test]
    fn a_typed_address_that_downloads_leaves_the_page_and_its_address_as_they_were() {
        let mut s = state(&["https://a.test/"]);
        s.spaces[0].tabs[0].page = Some(exo_webview::TabId(7));
        s.apply(Event::Url { tab: exo_webview::TabId(7), url: "https://a.test/".into() });
        s.spaces[0].tabs[0].url = "https://files.test/big.zip".into();
        s.apply(Event::Download {
            tab: exo_webview::TabId(7), id: exo_webview::DownloadId(1), url: "https://files.test/big.zip".into(),
            path: "C:/x/big.zip".into(), mime: String::new(), total_bytes: 10,
        });
        assert_eq!(s.space().tabs[0].url, "https://a.test/");
        assert_eq!(s.address.text, "https://a.test/");
        assert_eq!(s.downloads.len(), 1);
    }

    #[test]
    fn a_split_pane_can_reuse_its_hidden_page_without_changing_the_active_address() {
        let mut s = state(&["https://left.test/", "https://right.test/"]);
        let tab = TabId(5);
        s.space_mut().tabs[0].page = Some(TabId(4));
        s.space_mut().tabs[1].page = Some(tab);
        s.space_mut().tabs[1].private = true;
        s.split_with(1);
        s.apply(Event::Url { tab, url: "about:blank".into() });
        assert!(!s.split_tab().unwrap().wanted);
        assert_eq!(s.address.text, "https://left.test/");
        s.apply(Event::Url { tab, url: "https://next.test/".into() });
        let pane = s.split_tab().unwrap();
        assert!(pane.wanted && pane.private && !pane.is_blank());
        assert_eq!(pane.page, Some(tab));
        assert_eq!(s.active_page(), Some(TabId(4)));
        assert_eq!(s.address.text, "https://left.test/");
    }

    #[test]
    fn returning_to_start_hides_the_retained_page_in_either_download_order() {
        use exo_webview::{DownloadId, TabId};
        for url_first in [true, false] {
            let mut s = State::from_session(None, Default::default());
            s.go("https://files.test/tool.exe");
            let tab = TabId(17);
            s.space_mut().tabs[0].page = Some(tab);
            s.space_mut().tabs[0].title = "Old page".into();
            s.space_mut().tabs[0].loading = true;
            if url_first { s.apply(Event::Url { tab, url: "about:blank".into() }); }
            s.apply(Event::Download {
                tab, id: DownloadId(3), url: "https://files.test/tool.exe".into(),
                path: "C:/test/tool.exe".into(), mime: String::new(), total_bytes: 10,
            });
            s.apply(Event::Title { tab, title: "about:blank".into() });
            let t = s.active_tab().unwrap();
            assert!(t.is_blank() && !t.wanted && !t.loading);
            assert_eq!(t.label(), "Start");
            assert!(s.address.text.is_empty() && s.focus_when_made.is_none());
            assert_eq!(s.active_page(), Some(tab));
            s.go("https://next.test/");
            assert!(s.active_tab().unwrap().wanted);
            assert_eq!(s.active_page(), Some(tab));
            assert_eq!(s.address.text, "https://next.test/");
            s.go("about:blank");
            assert!(!s.active_tab().unwrap().wanted);
            assert!(s.address.text.is_empty());
        }
    }

    #[test]
    fn a_blank_tab_download_reverts_to_blank_keeps_its_page_and_completes() {
        use exo_webview::{DownloadId, DownloadState, TabId};
        let mut s = State::from_session(None, Default::default());
        s.store = Some(exo_store::Store::open_in_memory());
        s.go("https://files.test/Nexus%20Installer.exe");
        let page = TabId(42);
        s.spaces[0].tabs[0].page = Some(page);
        let id = DownloadId(9);
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")
            .to_string_lossy().into_owned();
        s.apply(Event::Navigated { tab: page, url: "about:blank".into(), ok: false });
        assert!(s.space().tabs[0].is_blank());
        assert_eq!(s.space().tabs[0].page, Some(page));
        assert!(s.address.text.is_empty());
        s.apply(Event::Download {
            tab: page, id, url: "https://files.test/Nexus%20Installer.exe".into(),
            path: target.clone(), mime: "application/octet-stream".into(), total_bytes: 1024,
        });
        s.apply(Event::DownloadProgress { id, received: 1024, total: 1024 });
        assert_eq!(crate::view::download_status(&s.downloads[0]), "100%");
        let pending = exo_webview::download::Pending::start(target.clone()).unwrap();
        s.apply(Event::DownloadDone {
            id, state: DownloadState::Completed, destination: Some(pending), received: 1024, total: 1024,
        });
        s.settle_downloads(Duration::from_secs(5));
        assert_eq!(s.downloads.len(), 1);
        assert_eq!(s.downloads[0].done, Some(DownloadState::Completed));
        assert_eq!(crate::view::download_status(&s.downloads[0]), "Done");
        assert_eq!(s.downloads[0].path, target);
        assert!(s.downloads[0].file_id.is_some());
        let saved = s.store.as_ref().unwrap().stored_downloads(1).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].entry.state, exo_store::DownloadState::Completed);
        assert_eq!(saved[0].entry.path, target);

        let key = s.active_tab().unwrap().key;
        let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (1280.0, 800.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        assert!(rt.presented(&format!("start-search-box-{key}")).is_some());
        assert!(rt.presented(&format!("page-{key}")).is_none());
        assert!(rt.state.address.text.is_empty());
        if std::env::var_os("EXO_PROOF_DIR").is_some() {
            let path = exo_kit::proof::out_dir("start").join("start-after-download-1280x800.png");
            exo_kit::proof::Proof::new().save(&mut rt, (1280, 800), &path);
        }
    }

    #[test]
    fn going_somewhere_from_a_flown_out_column_puts_it_away_so_the_page_can_load() {
        let mut s = state(&["about:blank"]);
        s.folded = true;
        s.address_focused = true;
        assert!(s.tend_fly());
        assert!(s.fly.is_some());
        s.go("example.com");
        assert!(s.fly.is_none());
        assert!(!s.pages_covered);
        assert!(!s.tend_fly());
        assert_eq!(s.space().tabs[0].url, "https://example.com");
    }

    #[test]
    fn a_returned_key_cannot_reselect_a_split_pane_or_replace_an_edit() {
        use exo_webview::KeySource;
        let mut s = state(&["a", "b"]);
        s.spaces[0].tabs[0].page = Some(TabId(4));
        s.spaces[0].tabs[1].page = Some(TabId(5));
        s.split_with(1);
        s.apply(Event::Focused { tab: TabId(5) });
        s.editing_address = true;
        s.address = TextEdit::new("hold this".to_string());
        let key = |source| Event::Key { tab: TabId(4), vk: 76, ctrl: true, shift: false, alt: false, source };
        assert_eq!(s.apply(key(KeySource::Page(0))), None);
        assert_eq!(s.active_page(), Some(TabId(5)));
        assert_eq!(s.address.text, "hold this");
        s.editing_address = false;
        assert_eq!(s.apply(key(KeySource::Native)), Some(crate::keys::Shortcut::FocusAddress));
        assert_eq!(s.active_page(), Some(TabId(4)));
    }

    #[test]
    fn a_find_shortcut_cannot_follow_a_later_focus_event_into_another_pane() {
        let mut s = state(&["a", "b"]);
        s.spaces[0].tabs[0].page = Some(TabId(4));
        s.spaces[0].tabs[1].page = Some(TabId(5));
        s.split_with(1);
        let target = crate::KeyLanding::new(&s, 7).unwrap();
        assert!(target.same_selection(&s));
        s.apply(Event::Focused { tab: TabId(5) });
        assert!(!target.same_selection(&s));
        s.apply(Event::Focused { tab: TabId(4) });
        assert!(!target.same_selection(&s));
    }

    #[test]
    fn recent_switching_keeps_the_original_order_until_control_is_released() {
        let mut s = state(&["a", "b", "c", "d"]);
        for i in [0, 3, 1] { s.select(i); }
        s.cycle_recent(1);
        assert_eq!(s.space().active, 3);
        s.cycle_recent(1);
        assert_eq!(s.space().active, 0);
        s.cycle_recent(-1);
        assert_eq!(s.space().active, 3);
        s.apply(Event::ControlReleased);
        s.cycle_recent(1);
        assert_eq!(s.space().active, 1, "a brief stop at A did not promote it");
        s.tab_cycle = None;
        s.cycle_recent(1);
        assert_eq!(s.space().active, 3);
        s.cycle(1);
        assert_eq!(s.space().active, 0, "Page Down uses the column");
        assert!(s.tab_cycle.is_none());
    }

    #[test]
    fn recent_switching_follows_keys_and_respects_space_boundaries() {
        let mut s = state(&["a", "b", "c", "d"]);
        s.select(1);
        s.select(3);
        s.cycle_recent(1);
        s.move_tab(1, 2);
        assert_eq!(s.active_tab().unwrap().url, "b");
        s.close(0);
        s.cycle_recent(1);
        assert_eq!(s.active_tab().unwrap().url, "c");
        s.cycle_recent(1);
        assert_eq!(s.active_tab().unwrap().url, "d");
        s.new_space();
        s.cycle_recent(1);
        assert!(s.tab_cycle.is_none());
        assert!(s.active_tab().unwrap().is_blank());
        s.switch_space(0);
        s.cycle_recent(1);
        assert_eq!(s.active_tab().unwrap().url, "b");
    }

    #[test]
    fn quiet_reveals_only_the_controls_at_the_chosen_edge() {
        let mut s = state(&["https://a.test/", "https://b.test/"]);
        s.quiet = true;
        s.focus_address = false;
        let top = crate::platform::Pointer { x: 400.0, y: 0.0, inside: true, at_top: true, at_left: false };
        let left = crate::platform::Pointer { x: 0.0, y: 200.0, at_top: false, at_left: true, ..top };
        assert!(s.tend_quiet(Some(top), 260.0));
        assert!(!s.peek.as_ref().unwrap().column);
        assert!(s.tend_quiet(Some(left), 260.0));
        assert!(s.peek.as_ref().unwrap().column);
        s.end_peek();
        s.find_when_shown = Some((Instant::now(), s.active_tab().unwrap().key));
        assert!(!s.tend_quiet(Some(top), 260.0));
        s.find_when_shown = None;
        assert!(!s.tend_quiet(Some(top), 260.0));
        let page = crate::platform::Pointer { y: 100.0, at_top: false, ..top };
        assert!(!s.tend_quiet(Some(page), 260.0));
        assert!(s.tend_quiet(Some(top), 260.0));
        s.start_peek();
        assert!(s.peek.as_ref().unwrap().column);
        s.cycle(1);
        assert!(s.tend_quiet(None, 260.0));
        assert!(s.peek.is_none() && !s.pages_covered);
    }

    #[test]
    fn a_pin_cannot_borrow_an_icon_from_the_previous_site() {
        for url in ["https://new.test/", "https://old.test:444/", "http://old.test/"] {
            let mut s = state(&["https://old.test/"]);
            let tab = TabId(15);
            let page = &mut s.space_mut().tabs[0];
            page.page = Some(tab);
            page.icon = Some(SiteIcon::new(&page.url, 1, rune::Pixels::from_rgba(1, 1, vec![250, 100, 90, 255])));
            s.apply(Event::Url { tab, url: "https://old.test/next#place".into() });
            assert!(s.active_tab().unwrap().favicon(false).is_some());
            s.apply(Event::Url { tab, url: url.into() });
            s.apply(Event::Navigated { tab, ok: true, url: url.into() });
            assert!(s.active_tab().unwrap().favicon(false).is_none());
            s.toggle_pin(0);
            s.close(0);
            let pin = &s.space().tabs[0];
            assert_eq!(pin.home_url, url);
            assert!(pin.icon.is_none());
        }
    }

    fn mark_png(pixel: [u8; 4]) -> Vec<u8> {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            let mut image = encoder.write_header().unwrap();
            image.write_image_data(&pixel).unwrap();
        }
        png
    }

    #[test]
    fn only_drawn_pages_allocate_native_hosts_and_a_closed_pin_releases_its_slot() {
        let tabs = (0..128).map(|i| {
            let url = format!("https://docs.test/{i}");
            SavedTab { home_url: url.clone(), url, pinned: i < 8, ..Default::default() }
        }).collect();
        let session = Session {
            spaces: vec![SavedSpace { tabs, active: 71, ..Default::default() }],
            ..Default::default()
        };
        let mut s = State::from_session(Some(session), Default::default());
        s.cancel_icon_restore();
        s.open_tab("https://background.test/", true);
        s.tend_pages();
        let hosts = |s: &State| s.space().tabs.iter().filter(|t| t.view.get().is_some()).count();
        assert_eq!(hosts(&s), 0);
        let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (1280.0, 800.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        assert_eq!(hosts(&rt.state), 1);
        assert_eq!(rt.native_views().len(), 1);
        let first = rt.state.space().tabs[71].view.get().unwrap().id();
        rt.update(|s, _| s.split_with(3));
        exo_kit::proof::settle(&mut rt);
        assert_eq!(hosts(&rt.state), 2);
        assert_eq!(rt.native_views().len(), 2);
        let pin = rt.state.space().tabs[3].view.get().unwrap().id();
        assert_ne!(pin, first);
        rt.update(|s, _| s.close(3));
        exo_kit::proof::settle(&mut rt);
        assert_eq!(hosts(&rt.state), 1);
        assert_eq!(rt.state.active_tab().unwrap().native_view().id(), first);
        rt.update(|s, _| s.new_tab());
        exo_kit::proof::settle(&mut rt);
        assert_eq!(hosts(&rt.state), 1);
        assert_eq!(rt.native_views().len(), 0);
        rt.update(|s, _| s.select(3));
        exo_kit::proof::settle(&mut rt);
        assert_eq!(hosts(&rt.state), 2);
        assert_ne!(rt.state.active_tab().unwrap().native_view().id(), pin);
    }

    #[test]
    fn a_pin_to_a_new_tab_never_adopts_the_last_site_as_its_home() {
        for restore_session in [false, true] {
            let mut s = state(&[""]);
            s.toggle_pin(0);
            s.go("https://read.test/article");
            let saved = serde_json::to_vec(&s.to_session()).unwrap();
            let settings = Settings { restore_session, ..Default::default() };
            let mut s = State::from_session(Some(serde_json::from_slice(&saved).unwrap()), settings);
            let pin = &s.space().tabs[0];
            assert!(pin.pinned && pin.home_url.is_empty());
            assert_eq!(pin.url, if restore_session { "https://read.test/article" } else { "" });
            s.close(0);
            assert!(s.space().tabs[0].is_blank());
            assert!(s.space().tabs[0].home_url.is_empty());
        }
    }

    #[test]
    fn old_pins_without_a_separate_home_keep_their_address_when_restore_is_off() {
        let space = SavedSpace {
            tabs: vec![
                serde_json::from_str(r#"{"url":"https://docs.test/guide","pinned":true}"#).unwrap(),
                SavedTab { url: "https://ignored.test/".into(), ..Default::default() },
                SavedTab { url: "https://changed.test/".into(), home_url: "https://home.test/".into(), pinned: true, ..Default::default() },
            ],
            ..Default::default()
        };
        let session = Session { spaces: vec![space], ..Default::default() };
        let settings = Settings { restore_session: false, ..Default::default() };
        let s = State::from_session(Some(session), settings);
        assert_eq!(s.space().tabs.len(), 2);
        assert_eq!(s.active_tab().unwrap().url, "https://docs.test/guide");
        assert_eq!(s.space().tabs[0].home_url, "https://docs.test/guide");
        assert_eq!(s.space().tabs[1].url, "https://home.test/");
        assert!(s.space().tabs.iter().all(|t| t.pinned));
    }

    #[test]
    fn a_cached_icon_does_not_block_the_first_live_reply_after_a_fragment_change() {
        let source = "https://guide.test/start";
        let mut tab = Tab::new(3, source, "Guide");
        tab.pinned = true;
        tab.icon = Some(SiteIcon::new(source, 0, rune::Pixels::from_rgba(1, 1, vec![55, 160, 92, 255])));
        tab.home_icon = tab.icon.clone();
        tab.url.push_str("#contents");
        tab.home_url.push_str("#index");
        let pixel = [210, 60, 10, 255];
        assert!(tab.accept_icon(source, 9, &mark_png(pixel)));
        assert_eq!(tab.favicon(false).unwrap().to_rgba().unwrap().2, pixel);
        assert_eq!(tab.home_icon.as_ref().unwrap().request, 9);
    }

    /// Compare the time until the session is usable and until all the same
    /// artwork has arrived. Run in a fresh child so no real icon cache (or
    /// other parallel test) can ever be read, populated or cleared here.
    #[test]
    #[ignore = "Strobe comparison; run the optimized test binary with --ignored --nocapture"]
    fn restore_with_site_icons() {
        const CHILD: &str = "EXO_RESTORE_PROBE";
        let Some(probe) = std::env::var_os(CHILD) else {
            let root = std::env::temp_dir().join(format!("exo-icon-restore-{}", crate::agent::new_token().unwrap()));
            std::fs::create_dir(&root).unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "model::tests::restore_with_site_icons", "--ignored", "--nocapture"])
                .env("EXO_BROWSER_DATA", &root).env(CHILD, &root).status();
            std::fs::remove_dir_all(&root).unwrap();
            assert!(result.unwrap().success());
            return
        };
        let dir = crate::session::data_dir();
        assert_eq!(dir, std::path::PathBuf::from(probe));
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        assert!(dir.file_name().unwrap().to_string_lossy().starts_with("exo-icon-restore-"));
        assert!(dir.read_dir().unwrap().next().is_none());

        const SITES: usize = 64;
        const PER_SPACE: usize = 384;
        const SPACES: usize = 4;
        let site = |n: usize| format!("https://site-{}.test", n % SITES);
        for n in 0..SITES {
            let mut png = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut png, 32, 32);
                encoder.set_color(png::ColorType::Rgba);
                let mut image = encoder.write_header().unwrap();
                image.write_image_data(&[n as u8, 160, 92, 255].repeat(32 * 32)).unwrap();
            }
            crate::icons::remember(&site(n), 100 + n as u64, &png);
        }
        assert!(crate::icons::finish(Duration::from_secs(10)), "icon worker did not complete");
        let session = Session {
            spaces: (0..SPACES).map(|si| SavedSpace {
                name: format!("Space {si}"), active: PER_SPACE - 2,
                tabs: (0..PER_SPACE).map(|i| SavedTab {
                    url: format!("{}/docs/{i}", site(i)),
                    title: format!("Documentation {i}"), pinned: i < 48,
                    home_url: if i < 48 { format!("{}/home", site(i + 1)) } else { String::new() },
                }).collect(),
                ..Default::default()
            }).collect(),
            current: 2,
            ..Default::default()
        };
        let start = Instant::now();
        let mut s = State::from_session(Some(session), Settings::default());
        s.tend_pages();
        let ready = start.elapsed();
        assert!(crate::icons::finish(Duration::from_secs(10)), "icon worker did not complete");
        s.tend_pages();
        let complete = start.elapsed();
        assert_eq!(s.current, 2);
        assert_eq!(s.spaces.len(), SPACES);
        for sp in &s.spaces {
            assert_eq!(sp.tabs.len(), PER_SPACE);
            assert_eq!(sp.active, PER_SPACE - 2);
            for (i, tab) in sp.tabs.iter().enumerate() {
                assert!(tab.page.is_none());
                assert_eq!(tab.wanted, sp.id == s.space().id && i == sp.active);
                let pixel = |art: &SiteIcon| art.image.to_rgba().unwrap().2[0];
                assert_eq!(pixel(tab.current_icon().unwrap()), (i % SITES) as u8);
                assert_eq!(tab.home_icon.as_deref().map(pixel), (i < 48).then_some((i + 1) as u8));
            }
        }
        println!("strobe:metric session_ready_ms={:.4}", ready.as_secs_f64() * 1e3);
        println!("strobe:metric session_icons_ms={:.4}", complete.as_secs_f64() * 1e3);
    }

    #[test]
    fn the_first_icon_can_cross_a_fragment_or_path_change_but_cannot_replace_a_newer_one() {
        let first = "https://docs.test/index";
        let mut s = state(&[first]);
        let page = TabId(26);
        s.space_mut().tabs[0].page = Some(page);
        s.toggle_pin(0);
        let current = "https://docs.test/article#code";
        s.apply(Event::Url { tab: page, url: current.into() });
        let t = &mut s.space_mut().tabs[0];
        let old = [210, 60, 10, 255];
        let new = [30, 60, 170, 255];
        assert!(t.accept_icon(first, 1, &mark_png(old)));
        assert_eq!(t.favicon(false).unwrap().to_rgba().unwrap().2, old);
        assert!(t.accept_icon(current, 3, &mark_png(new)));
        assert!(!t.accept_icon(first, 2, &mark_png(old)), "do not overwrite the newer cached image");
        assert_eq!(t.favicon(false).unwrap().to_rgba().unwrap().2, new);
        s.close(0);
        assert_eq!(s.space().tabs[0].favicon(false).unwrap().to_rgba().unwrap().2, old);

        let mut plain = Tab::new(33, current, "");
        assert!(plain.accept_icon(first, 1, &mark_png(old)));
        assert!(!plain.accept_icon("http://docs.test/article", 2, &mark_png(new)));
        assert_eq!(plain.favicon(false).unwrap().to_rgba().unwrap().2, old);
    }

    #[test]
    fn returning_to_the_first_address_cannot_resurrect_an_older_icon_request() {
        let first = "https://docs.test/a";
        let next = "https://docs.test/b";
        let mut s = state(&[first]);
        let tab = TabId(30);
        s.space_mut().tabs[0].page = Some(tab);
        s.toggle_pin(0);
        s.apply(Event::Url { tab, url: next.into() });
        s.apply(Event::Url { tab, url: first.into() });
        let t = &mut s.space_mut().tabs[0];
        let new = [50, 60, 190, 255];
        assert!(t.accept_icon(next, 2, &mark_png(new)));
        assert!(!t.accept_icon(first, 1, &mark_png([210, 60, 10, 255])));
        assert_eq!(t.favicon(false).unwrap().to_rgba().unwrap().2, new);
        s.close(0);
        assert_eq!(s.space().tabs[0].favicon(false).unwrap().to_rgba().unwrap().2, new);
    }

    #[test]
    fn a_late_home_icon_stays_with_the_pin_after_following_another_site() {
        let mut s = state(&["https://home.test/"]);
        s.toggle_pin(0);
        let page = &mut s.space_mut().tabs[0];
        page.url = "https://elsewhere.test/".into();
        let away = [10, 20, 30, 255];
        let home = [40, 50, 60, 255];
        assert!(page.accept_icon("https://elsewhere.test/", 2, &mark_png(away)));
        assert!(page.accept_icon("https://home.test/", 1, &mark_png(home)));
        assert_eq!(page.favicon(false).unwrap().to_rgba().unwrap().2, away);
        s.close(0);
        assert_eq!(s.space().tabs[0].favicon(false).unwrap().to_rgba().unwrap().2, home);
    }

    #[test]
    fn a_late_icon_never_overwrites_the_current_site_in_a_private_tab() {
        let mut s = state(&["https://new.test/"]);
        let tab = TabId(16);
        let t = &mut s.space_mut().tabs[0];
        t.page = Some(tab);
        t.private = true;
        let png = mark_png([210, 40, 120, 255]);
        s.apply(Event::Favicon { tab, request: 2, url: "https://old.test/".into(), png: png.clone() });
        assert!(s.active_tab().unwrap().icon.is_none());
        s.apply(Event::Favicon { tab, request: 3, url: "https://new.test/".into(), png });
        assert!(s.active_tab().unwrap().icon.is_some());
        s.apply(Event::Favicon { tab, request: 1, url: "https://old.test/".into(), png: Vec::new() });
        assert!(s.active_tab().unwrap().icon.is_some());
    }

    #[test]
    fn closing_a_pin_leaves_its_split_partner_and_discards_the_previous_page() {
        let mut s = state(&["https://home.test/", "https://second.test/", "https://third.test/"]);
        let mark = vec![70, 105, 215, 255];
        s.space_mut().tabs[0].icon = Some(SiteIcon::new("https://home.test/", 1, rune::Pixels::from_rgba(1, 1, mark.clone())));
        s.toggle_pin(0);
        let page = TabId(90);
        let key = s.space().tabs[0].key;
        let partner = s.space().tabs[1].key;
        s.split_with(1);
        let pin = &mut s.space_mut().tabs[0];
        pin.page = Some(page);
        pin.url = "https://elsewhere.test/".into();
        pin.page_url = pin.url.clone();
        pin.title = "Previous site".into();
        let last = rune::Pixels::from_rgba(1, 1, vec![255, 0, 0, 255]);
        pin.icon = Some(SiteIcon::new(&pin.url, 2, last.clone()));
        pin.ambient = Some(last.clone());
        pin.document = Some(100);
        pin.muted = true;
        pin.playing = true;
        pin.can_back = true;
        pin.can_forward = true;
        pin.failed = Some("old error".into());
        s.prompts.push(Prompt { page, private: false, id: exo_webview::PermissionId(1),
            origin: "https://elsewhere.test/".into(), kind: exo_webview::PermissionKind::Microphone });
        s.pictures_asked.insert(page, (1, Instant::now()));
        s.shots.insert(key, (Instant::now(), last));
        s.ambient_asked = Some(key);
        s.find_when_shown = Some((Instant::now(), key));
        s.close(0);
        assert_eq!(s.active_tab().unwrap().key, partner);
        assert!(s.space().split.is_none());
        let pin = &s.space().tabs[0];
        assert_eq!(pin.key, key);
        assert_eq!(pin.url, "https://home.test/");
        assert!(pin.title.is_empty() && pin.page_url.is_empty());
        assert_eq!(pin.favicon(false).unwrap().to_rgba().unwrap().2, mark);
        assert!(pin.ambient.is_none() && s.shots.is_empty() && s.find_when_shown.is_none());
        assert!(pin.pinned && pin.muted && !pin.wanted && !pin.playing);
        assert!(pin.page.is_none() && pin.document.is_none() && pin.failed.is_none());
        assert!(!pin.can_back && !pin.can_forward);
        assert!(s.prompts.is_empty() && s.pictures_asked.is_empty() && s.ambient_asked.is_none());
        assert!(s.heard_elsewhere().is_none());
        assert!(s.closed.is_empty());
        s.select(0);
        assert!(s.active_tab().unwrap().wanted);
    }

    #[test]
    fn closing_the_only_pin_does_not_immediately_load_it_again() {
        let mut s = state(&["https://home.test/"]);
        s.toggle_pin(0);
        s.select(0);
        s.close(0);
        assert!(!s.space().tabs[0].wanted && s.space().tabs[0].pinned);
        assert!(s.active_tab().unwrap().is_blank() && s.focus_address);
        assert_eq!(s.space().tabs.len(), 2);
        s.close(0);
        assert_eq!(s.space().tabs.len(), 2);
    }

    #[test]
    fn removing_the_last_unpinned_tab_never_reloads_a_closed_pin() {
        for moving in [false, true] {
            let mut s = state(&["https://home.test/"]);
            s.toggle_pin(0);
            s.close(0);
            let blank = s.active_tab().unwrap().key;
            if moving {
                s.add_space("Other");
                s.move_to_space(1, 1);
                assert_eq!(s.spaces[1].tabs[0].key, blank);
            } else {
                s.close(1);
            }
            assert!(!s.space().tabs[0].wanted && s.space().tabs[0].pinned);
            assert!(s.active_tab().unwrap().is_blank() && s.focus_address);
            assert_ne!(s.active_tab().unwrap().key, blank);
            assert_eq!(s.space().tabs.len(), 2);
        }
    }

    #[test]
    fn removing_a_regular_tab_keeps_hidden_private_pages_hidden() {
        for moving in [true, false] {
            let mut s = state(&["https://pin.test/", "https://docs.test/"]);
            s.toggle_pin(0);
            s.open_tab_with("https://private.test/", true, true);
            s.close(0);
            assert_eq!(s.active_tab().unwrap().url, "https://docs.test/");
            let i = s.space().active;
            if moving {
                s.add_space("Other");
                s.move_to_space(i, 1);
            } else {
                s.close(i);
            }
            let t = s.active_tab().unwrap();
            assert!(t.is_blank() && !t.private);
            assert!(!s.space().tabs[0].wanted);
            assert!(s.space().tabs.iter().any(|t| t.private && !t.wanted));
        }
    }

    #[test]
    fn a_private_selection_with_only_closed_pins_restores_a_new_tab() {
        let mut s = state(&["https://home.test/"]);
        s.toggle_pin(0);
        s.close(0);
        s.open_tab_with("https://private.test/", false, true);
        s.close(1); // Close the background new tab.
        let saved = s.to_session();
        assert!(!serde_json::to_string(&saved).unwrap().contains("private.test"));
        let restored = State::from_session(Some(saved), Settings::default());
        assert!(!restored.space().tabs[0].wanted);
        assert!(restored.active_tab().unwrap().is_blank());
    }

    #[test]
    fn leaving_a_private_tab_keeps_the_previous_regular_selection_on_restart() {
        let mut s = state(&["https://pin.test/", "https://docs.test/"]);
        s.toggle_pin(0);
        s.close(0);
        for blank in [false, true] {
            if blank { s.new_tab(); }
            let before = serde_json::to_string(&s.to_session()).unwrap();
            s.open_tab_with("https://private.test/", false, true);
            let saved = s.to_session();
            assert_eq!(serde_json::to_string(&saved).unwrap(), before);
            let restored = State::from_session(Some(saved), Settings::default());
            assert!(!restored.space().tabs[0].wanted);
            assert_eq!(restored.active_tab().unwrap().is_blank(), blank);
            s.close(s.space().active);
        }
    }

    #[test]
    fn an_unfinished_space_name_cannot_keep_keys_from_a_blank_tabs_destination() {
        for from_panel in [false, true] {
            let mut s = state(&[""]);
            s.renaming = Some((s.space().id, TextEdit::new("Unfinished")));
            s.focus_key = Some("rename-space");
            let url = "https://docs.test/guide";
            if from_panel {
                s.open_panel(Panel::History);
                s.open_from_panel(url);
            } else {
                s.go(url);
            }
            assert_eq!(s.active_tab().unwrap().url, url);
            assert!(s.renaming.is_none() && s.focus_key.is_none());
            assert_eq!(s.space().name, "Home");
            assert_eq!(s.focus_when_made, Some(s.active_tab().unwrap().key));
        }
    }

    #[test]
    fn an_external_link_leaves_a_space_rename_before_the_page_takes_focus() {
        for private in [true, false] {
            let mut s = state(&["https://docs.test/"]);
            s.renaming = Some((s.space().id, TextEdit::new("Unfinished")));
            s.focus_key = Some("rename-space");
            crate::open_launch(&mut s, crate::platform::Launch {
                private, urls: vec!["https://destination.test/".into()], ..Default::default()
            });
            assert!(s.renaming.is_none() && s.focus_key.is_none());
            assert_eq!(s.space().name, "Home");
            assert_eq!(s.focus_when_made, Some(s.active_tab().unwrap().key));
        }
    }

    #[test]
    fn an_external_address_replaces_the_restored_address_focus_request() {
        for private in [true, false] {
            let mut first = state(&["https://home.test/"]);
            first.folded = true;
            first.new_tab();
            let mut s = State::from_session(Some(first.to_session()), Settings::default());
            assert!(s.folded && s.focus_address);
            let url = "https://destination.test/";
            crate::open_launch(&mut s, crate::platform::Launch {
                private, urls: vec![url.into()], ..Default::default()
            });
            let t = s.active_tab().unwrap();
            assert_eq!(t.private, private);
            assert_eq!(t.url, url);
            assert!(!s.focus_address && !s.editing_address);
            assert_eq!(s.focus_when_made, Some(t.key));
            assert!(!s.tend_fly() && s.fly.is_none());
        }
    }

    #[test]
    fn a_tab_moved_in_the_background_does_not_change_another_spaces_last_selection() {
        let mut s = state(&["https://first.test/", "https://selected.test/"]);
        s.select(1);
        s.new_private_tab();
        s.new_space();
        s.open_tab("https://incoming.test/", false);
        s.move_to_space(s.space().active, 0);
        let saved = s.to_session();
        let dest = &saved.spaces[0];
        assert_eq!(dest.tabs.len(), 3);
        assert_eq!(dest.tabs[dest.active].url, "https://selected.test/");
        assert!(s.spaces[0].tabs[s.spaces[0].active].private);
    }

    #[test]
    fn restoring_the_active_new_tab_keeps_pins_dormant() {
        let mut s = state(&["https://home.test/"]);
        s.toggle_pin(0);
        s.close(0);
        s.open_tab("", true);
        s.open_tab_with("https://private.test/", true, true);
        let saved = s.to_session();
        assert_eq!(saved.spaces[0].tabs.len(), 2, "just the pin and active new tab");
        let s = State::from_session(Some(saved), Settings::default());
        assert!(s.active_tab().unwrap().is_blank() && s.focus_address);
        assert!(!s.space().tabs[0].wanted && s.space().tabs[0].pinned);
        assert_eq!(s.space().active, 1);
        assert_eq!(s.to_session().spaces[0].tabs.len(), 2);
    }

    #[test]
    fn moving_a_split_pane_only_leaves_its_partner_in_front() {
        for i in [0, 2] {
            let mut s = state(&["https://left.test/", "https://background.test/", "https://right.test/"]);
            s.add_space("Other");
            s.split_with(2);
            let partner = s.space().tabs[2 - i].key;
            let moving = s.space().tabs[i].key;
            s.move_to_space(i, 1);
            assert_eq!(s.active_tab().unwrap().key, partner);
            assert!(s.space().split.is_none());
            assert_eq!(s.spaces[1].tabs[0].key, moving);
        }
    }

    #[test]
    fn pins_stay_first_and_tabs_move_within_their_group() {
        let mut s = state(&["a", "b", "c", "d"]);
        let order = urls(&s);
        s.toggle_pin(2);
        assert_eq!(s.space().tabs[0].url, order[2]);
        assert!(s.space().tabs[0].pinned);
        // A pinned tab can't leave the pins; a tab can't move above them.
        s.move_tab(0, 3);
        assert_eq!(s.space().tabs[0].url, order[2]);
        s.move_tab(3, 0);
        assert_eq!(s.space().tabs[1].url, order[3]);
        assert!(!s.space().tabs[1].pinned);
    }

    #[test]
    fn moving_keeps_the_active_tab() {
        let mut s = state(&["a", "b", "c"]);
        s.select(1);
        let key = s.space().tabs[1].key;
        s.move_tab(1, 2);
        assert_eq!(s.space().tabs[s.space().active].key, key);
        s.move_tab(0, 2);
        assert_eq!(s.space().tabs[s.space().active].key, key);
    }

    #[test]
    fn closing_the_active_tab_picks_its_neighbour_and_can_be_undone() {
        let mut s = state(&["https://a.test", "https://b.test", "https://c.test"]);
        s.select(1);
        let closed = s.space().tabs[1].url.clone();
        s.close(1);
        assert_eq!(s.space().tabs.len(), 2);
        assert!(s.space().active < 2);
        s.reopen_closed();
        assert!(urls(&s).contains(&closed));
        assert_eq!(s.active_tab().unwrap().url, closed);
    }

    #[test]
    fn split_pairs_end_when_a_partner_closes_or_another_tab_is_picked() {
        let mut s = state(&["https://a.test", "https://b.test", "https://c.test"]);
        s.select(0);
        s.split_with(1);
        assert_eq!(s.split_tab().map(|t| t.url.clone()), Some(s.space().tabs[1].url.clone()));
        // Picking the partner keeps the pair, with the roles swapped.
        s.select(1);
        assert_eq!(s.space().active, 1);
        assert_eq!(s.split_tab().map(|t| t.key), Some(s.space().tabs[0].key));
        // Picking a third tab ends it.
        s.select(2);
        assert!(s.split_tab().is_none());
        s.select(0);
        s.split_with(2);
        s.close(0);
        assert!(s.split_tab().is_none());
        assert_eq!(s.active_tab().unwrap().url, "https://c.test");
    }

    #[test]
    fn permission_answers_cannot_move_with_the_list_or_reveal_a_private_origin() {
        use exo_webview::{PermissionId, PermissionKind};
        let mut s = state(&["https://normal.test", "https://private.test"]);
        s.spaces[0].tabs[0].page = Some(TabId(1));
        s.spaces[0].tabs[1].page = Some(TabId(2));
        s.spaces[0].tabs[1].private = true;
        s.folded = true;
        s.focus_address = false;
        let ask = |id| Event::Permission {
            tab: TabId(2), request: PermissionId(id), origin: "https://private.test".into(),
            kind: PermissionKind::Camera, user_initiated: true,
        };
        s.apply(ask(10));
        s.apply(ask(11));
        assert_eq!(s.visible_prompts().count(), 0);
        s.tend_fly();
        assert!(s.fly.is_none());
        s.answer_prompt(PermissionId(10), true);
        s.select(1);
        assert_eq!(s.visible_prompts().count(), 2);
        s.tend_fly();
        assert!(s.fly.is_some());
        s.apply(Event::PermissionGone { request: PermissionId(10) });
        s.answer_prompt(PermissionId(10), true);
        assert_eq!(s.visible_prompts().next().unwrap().id, PermissionId(11));
        s.answer_prompt(PermissionId(11), false);
        assert!(s.prompts.is_empty());
        s.apply(ask(12));
        s.apply(Event::Loading { tab: TabId(2), loading: true });
        assert_eq!(s.visible_prompts().count(), 1);
        s.apply(Event::Document { tab: TabId(2), id: 2 });
        assert!(s.prompts.is_empty());
        s.apply(ask(13));
        s.answer_prompt(PermissionId(12), true);
        assert_eq!(s.visible_prompts().next().unwrap().id, PermissionId(13));
    }

    #[test]
    fn private_names_and_suggestions_follow_the_current_mode() {
        let mut s = state(&["https://public.test"]);
        s.open_tab_with("https://private.test", true, true);
        s.space_mut().tabs[1].title = "Private destination".into();
        assert_eq!(s.column_label(&s.space().tabs[1]), "Private tab");
        s.select(1);
        assert_eq!(s.column_label(&s.space().tabs[1]), "Private destination");
        s.open_from_panel("https://another.test/");
        assert!(s.active_tab().unwrap().private);
        assert_eq!(s.to_session().spaces[0].tabs.len(), 1);
        s.select(0);
        assert_eq!(s.column_label(&s.space().tabs[2]), "Private tab");
    }

    #[test]
    fn private_tabs_are_never_saved() {
        let mut s = state(&["https://a.test"]);
        s.open_tab_with("https://secret.test", false, true);
        let saved = s.to_session();
        let all: Vec<&str> = saved.spaces.iter().flat_map(|sp| &sp.tabs).map(|t| t.url.as_str()).collect();
        assert!(all.contains(&"https://a.test"));
        assert!(!all.contains(&"https://secret.test"));
        assert_eq!(saved.spaces[0].active, 0);
    }

    #[test]
    fn tabs_move_between_spaces_and_spaces_can_go() {
        let mut s = state(&["https://a.test", "https://b.test"]);
        s.add_space("Work");
        s.move_to_space(1, 1);
        assert_eq!(s.spaces[1].tabs.len(), 1);
        assert_eq!(s.spaces[0].tabs.len(), 1);
        s.switch_space(1);
        assert_eq!(s.current, 1);
        s.delete_space(1);
        assert_eq!(s.spaces.len(), 1);
        assert_eq!(s.current, 0);
        assert!(s.closed.iter().any(|c| c.url == "https://b.test"));
    }

    #[test]
    fn restore_off_keeps_only_pins() {
        let session = Session {
            folded: false, quiet: false, current: 0,
            spaces: vec![SavedSpace { name: "Home".into(), hue: 255.0, active: 1, tabs: vec![
                SavedTab { url: "https://mail.test/inbox/3".into(), title: "Mail".into(), pinned: true, home_url: "https://mail.test".into() },
                SavedTab { url: "https://news.test".into(), title: "News".into(), pinned: false, home_url: String::new() },
            ] }],
        };
        let s = State::from_session(Some(session), Settings { restore_session: false, ..Settings::default() });
        assert_eq!(urls(&s), vec!["https://mail.test".to_string()]);
    }

    #[test]
    fn reopen_closed_remembers_the_latest_hundred_tabs() {
        let mut s = State::from_session(None, Default::default());
        for i in 0..(MAX_CLOSED + 20) {
            s.open_tab(&format!("https://site.test/{i}"), false);
            let at = s.space().active;
            s.close(at);
        }
        assert_eq!(s.closed.len(), MAX_CLOSED);
        assert_eq!(s.closed.first().unwrap().url, "https://site.test/20");
        assert_eq!(s.closed.last().unwrap().url, format!("https://site.test/{}", MAX_CLOSED + 19));
    }

    #[test]
    fn split_ratio_clamps_swaps_and_resets_on_unsplit() {
        let mut s = state(&["https://a.test", "https://b.test", "https://c.test"]);
        s.split_with(1);
        assert!((s.space().split_ratio - 0.5).abs() < 1e-6);
        assert!(!s.space().split_swapped);
        s.set_split_ratio(0.05);
        assert!((s.space().split_ratio - 0.2).abs() < 1e-6);
        s.set_split_ratio(0.95);
        assert!((s.space().split_ratio - 0.8).abs() < 1e-6);
        s.set_split_ratio(0.35);
        s.swap_split();
        assert!(s.space().split_swapped);
        assert!((s.space().split_ratio - 0.65).abs() < 1e-6);
        s.unsplit();
        assert!(!s.space().split_swapped);
        assert!((s.space().split_ratio - 0.5).abs() < 1e-6);
    }

    #[test]
    fn bulk_close_posts_reopen_notice() {
        let mut s = state(&["https://a.test", "https://b.test", "https://c.test"]);
        s.close_below(0);
        assert_eq!(s.space().tabs.len(), 1);
        assert!(s.notice.as_ref().is_some_and(|(line, _)| line.contains("Closed 2 tabs")));
    }

    fn assert_browser_invariants(s: &State) {
        assert!(!s.spaces.is_empty(), "spaces must never be empty");
        assert!(s.current < s.spaces.len(), "current space index out of bounds");
        let mut seen_keys = std::collections::HashSet::new();
        for (sp_idx, sp) in s.spaces.iter().enumerate() {
            if sp_idx == s.current {
                assert!(!sp.tabs.is_empty(), "current space must keep at least one tab");
            }
            if sp.tabs.is_empty() {
                assert_eq!(sp.active, 0, "empty space must have active == 0");
                assert!(sp.split.is_none(), "empty space must have no split partner");
            } else {
                assert!(sp.active < sp.tabs.len(), "active index out of bounds");
            }
            let pins = sp.pins();
            for (idx, t) in sp.tabs.iter().enumerate() {
                assert!(seen_keys.insert(t.key), "duplicate tab key {}", t.key);
                assert_eq!(t.pinned, idx < pins, "pinned tabs must stay partitioned before unpinned tabs");
            }
            if let Some(split_key) = sp.split {
                assert!(sp.index_of(split_key).is_some(), "split partner must exist in its space");
                assert_ne!(split_key, sp.tabs[sp.active].key, "a tab must never split with itself");
            }
            assert!(sp.split_ratio.is_finite() && (0.2..=0.8).contains(&sp.split_ratio),
                "split_ratio {} outside [0.2, 0.8]", sp.split_ratio);
        }
        let saved = s.to_session();
        for sp in &saved.spaces {
            for t in &sp.tabs {
                assert!(!t.url.contains("private-secret.test"), "private tab leaked into saved session");
            }
        }
    }

    proptest::proptest! {
        #[test]
        fn prop_browser_space_tab_split_invariants(
            ops in proptest::collection::vec((0u8..15, 0usize..8, 0u8..100), 1..48)
        ) {
            let mut s = State::from_session(None, Settings::default());
            assert_browser_invariants(&s);
            let sample_urls = [
                "https://alpha.test/a",
                "https://beta.test/b",
                "https://gamma.test/c",
                "https://delta.test/d",
                "https://epsilon.test/e",
                "https://zeta.test/f",
                "https://eta.test/g",
                "https://theta.test/h",
            ];
            for (op, arg, pct) in ops {
                let n = s.space().tabs.len();
                let idx = arg % n;
                match op {
                    0 => s.new_tab(),
                    1 => s.open_tab(sample_urls[arg % sample_urls.len()], pct % 2 == 0),
                    2 => s.open_tab_with("https://private-secret.test/x", pct % 2 == 0, true),
                    3 => s.select(idx),
                    4 => s.close(idx),
                    5 => s.toggle_pin(idx),
                    6 => s.split_with(idx),
                    7 => s.swap_split(),
                    8 => s.unsplit(),
                    9 => s.set_split_ratio(f32::from(pct) / 100.0),
                    10 => {
                        if s.spaces.len() < 4 {
                            s.add_space(&format!("Space {}", s.spaces.len()));
                        }
                    }
                    11 => {
                        let target = arg % s.spaces.len();
                        s.switch_space(target);
                    }
                    12 => {
                        if s.spaces.len() > 1 {
                            let target = arg % s.spaces.len();
                            s.delete_space(target);
                        }
                    }
                    13 => {
                        s.reopen_closed();
                    }
                    _ => {
                        if s.spaces.len() > 1 {
                            let target = arg % s.spaces.len();
                            s.move_to_space(idx, target);
                        }
                    }
                }
                assert_browser_invariants(&s);
            }
        }
    }
}
