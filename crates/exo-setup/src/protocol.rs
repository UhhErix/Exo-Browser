//! The engine's protocol: the joined setup file's trailer, its status lines and progress.

pub const MAGIC: &[u8; 8] = b"EXOSETUP";
pub const COPY_CAP: f64 = 0.88;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Install,
    Update,
    Uninstall,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trailer {
    pub engine_offset: u64,
    pub engine_size: u64,
    pub app_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub index: u32,
    pub total: u32,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Progress { fraction: f64, status: String },
    Done,
    Failed { message: String },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub uninstall: bool,
    pub update: bool,
    pub silent: bool,
    pub has_engine: bool,
    pub force_fallback: bool,
    pub from_temp: bool,
    pub preview: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    Incomplete,
    Silent,
    Fallback,
    Window,
}

pub fn plan(flags: Flags) -> Plan {
    if !flags.uninstall && !flags.has_engine && !flags.preview {
        return Plan::Incomplete;
    }
    if flags.silent {
        return Plan::Silent;
    }
    if flags.force_fallback {
        return Plan::Fallback;
    }
    Plan::Window
}

pub fn should_relaunch_uninstall(uninstall: bool, from_temp: bool) -> bool {
    uninstall && !from_temp
}

pub fn read_trailer(bytes: &[u8]) -> Option<Trailer> {
    let total = bytes.len() as u64;
    let start = bytes.len().checked_sub(24)?;
    read_trailer_tail(total, &bytes[start..])
}

pub fn read_trailer_tail(total: u64, tail: &[u8]) -> Option<Trailer> {
    if total < 24 || tail.len() < 24 {
        return None;
    }
    let tail = &tail[tail.len() - 24..];
    if &tail[16..24] != MAGIC.as_slice() {
        return None;
    }
    let engine_size = u64::from_le_bytes(tail[0..8].try_into().ok()?);
    let app_bytes = u64::from_le_bytes(tail[8..16].try_into().ok()?);
    if engine_size == 0 || engine_size > total - 24 {
        return None;
    }
    Some(Trailer {
        engine_offset: total - 24 - engine_size,
        engine_size,
        app_bytes,
    })
}

pub fn append_trailer(shell: &[u8], engine: &[u8], app_bytes: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(shell.len() + engine.len() + 24);
    out.extend_from_slice(shell);
    out.extend_from_slice(engine);
    out.extend_from_slice(&(engine.len() as u64).to_le_bytes());
    out.extend_from_slice(&app_bytes.to_le_bytes());
    out.extend_from_slice(MAGIC);
    out
}

pub fn last_line(text: &str) -> &str {
    let trimmed = text.trim_end_matches(['\r', '\n', ' ']);
    match trimmed.rfind('\n') {
        Some(at) => trimmed[at + 1..].trim_end_matches('\r').trim(),
        None => trimmed.trim(),
    }
}

pub fn copy_fraction(
    folder_bytes: u64,
    app_bytes: u64,
    incoming_exists: bool,
    copied_peak: f64,
) -> f64 {
    if incoming_exists {
        if app_bytes == 0 {
            0.5
        } else {
            (COPY_CAP * folder_bytes as f64 / app_bytes as f64).min(COPY_CAP)
        }
    } else if copied_peak > 0.0 {
        copied_peak.max(0.9)
    } else {
        copied_peak
    }
}

pub fn whole_percent(value: f64) -> Option<u32> {
    if !value.is_finite() {
        return None;
    }
    let share = value.clamp(0.0, 1.0);
    let pct = (share * 100.0 + 1e-9).floor() as u32;
    Some(pct.min(if share < 1.0 { 99 } else { 100 }))
}

pub fn should_publish(previous_status: &str, status: &str, previous: f64, next: f64) -> bool {
    status != previous_status || (next - previous) > 0.004
}

