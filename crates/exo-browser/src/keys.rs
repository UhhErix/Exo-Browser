//! Browser shortcuts, from Rune's keys (the shell has focus) and from WebView2's accelerator
//! keys (the page has focus), so they work the same wherever the caret is.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use exo_webview::KeyRoute;
use rune::{Key, KeyEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shortcut {
    NewTab,
    NewPrivateTab,
    CloseTab,
    ReopenClosed,
    FocusAddress,
    SwitchTab,
    Commands,
    Import,
    RecentTab,
    ReverseRecent,
    NextTab,
    PrevTab,
    /// Ctrl+1..8 pick that tab; Ctrl+9 the last.
    Nth(u8),
    Back,
    Forward,
    Reload,
    FoldSidebar,
    TogglePin,
    Duplicate,
    Bookmark,
    FullScreen,
    DevTools,
    NewSpace,
    /// Pick something on the page to hide for good on that site.
    HideElement,
    Reader,
    FloatVideo,
    History,
    Downloads,
    Bookmarks,
    Settings,
    Shortcuts,
    ClearData,
    /// Ctrl+P, Ctrl+Plus/Minus/0 while the shell has focus (the page handles them itself).
    Print,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Ctrl+Shift+Q: the column and top bar step aside; the page fills the window.
    Quiet,
    /// Ctrl+Shift+X: stops every agent's run (works in full screen, where the top bar is away).
    StopAgents,
    /// Ctrl+F while the column has focus: the page's find bar (in the page, the page has it).
    Find,
}

/// Names used by search and by keyboard settings. A command always routes
/// through the same path whether it was clicked, searched for, or pressed.
pub const COMMANDS: &[(Shortcut, &str, &str)] = {
    use Shortcut::*;
    &[
        (NewTab, "New tab", "Ctrl+T"),
        (NewPrivateTab, "New private tab", "Ctrl+Shift+N"),
        (ReopenClosed, "Reopen closed tab", "Ctrl+Shift+T"),
        (NewSpace, "New space", "Ctrl+Shift+S"),
        (SwitchTab, "Search tabs and pages", "Ctrl+K"),
        (Commands, "Run a command", "Ctrl+Shift+K"),
        (FocusAddress, "Focus address", "Ctrl+L"),
        (Find, "Find on page", "Ctrl+F"),
        (History, "History", "Ctrl+H"),
        (Bookmarks, "Bookmarks", "Ctrl+Shift+O"),
        (Downloads, "Downloads", "Ctrl+J"),
        (Settings, "Settings", "Ctrl+,"),
        (Shortcuts, "Keyboard shortcuts", ""),
        (Import, "Import from another browser", ""),
        (Quiet, "Quiet mode", "Ctrl+Shift+Q"),
        (FoldSidebar, "Fold or expand the column", "Ctrl+B"),
        (FullScreen, "Full screen", "F11"),
        (Reader, "Reading mode", "F9"),
        (FloatVideo, "Float the video", "Ctrl+Shift+P"),
        (Bookmark, "Add or remove bookmark", "Ctrl+Shift+B"),
        (TogglePin, "Pin or unpin tab", "Ctrl+D"),
        (Duplicate, "Duplicate tab", "Ctrl+Shift+D"),
        (CloseTab, "Close tab", "Ctrl+W"),
        (RecentTab, "Last used tab", "Ctrl+Tab"),
        (ReverseRecent, "Reverse recent tabs", "Ctrl+Shift+Tab"),
        (NextTab, "Next tab", "Ctrl+PgDn"),
        (PrevTab, "Previous tab", "Ctrl+PgUp"),
        (Back, "Go back", "Alt+Left"),
        (Forward, "Go forward", "Alt+Right"),
        (Reload, "Reload page", "Ctrl+R"),
        (ZoomIn, "Zoom in", "Ctrl+Plus"),
        (ZoomOut, "Zoom out", "Ctrl+Minus"),
        (ZoomReset, "Reset zoom", "Ctrl+0"),
        (Print, "Print page", "Ctrl+P"),
        (HideElement, "Hide something on this site", "Ctrl+Shift+H"),
        (DevTools, "Developer tools", "F12"),
        (ClearData, "Clear browsing data", "Ctrl+Shift+Delete"),
        (StopAgents, "Stop all agent runs", "Ctrl+Shift+X"),
    ]
};

/// The same physical shortcuts reach Rune as logical keys and WebView2 as
/// Windows virtual keys. Never record unmodified text, AltGr or Windows keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chord { vk: u8, ctrl: bool, shift: bool, alt: bool }

impl Chord {
    fn parse(label: &str) -> Option<Self> {
        let (ctrl, shift, alt, key) = if let Some(key) = label.strip_prefix("Ctrl+Shift+") {
            (true, true, false, key)
        } else if let Some(key) = label.strip_prefix("Ctrl+") {
            (true, false, false, key)
        } else if let Some(key) = label.strip_prefix("Alt+") {
            (false, false, true, key)
        } else { (false, false, false, label) };
        let vk = match key {
            "Tab" => 0x09, "PgUp" => 0x21, "PgDn" => 0x22, "Delete" => 0x2e,
            "Left" => 0x25, "Right" => 0x27, "," => 0xbc, "Plus" => 0xbb, "Minus" => 0xbd,
            _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => key.as_bytes()[0].to_ascii_uppercase(),
            _ => 0x6f + key.strip_prefix('F')?.parse::<u8>().ok().filter(|n| (1..=12).contains(n))?,
        };
        Some(Self { vk, ctrl, shift, alt })
    }

    pub fn read(ev: &KeyEvent) -> Option<Self> {
        let m = ev.mods;
        if m.logo || (m.alt && (m.ctrl || m.cmd)) { return None }
        let ctrl = m.ctrl || m.cmd;
        // Ctrl+H can arrive as U+0008, for example.
        let folded = rune::fold_ctrl_char(ev).map(Key::Command);
        let vk = match folded.as_ref().unwrap_or(&ev.key) {
            Key::Command(c) if ctrl && c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u8,
            Key::Command(',') if ctrl => 0xbc,
            Key::Command('=' | '+') if ctrl => 0xbb,
            Key::Command('-') if ctrl => 0xbd,
            Key::Function(n @ 1..=12) => 0x6f + n,
            Key::Tab => 0x09, Key::PageUp => 0x21, Key::PageDown => 0x22, Key::Delete => 0x2e,
            Key::Left => 0x25, Key::Right => 0x27,
            _ => return None,
        };
        Some(Self { vk, ctrl, shift: m.shift, alt: m.alt })
    }

    pub fn label(self) -> String {
        let prefix = if self.ctrl && self.shift { "Ctrl+Shift+" } else if self.ctrl { "Ctrl+" }
            else if self.alt { "Alt+" } else if self.shift { "Shift+" } else { "" };
        let key = match self.vk {
            0x09 => "Tab".to_string(), 0x21 => "PgUp".into(), 0x22 => "PgDn".into(), 0x2e => "Delete".into(),
            0x25 => "Left".into(), 0x27 => "Right".into(), 0xbc => ",".into(), 0xbb => "Plus".into(), 0xbd => "Minus".into(),
            n @ 0x70..=0x7b => format!("F{}", n - 0x6f),
            n => char::from(n).to_string(),
        };
        format!("{prefix}{key}")
    }

    fn assignable(self) -> bool {
        if self.alt { return false }
        // Keep editing, paste as plain text, site save, hard reload and the
        // system menu available even when recording over the search field.
        match (self.vk, self.ctrl, self.shift) {
            (b'A' | b'C' | b'V' | b'X' | b'Y' | b'Z' | b'S', true, false)
            | (b'C' | b'V' | b'Z' | b'R' | b'W' | b'L', true, true) => false,
            (b'A'..=b'Z', true, _) | (0xbc | 0x21 | 0x22, true, false) | (0x2e, true, true) => true,
            (0x70..=0x7b, false, false) => !matches!(self.vk, 0x72 | 0x79), // F3 Find next, F10 menu
            _ => false,
        }
    }

    /// Secondary keys stay available, including the hardware keypad.
    fn alias(self) -> Option<Shortcut> {
        use Shortcut::*;
        match (self.vk, self.ctrl, self.shift, self.alt) {
            (b'N', true, false, false) => Some(NewTab),
            (0x74, false, false, false) => Some(Reload),
            (0x75, false, false, false) => Some(FocusAddress),
            (n @ b'1'..=b'9', true, false, false) => Some(Nth(n - b'0')),
            (0x6b, true, _, false) | (0xbb, true, true, false) => Some(ZoomIn),
            (0x6d, true, false, false) => Some(ZoomOut),
            (0x60, true, false, false) => Some(ZoomReset),
            _ => None,
        }
    }
}

impl Shortcut {
    pub fn name(self) -> &'static str {
        COMMANDS.iter().find(|c| c.0 == self).map_or("Select a tab", |c| c.1)
    }

    pub fn default_hint(self) -> &'static str {
        COMMANDS.iter().find(|c| c.0 == self).map_or("", |c| c.2)
    }

    fn native(self) -> bool {
        use Shortcut::*;
        matches!(self, Find | Print | Reload | Back | Forward | DevTools)
    }

    pub fn editable(self) -> bool {
        use Shortcut::*;
        !self.native() && !matches!(self, Nth(_) | RecentTab | ReverseRecent | ZoomIn | ZoomOut | ZoomReset | StopAgents)
    }

    fn route(self, key: Chord) -> KeyRoute {
        use Shortcut::*;
        if self.native() { return KeyRoute::Native }
        // keys.js returns only trusted Ctrl chords. Editors get their usual
        // chance at e.g. Ctrl+B. Tab management and emergency controls win.
        if key.ctrl && matches!(self, SwitchTab | FoldSidebar | TogglePin | History | Downloads | FocusAddress
            | Settings | PrevTab | NextTab | ZoomIn | ZoomOut | ZoomReset | NewSpace | HideElement
            | FloatVideo | Duplicate | Bookmark | Bookmarks | StopAgents | Import)
        {
            KeyRoute::PageFirst
        } else { KeyRoute::Browser }
    }
}

