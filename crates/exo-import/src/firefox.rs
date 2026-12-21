use crate::util::{self, firefox_time_to_unix};
use crate::{Bookmark, Browser, Source, Visit};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Detect Firefox-family profiles from `profiles.ini` under a product data root
/// (for example %APPDATA%\Mozilla\Firefox).
pub(crate) fn detect_profiles(browser: Browser, root: &Path, out: &mut Vec<Source>) {
    if !root.is_dir() {
        return;
    }
    let ini_path = root.join("profiles.ini");
    let Ok(text) = fs::read_to_string(&ini_path) else {
        return;
    };
    let text = text.trim_start_matches('\u{feff}');
    for profile in parse_profiles_ini(text) {
        let dir = if profile.is_relative || !Path::new(&profile.path).is_absolute() {
            root.join(&profile.path)
        } else {
            PathBuf::from(&profile.path)
        };
        if !dir.is_dir() || !dir.join("places.sqlite").is_file() {
            continue;
        }
        let name = if profile.name.is_empty() {
            dir.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("profile")
                .to_string()
        } else {
            profile.name.clone()
        };
        out.push(Source {
            browser: browser.clone(),
            profile_name: name,
            profile_dir: dir,
        });
    }
}

struct IniProfile {
    path: String,
    name: String,
    is_relative: bool,
}

fn finish_profile(
    current: &mut Option<IniProfile>,
    seen: &mut HashSet<String>,
    out: &mut Vec<IniProfile>,
) {
    if let Some(profile) = current.take()
        && !profile.path.is_empty()
        && seen.insert(profile.path.clone())
    {
        out.push(profile);
    }
}

fn parse_profiles_ini(text: &str) -> Vec<IniProfile> {
    let mut out = Vec::new();
    let mut current: Option<IniProfile> = None;
    let mut in_profile = false;
    let mut seen = HashSet::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            finish_profile(&mut current, &mut seen, &mut out);
            let section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            in_profile = section.starts_with("profile");
            if in_profile {
                current = Some(IniProfile {
                    path: String::new(),
                    name: String::new(),
                    is_relative: true,
                });
            }
            continue;
        }
        if !in_profile {
            continue;
        }
        let Some(profile) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"');
        match key.as_str() {
            "path" => profile.path = value.to_string(),
            "name" => profile.name = value.to_string(),
            "isrelative" => profile.is_relative = value != "0",
            _ => {}
        }
    }
    finish_profile(&mut current, &mut seen, &mut out);
    out
}

pub(crate) fn bookmarks(src: &Source) -> Result<Vec<Bookmark>, String> {
    let db = src.profile_dir.join("places.sqlite");
    if !db.is_file() {
        return Err(format!("places database not found: {}", db.display()));
    }
    util::with_db_copy(&db, &["-wal", "-journal"], read_bookmarks)
}

struct FxNode {
    kind: i64,
    fk: Option<i64>,
    title: Option<String>,
    date_added: Option<i64>,
}

/// Root folder GUIDs in sidebar display order, with their exported names.
const ROOT_FOLDERS: [(&str, &str); 4] = [
    ("menu________", "Bookmarks Menu"),
    ("toolbar_____", "Bookmarks Toolbar"),
    ("unfiled_____", "Other Bookmarks"),
    ("mobile______", "Mobile Bookmarks"),
];

