//! The work: the engine, the files and the shortcuts, on a thread of its own.

use crate::model::{Bus, FOLDER_TAKEN, START_FAIL, STOPPED, UNPACK_FAIL};
use crate::product::Product;
use crate::protocol::{
    Note, Trailer, copy_fraction, engine_command_line, folder_bytes, install_engine_args,
    last_line, read_trailer_tail, should_publish, silent_engine_args,
};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Paths {
    /// The app's folder in %LOCALAPPDATA% (or `/ROOT=`): its data, and the program in `app`.
    pub root: PathBuf,
    pub app: PathBuf,
    /// Whether `root` is the app's usual folder (only then may "remove my data" delete it whole).
    pub usual_root: bool,
    /// Whether `root` came from `/ROOT=` (it's passed on to an engine that takes it).
    pub chosen_root: bool,
    pub temp: PathBuf,
    pub exe: PathBuf,
    pub desktop_link: PathBuf,
    pub start_link: PathBuf,
    pub test: bool,
    /// Whether the shortcuts' names are the ones above. Exo Launcher's engine names those of an
    /// install outside its usual folder after that folder ("Exo Launcher (…)"): Setup leaves
    /// them to the engine, and never touches the usual install's.
    pub links_known: bool,
}

pub fn paths(product: &Product, test_root: Option<PathBuf>, chosen: Option<PathBuf>) -> Paths {
    let test = test_root.is_some();
    // The variable first, as Exo's apps read it, so a test that moves it moves Setup too.
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(local_app_data)
        .unwrap_or_else(std::env::temp_dir);
    let usual = local.join(product.id);
    let chosen_root = chosen.is_some() && product.root_arg;
    let root = test_root
        .or(if product.root_arg { chosen } else { None })
        .unwrap_or_else(|| usual.clone());
    let desktop = desktop_dir().unwrap_or_else(|| home().join("Desktop"));
    let programs = programs_dir().unwrap_or_else(|| home().join("Start Menu").join("Programs"));
    let link = if test {
        format!("{} (test).lnk", product.name)
    } else {
        format!("{}.lnk", product.name)
    };
    let usual_root = same_path(&root, &usual);
    Paths {
        app: root.join("app"),
        usual_root,
        links_known: !product.root_arg || (usual_root && !test),
        chosen_root,
        temp: std::env::temp_dir().join(format!("{}Setup-{}", product.id, std::process::id())),
        exe: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ExoSetup.exe")),
        desktop_link: desktop.join(&link),
        start_link: programs.join(&link),
        root,
        test,
    }
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['\\', '/']))
}

/// An engine that takes `/ROOT=` is always told the folder, the usual one too: Setup and the engine
/// then agree on it, and an engine built for another folder refuses instead of installing there.
fn root_arg(product: &Product, paths: &Paths) -> Option<String> {
    product.root_arg.then(|| paths.root.display().to_string())
}

/// An install may go into a folder that isn't there yet, the usual one, one that already holds the
/// app, or an empty one; never into a folder of other files (an uninstall would take them).
pub fn root_acceptable(product: &Product, paths: &Paths) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(&paths.root) else {
        return true;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return false;
    }
    // A test folder is the test's own, like the usual one: a kept settings file in it is the app's.
    if paths.usual_root || paths.test || paths.app.join(product.exe).is_file() {
        return true;
    }
    std::fs::read_dir(&paths.root)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(false)
}

/// The install a Setup in an `app` folder belongs to: `<root>\app\ExoSetup.exe` gives `<root>`.
pub fn root_of_app_program(exe: &Path) -> Option<PathBuf> {
    let folder = exe.parent()?;
    let named_app = folder
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("app"));
    named_app
        .then(|| folder.parent().map(Path::to_path_buf))
        .flatten()
}

/// This PC's Windows build (RtlGetVersion: the real one, whatever the program's manifest says).
pub fn windows_build() -> Option<u32> {
    #[cfg(windows)]
    {
        use windows::Wdk::System::SystemServices::RtlGetVersion;
        use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is an OSVERSIONINFOW with its size set, as RtlGetVersion asks.
        unsafe { RtlGetVersion(&mut info) }
            .is_ok()
            .then_some(info.dwBuildNumber)
    }
    #[cfg(not(windows))]
    None
}

