use crate::{ArcSpace, Browser, Item, Source};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

/// Find Arc profiles: %LOCALAPPDATA%\Packages\TheBrowserCompany.Arc_*\LocalCache\Local\Arc\
/// containing `StorableSidebar.json`. Arc is Chromium underneath, and its bookmarks, history,
/// cookies, passwords and extensions sit in `User Data\Default` below that folder, so the source
/// points there (Chromium readers find them, and `Local State` one level up) and the sidebar is
/// looked for above it.
pub(crate) fn detect(local_app_data: &Path, out: &mut Vec<Source>) {
    let packages = local_app_data.join("Packages");
    let Ok(entries) = fs::read_dir(&packages) else {
        return;
    };
    let mut dirs: Vec<_> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("thebrowsercompany.arc_")
        })
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    for package in dirs {
        let arc_dir = package.join("LocalCache").join("Local").join("Arc");
        if arc_dir.join("StorableSidebar.json").is_file() {
            let chromium = arc_dir.join("User Data").join("Default");
            out.push(Source {
                browser: Browser::Arc,
                profile_name: "Arc".to_string(),
                profile_dir: if chromium.is_dir() { chromium } else { arc_dir },
            });
        }
    }
}

pub(crate) fn sidebar(src: &Source) -> Result<Vec<ArcSpace>, String> {
    if src.browser != Browser::Arc {
        return Err(format!(
            "arc_sidebar only supports Arc sources, got {:?}",
            src.browser
        ));
    }
    // In the profile's folder itself, or two up from `User Data\Default`.
    let path = src
        .profile_dir
        .ancestors()
        .take(3)
        .map(|dir| dir.join("StorableSidebar.json"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| src.profile_dir.join("StorableSidebar.json"));
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let root: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("invalid Arc sidebar JSON in {}: {e}", path.display()))?;

    let containers = root
        .pointer("/sidebar/containers")
        .or_else(|| root.get("containers"))
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{} has no sidebar.containers array", path.display()))?;
    let container = containers
        .iter()
        .find(|c| c["spaces"].is_array() && c["items"].is_array())
        .ok_or_else(|| format!("{} has no container with spaces and items arrays", path.display()))?;

    let spaces = parse_flat(container.get("spaces"));
    let items = parse_flat(container.get("items"));
    let index = ArcIndex::new(items);

    let mut out = Vec::new();
    for (_space_id, space) in &spaces {
        let title =
            non_empty_str(space.get("title")).unwrap_or_else(|| "Untitled".to_string());
        let color = space
            .get("customInfo")
            .and_then(|c| c.get("windowTheme"))
            .and_then(find_color);
        let pinned_id = pinned_container_id(space.get("containerIDs"));
        let mut pinned = Vec::new();
        if let Some(pid) = pinned_id {
            let mut visited = HashSet::new();
            visited.insert(pid.clone());
            index.build_children(&pid, &mut visited, 0, &mut pinned);
        }
        out.push(ArcSpace {
            title,
            color,
            pinned,
            favorites: false,
        });
    }

    if let Some(fav_id) = index.favorites_container() {
        let mut pinned = Vec::new();
        let mut visited = HashSet::new();
        visited.insert(fav_id.clone());
        index.build_children(&fav_id, &mut visited, 0, &mut pinned);
        out.push(ArcSpace {
            title: "Favorites".to_string(),
            color: None,
            pinned,
            favorites: true,
        });
    }
    Ok(out)
}

/// Parse Arc's flat `[id, object, id, object, ...]` arrays, and plain arrays of objects.
fn parse_flat(value: Option<&Value>) -> Vec<(String, Value)> {
    let Some(arr) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < arr.len() {
        if let Some(id) = arr[i].as_str() {
            if let Some(obj) = arr.get(i + 1).filter(|v| v.is_object()) {
                out.push((id.to_string(), obj.clone()));
                i += 2;
                continue;
            }
            i += 1;
        } else if arr[i].is_object() {
            let id = arr[i]
                .get("id")
                .and_then(id_string)
                .unwrap_or_else(|| format!("#{i}"));
            out.push((id, arr[i].clone()));
            i += 1;
        } else {
            i += 1;
        }
    }
    out
}

fn id_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    let s = value?.as_str()?;
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

