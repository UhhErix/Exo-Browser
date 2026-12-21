use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds between 1601-01-01 (Windows/Chromium epoch) and 1970-01-01 (Unix epoch).
const WINDOWS_EPOCH_OFFSET_SECS: i64 = 11_644_473_600;
const MICROS_PER_SEC: i64 = 1_000_000;

/// Chromium timestamps are microseconds since 1601-01-01 UTC. Returns `None` for zero,
/// negative or pre-1970 values.
pub(crate) fn chromium_time_to_unix(micros: i64) -> Option<i64> {
    if micros <= 0 {
        return None;
    }
    let secs = micros / MICROS_PER_SEC;
    if secs < WINDOWS_EPOCH_OFFSET_SECS {
        return None;
    }
    Some(secs - WINDOWS_EPOCH_OFFSET_SECS)
}

/// Firefox timestamps are microseconds since 1970-01-01 UTC. Returns `None` for zero or
/// negative values.
pub(crate) fn firefox_time_to_unix(micros: i64) -> Option<i64> {
    if micros <= 0 {
        return None;
    }
    Some(micros / MICROS_PER_SEC)
}

/// Only http and https URLs are imported into history.
pub(crate) fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// A uniquely named temp directory that removes itself when dropped.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir();
        for _ in 0..64 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = base.join(format!("exo-import-{}-{nanos}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("cannot create temp dir {}: {e}", path.display())),
            }
        }
        Err("cannot create a unique temp dir".to_string())
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Copy a live SQLite database (and any journal/WAL sidecars) into a private temp directory,
/// run `f` on the copy, and remove the directory afterwards even when `f` fails.
pub(crate) fn with_db_copy<T>(
    db: &Path,
    sidecars: &[&str],
    f: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let file_name = db
        .file_name()
        .ok_or_else(|| format!("invalid database path {}", db.display()))?;
    let temp = TempDir::create()?;
    let copy = temp.path().join(file_name);
    fs::copy(db, &copy).map_err(|e| format!("cannot copy {}: {e}", db.display()))?;
    for suffix in sidecars {
        let mut src_os = db.as_os_str().to_os_string();
        src_os.push(suffix);
        let src = PathBuf::from(src_os);
        if src.is_file() {
            let mut dst_os = file_name.to_os_string();
            dst_os.push(suffix);
            let dst = temp.path().join(dst_os);
            fs::copy(&src, &dst).map_err(|e| format!("cannot copy {}: {e}", src.display()))?;
        }
    }
    let result = f(&copy);
    drop(temp);
    result
}

/// Open a copied database. The copy lives in a disposable temp directory, so it is opened
/// read-write to let SQLite replay a WAL file; the original profile is never opened.
pub(crate) fn open_copy(path: &Path) -> Result<Connection, String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(path, flags)
        .map_err(|e| format!("cannot open copied database {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{chromium_time_to_unix, firefox_time_to_unix, is_http_url};

    const CHROME_EPOCH_MICROS: i64 = 11_644_473_600 * 1_000_000;

    #[test]
    fn chromium_epoch_conversion() {
        assert_eq!(chromium_time_to_unix(CHROME_EPOCH_MICROS), Some(0));
        assert_eq!(
            chromium_time_to_unix(CHROME_EPOCH_MICROS + 1_700_000_000 * 1_000_000),
            Some(1_700_000_000)
        );
        // 13344473600000000 is 2023-11-14T22:13:20Z.
        assert_eq!(
            chromium_time_to_unix(13_344_473_600_000_000),
            Some(1_700_000_000)
        );
        assert_eq!(chromium_time_to_unix(0), None);
        assert_eq!(chromium_time_to_unix(-5), None);
        assert_eq!(chromium_time_to_unix(CHROME_EPOCH_MICROS - 1), None);
    }

    #[test]
    fn firefox_epoch_conversion() {
        assert_eq!(
            firefox_time_to_unix(1_700_000_000_000_000),
            Some(1_700_000_000)
        );
        assert_eq!(firefox_time_to_unix(1_000_000), Some(1));
        assert_eq!(firefox_time_to_unix(0), None);
        assert_eq!(firefox_time_to_unix(-1), None);
    }

    #[test]
    fn http_filter() {
        assert!(is_http_url("http://example.com/"));
        assert!(is_http_url("https://example.com/"));
        assert!(is_http_url("HTTPS://example.com/"));
        assert!(!is_http_url("chrome://settings/"));
        assert!(!is_http_url("place:sort=8"));
        assert!(!is_http_url("ftp://example.com/"));
        assert!(!is_http_url("about:blank"));
        assert!(!is_http_url(""));
    }
}