static DEFAULTS: LazyLock<BTreeMap<Chord, Shortcut>> = LazyLock::new(||
    COMMANDS.iter().filter_map(|&(action, _, hint)| Some((Chord::parse(hint)?, action))).collect());

/// Only deviations are persisted. Decode entries independently: an obsolete
/// command or a damaged binding must not reset unrelated browser settings.
#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "serde_json::Value", into = "serde_json::Value")]
pub struct Bindings(BTreeMap<Shortcut, Chord>);

impl From<Bindings> for serde_json::Value {
    fn from(map: Bindings) -> Self {
        Self::Object(map.0.into_iter().map(|(a, key)| (format!("{a:?}"), key.label().into())).collect())
    }
}

impl From<serde_json::Value> for Bindings {
    fn from(value: serde_json::Value) -> Self {
        let mut map = Self::default();
        for &(action, _, _) in COMMANDS {
            let Some(key) = value.get(format!("{action:?}")).and_then(Self::parse_key) else { continue };
            if action.editable() && Some(key) != Chord::parse(action.default_hint())
                && !map.0.values().any(|v| *v == key)
            {
                map.0.insert(action, key);
            }
        }
        // Validate the final map, not a sequence of edits. Two commands may
        // have swapped keys. Reject a conflict and any changes depending on it.
        while let Some(&action) = map.0.iter().find_map(|(action, key)|
            DEFAULTS.get(key).filter(|other| !map.0.contains_key(other)).map(|_| action))
        {
            map.0.remove(&action);
        }
        map
    }
}