fn pinned_container_id(value: Option<&Value>) -> Option<String> {
    // The container map can be an object or alternating keys and values.
    let value = value?;
    if let Some(id) = value.get("pinned").and_then(id_string) {
        return Some(id);
    }
    let arr = value.as_array()?;
    let mut i = 0usize;
    while i + 1 < arr.len() {
        if let Some(label) = arr[i].as_str()
            && let Some(id) = arr.get(i + 1).and_then(id_string)
        {
            if label == "pinned" {
                return Some(id);
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    None
}

struct ArcIndex {
    order: Vec<String>,
    items: HashMap<String, Value>,
    by_parent: HashMap<String, Vec<String>>,
}

impl ArcIndex {
    fn new(items: Vec<(String, Value)>) -> Self {
        let mut index = ArcIndex {
            order: Vec::new(),
            items: HashMap::new(),
            by_parent: HashMap::new(),
        };
        let mut listed = HashSet::new();
        for (id, item) in items {
            if index.items.contains_key(&id) {
                continue;
            }
            listed.extend(Self::listed_children(&item).filter(|child| *child != id));
            index.order.push(id.clone());
            index.items.insert(id, item);
        }
        // A move can leave a stale parentID. Explicit placement takes precedence
        // even when the old parent is in a space we visit first.
        for id in &index.order {
            if !listed.contains(id)
                && let Some(parent) = index.items[id].get("parentID").and_then(id_string)
            {
                index.by_parent.entry(parent).or_default().push(id.clone());
            }
        }
        index
    }

    fn listed_children(item: &Value) -> impl Iterator<Item = String> + '_ {
        item.get("childrenIds")
            .or_else(|| item.get("childrenIDs"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(id_string)
    }

    fn child_ids(&self, id: &str, item: &Value) -> Vec<String> {
        let mut ids: Vec<_> = Self::listed_children(item).collect();
        // A partial list supplies ordering; unlisted children follow it.
        if let Some(fallback) = self.by_parent.get(id) {
            ids.extend_from_slice(fallback);
        }
        ids
    }

    fn favorites_container(&self) -> Option<String> {
        self.order
            .iter()
            .find(|id| {
                let Some(item) = self.items.get(*id) else {
                    return false;
                };
                let Some(container_type) = item.pointer("/data/itemContainer/containerType") else {
                    return false;
                };
                match container_type {
                    Value::Object(map) => map
                        .get("topApps")
                        .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false)),
                    Value::String(s) => s == "topApps",
                    _ => false,
                }
            })
            .cloned()
    }

    fn build_children(
        &self,
        parent_id: &str,
        visited: &mut HashSet<String>,
        depth: usize,
        out: &mut Vec<Item>,
    ) {
        if depth > 64 {
            return;
        }
        // A partially written sidebar may omit the container itself but still give
        // its children a parentID. Use those in export order when there is no list.
        let parent = self.items.get(parent_id).unwrap_or(&Value::Null);
        for cid in self.child_ids(parent_id, parent) {
            if !visited.insert(cid.clone()) {
                continue;
            }
            let Some(child) = self.items.get(&cid) else {
                continue;
            };
            let Some(data) = child.get("data").and_then(Value::as_object) else {
                continue;
            };
            if let Some(tab) = data.get("tab").and_then(Value::as_object) {
                let Some(url) = tab
                    .get("savedURL")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let title = non_empty_str(child.get("title"))
                    .or_else(|| {
                        tab.get("savedTitle")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| url.to_string());
                out.push(Item::Link {
                    title,
                    url: url.to_string(),
                });
            } else if data.get("list").is_some_and(|v| !v.is_null()) {
                let title =
                    non_empty_str(child.get("title")).unwrap_or_else(|| "Untitled".to_string());
                let mut children = Vec::new();
                self.build_children(&cid, visited, depth + 1, &mut children);
                out.push(Item::Folder { title, children });
            } else if data.get("itemContainer").is_some_and(Value::is_object) {
                // A nested container is not shown as an item; splice its children in place.
                self.build_children(&cid, visited, depth + 1, out);
            }
            // Unknown data shapes are skipped so one broken item cannot fail the import.
        }
    }
}

fn find_color(theme: &Value) -> Option<String> {
    match theme {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Object(map) => {
            for (key, value) in map {
                if key.to_ascii_lowercase().contains("background")
                    && let Some(s) = value.as_str()
                {
                    let t = s.trim();
                    if !t.is_empty() {
                        return Some(t.to_string());
                    }
                }
            }
            find_color_string(theme)
        }
        Value::Array(items) => items.iter().find_map(find_color),
        _ => None,
    }
}

fn find_color_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => {
            let t = s.trim();
            is_color_literal(t).then(|| t.to_string())
        }
        Value::Object(map) => map.values().find_map(find_color_string),
        Value::Array(items) => items.iter().find_map(find_color_string),
        _ => None,
    }
}

fn is_color_literal(s: &str) -> bool {
    if let Some(hex) = s.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    let lower = s.to_ascii_lowercase();
    ["rgb(", "rgba(", "hsl(", "hsla("]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}
