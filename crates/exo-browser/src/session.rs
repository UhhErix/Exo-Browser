//! The last session on disk: spaces, their tabs and pins, written a moment after each change.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Session {
    pub spaces: Vec<SavedSpace>,
    pub current: usize,
    pub folded: bool,
    pub quiet: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedSpace {
    pub name: String,
    pub hue: f32,
    pub active: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Serialize, Default)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub home_url: String,
}

impl<'de> Deserialize<'de> for SavedTab {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        // Pins from before home addresses were saved go back to their URL.
        // An explicit empty home is a pinned new tab, even after browsing.
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Stored {
            url: String,
            title: String,
            pinned: bool,
            home_url: Option<String>,
        }
        let Stored { url, title, pinned, home_url } = Stored::deserialize(de)?;
        let home_url = home_url.unwrap_or_else(|| if pinned { url.clone() } else { String::new() });
        Ok(Self { url, title, pinned, home_url })
    }
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("EXO_BROWSER_DATA").map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("ExoBrowser")
    })
}

fn path() -> PathBuf { data_dir().join("session.json") }

pub fn load() -> Option<Session> { load_from(&path()) }

/// The session on disk. One that can't be read is set aside (`session.json.broken`), never
/// written over by the next save; a save cut short between its write and its rename left the
/// whole session beside it, which is used then.
fn load_from(path: &std::path::Path) -> Option<Session> {
    // Another program (a scanner, a backup) may hold the file for a moment.
    let mut read = std::fs::read(path);
    for _ in 0..3 {
        match &read {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(50));
                read = std::fs::read(path);
            }
            _ => break,
        }
    }
    match read {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(session) => return Some(session),
            Err(e) => {
                eprintln!("exo-browser: session unreadable, kept as session.json.broken: {e}");
                let _ = std::fs::rename(path, path.with_extension("json.broken"));
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("exo-browser: session not read: {e}"),
    }
    let tmp = std::fs::read(path.with_extension("json.tmp")).ok()?;
    serde_json::from_slice(&tmp).ok()
}

/// Writes atomically and durably: the new file is on disk before it takes the old one's place,
/// so neither a crash nor a power cut leaves a broken or empty session.
pub fn save(session: &Session) -> std::io::Result<()> { save_to(&path(), session) }

fn save_to(path: &std::path::Path, session: &Session) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(session).map_err(std::io::Error::other)?;
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_space(name: &str) -> Session {
        serde_json::from_value(serde_json::json!({ "current": 0, "spaces": [{ "name": name, "hue": 255.0, "tabs": [], "active": 0 }] }))
            .unwrap_or_else(|e| panic!("fixture session: {e}"))
    }

    fn first_name(s: Session) -> String { s.spaces[0].name.clone() }

    #[test]
    fn an_unreadable_session_is_kept_aside_and_a_complete_unrenamed_save_is_used() {
        let dir = std::env::temp_dir().join(format!("exo-session-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("session.json");
        save_to(&file, &one_space("Work")).unwrap();
        assert!(!file.with_extension("json.tmp").exists());
        assert_eq!(first_name(load_from(&file).unwrap()), "Work");
        // A power cut left the file empty, and a newer save was written but not renamed.
        std::fs::write(&file, b"").unwrap();
        std::fs::write(file.with_extension("json.tmp"), serde_json::to_vec(&one_space("Newer")).unwrap()).unwrap();
        assert_eq!(first_name(load_from(&file).unwrap()), "Newer");
        assert!(file.with_extension("json.broken").is_file() && !file.exists());
        // Nothing usable at all: no session, and the broken copy stays for the user.
        std::fs::write(&file, b"{\"spaces\":").unwrap();
        std::fs::write(file.with_extension("json.tmp"), b"{").unwrap();
        assert!(load_from(&file).is_none());
        assert_eq!(std::fs::read(file.with_extension("json.broken")).unwrap(), b"{\"spaces\":");
        let _ = std::fs::remove_dir_all(&dir);
    }
}