/// The engine's status line as the window shows it. The app's name is the window's title, so the
/// steps don't repeat it.
pub fn step_for(mode: Mode, status: &str, name: &str) -> Step {
    let status = status.trim();
    let closing = format!("Closing {name}");
    if mode == Mode::Uninstall {
        let (index, label) = match status {
            "Removing files" => (2, "Removing files"),
            s if s.starts_with("Removing your") => (2, s),
            s if s == closing => (1, "Closing it"),
            "" => (1, "Starting"),
            other => (1, other),
        };
        return Step {
            index,
            total: 2,
            label: label.to_string(),
        };
    }
    let (index, label) = match status {
        "Copying files" => (2, "Copying files"),
        "Checking files" => (3, "Checking files"),
        "Installing" => (4, "Installing"),
        "Starting the new version" => (4, "Starting the new version"),
        "Finishing" | "Cleaning up" => (4, "Finishing"),
        s if s == closing => (1, "Closing it"),
        "" | "Starting" => (1, "Starting"),
        other => (4, other),
    };
    Step {
        index,
        total: 4,
        label: label.to_string(),
    }
}

pub fn seconds_left(elapsed_secs: f64, fraction: f64) -> Option<u32> {
    if !elapsed_secs.is_finite() || !fraction.is_finite() {
        return None;
    }
    if fraction <= 0.02 || fraction >= 0.995 || elapsed_secs < 1.5 {
        return None;
    }
    let total = elapsed_secs / fraction;
    let left = total - elapsed_secs;
    if !left.is_finite() || left < 1.0 || left > 30.0 * 60.0 {
        return None;
    }
    Some(left.round() as u32)
}

pub fn eta_words(secs: u32) -> String {
    if secs < 90 {
        let unit = if secs == 1 { "second" } else { "seconds" };
        format!("about {secs} {unit} left")
    } else {
        let mins = (secs + 30) / 60;
        let unit = if mins == 1 { "minute" } else { "minutes" };
        format!("about {mins} {unit} left")
    }
}

/// The time left, when there's enough of it to be worth saying.
pub fn eta_aside(eta: Option<u32>) -> Option<String> {
    eta.filter(|secs| *secs >= 8).map(eta_words)
}

pub fn disk_size(bytes: u64) -> (String, &'static str) {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        (one_place(b / GB), "GB")
    } else if b >= 10.0 * MB {
        (format!("{}", (b / MB).round() as u64), "MB")
    } else if b >= MB {
        (one_place(b / MB), "MB")
    } else if b >= 10.0 * KB {
        (format!("{}", (b / KB).round() as u64), "KB")
    } else {
        (format!("{bytes}"), "B")
    }
}

fn one_place(n: f64) -> String {
    let tenths = (n * 10.0).round() / 10.0;
    if (tenths - tenths.round()).abs() < 0.05 {
        format!("{}", tenths.round() as u64)
    } else {
        format!("{tenths:.1}")
    }
}

pub fn failure_title(mode: Mode, updating: bool) -> &'static str {
    match mode {
        Mode::Uninstall => "Not uninstalled",
        Mode::Update => "Not updated",
        Mode::Install if updating => "Not updated",
        Mode::Install => "Not installed",
    }
}

pub fn folder_bytes(path: &std::path::Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            total += folder_bytes(&entry.path());
        } else {
            total += meta.len();
        }
    }
    total
}

/// A preview's install, in the engine's order: copy, check, swap in, finish.
pub fn fake_install_note(elapsed: f64) -> Note {
    if elapsed < 0.3 {
        progress(0.02, "Starting")
    } else if elapsed < 3.0 {
        let t = ((elapsed - 0.3) / 2.7).clamp(0.0, 1.0);
        progress(0.04 + t * 0.76, "Copying files")
    } else if elapsed < 3.8 {
        progress(0.86, "Checking files")
    } else if elapsed < 4.4 {
        progress(0.92, "Installing")
    } else if elapsed < 5.0 {
        progress(0.97, "Finishing")
    } else {
        Note::Done
    }
}

pub fn fake_uninstall_note(elapsed: f64, name: &str) -> Note {
    if elapsed < 1.2 {
        progress(0.3, &format!("Closing {name}"))
    } else if elapsed < 2.4 {
        progress(0.8, "Removing files")
    } else {
        Note::Done
    }
}

fn progress(fraction: f64, status: &str) -> Note {
    Note::Progress {
        fraction,
        status: status.to_string(),
    }
}

