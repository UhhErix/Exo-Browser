//! History and engine data clear independently. A locked history database
//! must finish its own clear before a subsequent launch can show or update it.

use exo_store::Store;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

const PENDING: &str = "pending-history-clear.json";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
enum Range { All, Since(i64) }

impl Range {
    fn since(self) -> Option<i64> {
        match self { Self::All => None, Self::Since(t) => Some(t) }
    }

    fn apply(self, store: &mut Store) -> Result<(), String> {
        match self {
            Self::All => store.forget_all_history(),
            Self::Since(t) => store.forget_since(t),
        }.map_err(|e| e.to_string())
    }
}

fn pending(dir: &Path) -> Result<Option<Range>, String> {
    match fs::read(dir.join(PENDING)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn remember(dir: &Path, range: Range) -> io::Result<()> {
    let tmp = dir.join("pending-history-clear.json.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(&serde_json::to_vec(&range)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, dir.join(PENDING))
}

fn finish(dir: &Path, store: &mut Store, range: Range) -> Result<(), String> {
    range.apply(store)?;
    // Don't record newer visits if this note would delete them at next launch.
    fs::remove_file(dir.join(PENDING)).map_err(|e| e.to_string())
}

pub fn open(dir: &Path) -> Result<Store, String> {
    let owed = pending(dir)?;
    let mut store = Store::open(dir)?;
    if let Some(range) = owed { finish(dir, &mut store, range)?; }
    Ok(store)
}

#[derive(Debug, PartialEq)]
pub enum Clear { Done, Queued, Failed }

pub fn clear(dir: &Path, store: &mut Option<Store>, since: Option<i64>) -> Clear {
    let previous = match pending(dir) {
        Ok(owed) => owed,
        Err(e) => {
            // A malformed or unreadable range never authorizes a broader deletion.
            eprintln!("exo-browser: cannot read pending history clear: {e}");
            *store = None;
            return Clear::Failed;
        }
    };
    let range = crate::importer::wider(previous.map(Range::since), since)
        .map_or(Range::All, Range::Since);
    if let Err(e) = remember(dir, range) {
        eprintln!("exo-browser: cannot queue history clear: {e}");
        // A writable database can still satisfy the request immediately.
        if previous.is_none() && store.as_mut().is_some_and(|s| range.apply(s).is_ok()) {
            return Clear::Done;
        }
        *store = None;
        return Clear::Failed;
    }
    if let Some(s) = store {
        match finish(dir, s, range) {
            Ok(()) => return Clear::Done,
            Err(e) => eprintln!("exo-browser: history clear deferred: {e}"),
        }
    }
    *store = None;
    Clear::Queued
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_history_is_cleared_before_the_next_read() {
        let dir = std::env::temp_dir().join(format!("exo-history-{}", crate::agent::new_token().unwrap()));
        {
            let mut s = open(&dir).unwrap();
            s.record_visit("https://early.test/", "Early", 1);
            s.record_visit("https://later.test/", "Later", 20);
        }
        assert_eq!(clear(&dir, &mut None, Some(10)), Clear::Queued);
        assert_eq!(clear(&dir, &mut None, Some(25)), Clear::Queued);
        assert_eq!(pending(&dir).unwrap(), Some(Range::Since(10)));
        {
            let s = open(&dir).unwrap();
            assert_eq!(s.history("", 10, None).len(), 1);
            assert!(s.suggest("later", 1).is_empty());
            assert!(pending(&dir).unwrap().is_none());
        }
        fs::write(dir.join(PENDING), b"{").unwrap();
        assert!(open(&dir).is_err());
        assert_eq!(clear(&dir, &mut None, Some(4)), Clear::Failed);
        assert_eq!(Store::open(&dir).unwrap().history("", 10, None).len(), 1);
        fs::remove_file(dir.join(PENDING)).unwrap();
        let mut s = Some(open(&dir).unwrap());
        assert_eq!(clear(&dir, &mut s, None), Clear::Done);
        assert!(s.unwrap().history("", 10, None).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}
