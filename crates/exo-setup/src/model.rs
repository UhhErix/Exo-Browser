//! The window's state: what it shows and what it asks the host to do next.

use crate::product::Product;
use crate::protocol::{
    Mode, Note, Step, eta_aside, failure_title, fake_install_note, fake_uninstall_note,
    seconds_left, step_for, whole_percent,
};
use std::sync::{Arc, Mutex};

pub const UNPACK_FAIL: &str = "Setup couldn't unpack itself. Download it again and retry.";
pub const START_FAIL: &str = "Setup couldn't start its installer.";
pub const STOPPED: &str = "Setup stopped before it finished. Nothing installed was changed.";
pub const FOLDER_TAKEN: &str = "That folder holds other files. Choose an empty folder.";

/// How long a finished install shows before the app opens and the window goes.
pub const OPEN_AFTER: f64 = 0.9;
/// How long a finished update or uninstall stays before the window goes by itself.
pub const CLOSE_AFTER: f64 = 2.4;
/// How long a failed in-app update stays: the version before is open again by then.
pub const FAILED_UPDATE_CLOSE_AFTER: f64 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Only an uninstall waits to be asked.
    Ready,
    Working,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Install {
        desktop: bool,
        update: bool,
    },
    Uninstall {
        remove_data: bool,
    },
    /// Puts the desktop shortcut there or takes it away.
    Desktop(bool),
    /// Opens the app (and the window goes).
    Launch,
    /// An update that failed: the version that is there opens again.
    Reopen,
    Close,
}

/// Notes from the work thread, and the waker that gets the window to read them.
#[derive(Default)]
pub struct Bus {
    notes: Mutex<Vec<Note>>,
    waker: Mutex<Option<Waker>>,
}

pub type Waker = Arc<dyn Fn() + Send + Sync>;

impl Bus {
    pub fn set_waker(&self, waker: Waker) {
        *self.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(waker);
    }