/// Whether this PC's Windows is too old for the app: only when its build is known and lower.
pub fn windows_too_old(product: &Product, build: Option<u32>) -> Option<&'static str> {
    let (minimum, name) = product.min_windows?;
    build.is_some_and(|build| build < minimum).then_some(name)
}

pub fn tell(product: &Product, text: &str) {
    #[cfg(windows)]
    message_box(&format!("{} Setup", product.name), text);
    #[cfg(not(windows))]
    {
        let _ = product;
        eprintln!("{text}");
    }
}

pub fn app_exists(product: &Product, paths: &Paths) -> bool {
    paths.app.join(product.exe).is_file()
}

fn installed(product: &Product, paths: &Paths) -> bool {
    product
        .required
        .iter()
        .all(|name| paths.app.join(name).is_file())
}

pub fn read_joined(exe: &Path) -> Option<Trailer> {
    let mut file = std::fs::File::open(exe).ok()?;
    let total = file.metadata().ok()?.len();
    if total < 24 {
        return None;
    }
    file.seek(SeekFrom::Start(total - 24)).ok()?;
    let mut tail = [0u8; 24];
    file.read_exact(&mut tail).ok()?;
    read_trailer_tail(total, &tail)
}

pub fn prepare_temp(paths: &Paths) {
    let _ = std::fs::create_dir_all(&paths.temp);
}

pub fn cleanup_temp(paths: &Paths) {
    let _ = std::fs::remove_dir_all(&paths.temp);
}

pub fn silent_install(
    product: &Product,
    paths: &Paths,
    trailer: &Trailer,
    nolaunch: bool,
    desktop: Option<&str>,
) -> i32 {
    let Some(engine) = extract_engine(paths, trailer) else {
        return 1;
    };
    let root = root_arg(product, paths);
    run_wait(
        &engine,
        &silent_engine_args(nolaunch, desktop, root.as_deref()),
        &paths.temp,
    )
}

pub fn silent_uninstall(product: &'static Product, paths: &Paths, remove_data: bool) -> i32 {
    uninstall_steps(product, &Bus::default(), paths, remove_data)
}

/// The engine's own screens, when the window can't start.
pub fn fallback(
    product: &'static Product,
    paths: &Paths,
    trailer: Option<&Trailer>,
    update: bool,
    uninstall: bool,
) -> i32 {
    if uninstall {
        return uninstall_steps(product, &Bus::default(), paths, false);
    }
    let Some(trailer) = trailer else { return 1 };
    let Some(engine) = extract_engine(paths, trailer) else {
        return 1;
    };
    let mut args = Vec::new();
    if update {
        args.push("/S".to_string());
    }
    if let Some(root) = root_arg(product, paths) {
        args.push(format!("/ROOT={root}"));
    }
    run_wait(&engine, &args, &paths.temp)
}

/// An uninstall runs from a copy in the temporary folder, so the app's folder can go.
pub fn relaunch_uninstall(
    product: &Product,
    exe: &Path,
    silent: bool,
    remove_data: bool,
    root: Option<&Path>,
) -> bool {
    let copy = std::env::temp_dir().join(format!(
        "{}Setup-uninstall-{}.exe",
        product.id,
        std::process::id()
    ));
    if std::fs::copy(exe, &copy).is_err() {
        return false;
    }
    let mut command = Command::new(&copy);
    command.arg("--uninstall").arg("--from-temp");
    if silent {
        command.arg("/S");
    }
    if remove_data {
        command.arg("/REMOVEDATA");
    }
    if let Some(root) = root {
        command.arg(format!("/ROOT={}", root.display()));
    }
    command.current_dir(std::env::temp_dir()).spawn().is_ok()
}

/// Deletes the temporary copy an uninstall ran from, once it has exited. cmd.exe reads its own
/// command line: the line goes to it as written (`raw_arg`), since an `arg` would escape the path's
/// quotes the C way (`\\"`), which cmd.exe doesn't read, and the copy would stay.
pub fn schedule_self_delete(exe: &Path) {
    let Some(cmd) = std::env::var_os("ComSpec") else {
        return;
    };
    let mut command = Command::new(cmd);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command
            .creation_flags(CREATE_NO_WINDOW)
            .raw_arg(self_delete_line(exe));
    }
    #[cfg(not(windows))]
    command.arg(self_delete_line(exe));
    let _ = command.spawn();
}

