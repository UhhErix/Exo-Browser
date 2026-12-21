use crate::util::{self, chromium_time_to_unix};
use crate::{Bookmark, Browser, Source, Visit};
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Detect Chromium-style profiles in a `User Data` directory.
pub(crate) fn detect_user_data(browser: Browser, user_data: &Path, out: &mut Vec<Source>) {
    if !user_data.is_dir() {
        return;
    }

    // Preferred: Local State profile.info_cache (dir name -> display name).
    let local_state = read_json(&user_data.join("Local State"));
    let mut listed: Vec<(String, String)> = Vec::new();
    if let Some(Value::Object(cache)) = local_state
        .as_ref()
        .and_then(|v| v.pointer("/profile/info_cache"))
    {
        for (dir_name, info) in cache {
            let name = info
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(dir_name);
            listed.push((dir_name.clone(), name.to_string()));
        }
        listed.sort_by(|a, b| a.0.cmp(&b.0));
    }

    if !listed.is_empty() {
        for (dir_name, name) in listed {
            let dir = user_data.join(&dir_name);
            if dir.is_dir() && has_data(&dir) {
                out.push(Source {
                    browser: browser.clone(),
                    profile_name: name,
                    profile_dir: dir,
                });
            }
        }
        return;
    }

    // Fallback: Default and "Profile N" directories that contain bookmarks or history.
    let mut keys: Vec<String> = Vec::new();
    if user_data.join("Default").is_dir() {
        keys.push("Default".to_string());
    }
    if let Ok(entries) = fs::read_dir(user_data) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name != "Default" && is_profile_dir_name(&name) && entry.path().is_dir() {
                keys.push(name);
            }
        }
    }
    keys.sort_by_key(|key| {
        if key == "Default" {
            (0u8, 0u32)
        } else {
            (
                1u8,
                key.strip_prefix("Profile ")
                    .and_then(|n| n.trim().parse::<u32>().ok())
                    .unwrap_or(0),
            )
        }
    });
    for key in keys {
        let dir = user_data.join(&key);
        if has_data(&dir) {
            out.push(Source {
                browser: browser.clone(),
                profile_name: key,
                profile_dir: dir,
            });
        }
    }
}

fn has_data(dir: &Path) -> bool {
    dir.join("Bookmarks").is_file() || dir.join("History").is_file()
}

fn is_profile_dir_name(name: &str) -> bool {
    name == "Default"
        || name
            .strip_prefix("Profile ")
            .is_some_and(|rest| !rest.trim().is_empty())
}

fn read_json(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

pub(crate) fn bookmarks(src: &Source) -> Result<Vec<Bookmark>, String> {
    let path = src.profile_dir.join("Bookmarks");
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("invalid bookmarks JSON in {}: {e}", path.display()))?;
    let roots = value
        .get("roots")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{} has no roots object", path.display()))?;

    let mut out = Vec::new();
    for (key, display) in [
        ("bookmark_bar", "Bookmarks bar"),
        ("other", "Other bookmarks"),
        ("synced", "Mobile bookmarks"),
    ] {
        let Some(root_node) = roots.get(key) else {
            continue;
        };
        let mut folder = vec![display.to_string()];
        if let Some(children) = root_node.get("children").and_then(Value::as_array) {
            for child in children {
                walk_bookmark(child, &mut folder, &mut out);
            }
        }
    }
    Ok(out)
}

fn walk_bookmark(node: &Value, folder: &mut Vec<String>, out: &mut Vec<Bookmark>) {
    match node.get("type").and_then(Value::as_str) {
        Some("url") => {
            let Some(url) = node.get("url").and_then(Value::as_str) else {
                return;
            };
            let title = node
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let added_unix = node
                .get("date_added")
                .and_then(json_i64)
                .and_then(chromium_time_to_unix);
            out.push(Bookmark {
                title,
                url: url.to_string(),
                folder: folder.clone(),
                added_unix,
            });
        }
        Some("folder") => {
            let name = node
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            folder.push(name);
            if let Some(children) = node.get("children").and_then(Value::as_array) {
                for child in children {
                    walk_bookmark(child, folder, out);
                }
            }
            folder.pop();
        }
        _ => {}
    }
}

/// Chromium stores `date_added` as a string, but tolerate a JSON number too.
fn json_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok())),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

pub(crate) fn history(src: &Source, limit: usize) -> Result<Vec<Visit>, String> {
    let db = src.profile_dir.join("History");
    if !db.is_file() {
        return Err(format!("history database not found: {}", db.display()));
    }
    util::with_db_copy(&db, &["-wal", "-journal"], |copy| read_history(copy, limit))
}

fn read_history(db: &Path, limit: usize) -> Result<Vec<Visit>, String> {
    let conn = util::open_copy(db)?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn
        .prepare(
            "SELECT url, title, visit_count, last_visit_time FROM urls \
             WHERE url LIKE 'http://%' OR url LIKE 'https://%' \
             ORDER BY last_visit_time DESC LIMIT ?1",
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
        let (url, title, visit_count, last_visit_time) =
            row.map_err(|e| format!("cannot read history row: {e}"))?;
        if !util::is_http_url(&url) {
            continue;
        }
        let visits = visit_count.unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32;
        let last_visit_unix = last_visit_time
            .and_then(chromium_time_to_unix)
            .unwrap_or(0);
        out.push(Visit {
            url,
            title: title.unwrap_or_default(),
            visits,
            last_visit_unix,
        });
    }
    Ok(out)
}