    pub fn push(&self, note: Note) {
        self.notes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(note);
        if let Some(waker) = self.waker.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            waker();
        }
    }

    pub(crate) fn drain(&self) -> Vec<Note> {
        std::mem::take(&mut *self.notes.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[derive(Clone)]
pub struct Setup {
    pub product: &'static Product,
    pub mode: Mode,
    /// An install over a copy that is already there.
    pub updating: bool,
    pub desktop: bool,
    /// The desktop switch as the engine was told it; the window applies the switch itself only
    /// when it was changed after that, so the shortcuts are otherwise the engine's alone.
    pub engine_desktop: Option<bool>,
    pub remove_data: bool,
    pub screen: Screen,
    pub status: String,
    pub fraction: f64,
    pub eta: Option<u32>,
    pub problem: String,
    pub job: Option<Job>,
    /// Asked to close during a first install: once the engine is done, it's uninstalled again.
    pub undo: bool,
    /// The uninstall running (or done) is an undone install.
    pub undoing: bool,
    /// The app isn't opened when it's done (`/NOLAUNCH`, or a preview).
    pub no_launch: bool,
    pub fake: bool,
    fake_from: Option<f64>,
    started: bool,
    work_from: Option<f64>,
    /// Seconds after the next `drain` at which the window goes, or the app opens.
    close_after: Option<f64>,
    close_at: Option<f64>,
    launch_after: Option<f64>,
    launch_at: Option<f64>,
    /// Whether Setup knows the shortcuts' names (`Paths::links_known`): only then does it show
    /// the desktop switch and apply it after the engine.
    pub links_known: bool,
    /// The button keyboard focus was last put on (`view::default_button`).
    pub focused_button: Option<&'static str>,
    pub bus: Arc<Bus>,
}

impl Setup {
    pub fn new(product: &'static Product, mode: Mode) -> Self {
        Self {
            product,
            mode,
            updating: false,
            desktop: true,
            engine_desktop: None,
            remove_data: false,
            screen: Screen::Ready,
            status: String::new(),
            fraction: 0.0,
            eta: None,
            problem: String::new(),
            job: None,
            undo: false,
            undoing: false,
            no_launch: false,
            fake: false,
            fake_from: None,
            started: false,
            work_from: None,
            close_after: None,
            close_at: None,
            launch_after: None,
            launch_at: None,
            links_known: true,
            focused_button: None,
            bus: Arc::new(Bus::default()),
        }
    }

    /// Installs and updates start at once; there is nothing to choose first.
    pub fn starts_at_once(&self) -> bool {
        self.mode != Mode::Uninstall
    }

    pub fn begin(&mut self) {
        if self.started && self.screen != Screen::Failed {
            return;
        }
        self.started = true;
        self.problem.clear();
        self.screen = Screen::Working;
        self.fraction = 0.0;
        self.eta = None;
        self.status.clear();
        self.work_from = None;
        self.fake_from = None;
        if self.mode != Mode::Uninstall {
            self.engine_desktop = Some(self.desktop);
        }
        self.job = Some(match self.mode {
            Mode::Uninstall => Job::Uninstall {
                remove_data: self.remove_data,
            },
            Mode::Update => Job::Install {
                desktop: self.desktop,
                update: true,
            },
            Mode::Install => Job::Install {
                desktop: self.desktop,
                update: false,
            },
        });
    }

    /// A first install can be undone by closing the window while it runs.
    pub fn can_undo(&self) -> bool {
        self.mode == Mode::Install && !self.updating && self.screen == Screen::Working && !self.undo
    }

    pub fn can_close(&self) -> bool {
        self.screen != Screen::Working || self.can_undo()
    }

    /// Close, Escape or the window's own close.
    pub fn request_close(&mut self) {
        match self.screen {
            Screen::Working if self.can_undo() => self.undo = true,
            Screen::Working => {}
            _ => self.job = Some(Job::Close),
        }
    }

    /// Enter, or the window's main button.
    pub fn activate_primary(&mut self) {
        match (self.screen, self.mode) {
            // Enter on the question keeps the app; uninstalling takes the button.
            (Screen::Ready, Mode::Uninstall) => self.job = Some(Job::Close),
            (Screen::Ready, _) => self.begin(),
            (Screen::Done, Mode::Uninstall) => self.job = Some(Job::Close),
            (Screen::Done, _) if self.fake => self.job = Some(Job::Close),
            (Screen::Done, _) => self.job = Some(Job::Launch),
            (Screen::Failed, Mode::Uninstall) => self.job = Some(Job::Close),
            (Screen::Failed, _) => self.begin(),
            (Screen::Working, _) => {}
        }
    }

    pub fn uninstall(&mut self) {
        if self.mode == Mode::Uninstall && self.screen == Screen::Ready {
            self.begin();
        }
    }

    pub fn toggle_desktop(&mut self) {
        self.desktop = !self.desktop;
        if self.screen == Screen::Done && self.mode != Mode::Uninstall {
            self.job = Some(Job::Desktop(self.desktop));
        }
    }

    pub fn toggle_remove_data(&mut self) {
        if self.screen == Screen::Ready {
            self.remove_data = !self.remove_data;
        }
    }

    pub fn apply(&mut self, note: Note, now: f64) {
        if self.work_from.is_none() {
            self.work_from = Some(now);
        }
        match note {
            Note::Progress { fraction, status } => {
                if self.screen != Screen::Working {
                    return;
                }
                self.fraction = fraction.clamp(0.0, 1.0).max(self.fraction);
                self.status = status;
                let elapsed = now - self.work_from.unwrap_or(now);
                self.eta = seconds_left(elapsed, self.fraction);
            }
            Note::Done => self.finish(),
            Note::Failed { message } => {
                self.screen = Screen::Failed;
                self.problem = message;
                self.eta = None;
                if self.mode == Mode::Update {
                    self.job = Some(Job::Reopen);
                    self.close_after = Some(FAILED_UPDATE_CLOSE_AFTER);
                }
            }
        }
    }

    fn finish(&mut self) {
        self.fraction = 1.0;
        self.eta = None;
        if self.undo && self.mode == Mode::Install {
            // The install the window was asked to drop goes again; its data was never there.
            self.mode = Mode::Uninstall;
            self.undo = false;
            self.undoing = true;
            self.remove_data = false;
            self.started = false;
            self.begin();
            return;
        }
        self.screen = Screen::Done;
        match self.mode {
            Mode::Uninstall => self.close_after = Some(CLOSE_AFTER),
            Mode::Update => {
                self.job = Some(Job::Launch);
            }
            Mode::Install => {
                if self.links_known && self.engine_desktop != Some(self.desktop) {
                    self.job = Some(Job::Desktop(self.desktop));
                }
                if !self.no_launch && !self.fake {
                    self.launch_after = Some(OPEN_AFTER);
                }
            }
        }
    }

    /// Reads what the work thread said; true when something changed.
    pub fn drain(&mut self, now: f64) -> bool {
        let mut changed = false;
        if self.fake && self.screen == Screen::Working {
            let origin = *self.fake_from.get_or_insert(now);
            let note = match self.mode {
                Mode::Uninstall => fake_uninstall_note(now - origin, self.product.name),
                _ => fake_install_note(now - origin),
            };
            self.apply(note, now);
            changed = true;
        }
        let notes = self.bus.drain();
        changed |= !notes.is_empty();
        for note in notes {
            self.apply(note, now);
        }
        if let Some(after) = self.close_after.take() {
            self.close_at = Some(now + after);
        }
        if let Some(after) = self.launch_after.take() {
            self.launch_at = Some(now + after);
        }
        if self.launch_at.is_some_and(|at| now >= at) {
            self.launch_at = None;
            if self.job.is_none() {
                self.job = Some(Job::Launch);
            } else {
                self.launch_at = Some(now);
            }
            changed = true;
        }
        changed
    }

    /// Whether the window is still waiting on a timer (so it keeps being polled).
    pub fn waiting(&self) -> bool {
        self.close_at.is_some()
            || self.launch_at.is_some()
            || (self.fake && self.screen == Screen::Working)
    }

    pub fn due_to_close(&self, now: f64) -> bool {
        self.close_at.is_some_and(|at| now >= at)
    }

    pub fn percent(&self) -> Option<u32> {
        whole_percent(self.fraction)
    }

    pub fn step(&self) -> Step {
        step_for(self.mode, &self.status, self.product.name)
    }

    /// The line under the progress: the step, and the time left when there's enough of it.
    pub fn status_line(&self) -> String {
        if self.undo {
            return "Undoing once this step ends".to_string();
        }
        let step = self.step().label;
        match eta_aside(self.eta) {
            Some(eta) => format!("{step} · {eta}"),
            None => step,
        }
    }

    /// The app's name: it stays the title on every screen, and the line under it says what's
    /// happening.
    pub fn title(&self) -> String {
        self.product.name.to_string()
    }

    pub fn sentence(&self) -> String {
        let p = self.product;
        let stays = format!("{} stay on this PC.", p.data);
        let goes = format!("{} go too.", p.data);
        match (self.screen, self.mode) {
            (Screen::Ready, Mode::Uninstall) if self.remove_data => format!("Uninstall it? {goes}"),
            (Screen::Ready, Mode::Uninstall) => format!("Uninstall it? {stays}"),
            (Screen::Working, Mode::Uninstall) if self.undoing => "Undoing the install".to_string(),
            (Screen::Working, Mode::Uninstall) => "Uninstalling".to_string(),
            (Screen::Working, Mode::Update) => format!("Updating to {}", p.version),
            (Screen::Working, Mode::Install) if self.updating => {
                format!("Updating to {}", p.version)
            }
            (Screen::Working, _) | (Screen::Ready, _) => p.sentence.to_string(),
            (Screen::Done, Mode::Uninstall) if self.undoing => "Nothing was installed.".to_string(),
            (Screen::Done, Mode::Uninstall) if self.remove_data => {
                format!("Removed. {} are gone too.", p.data)
            }
            (Screen::Done, Mode::Uninstall) => format!("Removed. {stays}"),
            (Screen::Done, _) if self.no_launch || self.fake => {
                if self.updating || self.mode == Mode::Update {
                    format!("Updated to {}.", p.version)
                } else {
                    format!("{} is installed.", p.version)
                }
            }
            (Screen::Done, _) => format!("Opening {}", p.name),
            (Screen::Failed, mode) => {
                let problem = if self.problem.is_empty() {
                    STOPPED
                } else {
                    self.problem.as_str()
                };
                if self.undoing {
                    problem.to_string()
                } else {
                    format!("{}. {problem}", failure_title(mode, self.updating))
                }
            }
        }
    }

    /// The main button's words, or none where the window needs no button.
    pub fn primary_label(&self) -> Option<String> {
        match (self.screen, self.mode) {
            (Screen::Ready, Mode::Uninstall) => Some("Uninstall".to_string()),
            (Screen::Done, Mode::Uninstall) => Some("Close".to_string()),
            (Screen::Done, _) if self.fake => Some("Close".to_string()),
            (Screen::Done, _) => Some(format!("Open {}", self.product.name)),
            (Screen::Failed, Mode::Uninstall) => Some("Close".to_string()),
            (Screen::Failed, Mode::Update) => None,
            (Screen::Failed, _) => Some("Try again".to_string()),
            _ => None,
        }
    }

    /// Whether the desktop-shortcut switch belongs on this screen.
    pub fn shows_desktop(&self) -> bool {
        self.mode == Mode::Install
            && matches!(self.screen, Screen::Working | Screen::Done)
            && !self.undo
            && self.links_known
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::product::test_product;

    fn install() -> Setup {
        let mut s = Setup::new(test_product(), Mode::Install);
        s.begin();
        s
    }

    fn progress(s: &mut Setup, fraction: f64, status: &str, now: f64) {
        s.apply(
            Note::Progress {
                fraction,
                status: status.into(),
            },
            now,
        );
    }

    #[test]
    fn an_install_starts_at_once_and_opens_the_app_when_done() {
        let mut s = install();
        assert!(s.starts_at_once());
        assert_eq!(s.screen, Screen::Working);
        assert_eq!(
            s.job.take(),
            Some(Job::Install {
                desktop: true,
                update: false
            })
        );
        assert_eq!(s.primary_label(), None);
        progress(&mut s, 0.5, "Copying files", 1.0);
        assert_eq!(s.percent(), Some(50));
        assert_eq!(s.status_line(), "Copying files");
        s.apply(Note::Done, 2.0);
        assert_eq!(s.screen, Screen::Done);
        assert_eq!(s.job, None, "the engine made the shortcuts as it was told");
        assert_eq!(s.sentence(), "Opening Exo Test");
        s.drain(2.0);
        assert!(s.job.is_none());
        s.drain(2.0 + OPEN_AFTER);
        assert_eq!(s.job, Some(Job::Launch));
    }

    #[test]
    fn progress_never_goes_backwards() {
        let mut s = install();
        progress(&mut s, 0.6, "Copying files", 1.0);
        progress(&mut s, 0.3, "Checking files", 2.0);
        assert_eq!(s.percent(), Some(60));
        assert_eq!(s.status_line(), "Checking files");
    }

    #[test]
    fn closing_a_first_install_undoes_it_once_the_engine_is_done() {
        let mut s = install();
        s.job = None;
        assert!(s.can_close());
        s.request_close();
        assert!(s.undo);
        assert!(s.job.is_none(), "the engine is never cut off mid-step");
        assert_eq!(s.status_line(), "Undoing once this step ends");
        assert!(!s.shows_desktop());
        s.apply(Note::Done, 3.0);
        assert_eq!(s.mode, Mode::Uninstall);
        assert_eq!(s.screen, Screen::Working);
        assert_eq!(s.job.take(), Some(Job::Uninstall { remove_data: false }));
        assert_eq!(s.sentence(), "Undoing the install");
        s.apply(Note::Done, 4.0);
        assert_eq!(s.title(), "Exo Test");
        assert_eq!(s.sentence(), "Nothing was installed.");
        s.drain(4.0);
        assert!(s.due_to_close(4.0 + CLOSE_AFTER));
    }

    #[test]
    fn an_update_over_an_installed_copy_cannot_be_undone() {
        let mut s = Setup::new(test_product(), Mode::Install);
        s.updating = true;
        s.begin();
        s.job = None;
        assert!(!s.can_close());
        s.request_close();
        assert!(!s.undo && s.job.is_none());
        assert_eq!(s.sentence(), "Updating to Beta 0.1.0");
    }

    #[test]
    fn uninstall_asks_once_and_enter_keeps_the_app() {
        let mut s = Setup::new(test_product(), Mode::Uninstall);
        assert!(!s.starts_at_once());
        assert_eq!(s.title(), "Exo Test");
        assert_eq!(
            s.sentence(),
            "Uninstall it? Your sign-in and settings stay on this PC."
        );
        s.toggle_remove_data();
        assert_eq!(
            s.sentence(),
            "Uninstall it? Your sign-in and settings go too."
        );
        s.activate_primary();
        assert_eq!(s.job.take(), Some(Job::Close));
        s.uninstall();
        assert_eq!(s.job.take(), Some(Job::Uninstall { remove_data: true }));
        s.toggle_remove_data();
        assert!(s.remove_data, "the choice is fixed once it runs");
        s.apply(Note::Done, 1.0);
        assert_eq!(
            s.sentence(),
            "Removed. Your sign-in and settings are gone too."
        );
        assert_eq!(s.primary_label().as_deref(), Some("Close"));
    }

    #[test]
    fn a_failed_install_can_be_tried_again() {
        let mut s = install();
        s.job = None;
        s.apply(
            Note::Failed {
                message: String::new(),
            },
            1.0,
        );
        assert_eq!(s.title(), "Exo Test");
        assert_eq!(s.sentence(), format!("Not installed. {STOPPED}"));
        assert_eq!(s.primary_label().as_deref(), Some("Try again"));
        s.activate_primary();
        assert_eq!(s.screen, Screen::Working);
        assert_eq!(
            s.job,
            Some(Job::Install {
                desktop: true,
                update: false
            })
        );
    }

    #[test]
    fn a_failed_update_reopens_the_version_before_and_goes() {
        let mut s = Setup::new(test_product(), Mode::Update);
        s.begin();
        s.job = None;
        s.apply(
            Note::Failed {
                message: "No room on the disk.".into(),
            },
            1.0,
        );
        assert_eq!(s.job, Some(Job::Reopen));
        assert_eq!(s.sentence(), "Not updated. No room on the disk.");
        assert_eq!(s.primary_label(), None);
        s.drain(1.0);
        assert!(s.due_to_close(1.0 + FAILED_UPDATE_CLOSE_AFTER));
    }

    #[test]
    fn the_desktop_switch_turned_while_installing_applies_when_done() {
        let mut s = install();
        assert_eq!(s.engine_desktop, Some(true));
        s.job = None;
        s.toggle_desktop();
        assert_eq!(s.job, None, "the engine is still at work");
        s.toggle_desktop();
        s.toggle_desktop();
        s.apply(Note::Done, 1.0);
        assert_eq!(s.job, Some(Job::Desktop(false)));
    }

    #[test]
    fn the_desktop_switch_after_the_install_applies_at_once() {
        let mut s = install();
        s.no_launch = true;
        s.apply(Note::Done, 1.0);
        s.job = None;
        s.toggle_desktop();
        assert_eq!(s.job, Some(Job::Desktop(false)));
        assert_eq!(s.sentence(), "Beta 0.1.0 is installed.");
        assert_eq!(s.primary_label().as_deref(), Some("Open Exo Test"));
    }

    #[test]
    fn a_preview_walks_the_steps_without_touching_anything() {
        let mut s = install();
        s.fake = true;
        s.job = None;
        assert!(s.drain(0.0));
        assert!(s.waiting());
        s.drain(10.0);
        assert_eq!(s.screen, Screen::Done);
        assert_eq!(s.primary_label().as_deref(), Some("Close"));
        s.activate_primary();
        assert_eq!(s.job, Some(Job::Close));
    }
}
