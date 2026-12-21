//! The setup program: what it was asked, then the window (or the engine alone).

use crate::host::{self, Paths};
use crate::model::{Bus, FOLDER_TAKEN, Job, Setup, UNPACK_FAIL};
use crate::product::Product;
use crate::protocol::{Flags, Mode, Note, Plan, Trailer, plan, should_relaunch_uninstall};
use crate::view::{WINDOW_H, WINDOW_W, default_button, view};
use rune::{App, AppSpec, Key, WindowOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

struct Runtime {
    product: &'static Product,
    paths: Paths,
    trailer: Option<Trailer>,
    /// This program, and whether it is the temporary copy an uninstall runs from (it goes too).
    exe: PathBuf,
    from_temp_uninstall: bool,
}

static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
const SETUP_FONTS: &[&[u8]] = &[exo_kit::EXO_SANS_FONT];
static PRODUCT: OnceLock<&'static Product> = OnceLock::new();

/// Runs an Exo app's setup program to the end.
///
/// `--uninstall` asks to uninstall, `/UPDATE` is the app's own update, `/S` does the work without
/// a window, `/REMOVEDATA`, `/NOLAUNCH` and `/DESKTOP=0|1` are passed on, `/ROOT=` chooses the
/// folder (for apps that allow it), and `--fake` walks the screens without touching anything.
/// `/HANDOVER=<window>` with `/UPDATE` names the app's window: the update goes under a picture of
/// it, with no window of Setup's own.
pub fn run(product: &'static Product) {
    let _ = PRODUCT.set(product);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let uninstall = has(&args, "--uninstall");
    let from_temp = has(&args, "--from-temp");
    let update = has(&args, "/UPDATE");
    let remove_data = has(&args, "/REMOVEDATA");
    let nolaunch = has(&args, "/NOLAUNCH");
    // `EXO_SILENT_INSTALL` is every Exo app's (Exo Launcher's scripts set it); an update keeps its window.
    let silent = has(&args, "/S")
        || (!uninstall
            && !update
            && (product.env_var("SILENT_INSTALL").is_some()
                || std::env::var_os("EXO_SILENT_INSTALL").is_some()));
    let fake = has(&args, "--fake");
    let force_fallback =
        has(&args, "--force-fallback") || product.env_var("SETUP_FORCE_FALLBACK").is_some();
    let desktop = option(&args, "/DESKTOP=");
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ExoSetup.exe"));
    let mut chosen = option(&args, "/ROOT=").map(|root| PathBuf::from(root.trim_matches('"')));
    // Settings > Apps runs "<root>\app\ExoSetup.exe --uninstall": that install goes, wherever it
    // was put, not the one in the usual folder.
    if uninstall
        && !from_temp
        && !fake
        && product.root_arg
        && let Some(root) = host::root_of_app_program(&exe)
    {
        chosen = Some(root);
    }
    let trailer = host::read_joined(&exe);
    let paths = live_paths(product, fake, chosen.clone());
    // Only the picture, for an update something else swaps in (a file-level update): held until the
    // window has gone with its program and the version after it, told of `/READY=`, is up.
    if let Some(window) = exo_handover::window_of(option(&args, "/HOLD=").as_deref()) {
        let ready = option(&args, "/READY=")
            .and_then(|number| number.trim().parse().ok())
            .unwrap_or_else(std::process::id);
        let held = exo_handover::hold_until_replaced(product.id, window, &paths.app, ready);
        std::process::exit(if held { 0 } else { 1 });
    }
    // An app that needs a newer Windows says so before anything is written; an uninstall still runs.
    if !uninstall
        && !fake
        && let Some(windows) = host::windows_too_old(product, host::windows_build())
    {
        if !silent {
            host::tell(product, &format!("{} needs {windows}.", product.name));
        }
        std::process::exit(1);
    }
    // A folder of other files is never installed into (an uninstall would take them): said and
    // left before anything is written.
    if !uninstall && !fake && !host::root_acceptable(product, &paths) {
        if !silent {
            host::tell(product, FOLDER_TAKEN);
        }
        std::process::exit(1);
    }

    if !fake
        && should_relaunch_uninstall(uninstall, from_temp)
        && host::relaunch_uninstall(product, &exe, silent, remove_data, chosen.as_deref())
    {
        return;
    }

    // An update that can go under a picture of the app's window does, silent or not.
    if update
        && !uninstall
        && !fake
        && let Some(engine) = trailer.clone()
        && let Some(picture) = exo_handover::window_of(option(&args, "/HANDOVER=").as_deref())
            .and_then(|window| exo_handover::hold(product.id, window, &paths.app))
    {
        let desktop = match desktop.as_deref() {
            Some("0") => false,
            Some("1") => true,
            _ if host::app_exists(product, &paths) => paths.desktop_link.is_file(),
            _ => true,
        };
        host::prepare_temp(&paths);
        let code = update_held(product, &paths, engine, desktop, picture);
        host::cleanup_temp(&paths);
        std::process::exit(code);
    }

    match plan(Flags {
        uninstall,
        update,
        silent,
        has_engine: trailer.is_some(),
        force_fallback,
        from_temp,
        preview: fake,
    }) {
        Plan::Incomplete => {
            host::tell(
                product,
                &format!(
                    "This copy of {} Setup is incomplete. Download it again.",
                    product.name
                ),
            );
            std::process::exit(1);
        }
        Plan::Silent => {
            host::prepare_temp(&paths);
            let code = if uninstall {
                host::silent_uninstall(product, &paths, remove_data)
            } else {
                match trailer.as_ref() {
                    Some(trailer) => {
                        host::silent_install(product, &paths, trailer, nolaunch, desktop.as_deref())
                    }
                    None => 1,
                }
            };
            host::cleanup_temp(&paths);
            if uninstall && from_temp {
                host::schedule_self_delete(&exe);
            }
            std::process::exit(code);
        }
        Plan::Fallback => {
            host::prepare_temp(&paths);
            let code = host::fallback(product, &paths, trailer.as_ref(), update, uninstall);
            host::cleanup_temp(&paths);
            std::process::exit(code);
        }
        Plan::Window => {}
    }

    host::prepare_temp(&paths);
    let mode = if uninstall {
        Mode::Uninstall
    } else if update {
        Mode::Update
    } else {
        Mode::Install
    };
    let mut setup = Setup::new(product, mode);
    setup.fake = fake;
    setup.no_launch = nolaunch;
    setup.links_known = paths.links_known;
    setup.updating = !fake && host::app_exists(product, &paths);
    setup.desktop = match desktop.as_deref() {
        Some("0") => false,
        Some("1") => true,
        _ if setup.updating => paths.desktop_link.is_file(),
        _ => true,
    };
    if setup.starts_at_once() {
        setup.begin();
    }
    let _ = RUNTIME.set(Mutex::new(Runtime {
        product,
        paths: paths.clone(),
        trailer,
        exe: exe.clone(),
        from_temp_uninstall: uninstall && from_temp,
    }));
    let title: &'static str = Box::leak(
        match mode {
            Mode::Uninstall => format!("Uninstall {}", product.name),
            Mode::Update => format!("Updating {}", product.name),
            Mode::Install => format!("{} Setup", product.name),
        }
        .into_boxed_str(),
    );
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // A sentence never ends on one short word alone ("PC."): Chromium's `text-wrap-style: pretty`.
    rune::text::set_pretty_wrap(true);
    let mut spec = AppSpec::new(title, (WINDOW_W, WINDOW_H), placeholder, view);
    // Setup draws only the kit's sans; the italic and mono faces stay out of its file.
    spec.fonts = SETUP_FONTS;
    spec.families = exo_kit::FONT_FAMILIES;
    spec.setup = Some(install_waker);
    spec.poll = Some(poll);
    spec.on_key = Some(on_key);
    let mut options = WindowOptions::default();
    options.transparent = true;
    options.borderless = true;
    options.resizable = false;
    options.min_size = Some((WINDOW_W, WINDOW_H));
    options.max_size = Some((WINDOW_W, WINDOW_H));
    let app = App::new(spec)
        .args(Vec::<String>::new())
        .init(move || setup)
        .window_options(options)
        .keep_running()
        .on_close(close_request);
    let started = app.try_run();
    host::cleanup_temp(&paths);
    if uninstall && from_temp {
        host::schedule_self_delete(&exe);
    }
    if started.is_err() && !fake {
        let code = host::fallback(
            product,
            &paths,
            host::read_joined(&exe).as_ref(),
            update,
            uninstall,
        );
        std::process::exit(code);
    }
}

