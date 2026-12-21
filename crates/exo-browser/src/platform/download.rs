//! A download is selected in Explorer, never passed to an external
//! application that may open a different file after the handoff.

pub(crate) use exo_webview::download::{Status, status};

#[cfg(windows)]
fn reveal(path: &str, original: Option<&[u8]>) -> Result<(), &'static str> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{ILCreateFromPathW, SHOpenFolderAndSelectItems};

    let guard = exo_webview::download::selection(path, original)?;
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let failed = "Couldn’t show this file in its folder.";
    // SAFETY: selection accepted a local absolute path without embedded
    // NULs. Callers run this inside with_com on its own thread.
    let item = unsafe { ILCreateFromPathW(windows::core::PCWSTR(path.as_ptr())) };
    if item.is_null() { return Err(failed) }
    // The shell resolves the drive letter again. Refuse if it was remapped
    // to another volume (or a network share) since the file was checked.
    if !guard.still_mapped() {
        // SAFETY: the shell returned this task-allocated PIDL to us.
        unsafe { CoTaskMemFree(Some(item.cast())) };
        return Err("This file is unavailable. Check its download folder.")
    }
    // SAFETY: with a zero child count the PIDL names the file to select
    // in its parent. The PIDL is owned until the call returns.
    let result = unsafe { SHOpenFolderAndSelectItems(item, None, 0) };
    // SAFETY: the shell returned this task-allocated PIDL to us.
    unsafe { CoTaskMemFree(Some(item.cast())) };
    result.map_err(|_| failed)
}

/// The answer to one Explorer selection made off the UI thread.
pub(crate) type Revealed = std::sync::mpsc::Receiver<Result<(), &'static str>>;

/// Selects the file in Explorer on its own thread: the shell can block for
/// hundreds of milliseconds. The answer is sent back and the UI woken.
pub(crate) fn reveal_in_background(path: String, original: Option<Vec<u8>>) -> Revealed {
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = crate::waker();
    // A thread that never starts drops tx: the receiver sees the failure.
    let _ = std::thread::Builder::new().name("exo-reveal".into()).spawn(move || {
        let _ = tx.send(with_com(|| reveal(&path, original.as_deref())));
        if let Some(wake) = wake { wake(); }
    });
    rx
}

/// The folder the user picks, chosen off the UI thread: the dialog is
/// modal to Exo's window but runs its own message loop elsewhere.
pub(crate) type Picked = std::sync::mpsc::Receiver<Option<std::path::PathBuf>>;

pub(crate) fn pick_folder(start: std::path::PathBuf) -> Picked {
    let (tx, rx) = std::sync::mpsc::channel();
    let owner = crate::platform::own_window();
    let wake = crate::waker();
    let _ = std::thread::Builder::new().name("exo-pick-folder".into()).spawn(move || {
        let mut picked = None;
        let _ = with_com(|| { picked = pick(owner, &start); Ok(()) });
        let _ = tx.send(picked);
        if let Some(wake) = wake { wake(); }
    });
    rx
}

#[cfg(windows)]
fn pick(owner: Option<isize>, start: &std::path::Path) -> Option<std::path::PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
        SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::{PCWSTR, w};
    // SAFETY: COM is initialised on this thread (with_com); every pointer
    // passed lives through its call and the returned name is freed once.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?;
        let _ = dialog.SetTitle(w!("Save downloads to"));
        let start: Vec<u16> = start.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(start.as_ptr()), None) {
            let _ = dialog.SetFolder(&item);
        }
        // Cancel comes back as an error.
        dialog.Show(owner.map(|h| HWND(h as *mut _))).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        path.map(std::path::PathBuf::from)
    }
}

#[cfg(not(windows))]
fn pick(_: Option<isize>, _: &std::path::Path) -> Option<std::path::PathBuf> { None }
#[cfg(windows)]
fn with_com(f: impl FnOnce() -> Result<(), &'static str>) -> Result<(), &'static str> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
    // SAFETY: a fresh thread joins a single-threaded apartment for the
    // shell call and leaves it before the thread ends.
    let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
    if !ok { return Err("Couldn’t show this file in its folder.") }
    let result = f();
    // SAFETY: balances the successful CoInitializeEx above on this thread.
    unsafe { CoUninitialize() };
    result
}

#[cfg(not(windows))]
fn with_com(f: impl FnOnce() -> Result<(), &'static str>) -> Result<(), &'static str> { f() }
#[cfg(not(windows))]
fn reveal(_: &str, _: Option<&[u8]>) -> Result<(), &'static str> {
    Err("Showing a download in its folder requires Windows.")
}
