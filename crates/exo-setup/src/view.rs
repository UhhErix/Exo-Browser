//! The window: the app's icon and name in the middle of black, one line under them, the progress
//! when there is work, and a button only where one is needed.

use crate::model::{Screen, Setup};
use crate::protocol::Mode;
use exo_kit::{
    BG, Btn, CONTROL_H_HERO, FG, IconBtn, MOTION_FLIGHT, MOTION_STANDARD, PAGE_X, SPACE_4, SPACE_8,
    SPACE_12, SPACE_24, Switch, fg_secondary, fg_tertiary, icon_close, icon_minimize,
    progress_bar_fill, type_body, type_detail, type_page_title, type_tabular, window_glyph_ink,
};
use rune::{Align, Cx, El, SpringPair, Transition, col, el, row, text};

pub const WINDOW_W: f32 = 440.0;
pub const WINDOW_H: f32 = 520.0;
const ICON: f32 = 88.0;
const BAR_W: f32 = 280.0;
const LINE_W: f32 = 320.0;
/// The progress block keeps its room when it's empty, so nothing above it moves.
const PROGRESS_H: f32 = 36.0;
/// The footer keeps one height on every screen (a switch row and a button at most), so the icon
/// and its words stay where they are while buttons come and go.
const FOOTER_H: f32 = 128.0;
const FOOTER_BOTTOM: f32 = 32.0;

pub fn view(state: &Setup, _cx: &mut Cx<Setup>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .child(chrome(state))
        .child(stage(state).grow(1.0))
        .child(footer(state))
}

fn chrome(state: &Setup) -> El {
    let mut controls = row().gap(SPACE_4).center_y().child(
        IconBtn::quiet(
            "minimize",
            "Minimize",
            icon_minimize(16.0, window_glyph_ink()),
        )
        .compact()
        .on_press_tx(|_: &mut Setup, tx: &mut rune::Tx| tx.minimize()),
    );
    if state.can_close() {
        let label = if state.can_undo() {
            "Cancel the install"
        } else {
            "Close"
        };
        controls = controls.child(
            IconBtn::quiet("close", label, icon_close(16.0, window_glyph_ink()))
                .compact()
                .on_press_tx(|state: &mut Setup, _: &mut rune::Tx| state.request_close()),
        );
    }
    row()
        .w_full()
        .h(CONTROL_H_HERO)
        .px(SPACE_12)
        .center_y()
        .child(el().grow(1.0).h_full().window_drag())
        .child(controls)
}

/// The icon arrives the way the app will: from slightly small and clear to whole.
fn icon_in() -> Transition {
    Transition::scale(0.86)
        .combined(Transition::opacity())
        .springs(SpringPair::new(MOTION_FLIGHT, MOTION_STANDARD))
}

fn stage(state: &Setup) -> El {
    let product = state.product;
    col()
        .w_full()
        .px(PAGE_X)
        .justify_center()
        .items_center()
        .window_drag()
        .child(
            (product.app_icon)(ICON)
                .key("app-icon")
                .transition(icon_in()),
        )
        .child(
            text(state.title())
                .key("title")
                .font(type_page_title())
                .color(FG)
                .align(Align::Center)
                .max_w(LINE_W)
                .wrap()
                .mt(SPACE_24),
        )
        .child(
            text(state.sentence())
                .key("sentence")
                .role("status")
                .font(type_body())
                .color(fg_secondary())
                .align(Align::Center)
                .max_w(LINE_W)
                .wrap()
                .mt(SPACE_8),
        )
        .child(progress(state).mt(SPACE_24))
}

fn progress(state: &Setup) -> El {
    let block = col().w(BAR_W).h(PROGRESS_H).gap(SPACE_8);
    let shown = state.screen == Screen::Working
        || (state.screen == Screen::Done
            && state.mode != Mode::Uninstall
            && !state.no_launch
            && !state.fake);
    if !shown {
        return block;
    }
    let line = state.status_line();
    let percent = state.percent().unwrap_or(0);
    block
        .child(
            progress_bar_fill(state.fraction as f32)
                .label(&line)
                .key("bar")
                .transition(Transition::opacity()),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(text(line).font(type_detail()).color(fg_secondary()))
                .child(
                    text(format!("{percent}%"))
                        .font(type_tabular(type_detail()))
                        .color(fg_tertiary()),
                ),
        )
}