/// What the window asks of the engine: a silent install that leaves opening the app to the window.
/// `desktop` `None` leaves the desktop shortcut as the engine finds it.
pub fn install_engine_args(desktop: Option<bool>, root: Option<&str>) -> Vec<String> {
    let mut args = vec!["/S".to_string(), "/NOLAUNCH".to_string()];
    if let Some(desktop) = desktop {
        args.push(format!("/DESKTOP={}", if desktop { "1" } else { "0" }));
    }
    if let Some(root) = root {
        args.push(format!("/ROOT={root}"));
    }
    args
}

/// The engine's command line as NSIS reads it, not the C way. `/NAME=value` with a space in the value
/// is written `/NAME="value"` (NSIS's GetOptions takes the quotes off), and `_?=folder` goes last
/// and bare, since NSIS reads everything after it as the folder and a quote would be part of it.
/// (A C-style command line would quote the whole `"/NAME=value"`, and with a space in the user's
/// folder the engine would lose its status file and its folder.)
pub fn engine_command_line(args: &[String]) -> String {
    let mut words: Vec<String> = Vec::with_capacity(args.len());
    let mut bound = None;
    for arg in args {
        if arg.starts_with("_?=") {
            bound = Some(arg.clone());
        } else if arg.contains([' ', '\t'])
            && let Some((name, value)) = arg.split_once('=')
        {
            words.push(format!("{name}=\"{value}\""));
        } else {
            words.push(arg.clone());
        }
    }
    words.extend(bound);
    words.join(" ")
}

