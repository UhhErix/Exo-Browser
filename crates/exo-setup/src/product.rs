//! What one Exo app tells the setup window about itself.

use rune::{Color, El};
use std::ffi::OsString;

/// One Exo app as Setup knows it.
pub struct Product {
    /// "Exo Cinema": the window's title, the shortcuts' name and every sentence.
    pub name: &'static str,
    /// "ExoCinema": the app's folder in %LOCALAPPDATA% (the program goes in its `app` folder, the
    /// app's data beside it) and the stem of Setup's temporary names.
    pub id: &'static str,
    /// "EXO_CINEMA": the prefix of the environment switches `_SETUP_TEST_ROOT`,
    /// `_SILENT_INSTALL` and `_SETUP_FORCE_FALLBACK`.
    pub env: &'static str,
    /// The version as people read it: "Beta 0.1.0".
    pub version: &'static str,
    /// One line on what the app is, under its name while it installs.
    pub sentence: &'static str,
    /// What an uninstall leaves on this PC unless asked to take it: "Your sign-in and settings".
    pub data: &'static str,
    /// The app's program in its `app` folder. Setup opens it when it's done.
    pub exe: &'static str,
    /// Files an install has to leave in the `app` folder to count as done.
    pub required: &'static [&'static str],
    /// The arguments that make `exe` fetch the app's optional parts after an install. It appends
    /// "done<TAB>total<TAB>words" lines to the file given as `--progress=<file>`. A part that
    /// doesn't come never fails the install: the app fetches it after it starts.
    pub parts: Option<&'static str>,
    /// Whether the engine takes the install folder as `/ROOT=` (Exo Launcher's can be moved).
    pub root_arg: bool,
    /// A test build's own folder, fixed when it was built (`option_env!("EXO_SETUP_TEST_ROOT")`):
    /// such a Setup never touches the real install.
    pub test_root: Option<&'static str>,
    /// The oldest Windows the app runs on, as a build number and its name: `(22000, "Windows 11")`.
    /// Setup says so and installs nothing on an older one (an uninstall still runs there).
    pub min_windows: Option<(u32, &'static str)>,
    /// The app's mark in one colour.
    pub mark: fn(f32, Color) -> El,
    /// The app's icon tile.
    pub app_icon: fn(f32) -> El,
}

impl Product {
    pub fn env_var(&self, name: &str) -> Option<OsString> {
        std::env::var_os(format!("{}_{name}", self.env))
    }

    /// The data words for the middle of a sentence: "your sign-in and settings".
    pub fn data_lower(&self) -> String {
        let mut chars = self.data.chars();
        match chars.next() {
            Some(first) => first.to_lowercase().chain(chars).collect(),
            None => String::new(),
        }
    }
}

#[cfg(test)]
pub(crate) fn test_product() -> &'static Product {
    static PRODUCT: Product = Product {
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
        min_windows: None,
        mark: exo_kit::exo_mark,
        app_icon: exo_kit::exo_app_icon,
    };
    &PRODUCT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_words_lower_only_their_first_letter() {
        assert_eq!(test_product().data_lower(), "your sign-in and settings");
    }
}