fn read_bookmarks(db: &Path) -> Result<Vec<Bookmark>, String> {
    let conn = util::open_copy(db)?;

    let mut places: HashMap<i64, String> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT p.id, p.url FROM moz_places p \
                 INNER JOIN moz_bookmarks b ON b.fk = p.id \
                 WHERE b.type = 1",
            )
            .map_err(|e| format!("cannot query {}: {e}", db.display()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(|e| format!("cannot query {}: {e}", db.display()))?;
        for row in rows {
            let (id, url) = row.map_err(|e| format!("cannot read place row: {e}"))?;
            if let Some(url) = url {
                places.insert(id, url);
            }
        }
    }

    let mut nodes: HashMap<i64, FxNode> = HashMap::new();
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut by_guid: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, type, fk, parent, title, dateAdded, guid FROM moz_bookmarks \
                 ORDER BY parent, position, id",
            )
            .map_err(|e| format!("cannot query {}: {e}", db.display()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(|e| format!("cannot query {}: {e}", db.display()))?;
        for row in rows {
            let (id, kind, fk, parent, title, date_added, guid) =
                row.map_err(|e| format!("cannot read bookmark row: {e}"))?;
            if let Some(parent) = parent {
                children.entry(parent).or_default().push(id);
            }
            if let Some(guid) = guid.as_deref() {
                by_guid.entry(guid.to_string()).or_insert(id);
            }
            nodes.insert(
                id,
                FxNode {
                    kind: kind.unwrap_or(0),
                    fk,
                    title,
                    date_added,
                },
            );
        }
    }

    let mut out = Vec::new();
    for (guid, display) in ROOT_FOLDERS {
        let Some(&root_id) = by_guid.get(guid) else {
            continue;
        };
        let mut path = vec![display.to_string()];
        walk_folder(
            root_id,
            &mut path,
            0,
            &nodes,
            &children,
            &places,
            &mut out,
        );
    }
    Ok(out)
}

fn walk_folder(
    folder_id: i64,
    path: &mut Vec<String>,
    depth: usize,
    nodes: &HashMap<i64, FxNode>,
    children: &HashMap<i64, Vec<i64>>,
    places: &HashMap<i64, String>,
    out: &mut Vec<Bookmark>,
) {
    if depth > 128 {
        return;
    }
    let Some(kids) = children.get(&folder_id) else {
        return;
    };
    for &kid in kids {
        let Some(node) = nodes.get(&kid) else {
            continue;
        };
        match node.kind {
            1 => {
                let Some(url) = node.fk.and_then(|fk| places.get(&fk)) else {
                    continue;
                };
                let added_unix = node.date_added.and_then(firefox_time_to_unix);
                out.push(Bookmark {
                    title: node.title.clone().unwrap_or_default(),
                    url: url.clone(),
                    folder: path.clone(),
                    added_unix,
                });
            }
            2 => {
                path.push(node.title.clone().unwrap_or_default());
                walk_folder(kid, path, depth + 1, nodes, children, places, out);
                path.pop();
            }
            _ => {}
        }
    }
}

pub(crate) fn history(src: &Source, limit: usize) -> Result<Vec<Visit>, String> {
    let db = src.profile_dir.join("places.sqlite");
    if !db.is_file() {
        return Err(format!("places database not found: {}", db.display()));
    }
    util::with_db_copy(&db, &["-wal", "-journal"], |copy| {
        read_history(copy, limit)
    })
}

fn read_history(db: &Path, limit: usize) -> Result<Vec<Visit>, String> {
    let conn = util::open_copy(db)?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn
        .prepare(
            "SELECT url, title, visit_count, last_visit_date FROM moz_places \
             WHERE url LIKE 'http://%' OR url LIKE 'https://%' \
             ORDER BY last_visit_date DESC LIMIT ?1",
        )
        .map_err(|e| format!("cannot query {}: {e}", db.display()))?;
    let rows = stmt
        .query_map([limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })
        .map_err(|e| format!("cannot query {}: {e}", db.display()))?;

    let mut out = Vec::new();
    for row in rows {
        let (url, title, visit_count, last_visit_date) =
            row.map_err(|e| format!("cannot read history row: {e}"))?;
        if !util::is_http_url(&url) {
            continue;
        }
        let visits = visit_count.unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32;
        let last_visit_unix = last_visit_date.and_then(firefox_time_to_unix).unwrap_or(0);
        out.push(Visit {
            url,
            title: title.unwrap_or_default(),
            visits,
            last_visit_unix,
        });
    }
    Ok(out)
}