pub fn silent_engine_args(
    nolaunch: bool,
    desktop: Option<&str>,
    root: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["/S".to_string()];
    if let Some(root) = root {
        args.push(format!("/ROOT={root}"));
    }
    if nolaunch {
        args.push("/NOLAUNCH".to_string());
    }
    if let Some(value) = desktop
        && (value == "0" || value == "1")
    {
        args.push(format!("/DESKTOP={value}"));
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_flags() -> Flags {
        Flags {
            has_engine: true,
            ..Flags::default()
        }
    }

    #[test]
    fn a_preview_installs_in_the_engines_order_and_never_goes_back() {
        let mut seen: Vec<String> = Vec::new();
        let mut last = 0.0;
        for tenth in 0..60 {
            match fake_install_note(f64::from(tenth) / 10.0) {
                Note::Progress { fraction, status } => {
                    assert!(fraction >= last, "{status} at {fraction} after {last}");
                    last = fraction;
                    if seen.last() != Some(&status) {
                        seen.push(status);
                    }
                }
                Note::Done => break,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            seen,
            [
                "Starting",
                "Copying files",
                "Checking files",
                "Installing",
                "Finishing"
            ]
        );
    }

    #[test]
    fn the_engine_line_quotes_values_the_nsis_way_and_binds_the_folder_last() {
        let args = vec![
            "/S".to_string(),
            "_?=C:\\Users\\A B\\AppData\\Local\\ExoTest\\app".to_string(),
            "/DESKTOP=1".to_string(),
            "/STATUSFILE=C:\\Users\\A B\\Temp\\status.txt".to_string(),
            "/ROOT=D:\\Games\\Exo".to_string(),
        ];
        assert_eq!(
            engine_command_line(&args),
            r#"/S /DESKTOP=1 /STATUSFILE="C:\Users\A B\Temp\status.txt" /ROOT=D:\Games\Exo _?=C:\Users\A B\AppData\Local\ExoTest\app"#
        );
        assert_eq!(engine_command_line(&["/S".to_string()]), "/S");
    }

    #[test]
    fn plan_follows_the_flags() {
        assert_eq!(
            plan(Flags {
                has_engine: false,
                ..Flags::default()
            }),
            Plan::Incomplete
        );
        assert_eq!(
            plan(Flags {
                has_engine: false,
                uninstall: true,
                ..Flags::default()
            }),
            Plan::Window
        );
        assert_eq!(
            plan(Flags {
                has_engine: false,
                preview: true,
                ..Flags::default()
            }),
            Plan::Window
        );
        assert_eq!(
            plan(Flags {
                silent: true,
                ..base_flags()
            }),
            Plan::Silent
        );
        assert_eq!(
            plan(Flags {
                force_fallback: true,
                ..base_flags()
            }),
            Plan::Fallback
        );
        assert_eq!(plan(base_flags()), Plan::Window);
        assert!(should_relaunch_uninstall(true, false));
        assert!(!should_relaunch_uninstall(true, true));
        assert!(!should_relaunch_uninstall(false, false));
    }

    #[test]
    fn a_trailer_round_trips_and_a_bad_one_is_refused() {
        let joined = append_trailer(b"shell", b"engine!", 1234);
        let t = read_trailer(&joined).unwrap();
        assert_eq!((t.engine_offset, t.engine_size, t.app_bytes), (5, 7, 1234));
        assert!(read_trailer(b"too short").is_none());
        let mut bad = joined.clone();
        let n = bad.len();
        bad[n - 1] = b'X';
        assert!(read_trailer(&bad).is_none());
        let mut huge = append_trailer(b"", b"e", 0);
        huge[0..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(read_trailer(&huge).is_none());
    }

    #[test]
    fn steps_name_the_work_not_the_app() {
        assert_eq!(
            step_for(Mode::Install, "Copying files", "Exo Test").label,
            "Copying files"
        );
        assert_eq!(
            step_for(Mode::Install, "Closing Exo Test", "Exo Test").label,
            "Closing it"
        );
        assert_eq!(step_for(Mode::Install, "", "Exo Test").label, "Starting");
        assert_eq!(
            step_for(Mode::Install, "Getting WebView2", "Exo Test").label,
            "Getting WebView2"
        );
        assert_eq!(
            step_for(Mode::Uninstall, "Closing Exo Test", "Exo Test").label,
            "Closing it"
        );
        assert_eq!(
            step_for(
                Mode::Uninstall,
                "Removing your sign-in and settings",
                "Exo Test"
            )
            .label,
            "Removing your sign-in and settings"
        );
    }

    #[test]
    fn percent_never_reads_100_before_the_end() {
        assert_eq!(whole_percent(0.999), Some(99));
        assert_eq!(whole_percent(1.0), Some(100));
        assert_eq!(whole_percent(-1.0), Some(0));
        assert_eq!(whole_percent(f64::NAN), None);
    }

    #[test]
    fn copying_climbs_to_its_cap_and_never_falls_back() {
        assert_eq!(copy_fraction(50, 100, true, 0.0), COPY_CAP * 0.5);
        assert_eq!(copy_fraction(500, 100, true, 0.0), COPY_CAP);
        assert_eq!(copy_fraction(1, 0, true, 0.0), 0.5);
        assert_eq!(copy_fraction(0, 100, false, 0.4), 0.9);
        assert_eq!(copy_fraction(0, 100, false, -1.0), -1.0);
    }

    #[test]
    fn time_left_is_said_only_when_it_is_worth_it() {
        assert_eq!(seconds_left(1.0, 0.5), None);
        assert_eq!(seconds_left(10.0, 0.5), Some(10));
        assert_eq!(eta_aside(Some(5)), None);
        assert_eq!(
            eta_aside(Some(20)).as_deref(),
            Some("about 20 seconds left")
        );
        assert_eq!(eta_words(150), "about 3 minutes left");
    }

    #[test]
    fn engine_args_carry_the_root_only_when_given() {
        assert_eq!(
            install_engine_args(Some(true), None),
            ["/S", "/NOLAUNCH", "/DESKTOP=1"]
        );
        assert_eq!(
            install_engine_args(Some(false), Some("D:\\Exo")),
            ["/S", "/NOLAUNCH", "/DESKTOP=0", "/ROOT=D:\\Exo"]
        );
        assert_eq!(
            silent_engine_args(true, Some("1"), None),
            ["/S", "/NOLAUNCH", "/DESKTOP=1"]
        );
        assert_eq!(silent_engine_args(false, Some("maybe"), None), ["/S"]);
    }

    #[test]
    fn sizes_read_like_explorer() {
        assert_eq!(disk_size(512), ("512".to_string(), "B"));
        assert_eq!(disk_size(150 * 1024 * 1024), ("150".to_string(), "MB"));
        assert_eq!(disk_size(3 * 1024 * 1024 / 2), ("1.5".to_string(), "MB"));
    }
}
