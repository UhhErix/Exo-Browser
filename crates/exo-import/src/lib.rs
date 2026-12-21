//! Read-only import of bookmarks, history, Arc's sidebar and sign-ins (cookies, passwords,
//! extensions) from the browsers installed on this Windows PC.
//!
//! Nothing here writes to a browser profile. SQLite databases are copied into a private temp
//! directory before they are opened, so a running browser's lock does not block the import;
//! the copy is removed afterwards, on success or error.

mod arc;
mod chromium;
mod firefox;
pub mod secrets;
pub mod held;
pub mod signins;
mod util;

use serde::Serialize;
use std::path::{Path, PathBuf};

/// Browsers whose profiles exo-import understands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Browser {
    Chrome,
    Edge,
    Brave,
    Vivaldi,
    Opera,
    OperaGx,
    Helium,
    Arc,
    Chromium,
    Firefox,
    Zen,
    Floorp,
    LibreWolf,
}

/// One browser profile found on disk.
#[derive(Clone, Debug, Serialize)]
pub struct Source {
    pub browser: Browser,
    pub profile_name: String,
    pub profile_dir: PathBuf,
}

/// Base folders that hold browser data. Production uses %LOCALAPPDATA% and %APPDATA%.
#[derive(Clone, Debug)]
pub struct Roots {
    pub local_app_data: PathBuf,
    pub app_data: PathBuf,
}

/// A single imported bookmark.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    /// Folder names from the root display name down to the bookmark's parent folder.
    pub folder: Vec<String>,
    pub added_unix: Option<i64>,
}

/// A history entry aggregated per URL.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last_visit_unix: i64,
}

/// An entry in an Arc pinned tree.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Item {
    Link { title: String, url: String },
    Folder { title: String, children: Vec<Item> },
}

/// An Arc space with its pinned items; `favorites` marks the synthetic favorites space.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ArcSpace {
    pub title: String,
    pub color: Option<String>,
    pub pinned: Vec<Item>,
    pub favorites: bool,
}

/// Every installed browser profile found under the given roots.
pub fn detect(roots: &Roots) -> Vec<Source> {
    let mut out = Vec::new();

    let chromium_roots: [(&[&str], Browser); 6] = [
        (&["Google", "Chrome", "User Data"], Browser::Chrome),
        (&["Microsoft", "Edge", "User Data"], Browser::Edge),
        (&["BraveSoftware", "Brave-Browser", "User Data"], Browser::Brave),
        (&["Vivaldi", "User Data"], Browser::Vivaldi),
        (&["Chromium", "User Data"], Browser::Chromium),
        (&["imput", "Helium", "User Data"], Browser::Helium),
    ];
    for (parts, browser) in chromium_roots {
        let user_data = join_parts(&roots.local_app_data, parts);
        chromium::detect_user_data(browser, &user_data, &mut out);
    }

    for (folder, browser) in [
        ("Opera Stable", Browser::Opera),
        ("Opera GX Stable", Browser::OperaGx),
    ] {
        let dir = roots.app_data.join("Opera Software").join(folder);
        if dir.is_dir() {
            out.push(Source {
                browser,
                profile_name: folder.to_string(),
                profile_dir: dir,
            });
        }
    }

    let firefox_roots: [(&[&str], Browser); 4] = [
        (&["Mozilla", "Firefox"], Browser::Firefox),
        (&["zen"], Browser::Zen),
        (&["Floorp"], Browser::Floorp),
        (&["librewolf"], Browser::LibreWolf),
    ];
    for (parts, browser) in firefox_roots {
        let root = join_parts(&roots.app_data, parts);
        firefox::detect_profiles(browser, &root, &mut out);
    }

    arc::detect(&roots.local_app_data, &mut out);
    out
}

/// Detect profiles using %LOCALAPPDATA% and %APPDATA%.
pub fn detect_default() -> Vec<Source> {
    let env_path = |key: &str| std::env::var_os(key).map(PathBuf::from).unwrap_or_default();
    detect(&Roots {
        local_app_data: env_path("LOCALAPPDATA"),
        app_data: env_path("APPDATA"),
    })
}

/// When a profile was last used: its newest history or preferences file (the folder itself when
/// it has neither).
pub fn last_used(src: &Source) -> Option<std::time::SystemTime> {
    let modified = |path: PathBuf| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    ["History", "Preferences", "places.sqlite", "prefs.js"]
        .into_iter()
        .filter_map(|file| modified(src.profile_dir.join(file)))
        .max()
        .or_else(|| modified(src.profile_dir.clone()))
}

/// The profiles, the one used last first (equals keep the order they were found in).
pub fn by_last_use(mut sources: Vec<Source>) -> Vec<Source> {
    sources.sort_by_cached_key(|src| std::cmp::Reverse(last_used(src)));
    sources
}

fn join_parts(base: &Path, parts: &[&str]) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in parts {
        path.push(part);
    }
    path
}

/// Read a profile's bookmarks. Chromium-family profiles read `Bookmarks` JSON; Firefox-family
/// profiles read `places.sqlite`. Arc keeps bookmarks in its sidebar (see [`arc_sidebar`]).
pub fn bookmarks(src: &Source) -> Result<Vec<Bookmark>, String> {
    match src.browser {
        Browser::Firefox | Browser::Zen | Browser::Floorp | Browser::LibreWolf => {
            firefox::bookmarks(src)
        }
        _ => chromium::bookmarks(src),
    }
}

/// Read a profile's history, most recent first, at most `limit` entries. Only http and https
/// URLs are returned.
pub fn history(src: &Source, limit: usize) -> Result<Vec<Visit>, String> {
    match src.browser {
        Browser::Firefox | Browser::Zen | Browser::Floorp | Browser::LibreWolf => {
            firefox::history(src, limit)
        }
        _ => chromium::history(src, limit),
    }
}

/// Read an Arc profile's sidebar: its spaces with pinned items, plus a synthetic "Favorites"
/// space for the top-level favorites container. Only valid for [`Browser::Arc`].
pub fn arc_sidebar(src: &Source) -> Result<Vec<ArcSpace>, String> {
    arc::sidebar(src)
}