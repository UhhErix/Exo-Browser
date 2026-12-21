//! The interface grows with large windows, as a browser's page zoom grows a page.

use std::cell::Cell;

use rune::Cx;

/// Zoom a change must move by before the view takes it, so a window resting at a step edge
/// keeps one zoom.
const HOLD: f32 = 0.03;

/// Keep the interface at native size through 1920×1080, then grow with the
/// shorter side relative to 16:9, up to 1.25.
pub fn window_zoom(width: f32, height: f32) -> f32 {
    if !(width.is_finite() && height.is_finite()) || width <= 0.0 || height <= 0.0 {
        return 1.0;
    }
    let ratio = (width / 1920.0).min(height / 1080.0);
    (1.0 + 0.8 * (ratio - 1.0)).clamp(1.0, 1.25)
}

/// The zoom to apply after `current` in a window of `width` × `height` points, in steps of 0.05.
pub fn next_window_zoom(current: f32, width: f32, height: f32) -> f32 {
    let wanted = window_zoom(width, height);
    if (1.0..=1.25).contains(&current) && (wanted - current).abs() <= HOLD {
        current
    } else {
        (wanted * 20.0).round() / 20.0
    }
}

/// Zooms the view for its window, and the window's caption buttons with it; call it first in every
/// run of the view, since a run that skips it is unzoomed. `applied` keeps the zoom between runs
/// (1 before the first): the view's points shrink as it zooms, so the window's own size is the
/// view's size times it.
pub fn zoom_to_window<S>(cx: &mut Cx<S>, applied: &Cell<f32>) -> f32 {
    let current = Some(applied.get())
        .filter(|k| k.is_finite() && *k > 0.0)
        .unwrap_or(1.0);
    let (w, h) = cx.window_size();
    let zoom = next_window_zoom(current, w * current, h * current);
    cx.zoom(zoom);
    cx.set_titlebar(crate::components::exo_titlebar_at(zoom));
    applied.set(zoom);
    zoom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_grows_with_large_windows() {
        for (w, h, zoom) in [
            (640.0, 400.0, 1.0),
            (1280.0, 720.0, 1.0),
            (1600.0, 900.0, 1.0),
            (900.0, 1400.0, 1.0),
            (1920.0, 1032.0, 1.0),
            (1920.0, 1080.0, 1.0),
            (2048.0, 1152.0, 1.05),
            (2560.0, 1392.0, 1.25),
            (2560.0, 1440.0, 1.25),
            (3440.0, 1440.0, 1.25),
            (3840.0, 2160.0, 1.25),
        ] {
            assert_eq!(next_window_zoom(1.0, w, h), zoom, "{w}x{h}");
        }
        assert_eq!(window_zoom(0.0, 0.0), 1.0);
        assert_eq!(window_zoom(f32::NAN, 1080.0), 1.0);
    }

    #[test]
    fn zoom_remains_bounded_and_settles_after_one_step() {
        let dimensions = [
            f32::NAN,
            f32::NEG_INFINITY,
            f32::INFINITY,
            -1.0,
            0.0,
            f32::MIN_POSITIVE,
            480.0,
            1080.0,
            1134.0,
            1440.0,
            1920.0,
            1990.0,
            2160.0,
            2560.0,
            7680.0,
            f32::MAX,
        ];
        for width in dimensions {
            for height in dimensions {
                let wanted = window_zoom(width, height);
                assert!((1.0..=1.25).contains(&wanted));
                if width.is_finite() && height.is_finite() {
                    assert!(wanted <= window_zoom(width.max(3840.0), height));
                    assert!(wanted <= window_zoom(width, height.max(2160.0)));
                } else {
                    assert_eq!(wanted, 1.0);
                }
                for current in [
                    1.0,
                    1.05,
                    1.1,
                    1.15,
                    1.2,
                    1.25,
                    0.99,
                    1.26,
                    f32::NAN,
                    f32::INFINITY,
                ] {
                    let next = next_window_zoom(current, width, height);
                    assert!(
                        (1.0..=1.25).contains(&next),
                        "{width}x{height} after {current}: {next}"
                    );
                    assert_eq!(next, next_window_zoom(next, width, height));
                    assert!((next - wanted).abs() <= HOLD);
                }
            }
        }
    }

    #[test]
    fn a_window_near_a_step_keeps_its_zoom() {
        assert_eq!(next_window_zoom(1.0, 1990.0, 2000.0), 1.0);
        let zoom = next_window_zoom(1.0, 2000.0, 2000.0);
        assert_eq!(zoom, 1.05);
        for w in [2000.0, 1980.0, 1970.0] {
            assert_eq!(next_window_zoom(zoom, w, 2000.0), zoom, "{w}");
        }
        assert_eq!(next_window_zoom(zoom, 1960.0, 2000.0), 1.0);
    }
}