fn footer(state: &Setup) -> El {
    let mut column = col()
        .w_full()
        .h(FOOTER_H)
        .px(PAGE_X)
        .pb(FOOTER_BOTTOM)
        .gap(SPACE_12)
        .items_center()
        .justify_end();
    if state.mode == Mode::Uninstall && state.screen == Screen::Ready {
        column = column.child(switch_row(
            "remove-data",
            "Remove them too",
            state.remove_data,
            |state: &mut Setup| state.toggle_remove_data(),
        ));
    }
    if state.shows_desktop() {
        column = column.child(switch_row(
            "desktop",
            "Desktop shortcut",
            state.desktop,
            |state: &mut Setup| state.toggle_desktop(),
        ));
    }
    if let Some(buttons) = buttons(state) {
        column = column.child(buttons);
    }
    column
}

fn switch_row(key: &str, words: &str, on: bool, press: fn(&mut Setup)) -> El {
    row()
        .key(format!("{key}-row"))
        .w(BAR_W)
        .justify_between()
        .center_y()
        .child(
            text(words.to_string())
                .font(type_detail())
                .color(fg_secondary()),
        )
        .child(Switch::new(key, words, on).compact().on_press(press))
        .transition(Transition::opacity())
}

fn buttons(state: &Setup) -> Option<El> {
    // Text buttons get room at their sides, so the focus ring is a pill around the word, not a
    // circle on it; side by side, that room is the space between the words.
    let pair = |left: El, right: El| row().center_y().child(left).child(right);
    let plain = |key: &str, words: &str, press: fn(&mut Setup)| {
        Btn::plain(key, words).pad_x(SPACE_12).on_press(press)
    };
    let primary = |words: String| {
        Btn::primary("primary", words).on_press(|state: &mut Setup| state.activate_primary())
    };
    let close = |state: &mut Setup| state.request_close();
    let shown = match (state.screen, state.mode) {
        (Screen::Ready, Mode::Uninstall) => pair(
            plain("keep", "Keep", close),
            Btn::destructive("uninstall", "Uninstall")
                .pad_x(SPACE_12)
                .on_press(|state: &mut Setup| state.uninstall()),
        ),
        (Screen::Done, Mode::Uninstall) => plain("close-done", "Close", close),
        (Screen::Failed, Mode::Uninstall) => plain("close-failed", "Close", close),
        (Screen::Failed, Mode::Update) => return None,
        (Screen::Failed, _) => pair(
            plain("close-failed", "Close", close),
            primary(state.primary_label()?),
        ),
        (Screen::Done, _) if state.no_launch || state.fake => primary(state.primary_label()?),
        _ => return None,
    };
    // The row carries the key: a lone button keeps its own, which `default_button` focuses.
    Some(
        row()
            .key("buttons")
            .center_y()
            .child(shown)
            .transition(Transition::opacity()),
    )
}

/// The button keyboard focus goes to whenever the buttons change (app.rs puts it there), the one
/// Enter presses: Keep rather than Uninstall, Try again after a failed install, Close when done.
pub fn default_button(state: &Setup) -> Option<&'static str> {
    match (state.screen, state.mode) {
        (Screen::Ready, Mode::Uninstall) => Some("keep"),
        (Screen::Done, Mode::Uninstall) => Some("close-done"),
        (Screen::Failed, Mode::Uninstall) => Some("close-failed"),
        (Screen::Failed, Mode::Update) => None,
        (Screen::Failed, _) => state.primary_label().map(|_| "primary"),
        (Screen::Done, _) if state.no_launch || state.fake => {
            state.primary_label().map(|_| "primary")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::product::test_product;
    use crate::protocol::Note;

    fn labels(state: &Setup) -> String {
        format!(
            "{} | {} | {:?}",
            state.title(),
            state.sentence(),
            state.primary_label()
        )
    }

    #[test]
    fn every_screen_builds() {
        let product = test_product();
        let mut states = Vec::new();
        let mut install = Setup::new(product, Mode::Install);
        install.begin();
        states.push(install.clone());
        install.apply(
            Note::Progress {
                fraction: 0.4,
                status: "Copying files".into(),
            },
            1.0,
        );
        states.push(install.clone());
        install.request_close();
        states.push(install.clone());
        let mut done = Setup::new(product, Mode::Install);
        done.begin();
        done.no_launch = true;
        done.apply(Note::Done, 1.0);
        states.push(done);
        let mut failed = Setup::new(product, Mode::Install);
        failed.begin();
        failed.apply(
            Note::Failed {
                message: "No room.".into(),
            },
            1.0,
        );
        states.push(failed);
        let mut remove = Setup::new(product, Mode::Uninstall);
        states.push(remove.clone());
        remove.uninstall();
        remove.apply(Note::Done, 1.0);
        states.push(remove);
        for state in &states {
            assert_eq!(
                default_button(state).is_some(),
                buttons(state).is_some(),
                "{}",
                labels(state)
            );
            let _ = stage(state);
            let _ = footer(state);
            assert!(!labels(state).is_empty());
        }
    }
}
