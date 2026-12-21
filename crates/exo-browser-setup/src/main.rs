//! Exo Browser Setup: Exo's setup window (crate `exo-setup`, shared with Exo Launcher and Exo Cinema)
//! told about Exo Browser.
#![windows_subsystem = "windows"]

use exo_setup::Product;
use exo_kit::{exo_browser_app_icon as app_icon, exo_browser_mark as mark};

static EXO_BROWSER: Product = Product {
    name: "Exo Browser",
    id: "ExoBrowser",
    env: "EXO_BROWSER",
    version: env!("EXO_LABEL"),
    sentence: "The web, quiet and private.",
    data: "Your history, sign-ins and settings",
    exe: "exo-browser.exe",
    required: &["exo-browser.exe", "exo-agent.exe"],
    parts: None,
    root_arg: false,
    test_root: option_env!("EXO_SETUP_TEST_ROOT"),
    min_windows: None,
    mark,
    app_icon,
};

fn main() {
    exo_setup::run(&EXO_BROWSER);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_and_icon_build() {
        let _ = mark(24.0, rune::Color::WHITE);
        let _ = app_icon(88.0);
        assert!(EXO_BROWSER.version.contains("0."));
    }
}
