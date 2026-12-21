//! The browser's settings, kept in `settings.json` beside the session.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SearchEngine {
    #[default]
    Google,
    DuckDuckGo,
    Bing,
    Brave,
    Startpage,
    Ecosia,
}

impl SearchEngine {
    pub const ALL: [SearchEngine; 6] = [
        SearchEngine::Google, SearchEngine::DuckDuckGo, SearchEngine::Bing,
        SearchEngine::Brave, SearchEngine::Startpage, SearchEngine::Ecosia,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SearchEngine::Google => "Google",
            SearchEngine::DuckDuckGo => "DuckDuckGo",
            SearchEngine::Bing => "Bing",
            SearchEngine::Brave => "Brave Search",
            SearchEngine::Startpage => "Startpage",
            SearchEngine::Ecosia => "Ecosia",
        }
    }

    /// The results page for an already encoded query.
    pub fn query_url(self, encoded: &str) -> String {
        match self {
            SearchEngine::Google => format!("https://www.google.com/search?q={encoded}"),
            SearchEngine::DuckDuckGo => format!("https://duckduckgo.com/?q={encoded}"),
            SearchEngine::Bing => format!("https://www.bing.com/search?q={encoded}"),
            SearchEngine::Brave => format!("https://search.brave.com/search?q={encoded}"),
            SearchEngine::Startpage => format!("https://www.startpage.com/do/search?q={encoded}"),
            SearchEngine::Ecosia => format!("https://www.ecosia.org/search?q={encoded}"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum StartBookmarks {
    #[default]
    Cards,
    Tiles,
    Hidden,
}

impl StartBookmarks {
    pub const ALL: [Self; 3] = [Self::Cards, Self::Tiles, Self::Hidden];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cards => "Cards",
            Self::Tiles => "Tiles",
            Self::Hidden => "Hidden",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Cards => "cards",
            Self::Tiles => "tiles",
            Self::Hidden => "hidden",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "cards" => Some(Self::Cards),
            "tiles" => Some(Self::Tiles),
            "hidden" => Some(Self::Hidden),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    /// Session-only: an existing settings file could not be read safely.
    #[serde(skip)]
    pub unavailable: bool,
    pub search: SearchEngine,
    #[serde(skip_serializing_if = "crate::keys::Bindings::is_default")]
    pub shortcuts: crate::keys::Bindings,
    /// Reopen the last session's spaces and tabs at launch.
    pub restore_session: bool,
    /// A playing video floats in its own small window when its tab is left.
    pub float_video_on_leave: bool,
    /// Light pages are shown dark.
    pub darken_pages: bool,
    /// Tabs nobody looked at for this long give their memory back; 0 never.
    pub sleep_minutes: u32,
    /// Unpacked extensions (folders with a manifest.json), loaded at launch.
    pub extensions: Vec<PathBuf>,
    /// Coding agents the user paired may use Exo (pages of their own, off screen).
    pub agents: bool,
    /// Where new downloads are saved; None: the Downloads folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_folder: Option<PathBuf>,
    /// Revocations waiting for a writable access list (token hash to display name).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pending_agent_revocations: std::collections::BTreeMap<String, String>,
    /// An empty start page offers everything from the browser used last (off after Not now).
    pub offer_import: bool,
    /// How bookmarks appear under the Start page's search bar.
    pub start_bookmarks: StartBookmarks,
    /// Show bookmark folder filter pills on the Start page.
    pub start_folders: bool,
    /// Tint the window edges subtly with the active page's dominant colour.
    pub ambient_glow: bool,
    /// Play the opening launch animation when Exo Browser starts.
    pub play_intro: bool,
    pub reduce_motion: bool,
    /// Interface text and control scale (0.9..=1.25, default 1.0).
    pub ui_scale: f32,
}

impl Settings {
    pub fn clamped_ui_scale(&self) -> f32 {
        if self.ui_scale.is_finite() { self.ui_scale.clamp(0.85, 1.25) } else { 1.0 }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            unavailable: false, search: SearchEngine::Google, shortcuts: Default::default(), restore_session: true, float_video_on_leave: true,
            darken_pages: false, sleep_minutes: 30, extensions: Vec::new(), agents: false, download_folder: None,
            pending_agent_revocations: Default::default(), offer_import: true,
            start_bookmarks: StartBookmarks::Cards, start_folders: true, ambient_glow: false, play_intro: true, reduce_motion: false, ui_scale: 1.0,
        }
    }
}

fn path() -> PathBuf { crate::session::data_dir().join("settings.json") }

fn read_from(file: &std::path::Path) -> std::io::Result<Settings> {
    let text = std::fs::read_to_string(file)?;
    serde_json::from_str(&text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn load_from(file: &std::path::Path) -> Settings {
    match read_from(file) {
        Ok(settings) => settings,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(_) => Settings { unavailable: true, ..Settings::default() },
    }
}

pub fn load() -> Settings { load_from(&path()) }

/// After a failed read even a missing file is ambiguous. Only a complete
/// read can unlock this session; never save fallback defaults in its place.
pub fn retry() -> std::io::Result<Settings> { read_from(&path()) }

/// The extensions list as saved, when the settings read back whole and name it outright (none
/// saved yet, or a list missing, counts as unknown).
pub fn saved_extensions() -> Option<Vec<PathBuf>> {
    let text = std::fs::read_to_string(path()).ok()?;
    // Read as Settings from the text itself (a field written twice is refused there), and the
    // list must be there outright.
    let settings = serde_json::from_str::<Settings>(&text).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("extensions")?.as_array()?;
    Some(settings.extensions)
}

pub fn save(settings: &Settings) -> std::io::Result<()> { save_to(&path(), settings) }

pub(crate) fn save_to(path: &std::path::Path, settings: &Settings) -> std::io::Result<()> {
    if settings.unavailable { return Err(std::io::Error::other("the previous settings could not be read")) }
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&bytes)?;
        // On disk before it takes the old file's place: a power cut never leaves it empty.
        f.sync_all()?;
    }
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_fill_missing_fields() {
        let s = Settings { search: SearchEngine::Brave, darken_pages: true, reduce_motion: true, ..Settings::default() };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        let partial: Settings = serde_json::from_str(r#"{"search":"DuckDuckGo"}"#).unwrap();
        assert_eq!(partial.search, SearchEngine::DuckDuckGo);
        assert!(partial.restore_session);
        assert!(!partial.reduce_motion && partial.play_intro);
        assert_eq!(partial.sleep_minutes, 30);
    }

    #[test]
    fn failed_reads_keep_agents_off_and_preserve_the_original_settings() {
        let dir = std::env::temp_dir().join(format!("exo-settings-{}", crate::agent::new_token().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("settings.json");
        assert!(!load_from(&file).unavailable);
        std::fs::write(&file, b"{\"agents\":true,").unwrap();
        let fallback = load_from(&file);
        assert!(fallback.unavailable && !fallback.agents);
        assert!(save_to(&file, &fallback).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"{\"agents\":true,");
        let mut state = crate::model::State::from_session(None, fallback.clone());
        state.set_settings(Settings { agents: true, ..Settings::default() });
        assert!(state.settings.unavailable && !state.settings.agents);
        assert!(state.notice.is_some());
        let mut restored = Settings::default();
        restored.pending_agent_revocations.insert(crate::agent::hash_token("old"), "Example".into());
        save_to(&file, &restored).unwrap();
        assert!(save_to(&file, &fallback).is_err());
        assert_eq!(read_from(&file).unwrap(), restored);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_engine_builds_a_query_url() {
        for e in SearchEngine::ALL {
            let url = e.query_url("a+b");
            assert!(url.starts_with("https://") && url.ends_with("a+b"), "{url}");
        }
    }
}