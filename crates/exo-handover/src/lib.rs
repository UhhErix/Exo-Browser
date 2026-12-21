//! An Exo app's update without a visible restart. The app names its window to the program that
//! updates it; that program takes a picture of the window and holds it in the window's place
//! (`hold`), so the app seems to stay while it closes and its folder is swapped. The pointer over
//! the picture is the working one, and a thin line along its top edge fills as the update goes.
//! The new version opens beneath it and, once its real screen is drawn, says so (`ready`); the
//! picture then fades and the new version is simply there.
//!
//! Nothing here can stop an update: a window that isn't the app's, hidden, minimised or on
//! another desktop, a picture that comes out blank, or no window at all, and the update goes as
//! it always has.
//!
//! The app's side (`ready`) needs only the event's name; the `picture` feature is the updater's.

#[cfg(any(feature = "picture", test))]
use std::path::Path;
#[cfg(any(feature = "picture", test))]
use std::time::Duration;

/// Where the new version finds the name of the event it sets once its window is on screen.
pub const READY_VARIABLE: &str = "EXO_HANDOVER_READY";

/// The event the app waits on before it closes: set once the picture holds its place.
pub fn held_event(app: &str, window: isize) -> String {
    format!("Local\\{app}.Handover.{window}")
}

/// The event the new version sets once it is on screen.
pub fn ready_event(app: &str, holder: u32) -> String {
    format!("Local\\{app}.HandoverReady.{holder}")
}

/// Whether `name` is a ready event `app`'s updater makes.
pub fn is_ready_event(app: &str, name: &str) -> bool {
    name.strip_prefix(&format!("Local\\{app}.HandoverReady."))
        .is_some_and(|id| {
            !id.is_empty() && id.len() <= 10 && id.bytes().all(|b| b.is_ascii_digit())
        })
}

/// The window `--handover` names; none for a missing or zero one.
pub fn window_of(value: Option<&str>) -> Option<isize> {
    value?
        .trim()
        .parse::<isize>()
        .ok()
        .filter(|window| *window != 0)
}

/// Whether this start is the one an update made under a picture: the app opens straight on its
/// screen then (no intro), as the picture fades into it.
pub fn after_update(app: &str) -> bool {
    std::env::var(READY_VARIABLE).is_ok_and(|name| is_ready_event(app, &name))
}

/// The new version's real screen is up: the picture over it may go. Once per process, and
/// nothing when this start isn't an update's.
pub fn ready(app: &str) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Ok(name) = std::env::var(READY_VARIABLE)
            && is_ready_event(app, &name)
        {
            set_named(&name);
        }
    });
}

#[cfg(windows)]
fn set_named(name: &str) {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        fn SetEvent(event: *mut c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated name that outlives the call; the handle opened here is closed here.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr());
        if !event.is_null() {
            SetEvent(event);
            CloseHandle(event);
        }
    }
}

#[cfg(not(windows))]
fn set_named(_name: &str) {}

#[cfg(any(feature = "picture", test))]
const FADE: Duration = Duration::from_millis(220);

/// The picture's opacity `elapsed` into its fade: most of it goes at once, the last of it gently.
#[cfg(any(feature = "picture", test))]
fn fade_alpha(elapsed: Duration) -> u8 {
    let t = (elapsed.as_secs_f64() / FADE.as_secs_f64()).clamp(0.0, 1.0);
    ((1.0 - t).powi(3) * 255.0).round() as u8
}

/// Whether a picture is one colour throughout: the window gave nothing to draw.
#[cfg(any(feature = "picture", test))]
fn blank(bgra: &[u8]) -> bool {
    let mut pixels = bgra.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]);
    match pixels.next() {
        Some(first) => pixels.all(|p| p == first),
        None => true,
    }
}

/// The `w`×`h` part at `x`,`y` of a `full_w`-wide picture, fully opaque.
#[cfg(any(feature = "picture", test))]
fn crop(full: &[u8], full_w: i32, x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * full_w + x) * 4) as usize;
        for pixel in full[start..start + (w * 4) as usize].as_chunks::<4>().0 {
            out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
        }
    }
    out
}