impl Bindings {
    fn parse_key(value: &serde_json::Value) -> Option<Chord> {
        Chord::parse(value.as_str()?).filter(|k| k.assignable() && k.alias().is_none())
    }

    fn assigned(&self, key: Chord) -> Option<Shortcut> {
        key.alias().or_else(|| self.0.iter().find_map(|(&action, &k)| (k == key).then_some(action)))
            .or_else(|| DEFAULTS.get(&key).copied().filter(|action| !self.0.contains_key(action)))
    }

    pub fn hint(&self, action: Shortcut) -> std::borrow::Cow<'static, str> {
        match self.0.get(&action) {
            Some(key) => key.label().into(),
            None => action.default_hint().into(),
        }
    }

    pub fn help(&self, title: &str, action: Shortcut) -> String {
        let hint = self.hint(action);
        if hint.is_empty() { title.into() } else { format!("{title} ({hint})") }
    }

    pub fn changed(&self, action: Shortcut) -> bool { self.0.contains_key(&action) }
    pub fn is_default(&self) -> bool { self.0.is_empty() }

    pub fn check(&self, action: Shortcut, key: Chord) -> Result<(), String> {
        if !action.editable() { return Err("This shortcut is fixed.".into()) }
        if let Some(other) = self.assigned(key).filter(|&a| a != action) {
            return Err(format!("{} is already used for “{}”.", key.label(), other.name()));
        }
        if !key.assignable() || key.alias().is_some() {
            return Err(format!("{} is reserved. Try a different shortcut.", key.label()));
        }
        Ok(())
    }

    pub fn set(&mut self, action: Shortcut, key: Option<Chord>) -> Result<(), String> {
        let default = Chord::parse(action.default_hint());
        if let Some(key) = key.or(default) {
            self.check(action, key)?;
            if Some(key) != default { self.0.insert(action, key); return Ok(()) }
        }
        self.0.remove(&action);
        Ok(())
    }

    pub fn rune_key(&self, ev: &KeyEvent) -> Option<Shortcut> {
        let key = Chord::read(ev)?;
        self.assigned(key).or(match (key.vk, key.ctrl, key.shift, key.alt) {
            // Legacy shell-only alternatives (the page can use them).
            (b'W', true, true, false) => Some(Shortcut::CloseTab),
            (b'L', true, true, false) => Some(Shortcut::FocusAddress),
            _ => None,
        })
    }

    pub fn page_key(&self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Shortcut> {
        let key = Chord { vk: u8::try_from(vk).ok()?, ctrl, shift, alt };
        self.assigned(key).filter(|a| !a.native())
    }

    fn route(&self, key: Chord) -> KeyRoute {
        if let Some(a) = self.assigned(key) { a.route(key) }
        else if DEFAULTS.contains_key(&key) { KeyRoute::PageOnly }
        else { KeyRoute::Native }
    }

    pub fn install(&self) {
        exo_webview::set_key_routes(|vk, ctrl, shift| self.route(Chord { vk: vk as u8, ctrl, shift, alt: false }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_vk(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Shortcut> {
        Bindings::default().page_key(vk, ctrl, shift, alt)
    }

    fn browser_owns(vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        from_vk(vk, ctrl, shift, alt).is_some()
    }

    fn page_first(vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        Bindings::default().route(Chord { vk: vk as u8, ctrl, shift, alt }) == KeyRoute::PageFirst
    }

    #[test]
    fn every_default_hint_describes_the_key_that_runs_it() {
        let keys = Bindings::default();
        for &(action, _, hint) in COMMANDS {
            if hint.is_empty() { continue }
            let key = Chord::parse(hint).unwrap();
            assert_eq!(key.label(), hint);
            assert_eq!(keys.assigned(key), Some(action), "{hint}");
            assert_eq!(keys.route(key) == KeyRoute::Native, action.native());
            if action.editable() { keys.check(action, key).unwrap(); }
        }
    }

    #[test]
    fn changing_a_shortcut_updates_the_shell_webviews_and_hints() {
        let mut keys = Bindings::default();
        let action = Shortcut::FocusAddress;
        let event = KeyEvent { key: Key::Command('e'), mods: rune::Mods { ctrl: true, cmd: true, ..rune::Mods::NONE } };
        let key = Chord::read(&event).unwrap();
        keys.set(action, Some(key)).unwrap();
        assert_eq!(keys.hint(action), "Ctrl+E");
        assert_eq!(keys.help("Address", action), "Address (Ctrl+E)");
        assert_eq!(keys.rune_key(&event), Some(action));
        assert_eq!(keys.page_key(0x45, true, false, false), Some(action));
        assert_eq!(keys.route(key), KeyRoute::PageFirst);
        assert_eq!(keys.page_key(0x4C, true, false, false), None);
        assert_eq!(keys.route(Chord::parse("Ctrl+L").unwrap()), KeyRoute::PageOnly);
        assert_eq!(keys.rune_key(&KeyEvent { key: Key::Command('l'), mods: event.mods }), None);
        assert_eq!(keys.rune_key(&KeyEvent { key: Key::Text("\u{5}".into()), mods: event.mods }), Some(action));
        assert_eq!(keys.rune_key(&KeyEvent { mods: rune::Mods { alt: true, ..event.mods }, key: event.key.clone() }), None);
        assert_eq!(keys.rune_key(&KeyEvent { mods: rune::Mods { logo: true, ..event.mods }, key: event.key.clone() }), None);
        assert_eq!(keys.page_key(0x75, false, false, false), Some(action), "F6 stays available");
        keys.set(action, Chord::parse("F8")).unwrap();
        assert_eq!(keys.route(key), KeyRoute::Native);
        assert_eq!(keys.route(Chord::parse("F8").unwrap()), KeyRoute::Browser);
        assert_eq!(keys.rune_key(&KeyEvent { key: Key::Function(8), mods: rune::Mods::NONE }), Some(action));
        keys.set(action, None).unwrap();
        assert_eq!(keys, Bindings::default());
    }

    #[test]
    fn conflicts_aliases_and_emergency_keys_cannot_be_overwritten() {
        let mut keys = Bindings::default();
        for label in ["Ctrl+T", "Ctrl+N", "F5", "F6", "Ctrl+F", "Ctrl+P", "Ctrl+Shift+X", "Ctrl+Tab",
            "Ctrl+1", "Ctrl+0", "Ctrl+Plus", "Ctrl+Shift+W", "Ctrl+Shift+L", "Ctrl+C", "Ctrl+V", "Ctrl+Shift+V", "Alt+Left", "A"] {
            let error = keys.set(Shortcut::Import, Some(Chord::parse(label).unwrap())).unwrap_err();
            assert!(error.contains(label));
            assert!(keys.is_default());
        }
        for action in [Shortcut::StopAgents, Shortcut::RecentTab, Shortcut::Find, Shortcut::ZoomIn] {
            assert!(keys.set(action, Chord::parse("F8")).is_err());
        }
        keys.set(Shortcut::Import, Chord::parse("F8")).unwrap();
        assert!(keys.set(Shortcut::NewTab, Chord::parse("F8")).unwrap_err().contains("Import"));
        assert_eq!(keys.page_key(0x77, false, false, false), Some(Shortcut::Import));
        keys.set(Shortcut::Import, None).unwrap();
        assert!(keys.is_default());
    }

    #[test]
    fn settings_round_trip_swaps_and_reject_conflicts_without_losing_other_preferences() {
        use crate::settings::{SearchEngine, Settings};
        let mut s = Settings::default();
        let keys = &mut s.shortcuts;
        keys.set(Shortcut::History, Chord::parse("F8")).unwrap();
        keys.set(Shortcut::Downloads, Chord::parse("Ctrl+H")).unwrap();
        keys.set(Shortcut::History, Chord::parse("Ctrl+J")).unwrap();
        assert!(keys.set(Shortcut::History, None).is_err());
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        let partial = r#"{"search":"Brave","shortcuts":{"History":"Ctrl+J","Downloads":"Ctrl+T",
            "StopAgents":"F7","NewTab":"Ctrl+A","OldAction":"Ctrl+E","Settings":5,"Import":"F8"}}"#;
        let s: Settings = serde_json::from_str(partial).unwrap();
        assert_eq!(s.search, SearchEngine::Brave);
        assert_eq!(s.shortcuts.hint(Shortcut::History), "Ctrl+H");
        assert_eq!(s.shortcuts.hint(Shortcut::Downloads), "Ctrl+J");
        assert_eq!(s.shortcuts.hint(Shortcut::Import), "F8");
        assert_eq!(s.shortcuts.hint(Shortcut::StopAgents), "Ctrl+Shift+X");
        assert_eq!(s.shortcuts.0.len(), 1);
        assert!(!serde_json::to_string(&Settings::default()).unwrap().contains("shortcuts"));
    }

    #[test]
    fn browser_owns_chrome_shortcuts() {
        assert!(browser_owns(0x54, true, false, false)); // Ctrl+T
        assert!(browser_owns(0x54, true, true, false)); // Ctrl+Shift+T
        assert!(browser_owns(0x57, true, false, false)); // Ctrl+W
        assert!(browser_owns(0x4C, true, false, false)); // Ctrl+L
        assert!(browser_owns(0x4B, true, false, false)); // Ctrl+K
        assert!(browser_owns(0x4B, true, true, false)); // Ctrl+Shift+K
        assert!(browser_owns(0x4E, true, false, false)); // Ctrl+N
        assert!(browser_owns(0x4E, true, true, false)); // Ctrl+Shift+N
        assert!(browser_owns(0x09, true, false, false)); // Ctrl+Tab
        assert!(browser_owns(0x09, true, true, false)); // Ctrl+Shift+Tab
        for vk in 0x31..=0x39 {
            assert!(browser_owns(vk, true, false, false), "Ctrl+{}", vk as u8 as char);
        }
        assert!(browser_owns(0x44, true, false, false)); // Ctrl+D
        assert!(browser_owns(0x48, true, false, false)); // Ctrl+H
        assert!(browser_owns(0x4A, true, false, false)); // Ctrl+J
        assert!(browser_owns(0x53, true, true, false)); // Ctrl+Shift+S
        assert!(browser_owns(0x48, true, true, false)); // Ctrl+Shift+H
        assert!(browser_owns(0x75, false, false, false)); // F6
        assert!(browser_owns(0x7A, false, false, false)); // F11
    }

    #[test]
    fn page_and_engine_keys_are_left_alone() {
        assert!(!browser_owns(0x53, true, false, false)); // Ctrl+S belongs to the page
        assert!(!browser_owns(0x52, true, true, false)); // Ctrl+Shift+R hard reload -> engine
        assert!(!browser_owns(0x52, true, false, false)); // Ctrl+R reload -> engine
        assert!(!browser_owns(0x7B, false, false, false)); // F12 dev tools -> engine
        assert!(!browser_owns(0x25, false, false, true)); // Alt+Left back -> engine
        assert!(!browser_owns(0x27, false, false, true)); // Alt+Right forward -> engine
        assert!(!browser_owns(0x74, false, false, false)); // F5 reload -> engine
        assert!(!browser_owns(0x41, true, false, false)); // Ctrl+A select all -> page
        assert!(browser_owns(0x44, true, true, false)); // Ctrl+Shift+D -> duplicate the tab
        assert!(!browser_owns(0x54, true, false, true)); // Ctrl+Alt+T -> not ours
        assert!(!browser_owns(0x57, true, true, false)); // Ctrl+Shift+W -> not ours
        assert!(!browser_owns(0x31, true, true, false)); // Ctrl+Shift+1 -> not ours
        assert!(!browser_owns(0x54, false, false, false)); // plain T -> page
    }

    #[test]
    fn keys_web_apps_use_reach_the_page_first() {
        assert!(page_first(0x4B, true, false, false)); // Ctrl+K: Slack, GitHub, Discord
        assert!(page_first(0x42, true, false, false)); // Ctrl+B: bold
        assert!(page_first(0x50, true, true, false)); // Ctrl+Shift+P: vscode.dev
        assert!(!page_first(0x54, true, false, false)); // Ctrl+T stays the browser's
        assert!(!page_first(0x57, true, false, false)); // Ctrl+W
        assert!(!page_first(0x51, true, true, false)); // Ctrl+Shift+Q (Quiet)
        assert!(!page_first(0x31, true, false, false)); // Ctrl+1
        // Every page-first key is one the browser acts on when the page leaves it.
        for vk in 0..=0xFFu32 {
            for shift in [false, true] {
                if page_first(vk, true, shift, false) { assert!(browser_owns(vk, true, shift, false), "{vk:#x} {shift}"); }
            }
        }
    }

    #[test]
    fn browser_keeps_find_and_print_native_and_zoom_reaches_the_page_first() {
        // Ctrl+F, Ctrl+P stay with the page/WebView2.
        assert!(!browser_owns(0x46, true, false, false)); // F
        assert!(!browser_owns(0x50, true, false, false)); // P
        // Zoom keys: the page first (a design tool zooms itself), then Exo's steps.
        for vk in [0xBB, 0x6B, 0xBD, 0x6D, 0x30, 0x60] {
            assert!(browser_owns(vk, true, false, false) && page_first(vk, true, false, false), "{vk:#x}");
        }
        assert!(page_first(0xBB, true, true, false)); // Ctrl+Shift+= (Ctrl++)
        // Same with shift and plain.
        assert!(!browser_owns(0x46, true, true, false));
        // Ctrl+Shift+P is the browser's own: it floats the playing video.
        assert!(browser_owns(0x50, true, true, false));
        assert!(!browser_owns(0xBB, false, false, false));
        assert!(!browser_owns(0x46, false, false, false));
        assert!(!browser_owns(0x50, false, false, false));
        assert!(!browser_owns(0x30, false, false, false));
    }

    #[test]
    fn page_keys_match_shell_keys() {
        assert_eq!(from_vk(0x54, true, false, false), Some(Shortcut::NewTab));
        assert_eq!(from_vk(0x54, true, true, false), Some(Shortcut::ReopenClosed));
        assert_eq!(from_vk(0x09, true, true, false), Some(Shortcut::ReverseRecent));
        assert_eq!(from_vk(0x09, true, false, false), Some(Shortcut::RecentTab));
        assert_eq!(from_vk(0x21, true, false, false), Some(Shortcut::PrevTab));
        assert_eq!(from_vk(0x39, true, false, false), Some(Shortcut::Nth(9)));
        assert_eq!(from_vk(0x4E, true, true, false), Some(Shortcut::NewPrivateTab));
        assert_eq!(from_vk(0xBC, true, false, false), Some(Shortcut::Settings));
        assert_eq!(from_vk(0x41, true, false, false), None, "Ctrl+A stays with the page");
        assert_eq!(from_vk(0x46, true, false, false), None, "Ctrl+F stays with the page");
        assert_eq!(from_vk(0x50, true, false, false), None, "Ctrl+P stays with the page");
    }

    /// Every key the page hands over means something here, so none is swallowed for nothing.
    #[test]
    fn every_key_the_engine_hands_over_is_a_shortcut() {
        for vk in [0x54, 0x57, 0x4C, 0x4B, 0x4E, 0x09, 0x31, 0x39, 0x44, 0x48, 0x4A, 0x42, 0xBC, 0x21, 0x22, 0xBB, 0x6B, 0xBD, 0x6D, 0x30, 0x60] {
            assert!(from_vk(vk, true, false, false).is_some(), "Ctrl+{vk:#x}");
        }
        for vk in [0x54, 0x4E, 0x09, 0x53, 0x48, 0x50, 0x44, 0x42, 0x4F, 0x2E, 0x51, 0xBB] {
            assert!(from_vk(vk, true, true, false).is_some(), "Ctrl+Shift+{vk:#x}");
        }
        for vk in [0x75, 0x78, 0x7A] { assert!(from_vk(vk, false, false, false).is_some(), "{vk:#x}"); }
    }
}