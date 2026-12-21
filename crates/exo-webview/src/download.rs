//! Capture a local download's identity while WebView2 is reporting
//! completion. No later file lookup is allowed to supply that identity.

use std::fs::File;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Destination {
    pub path: String,
    pub file_id: Option<Vec<u8>>,
}

impl Destination {
    /// Synchronous capture; tests only. The browser uses [`Pending`].
    pub fn at_completion(path: String) -> Option<Self> {
        if path.is_empty() { return None }
        let file_id = capture(&path);
        Some(Self { path, file_id })
    }
}

/// The identity of a finished download, captured on a worker thread
/// started from the completion callback itself. A slow or filtered volume
/// can delay the answer, never the browser's UI thread or WebView2 events.
/// None until the worker finishes; then the identity, if one was captured.
type Landed = std::sync::Mutex<Option<Option<Vec<u8>>>>;

#[derive(Clone)]
pub struct Pending {
    path: String,
    slot: std::sync::Arc<(Landed, std::sync::Condvar)>,
}

static WAKE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Called once by the shell: wakes its event loop when a capture lands.
pub fn set_waker(wake: impl Fn() + Send + Sync + 'static) { let _ = WAKE.set(Box::new(wake)); }

impl Pending {
    /// Only for the operation's final ResultFilePath, at completion.
    /// The suggested name may belong to a different file.
    pub fn start(path: String) -> Option<Self> {
        if path.is_empty() { return None }
        let pending = Self { path, slot: Default::default() };
        let (worker, path) = (pending.slot.clone(), pending.path.clone());
        let started = std::thread::Builder::new().name("exo-download-identity".into()).spawn(move || {
            let id = capture(&path);
            let (lock, ready) = &*worker;
            *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
            ready.notify_all();
            if let Some(wake) = WAKE.get() { wake(); }
        });
        // No thread: fail closed, the download has no verified identity.
        if started.is_err() { *pending.slot.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(None); }
        Some(pending)
    }

    pub fn path(&self) -> &str { &self.path }

    /// The capture, once it has finished.
    pub fn ready(&self) -> Option<Destination> {
        let id = self.slot.0.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        Some(Destination { path: self.path.clone(), file_id: id })
    }

    /// Waits up to `limit` (closing the browser), else None.
    pub fn wait(&self, limit: std::time::Duration) -> Option<Destination> {
        let (lock, ready) = &*self.slot;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (guard, _) = ready.wait_timeout_while(guard, limit, |id| id.is_none()).unwrap_or_else(|e| e.into_inner());
        let id = guard.clone()?;
        Some(Destination { path: self.path.clone(), file_id: id })
    }
}

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool { std::sync::Arc::ptr_eq(&self.slot, &other.slot) }
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending").field("path", &self.path).field("ready", &self.ready().is_some()).finish()
    }
}

/// The drive's device right now. Explorer receives a drive path, so the
/// mapping is checked again immediately before handing it over.
#[cfg(windows)]
fn device_of(drive: u8) -> Option<String> {
    use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
    use windows::core::PCWSTR;
    let drive = [u16::from(drive), u16::from(b':'), 0];
    let mut device = [0; 512];
    // SAFETY: drive is NUL-terminated; the binding supplies the buffer size.
    if unsafe { QueryDosDeviceW(PCWSTR(drive.as_ptr()), Some(&mut device)) } == 0 { return None }
    let end = device.iter().position(|&c| c == 0)?;
    String::from_utf16(&device[..end]).ok().filter(|v| local_volume(v))
}

/// A verified file held open without write or delete sharing.
pub struct Selection {
    _file: File,
    #[cfg(windows)]
    drive: u8,
    #[cfg(windows)]
    device: String,
}