fn self_delete_line(exe: &Path) -> String {
    format!(
        "/d /c ping -n 3 127.0.0.1 >nul & del /f /q \"{}\"",
        exe.display()
    )
}

pub fn spawn_install(
    product: &'static Product,
    bus: Arc<Bus>,
    paths: Paths,
    trailer: Trailer,
    desktop: bool,
    update: bool,
) {
    std::thread::spawn(move || install_thread(product, &bus, &paths, &trailer, desktop, update));
}

pub fn spawn_uninstall(product: &'static Product, bus: Arc<Bus>, paths: Paths, remove_data: bool) {
    std::thread::spawn(move || {
        uninstall_steps(product, &bus, &paths, remove_data);
    });
}

/// Opens the app. Marked as Setup's own start, so an app that holds launches back during an update
/// doesn't hold this one; under a held picture it is the start the picture waits for.
pub fn launch(product: &Product, paths: &Paths) {
    let exe = paths.app.join(product.exe);
    if exe.is_file() {
        let mut command = Command::new(&exe);
        command.current_dir(&paths.app).env("EXO_FROM_SETUP", "1");
        if let Some((key, value)) = exo_handover::launch_env() {
            command.env(key, value);
        }
        if command.spawn().is_ok() {
            exo_handover::launched(&paths.app);
        }
    }
}

/// The desktop shortcut as asked: a copy of the Start menu's, or none.
pub fn set_desktop(paths: &Paths, on: bool) {
    if !paths.links_known {
        return;
    }
    if on {
        if !paths.desktop_link.is_file() && paths.start_link.is_file() {
            let _ = std::fs::copy(&paths.start_link, &paths.desktop_link);
        }
    } else {
        let _ = std::fs::remove_file(&paths.desktop_link);
    }
}