/// An update under a picture of the app's window: the line along the picture's top edge shows how
/// far it has come, and the app opens beneath it. Done or not, the app opens: a version that is
/// there again after a failed update says so itself.
fn update_held(
    product: &'static Product,
    paths: &Paths,
    engine: Trailer,
    desktop: bool,
    picture: exo_handover::Held,
) -> i32 {
    let bus = Arc::new(Bus::default());
    host::spawn_install(product, bus.clone(), paths.clone(), engine, desktop, true);
    let done = 'work: loop {
        for note in bus.drain() {
            match note {
                Note::Progress { fraction, .. } => picture.progress(fraction as f32),
                Note::Done => break 'work true,
                Note::Failed { .. } => break 'work false,
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    host::launch(product, paths);
    drop(picture);
    if done { 0 } else { 1 }
}

fn placeholder() -> Setup {
    Setup::new(
        PRODUCT
            .get()
            .copied()
            .expect("the product is set before the window opens"),
        Mode::Install,
    )
}

fn install_waker(setup: &mut Setup, waker: rune::Waker) {
    setup.bus.set_waker(waker);
}

fn close_request(setup: &mut Setup, tx: &mut rune::Tx) {
    setup.request_close();
    if setup.job == Some(Job::Close) {
        setup.job = None;
        leave(tx);
    }
}

fn with_runtime(work: impl FnOnce(&Runtime)) {
    if let Some(runtime) = RUNTIME.get().and_then(|cell| cell.lock().ok()) {
        work(&runtime);
    }
}

/// Ends the window. Rune ends the process as the window goes (nothing after `try_run` runs then),
/// so Setup's temporary folder, with the engine in it, goes first, and an uninstall's temporary
/// copy of Setup is set to go once it has exited.
fn leave(tx: &mut rune::Tx) {
    with_runtime(|r| {
        host::cleanup_temp(&r.paths);
        if r.from_temp_uninstall {
            host::schedule_self_delete(&r.exe);
        }
    });
    tx.quit();
}

fn poll(setup: &mut Setup, now: f64, tx: &mut rune::Tx) -> bool {
    let mut changed = setup.drain(now);
    changed |= place_focus(setup, tx);
    if setup.due_to_close(now) {
        leave(tx);
        return true;
    }
    let Some(job) = setup.job.take() else {
        if setup.waiting() {
            tx.wake_after(std::time::Duration::from_millis(50));
        }
        return changed;
    };
    let fake = setup.fake;
    match job {
        Job::Close => leave(tx),
        Job::Launch => {
            if !fake {
                with_runtime(|r| host::launch(r.product, &r.paths));
            }
            leave(tx);
        }
        Job::Reopen => {
            if !fake {
                with_runtime(|r| host::launch(r.product, &r.paths));
            }
        }
        Job::Desktop(on) => {
            if !fake {
                with_runtime(|r| host::set_desktop(&r.paths, on));
            }
        }
        Job::Install { desktop, update } if !fake => {
            let mut missing = false;
            with_runtime(|r| match r.trailer.clone() {
                Some(trailer) => host::spawn_install(
                    r.product,
                    setup.bus.clone(),
                    r.paths.clone(),
                    trailer,
                    desktop,
                    update,
                ),
                None => missing = true,
            });
            if missing {
                setup.apply(
                    Note::Failed {
                        message: UNPACK_FAIL.into(),
                    },
                    now,
                );
            }
        }
        Job::Uninstall { remove_data } if !fake => {
            with_runtime(|r| {
                host::spawn_uninstall(r.product, setup.bus.clone(), r.paths.clone(), remove_data)
            });
        }
        Job::Install { .. } | Job::Uninstall { .. } => {}
    }
    tx.wake_after(std::time::Duration::from_millis(16));
    true
}

/// Keyboard focus follows the buttons: when they change, it goes to the one Enter should press
/// (`default_button`) once it has faded in, with its ring only when the keyboard was in use. A button that went
/// (Uninstall, once pressed) never leaves focus on the window's Minimize.
fn place_focus(setup: &mut Setup, tx: &mut rune::Tx) -> bool {
    let wanted = default_button(setup);
    if wanted == setup.focused_button {
        return false;
    }
    setup.focused_button = wanted;
    if let Some(key) = wanted {
        let ring = tx.focus_visible();
        tx.focus_when_shown(key, ring);
    }
    true
}

fn on_key(setup: &mut Setup, event: &rune::KeyEvent, _tx: &mut rune::Tx) -> bool {
    match event.key {
        Key::Enter => {
            setup.activate_primary();
            true
        }
        Key::Escape => {
            setup.request_close();
            true
        }
        _ => false,
    }
}

fn live_paths(product: &Product, fake: bool, chosen: Option<PathBuf>) -> Paths {
    if fake {
        let root = std::env::temp_dir().join(format!(
            "{}-setup-preview-test-{}",
            product.id,
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(root.join("app"));
        return host::paths(product, Some(root), None);
    }
    let test_root = product
        .env_var("SETUP_TEST_ROOT")
        .map(PathBuf::from)
        .or_else(|| product.test_root.map(PathBuf::from));
    host::paths(product, test_root, chosen)
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg.eq_ignore_ascii_case(flag))
}

fn option(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .find(|arg| arg.len() >= name.len() && arg[..name.len()].eq_ignore_ascii_case(name))
        .map(|arg| arg[name.len()..].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::product::test_product;
    use rune::Tx;

    /// The focus `poll` asks for this frame, if any.
    fn asked(setup: &mut Setup) -> Option<String> {
        let mut tx = Tx::at(0.0);
        place_focus(setup, &mut tx);
        tx.requested().focus().map(|focus| focus.key.to_string())
    }

    #[test]
    fn focus_follows_the_buttons_to_the_one_enter_presses() {
        let mut remove = Setup::new(test_product(), Mode::Uninstall);
        assert_eq!(asked(&mut remove).as_deref(), Some("keep"));
        assert_eq!(asked(&mut remove), None, "asked once, not every frame");
        remove.uninstall();
        assert_eq!(asked(&mut remove), None);
        remove.apply(Note::Done, 1.0);
        assert_eq!(asked(&mut remove).as_deref(), Some("close-done"));

        let mut install = Setup::new(test_product(), Mode::Install);
        install.no_launch = true;
        install.begin();
        assert_eq!(asked(&mut install), None, "nothing to press while it works");
        install.apply(Note::Done, 1.0);
        assert_eq!(asked(&mut install).as_deref(), Some("primary"));

        let mut failed = Setup::new(test_product(), Mode::Install);
        failed.begin();
        failed.apply(
            Note::Failed {
                message: "No room.".into(),
            },
            1.0,
        );
        assert_eq!(asked(&mut failed).as_deref(), Some("primary"), "Try again");
    }
}