/// The part of a window's picture its frame really covers: `bounds` inside `outer`, else all of it.
#[cfg(any(feature = "picture", test))]
fn visible_part(outer: (i32, i32, i32, i32), bounds: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let (ol, ot, or, ob) = outer;
    let (bl, bt, br, bb) = bounds;
    if bl >= ol && bt >= ot && br <= or && bb <= ob && br > bl && bb > bt {
        (bl - ol, bt - ot, br - bl, bb - bt)
    } else {
        (0, 0, or - ol, ob - ot)
    }
}

/// Whether `file` is inside `folder` (letters in either case, either separator).
#[cfg(any(feature = "picture", test))]
fn inside(file: &Path, folder: &Path) -> bool {
    let norm = |p: &Path| {
        let text = p.to_string_lossy().replace('/', "\\").to_lowercase();
        let text = text
            .strip_prefix("\\\\?\\")
            .map(str::to_string)
            .unwrap_or(text);
        text.trim_end_matches('\\').to_string()
    };
    let (file, folder) = (norm(file), norm(folder));
    !folder.is_empty()
        && file.len() > folder.len() + 1
        && file.starts_with(&folder)
        && file.as_bytes()[folder.len()] == b'\\'
}

/// How many rows the progress line is on an `h`-tall picture: a hairline that still shows on a
/// large screen.
#[cfg(any(feature = "picture", test))]
fn line_rows(h: i32) -> i32 {
    (h / 360).clamp(2, 6).min(h.max(0))
}

/// How far along a `w`-wide line `fraction` reaches, in pixels.
#[cfg(any(feature = "picture", test))]
fn line_reach(w: i32, fraction: f32) -> i32 {
    ((w as f32) * fraction.clamp(0.0, 1.0)).round() as i32
}

/// Draws the line from `from` to `to` across the top `rows` of a `w`-wide picture: white, a little
/// of the picture still showing through.
#[cfg(any(feature = "picture", test))]
fn draw_line(bgra: &mut [u8], w: i32, rows: i32, from: i32, to: i32) {
    for row in 0..rows {
        for x in from.max(0)..to.min(w) {
            let at = ((row * w + x) * 4) as usize;
            for channel in &mut bgra[at..at + 3] {
                *channel = ((u16::from(*channel) + 255 * 7) / 8) as u8;
            }
            bgra[at + 3] = 255;
        }
    }
}

#[cfg(feature = "picture")]
mod picture;