impl Selection {
    /// Whether the drive letter still names the volume that was checked.
    pub fn still_mapped(&self) -> bool {
        #[cfg(windows)]
        { device_of(self.drive).as_deref() == Some(self.device.as_str()) }
        #[cfg(not(windows))]
        { true }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Status {
    Available,
    /// An older record, or a known destination without a stable ID.
    Unverified,
    Changed,
    Missing,
    Unavailable,
}

#[cfg(windows)]
fn local_name(path: &str) -> Option<(u8, &str)> {
    // Use a single interpretation for the kernel open and the shell.
    // No device namespaces, alternate streams, relative steps, reserved
    // device names or components Explorer would silently normalise.
    let bytes = path.as_bytes();
    if bytes.len() < 4 || !bytes[0].is_ascii_alphabetic() || &bytes[1..3] != b":\\" { return None }
    for part in path[3..].split('\\') {
        if part.is_empty() || part.ends_with([' ', '.'])
            || part.bytes().any(|b| b < b' ' || b"<>:\"/|?*".contains(&b))
        { return None }
        let base = part.split('.').next()?.trim_end_matches(' ');
        if base.len() <= 7 {
            let upper = base.to_ascii_uppercase();
            if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
                || upper.strip_prefix("LPT").or_else(|| upper.strip_prefix("COM"))
                    .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
            { return None }
        }
    }
    Some((bytes[0].to_ascii_uppercase(), &path[2..]))
}

#[cfg(windows)]
fn local_volume(device: &str) -> bool {
    device.strip_prefix(r"\Device\HarddiskVolume")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(windows)]
fn target(path: &str, lock: bool) -> Result<File, Status> {
    use std::os::windows::io::FromRawHandle;
    use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows::Wdk::Storage::FileSystem::{
        FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_NO_RECALL, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
    };
    use windows::Win32::Foundation::{
        HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, STATUS_NO_SUCH_FILE,
        STATUS_OBJECT_NAME_NOT_FOUND, STATUS_OBJECT_PATH_NOT_FOUND, UNICODE_STRING,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, SYNCHRONIZE,
    };
    use windows::Win32::System::IO::IO_STATUS_BLOCK;
    use windows::core::PWSTR;

    let (drive, tail) = local_name(path).ok_or(Status::Unavailable)?;
    let device = device_of(drive).ok_or(Status::Unavailable)?;

    // Use the resolved volume name, not the potentially remapped drive.
    // OBJ_DONT_REPARSE refuses redirects in *any* component in the same
    // operation as the open, including junctions to network shares.
    let mut nt: Vec<u16> = device.encode_utf16().chain(tail.encode_utf16()).collect();
    let bytes = u16::try_from(std::mem::size_of_val(nt.as_slice())).map_err(|_| Status::Unavailable)?;
    let name = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: PWSTR(nt.as_mut_ptr()) };
    let attrs = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    // An attributes-only handle does not enforce sharing exclusions.
    let (access, share) = if lock {
        (FILE_READ_ATTRIBUTES | FILE_READ_DATA, FILE_SHARE_READ)
    } else {
        (FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
    };
    let mut handle = HANDLE::default();
    let mut ios = IO_STATUS_BLOCK::default();
    // SAFETY: names, attributes and out parameters live through this
    // synchronous FILE_OPEN. No creation, writes, recall or EA buffers.
    let result = unsafe {
        NtCreateFile(&mut handle, access | SYNCHRONIZE, &attrs, &mut ios, None, Default::default(),
            share, FILE_OPEN, FILE_NON_DIRECTORY_FILE | FILE_OPEN_NO_RECALL | FILE_SYNCHRONOUS_IO_NONALERT,
            None, 0)
    };
    if matches!(result, STATUS_NO_SUCH_FILE | STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND) {
        return Err(Status::Missing)
    }
    if result.0 != 0 || handle.is_invalid() { return Err(Status::Unavailable) }
    // SAFETY: a successful synchronous open transferred ownership to us.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

#[cfg(not(windows))]
fn target(path: &str, _lock: bool) -> Result<File, Status> {
    let p = std::path::Path::new(path);
    if !p.is_absolute() || path.contains('\0') { return Err(Status::Unavailable) }
    if !p.symlink_metadata().map_err(|_| Status::Missing)?.is_file() { return Err(Status::Unavailable) }
    File::open(p).map_err(|_| Status::Missing)
}

#[cfg(windows)]
fn identity(file: &File, meta: &std::fs::Metadata) -> Option<Vec<u8>> {
    use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx};

    // The volume and file ID distinguish a replacement with the same
    // name, size and timestamps. Include normal in-place edits as well.
    let mut id = FILE_ID_INFO::default();
    // SAFETY: the handle is borrowed; the output is exactly FILE_ID_INFO.
    unsafe { GetFileInformationByHandleEx(HANDLE(file.as_raw_handle()), FileIdInfo,
        std::ptr::from_mut(&mut id).cast(), std::mem::size_of::<FILE_ID_INFO>() as u32) }.ok()?;
    if id.FileId.Identifier == [0; 16] { return None }
    let mut tag = Vec::with_capacity(48);
    tag.extend_from_slice(&id.VolumeSerialNumber.to_le_bytes());
    tag.extend_from_slice(&id.FileId.Identifier);
    tag.extend_from_slice(&meta.creation_time().to_le_bytes());
    tag.extend_from_slice(&meta.last_write_time().to_le_bytes());
    tag.extend_from_slice(&meta.len().to_le_bytes());
    Some(tag)
}

#[cfg(unix)]
fn identity(_: &File, meta: &std::fs::Metadata) -> Option<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    let mut tag = Vec::with_capacity(40);
    for n in [meta.dev(), meta.ino(), meta.mtime() as u64, meta.mtime_nsec() as u64, meta.len()] {
        tag.extend_from_slice(&n.to_le_bytes());
    }
    Some(tag)
}

#[cfg(not(any(unix, windows)))]
fn identity(_: &File, _: &std::fs::Metadata) -> Option<Vec<u8>> { None }

fn capture(path: &str) -> Option<Vec<u8>> {
    let file = target(path, false).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() { return None }
    identity(&file, &meta)
}

fn check(file: &File, original: Option<&[u8]>) -> Status {
    let Ok(meta) = file.metadata() else { return Status::Unavailable };
    if !meta.is_file() { return Status::Unavailable }
    let Some(original) = original else { return Status::Unverified };
    if identity(file, &meta).as_deref() == Some(original) { Status::Available } else { Status::Changed }
}

pub fn status(path: &str, original: Option<&[u8]>) -> Status {
    match target(path, false) {
        Ok(file) => check(&file, original),
        Err(reason) => reason,
    }
}

/// Only for selecting the file in its folder. Keep the returned read
/// handle through selection. Windows does not provide an atomic handoff
/// from a verified handle to the user's default application by pathname.
pub fn selection(path: &str, original: Option<&[u8]>) -> Result<Selection, &'static str> {
    // Explorer gets the drive path. Remember which volume it named.
    #[cfg(windows)]
    let before = local_name(path).and_then(|(drive, _)| device_of(drive));
    let (file, status) = match target(path, true) {
        Ok(file) => {
            let result = check(&file, original);
            (Some(file), result)
        }
        Err(status) => (None, status),
    };
    match (file, status) {
        (Some(file), Status::Available | Status::Unverified) => {
            #[cfg(windows)]
            {
                let unavailable = "This file is unavailable. Check its download folder.";
                let (drive, _) = local_name(path).ok_or(unavailable)?;
                let device = device_of(drive).filter(|d| before.as_ref() == Some(d)).ok_or(unavailable)?;
                Ok(Selection { _file: file, drive, device })
            }
            #[cfg(not(windows))]
            { Ok(Selection { _file: file }) }
        }
        (_, Status::Changed) => Err("The file has changed since it was downloaded."),
        (_, Status::Missing) => Err("The file moved or was deleted."),
        _ => Err("This file is unavailable. Check its download folder."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[cfg(windows)]
    #[test]
    fn a_link_in_any_parent_cannot_redirect_a_download_check() {
        let root = std::env::current_exe().unwrap().parent().unwrap().join(format!("redirected-download-{}", std::process::id()));
        let real = root.join("real");
        let redirected = root.join("redirect");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("file.txt"), b"contents").unwrap();
        // A local junction needs no CreateSymbolicLink privilege. Only
        // literal fixture names go through cmd, in the test directory.
        let link = std::process::Command::new("cmd.exe").args(["/d", "/c", "mklink", "/j", "redirect", "real"])
            .current_dir(&root).output().unwrap();
        assert!(link.status.success(), "{link:?}");
        let captured = capture(redirected.join("file.txt").to_str().unwrap());
        std::fs::remove_dir(redirected).unwrap();
        std::fs::remove_file(real.join("file.txt")).unwrap();
        std::fs::remove_dir(real).unwrap();
        std::fs::remove_dir(root).unwrap();
        assert!(captured.is_none(), "followed a directory link");
    }

    #[cfg(windows)]
    #[test]
    fn selection_excludes_replacement_until_the_shell_call_returns() {
        let root = std::env::current_exe().unwrap().parent().unwrap().join(format!("held-download-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("file.txt");
        let next = root.join("renamed.txt");
        std::fs::write(&path, b"contents").unwrap();
        let name = path.to_str().unwrap();
        let tag = capture(name).unwrap();
        let held = selection(name, Some(&tag)).unwrap();
        let writer = File::options().write(true).open(&path).is_ok();
        let renamed = std::fs::rename(&path, &next).is_ok();
        drop(held);
        std::fs::remove_file(if renamed { next } else { path }).unwrap();
        std::fs::remove_dir(root).unwrap();
        assert!(!writer && !renamed, "unprotected: writable={writer}, renamed={renamed}");
    }

    #[cfg(windows)]
    #[test]
    fn mapping_and_path_validation_do_not_probe_remote_or_ambiguous_names() {
        assert!(local_volume(r"\Device\HarddiskVolume12"));
        for device in [r"\Device\Mup\server\share", r"\Device\LanmanRedirector\..", r"\??\C:\folder",
            r"\Device\HarddiskVolume1\redirect", r"\Device\HarddiskVolume", r"\Device\HarddiskVolume1a"] {
            assert!(!local_volume(device), "{device}");
        }
        for path in [r"\\server\share\file", r"C:\f:\data", r"C:\..\file", r"C:\AUX", r"C:\com¹.txt",
            r"C:\NUL .txt", r"C:\Temp\file. ", r"C:\file:zone", r"\\?\C:\file", r"file://server/a",
            "C:\\temp\\name\0.txt", r"C:\folder/other", r"C:\a\.\file"] {
            assert!(local_name(path).is_none(), "{path}");
        }
        assert!(local_name(r"C:\Program Files\Reports\June, July.txt").is_some());
    }

    #[test]
    fn a_pending_capture_matches_a_synchronous_one_and_fails_closed_without_a_path() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").to_string_lossy().into_owned();
        assert!(Pending::start(String::new()).is_none());
        let pending = Pending::start(path.clone()).unwrap();
        let landed = pending.wait(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(Some(landed.clone()), Destination::at_completion(path.clone()));
        assert_eq!(pending.ready(), Some(landed));
        let absent = Pending::start(path.replace("Cargo.toml", "absent.toml")).unwrap();
        assert_eq!(absent.wait(std::time::Duration::from_secs(10)).unwrap().file_id, None);
        let held = selection(&path, None).unwrap();
        assert!(held.still_mapped());
    }

    #[test]
    fn only_absolute_files_are_download_targets() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(capture(folder.join("Cargo.toml").to_str().unwrap()).is_some());
        assert!(capture(folder.to_str().unwrap()).is_none());
        for path in ["", "Cargo.toml", "https://files.test/x", "/select,Cargo.toml", "shell:AppsFolder", "a\0b"] {
            assert!(capture(path).is_none());
        }
        #[cfg(windows)]
        for path in [r"\\.\NUL", r"\\?\GLOBALROOT\invalid", r"C:\x.txt:stream", r"C:\..\x.txt"] {
            assert!(capture(path).is_none());
        }
    }

    #[test]
    fn replacing_a_download_at_the_same_path_blocks_selection() {
        let exe = std::env::current_exe().unwrap();
        let dir = exe.parent().unwrap().join(format!("checked-download-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("original.txt");
        let saved = dir.join("saved.txt");
        let name = path.to_str().unwrap();
        std::fs::write(&path, b"original").unwrap();
        let id = capture(name).unwrap();
        assert_eq!(status(name, Some(&id)), Status::Available);
        assert!(selection(name, Some(&id)).is_ok());
        assert!(selection(name, None).is_ok());
        std::fs::rename(&path, &saved).unwrap();
        assert_eq!(status(name, Some(&id)), Status::Missing);
        std::fs::write(&path, b"replaced").unwrap();
        assert_eq!(status(name, Some(&id)), Status::Changed);
        assert!(selection(name, Some(&id)).is_err());
        let replaced = capture(name).unwrap();
        std::fs::write(&path, b"modified in place").unwrap();
        assert_eq!(status(name, Some(&replaced)), Status::Changed);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(saved).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