fn install_thread(
    product: &'static Product,
    bus: &Bus,
    paths: &Paths,
    trailer: &Trailer,
    desktop: bool,
    update: bool,
) {
    if !root_acceptable(product, paths) {
        bus.push(Note::Failed {
            message: FOLDER_TAKEN.into(),
        });
        return;
    }
    let Some(engine) = extract_engine(paths, trailer) else {
        bus.push(Note::Failed {
            message: UNPACK_FAIL.into(),
        });
        return;
    };
    let status = paths.temp.join("status.txt");
    let _ = std::fs::remove_file(&status);
    let _ = std::fs::remove_file(paths.root.join("update-error.log"));
    let root = root_arg(product, paths);
    // Over an install whose shortcut names Setup doesn't know, the engine keeps its desktop shortcut as it is.
    let desktop = (paths.links_known || !app_exists(product, paths)).then_some(desktop);
    let mut args = install_engine_args(desktop, root.as_deref());
    args.push(format!("/STATUSFILE={}", status.display()));
    let mut child = match spawn_engine(&engine, &args, &paths.temp) {
        Ok(child) => child,
        Err(_) => {
            bus.push(Note::Failed {
                message: START_FAIL.into(),
            });
            return;
        }
    };
    let incoming = paths.root.join(format!("app.incoming-{}", child.id()));
    // With parts still to come, the engine's work fills most of the bar, not all of it.
    let share = if product.parts.is_some() { 0.92 } else { 1.0 };
    let mut shown = String::new();
    let mut last = -2.0;
    let mut copied = -1.0;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => {
                let value = if incoming.is_dir() {
                    copied =
                        copy_fraction(folder_bytes(&incoming), trailer.app_bytes, true, copied);
                    copied
                } else {
                    copy_fraction(0, trailer.app_bytes, false, copied)
                };
                let step = std::fs::read_to_string(&status)
                    .map(|text| last_line(&text).to_string())
                    .unwrap_or_default();
                if should_publish(&shown, &step, last, value) {
                    shown.clone_from(&step);
                    last = value;
                    bus.push(Note::Progress {
                        fraction: value.max(0.0) * share,
                        status: step,
                    });
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
    let code = child
        .wait()
        .map(|status| status.code().unwrap_or(1))
        .unwrap_or(1);
    if code == 0 && installed(product, paths) {
        if !update {
            fetch_parts(product, bus, paths, share);
        }
        bus.push(Note::Done);
        return;
    }
    let mut why = std::fs::read_to_string(&status)
        .map(|text| last_line(&text).to_string())
        .unwrap_or_default();
    if why.is_empty()
        || why == "Checking files"
        || why == "Copying files"
        || why.starts_with("Closing ")
    {
        why = std::fs::read_to_string(paths.root.join("update-error.log"))
            .map(|text| last_line(&text).to_string())
            .unwrap_or_default();
    }
    if why.is_empty() {
        why = STOPPED.to_string();
    }
    bus.push(Note::Failed { message: why });
}

/// The app's optional parts, fetched by the installed app itself as the last stretch of the bar.
fn fetch_parts(product: &Product, bus: &Bus, paths: &Paths, from: f64) {
    let Some(args) = product.parts else { return };
    let file = paths.temp.join("parts.txt");
    let _ = std::fs::remove_file(&file);
    let mut command = Command::new(paths.app.join(product.exe));
    for arg in args.split_whitespace() {
        command.arg(arg);
    }
    let Ok(mut child) = command
        .arg(format!("--progress={}", file.display()))
        .current_dir(&paths.app)
        .stdin(Stdio::null())
        .spawn()
    else {
        return;
    };
    let mut shown = String::new();
    while let Ok(None) = child.try_wait() {
        std::thread::sleep(Duration::from_millis(120));
        let line = std::fs::read_to_string(&file)
            .map(|text| last_line(&text).to_string())
            .unwrap_or_default();
        if line == shown {
            continue;
        }
        shown.clone_from(&line);
        let mut fields = line.splitn(3, '\t');
        let (Some(done), Some(total), Some(words)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (Ok(done), Ok(total)) = (done.parse::<f64>(), total.parse::<f64>()) else {
            continue;
        };
        if total <= 0.0 {
            continue;
        }
        let share = (done / total).clamp(0.0, 1.0);
        bus.push(Note::Progress {
            fraction: from + (1.0 - from) * share * 0.99,
            status: words.to_string(),
        });
    }
}

fn uninstall_steps(product: &'static Product, bus: &Bus, paths: &Paths, remove_data: bool) -> i32 {
    bus.push(Note::Progress {
        fraction: 0.3,
        status: format!("Closing {}", product.name),
    });
    let engine = paths.app.join("Uninstall.exe");
    if !engine.is_file() && app_exists(product, paths) {
        bus.push(Note::Failed {
            message: format!(
                "{0}'s uninstaller is missing. Install {0} again, then uninstall it.",
                product.name
            ),
        });
        return 1;
    }
    if engine.is_file() {
        // From a copy, so the engine's own file can go; _?= binds it to the app's folder.
        let copy = paths.temp.join("uninstall-engine.exe");
        let _ = std::fs::create_dir_all(&paths.temp);
        let runner = if std::fs::copy(&engine, &copy).is_ok() {
            copy
        } else {
            engine.clone()
        };
        let mut args = vec!["/S".to_string()];
        if let Some(root) = root_arg(product, paths) {
            args.push(format!("/ROOT={root}"));
        }
        args.push(format!("_?={}", paths.app.display()));
        if run_wait(&runner, &args, &paths.temp) != 0 {
            bus.push(Note::Failed {
                message: format!(
                    "{0} is still running. Close {0} and try again.",
                    product.name
                ),
            });
            return 1;
        }
    }
    bus.push(Note::Progress {
        fraction: 0.8,
        status: "Removing files".into(),
    });
    finish_removed(product, paths);
    if remove_data && may_remove_data(paths) {
        bus.push(Note::Progress {
            fraction: 0.9,
            status: format!("Removing {}", product.data_lower()),
        });
        for _ in 0..50 {
            let _ = std::fs::remove_dir_all(&paths.root);
            if !paths.root.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if paths.root.exists() {
            bus.push(Note::Failed {
                message: format!(
                    "{} was removed, but some of its data is still in use. Restart Windows, then delete the {} folder in %LOCALAPPDATA%.",
                    product.name, product.id
                ),
            });
            return 1;
        }
    }
    bus.push(Note::Done);
    0
}

pub fn finish_removed(product: &Product, paths: &Paths) {
    let app = &paths.app;
    let _ = std::fs::remove_file(app.join("Uninstall.exe"));
    let _ = std::fs::remove_file(app.join("ExoSetup.exe"));
    if !app.join(product.exe).exists() {
        let _ = std::fs::remove_dir_all(app);
    }
    // The shortcuts went with the engine's uninstall, under the names it gave them.
}

/// The data goes with the app only from its usual folder (a chosen folder may hold more), and in
/// a test only from a folder named for one.
fn may_remove_data(paths: &Paths) -> bool {
    if paths.test {
        let name = paths
            .root
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        return name.contains("test") && paths.root.parent().is_some();
    }
    paths.usual_root
}

fn extract_engine(paths: &Paths, trailer: &Trailer) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(&paths.temp);
    let dest = paths.temp.join("engine.exe");
    let file = std::fs::File::open(&paths.exe).ok()?;
    let mut reader = std::io::BufReader::new(file);
    reader.seek(SeekFrom::Start(trailer.engine_offset)).ok()?;
    let mut out = std::fs::File::create(&dest).ok()?;
    let mut left = trailer.engine_size;
    let mut buf = vec![0u8; 1024 * 1024];
    while left > 0 {
        let chunk = std::cmp::min(left as usize, buf.len());
        reader.read_exact(&mut buf[..chunk]).ok()?;
        out.write_all(&buf[..chunk]).ok()?;
        left -= chunk as u64;
    }
    Some(dest)
}

fn run_wait(exe: &Path, args: &[String], dir: &Path) -> i32 {
    let Ok(mut child) = spawn_engine(exe, args, dir) else {
        return 1;
    };
    child
        .wait()
        .ok()
        .and_then(|status| status.code())
        .unwrap_or(1)
}

/// Starts the engine with its command line as NSIS reads it ([`engine_command_line`]).
fn spawn_engine(exe: &Path, args: &[String], dir: &Path) -> std::io::Result<std::process::Child> {
    let mut command = Command::new(exe);
    command.current_dir(dir).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.raw_arg(engine_command_line(args));
    }
    #[cfg(not(windows))]
    command.args(args);
    command.spawn()
}

fn local_app_data() -> Option<PathBuf> {
    #[cfg(windows)]
    return known_folder(windows::Win32::UI::Shell::FOLDERID_LocalAppData);
    #[cfg(not(windows))]
    None
}

fn desktop_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return known_folder(windows::Win32::UI::Shell::FOLDERID_Desktop);
    #[cfg(not(windows))]
    None
}

fn programs_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return known_folder(windows::Win32::UI::Shell::FOLDERID_Programs);
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
fn known_folder(id: windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::SHGetKnownFolderPath;
    // SAFETY: SHGetKnownFolderPath returns a CoTaskMem string, read once and freed here.
    unsafe {
        let pw = SHGetKnownFolderPath(&id, Default::default(), None).ok()?;
        let path = pw.to_string().ok();
        CoTaskMemFree(Some(pw.as_ptr() as *const _));
        path.map(PathBuf::from)
    }
}

#[cfg(windows)]
fn message_box(title: &str, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONSTOP, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;
    let body = wide(text);
    let title = wide(title);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONSTOP,
        );
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::product::test_product;

    fn temp_paths(name: &str, test: bool) -> Paths {
        let root = std::env::temp_dir().join(format!("exo-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Paths {
            app: root.join("app"),
            usual_root: !test,
            chosen_root: false,
            temp: root.join("tmp"),
            exe: root.join("ExoSetup.exe"),
            desktop_link: root.join("Exo Test.lnk"),
            start_link: root.join("start").join("Exo Test.lnk"),
            root,
            test,
            links_known: true,
        }
    }

    #[test]
    fn removed_tree_stays_inside_its_folder_and_leaves_shortcuts_to_the_engine() {
        let paths = temp_paths("remove", false);
        std::fs::create_dir_all(&paths.app).unwrap();
        std::fs::write(paths.app.join("Uninstall.exe"), b"u").unwrap();
        std::fs::write(paths.app.join("ExoSetup.exe"), b"s").unwrap();
        std::fs::write(paths.app.join("keep.txt"), b"settings-live-elsewhere").unwrap();
        std::fs::write(&paths.desktop_link, b"link").unwrap();
        finish_removed(test_product(), &paths);
        assert!(!paths.app.exists());
        // Shortcuts are the engine's to remove, under the names it gave them.
        assert!(paths.desktop_link.exists());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn a_running_app_is_left_in_place() {
        let paths = temp_paths("keep", false);
        std::fs::create_dir_all(&paths.app).unwrap();
        std::fs::write(paths.app.join("ExoTest.exe"), b"exe").unwrap();
        std::fs::write(paths.app.join("ExoSetup.exe"), b"s").unwrap();
        finish_removed(test_product(), &paths);
        assert!(paths.app.join("ExoTest.exe").is_file());
        assert!(!paths.app.join("ExoSetup.exe").exists());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn data_goes_only_from_the_usual_folder_or_a_test_folder() {
        assert!(may_remove_data(&temp_paths("test-walk", true)));
        assert!(!may_remove_data(&temp_paths("walk", true)));
        assert!(may_remove_data(&temp_paths("real", false)));
        let mut chosen = temp_paths("chosen", false);
        chosen.usual_root = false;
        assert!(!may_remove_data(&chosen));
    }

    #[test]
    fn a_folder_of_other_files_is_refused() {
        let mut paths = temp_paths("root", false);
        paths.usual_root = false;
        let product = test_product();
        assert!(
            root_acceptable(product, &paths),
            "a folder that isn't there yet"
        );
        std::fs::create_dir_all(&paths.root).unwrap();
        assert!(root_acceptable(product, &paths), "an empty folder");
        std::fs::write(paths.root.join("notes.txt"), b"mine").unwrap();
        assert!(!root_acceptable(product, &paths), "someone else's files");
        std::fs::create_dir_all(&paths.app).unwrap();
        std::fs::write(paths.app.join("ExoTest.exe"), b"exe").unwrap();
        assert!(root_acceptable(product, &paths), "the app is already there");
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn the_desktop_shortcut_copies_the_start_menus_or_goes() {
        let paths = temp_paths("links", false);
        std::fs::create_dir_all(paths.start_link.parent().unwrap()).unwrap();
        std::fs::write(&paths.start_link, b"lnk").unwrap();
        set_desktop(&paths, true);
        assert_eq!(std::fs::read(&paths.desktop_link).unwrap(), b"lnk");
        set_desktop(&paths, false);
        assert!(!paths.desktop_link.exists());
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn a_trailer_is_read_from_the_file_tail_alone() {
        let paths = temp_paths("trailer", false);
        std::fs::create_dir_all(&paths.root).unwrap();
        let joined = crate::protocol::append_trailer(b"shell-bytes", b"engine", 42);
        std::fs::write(&paths.exe, &joined).unwrap();
        let trailer = read_joined(&paths.exe).unwrap();
        assert_eq!(trailer.engine_size, 6);
        assert_eq!(trailer.app_bytes, 42);
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn an_older_windows_is_refused_only_when_the_app_names_one() {
        static NEEDS_11: Product = Product {
            name: "Exo Test",
            id: "ExoTest",
            env: "EXO_TEST",
            version: "Beta 0.1.0",
            sentence: "A test app.",
            data: "Your sign-in and settings",
            exe: "ExoTest.exe",
            required: &["ExoTest.exe"],
            parts: None,
            root_arg: false,
            test_root: None,
            min_windows: Some((22000, "Windows 11")),
            mark: exo_kit::exo_mark,
            app_icon: exo_kit::exo_app_icon,
        };
        assert_eq!(windows_too_old(&NEEDS_11, Some(19045)), Some("Windows 11"));
        assert_eq!(windows_too_old(&NEEDS_11, Some(22000)), None);
        assert_eq!(
            windows_too_old(&NEEDS_11, None),
            None,
            "an unknown build is let through"
        );
        assert_eq!(
            windows_too_old(crate::product::test_product(), Some(19045)),
            None
        );
        assert!(windows_build().is_some_and(|build| build >= 10240));
    }

    #[test]
    fn setup_touches_only_shortcuts_whose_names_it_knows() {
        static MOVABLE: Product = Product {
            name: "Exo Test",
            id: "ExoTest",
            env: "EXO_TEST",
            version: "Beta 0.1.0",
            sentence: "A test app.",
            data: "Your sign-in and settings",
            exe: "ExoTest.exe",
            required: &["ExoTest.exe"],
            parts: None,
            root_arg: true,
            test_root: None,
            min_windows: None,
            mark: exo_kit::exo_mark,
            app_icon: exo_kit::exo_app_icon,
        };
        let elsewhere = std::env::temp_dir().join("exo-setup-links-elsewhere");
        assert!(paths(&MOVABLE, None, None).links_known, "the usual folder");
        assert!(
            !paths(&MOVABLE, None, Some(elsewhere.clone())).links_known,
            "a folder of its own"
        );
        assert!(
            !paths(&MOVABLE, Some(elsewhere.clone()), None).links_known,
            "a test folder"
        );
        let fixed = crate::product::test_product();
        assert!(
            paths(fixed, Some(elsewhere), None).links_known,
            "a fixed app's test names its links (test)"
        );
        let ignored = paths(
            &MOVABLE,
            None,
            Some(std::env::temp_dir().join("exo-setup-links-ignored")),
        );
        set_desktop(&ignored, false);
    }

    #[test]
    fn an_engine_that_takes_a_folder_is_always_told_it() {
        static MOVABLE: Product = Product {
            name: "Exo Test",
            id: "ExoTest",
            env: "EXO_TEST",
            version: "Beta 0.1.0",
            sentence: "A test app.",
            data: "Your sign-in and settings",
            exe: "ExoTest.exe",
            required: &["ExoTest.exe"],
            parts: None,
            root_arg: true,
            test_root: None,
            min_windows: None,
            mark: exo_kit::exo_mark,
            app_icon: exo_kit::exo_app_icon,
        };
        let usual = paths(&MOVABLE, None, None);
        assert_eq!(
            root_arg(&MOVABLE, &usual),
            Some(usual.root.display().to_string())
        );
        let fixed = crate::product::test_product();
        assert_eq!(root_arg(fixed, &paths(fixed, None, None)), None);
    }

    #[test]
    fn kept_data_blocks_a_reinstall_only_in_a_folder_setup_does_not_know() {
        let mut paths = temp_paths("kept-data", true);
        std::fs::create_dir_all(&paths.root).unwrap();
        std::fs::write(paths.root.join("settings.json"), b"{}").unwrap();
        assert!(
            root_acceptable(test_product(), &paths),
            "a test folder with kept data"
        );
        paths.test = false;
        assert!(
            !root_acceptable(test_product(), &paths),
            "a chosen folder of other files"
        );
        paths.usual_root = true;
        assert!(root_acceptable(test_product(), &paths), "the usual folder");
        let _ = std::fs::remove_dir_all(&paths.root);
    }

    #[test]
    fn an_uninstall_belongs_to_the_install_its_program_is_in() {
        assert_eq!(
            root_of_app_program(Path::new(r"D:\Games\Exo\app\ExoSetup.exe")),
            Some(PathBuf::from(r"D:\Games\Exo"))
        );
        assert_eq!(
            root_of_app_program(Path::new(
                r"C:\Users\A\AppData\Local\ExoLauncher\APP\ExoSetup.exe"
            )),
            Some(PathBuf::from(r"C:\Users\A\AppData\Local\ExoLauncher"))
        );
        assert_eq!(
            root_of_app_program(Path::new(r"C:\Users\A\Downloads\ExoLauncher-Setup.exe")),
            None
        );
    }

    #[test]
    fn the_self_delete_line_quotes_the_path_for_cmd() {
        let line = self_delete_line(Path::new(
            r"C:\Users\A B\AppData\Local\Temp\ExoTestSetup-uninstall-1.exe",
        ));
        assert_eq!(
            line,
            r#"/d /c ping -n 3 127.0.0.1 >nul & del /f /q "C:\Users\A B\AppData\Local\Temp\ExoTestSetup-uninstall-1.exe""#
        );
        assert!(!line.contains("\\\""));
    }
}