#[cfg(feature = "picture")]
pub use picture::{Held, hold, hold_for, hold_until_replaced, launch_env, launched};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn only_a_real_window_is_named() {
        assert_eq!(window_of(Some("132456")), Some(132456));
        assert_eq!(window_of(Some(" 42 ")), Some(42));
        assert_eq!(window_of(Some("0")), None);
        assert_eq!(window_of(Some("abc")), None);
        assert_eq!(window_of(None), None);
    }

    #[test]
    fn the_events_are_named_for_the_app_the_window_and_the_updater() {
        assert_eq!(
            held_event("ExoLauncher", 4242),
            "Local\\ExoLauncher.Handover.4242"
        );
        assert_eq!(
            ready_event("ExoCinema", 77),
            "Local\\ExoCinema.HandoverReady.77"
        );
    }

    #[test]
    fn only_a_ready_event_the_apps_updater_makes_is_set() {
        assert!(is_ready_event(
            "ExoLauncher",
            &ready_event("ExoLauncher", 4242)
        ));
        assert!(
            !is_ready_event("ExoCinema", &ready_event("ExoLauncher", 4242)),
            "another app's"
        );
        assert!(!is_ready_event(
            "ExoLauncher",
            "Local\\ExoLauncher.HandoverReady."
        ));
        assert!(!is_ready_event(
            "ExoLauncher",
            "Local\\ExoLauncher.HandoverReady.12345678901"
        ));
        assert!(!is_ready_event(
            "ExoLauncher",
            "Local\\ExoLauncher.HandoverReady.12a"
        ));
        assert!(!is_ready_event(
            "ExoLauncher",
            "Global\\ExoLauncher.HandoverReady.1"
        ));
    }

    #[test]
    fn the_fade_starts_whole_ends_clear_and_never_comes_back() {
        assert_eq!(fade_alpha(Duration::ZERO), 255);
        assert_eq!(fade_alpha(FADE), 0);
        assert_eq!(fade_alpha(FADE * 3), 0);
        let mut last = 255;
        for ms in 0..=FADE.as_millis() as u64 {
            let alpha = fade_alpha(Duration::from_millis(ms));
            assert!(alpha <= last, "at {ms} ms");
            last = alpha;
        }
        assert!(
            fade_alpha(FADE / 2) < 64,
            "most of it goes in the first half"
        );
    }

    #[test]
    fn a_picture_of_one_colour_is_blank_and_one_with_anything_on_it_is_not() {
        assert!(blank(&[]));
        assert!(blank(&[0, 0, 0, 0, 0, 0, 0, 255]), "alpha is not looked at");
        assert!(!blank(&[0, 0, 0, 255, 255, 255, 255, 255]));
    }

    #[test]
    fn the_part_kept_is_the_frame_inside_the_window_and_opaque() {
        let full: Vec<u8> = (0..4 * 3 * 4).map(|i| i as u8).collect();
        let part = crop(&full, 4, 1, 1, 2, 2);
        assert_eq!(part.len(), 16);
        assert_eq!(&part[..4], &[20, 21, 22, 255]);
        assert_eq!(&part[12..], &[40, 41, 42, 255]);
        assert_eq!(
            visible_part((10, 10, 110, 60), (17, 10, 103, 53)),
            (7, 0, 86, 43)
        );
        assert_eq!(
            visible_part((10, 10, 110, 60), (0, 0, 500, 500)),
            (0, 0, 100, 50),
            "bounds outside: all of it"
        );
        assert_eq!(
            visible_part((10, 10, 110, 60), (20, 20, 20, 30)),
            (0, 0, 100, 50),
            "empty bounds: all of it"
        );
    }

    #[test]
    fn a_window_counts_as_the_apps_only_from_inside_its_folder() {
        let app = PathBuf::from(r"C:\Users\a\AppData\Local\ExoLauncher\app");
        assert!(inside(
            Path::new(r"C:\Users\a\AppData\Local\ExoLauncher\app\exo-ui.exe"),
            &app
        ));
        assert!(inside(
            Path::new(r"c:\users\A\appdata\local\exolauncher\APP\ExoLauncher.exe"),
            &app
        ));
        assert!(inside(
            Path::new(r"\\?\C:\Users\a\AppData\Local\ExoLauncher\app\x\y.exe"),
            &app
        ));
        assert!(!inside(
            Path::new(r"C:\Users\a\AppData\Local\ExoLauncher\app.previous\exo-ui.exe"),
            &app
        ));
        assert!(!inside(
            Path::new(r"C:\Users\a\AppData\Local\ExoLauncher\app"),
            &app
        ));
        assert!(!inside(Path::new(r"C:\Windows\explorer.exe"), &app));
        assert!(!inside(Path::new(r"C:\x.exe"), Path::new("")));
    }

    #[test]
    fn the_line_is_a_hairline_that_fills_left_to_right_and_only_the_top() {
        assert_eq!(line_rows(400), 2);
        assert_eq!(line_rows(1440), 4);
        assert_eq!(line_rows(4320), 6);
        assert_eq!(line_rows(1), 1);
        assert_eq!(line_reach(1000, 0.25), 250);
        assert_eq!(line_reach(1000, -1.0), 0);
        assert_eq!(line_reach(1000, 7.0), 1000);

        let (w, h) = (8, 4);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        draw_line(&mut bgra, w, 2, 0, 3);
        let lit = |bgra: &[u8], x: i32, y: i32| bgra[((y * w + x) * 4) as usize] > 200;
        assert!(
            lit(&bgra, 0, 0) && lit(&bgra, 2, 1),
            "the reached part of the top rows"
        );
        assert!(!lit(&bgra, 3, 0), "not beyond the reach");
        assert!(!lit(&bgra, 0, 2), "not below the line");
        draw_line(&mut bgra, w, 2, 3, 99);
        assert!(
            lit(&bgra, 7, 1),
            "the rest fills without going past the edge"
        );
    }
}
