use crate::button::{Btn, IconBtn};
use crate::icons::{icon_close, icon_minimize, icon_win_maximize, icon_win_restore};
use crate::material::{Ground, Material, material};
use crate::tokens::{
    ANIM_FAST, ANIM_POPOVER, ANIM_REDUCED, ANIM_SHEET, ANIM_STANDARD, FG, MOTION_FAST,
    MOTION_FLIGHT, MOTION_POPOVER, MOTION_REDUCED, MOTION_SHEET, MOTION_STANDARD, PRESSED_ALPHA,
    PROGRESS_H, PROGRESS_RADIUS, PROGRESS_SLIDE, RADIUS_PILL, SPACE_4, TOP_BAR_CAPSULE_H,
    TOP_BAR_CAPSULE_Y, TOP_BAR_H, TOP_BAR_X, TRANSPARENT, bad, motion_reduced, pressed_ink,
    track_fill,
};
use rune::{
    Align, CaptionGlyph, CaptionStyle, Color, Cursor, Edge, El, Shape, Side, SpringPair, Titlebar,
    Transition, Vec2, canvas, el, row,
};

pub const CAPTION_BUTTON_WIDTH: f32 = 28.0;
pub const CAPTION_BUTTON_HEIGHT: f32 = 24.0;
pub const CAPTION_BUTTON_GAP: f32 = 2.0;
pub const CAPTION_CAPSULE_PAD: f32 = 4.0;
pub const CAPTION_TOP_INSET: f32 = TOP_BAR_CAPSULE_Y + CAPTION_CAPSULE_PAD;
pub const CAPTION_TRAILING_INSET: f32 = TOP_BAR_X + CAPTION_CAPSULE_PAD;
pub const TOP_TAB_H: f32 = CAPTION_BUTTON_HEIGHT;
pub const CAPTION_GLYPH: f32 = 16.0;

thread_local! {
    static CAPTION_ZOOM: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

pub fn caption_glyph(glyph: CaptionGlyph, color: Color) -> El {
    let size = CAPTION_GLYPH * CAPTION_ZOOM.with(std::cell::Cell::get);
    match glyph {
        CaptionGlyph::Minimize => icon_minimize(size, color),
        CaptionGlyph::Maximize => icon_win_maximize(size, color),
        CaptionGlyph::Restore => icon_win_restore(size, color),
        CaptionGlyph::Close => icon_close(size, color),
    }
}

/// The caption buttons at UI zoom `zoom`. Rune keeps them in window points at every zoom, so
/// they grow with the zoomed top bar only when their geometry does.
pub fn caption_style_at(zoom: f32) -> CaptionStyle {
    let glyph_zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    CAPTION_ZOOM.with(|cell| cell.set(glyph_zoom));
    CaptionStyle::new()
        .button_width(CAPTION_BUTTON_WIDTH * zoom)
        .button_height(CAPTION_BUTTON_HEIGHT * zoom)
        .gap(CAPTION_BUTTON_GAP * zoom)
        .trailing_inset(CAPTION_TRAILING_INSET * zoom)
        .top_inset(CAPTION_TOP_INSET * zoom)
        .radius(RADIUS_PILL)
        .hover_fill(TRANSPARENT)
        .press_fill(TRANSPARENT)
        .hover_symbol(FG)
        .press_symbol(pressed_ink())
        .close_hover_fill(TRANSPARENT)
        .close_press_fill(TRANSPARENT)
        .close_hover_symbol(bad())
        .close_press_symbol(bad().alpha(PRESSED_ALPHA))
        .glyph(caption_glyph)
}

pub fn exo_titlebar() -> Titlebar {
    exo_titlebar_at(1.0)
}

/// The titlebar at UI zoom `zoom`: its band and caption buttons in step with the top bar.
pub fn exo_titlebar_at(zoom: f32) -> Titlebar {
    Titlebar::new(TOP_BAR_H * zoom).caption_style(caption_style_at(zoom))
}

pub fn popover_origin(side: Side, align: Align) -> Vec2 {
    let along = match align {
        Align::Start => 0.0,
        Align::Center => 0.5,
        Align::End => 1.0,
    };
    match side {
        Side::Bottom => Vec2::new(along, 0.0),
        Side::Top => Vec2::new(along, 1.0),
        Side::Right => Vec2::new(0.0, along),
        Side::Left => Vec2::new(1.0, along),
    }
}

pub fn popover_transition_for(side: Side, align: Align) -> Transition {
    popover_transition_from(popover_origin(side, align))
}

pub fn reduced_fade_transition() -> Transition {
    Transition::opacity().springs(SpringPair::new(MOTION_REDUCED, MOTION_REDUCED))
}

pub fn popover_transition_from(anchor: Vec2) -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    let slide = Vec2::new((0.5 - anchor.x) * 6.0, (0.5 - anchor.y) * 6.0);
    let enter = Transition::offset(slide.x, slide.y).combined(Transition::opacity());
    let exit = Transition::offset(slide.x * 0.67, slide.y * 0.67).combined(Transition::opacity());
    Transition::asymmetric(enter, exit).springs(SpringPair::new(MOTION_POPOVER, MOTION_FAST))
}

pub fn apply_popover_motion(node: El, anchor: Vec2) -> El {
    let (enter, exit) = if motion_reduced() {
        (ANIM_REDUCED, ANIM_REDUCED)
    } else {
        (ANIM_POPOVER, ANIM_FAST)
    };
    node.transition(popover_transition_from(anchor))
        .transition_motion(enter, exit)
}

pub fn modal_scrim_transition() -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    Transition::asymmetric(Transition::opacity(), Transition::opacity())
        .springs(SpringPair::new(MOTION_SHEET, MOTION_FAST))
}

/// For the element that holds a glass card and mounts with it. It doesn't fade in: a fading
/// parent paints the card in a layer of its own, where Rune gives the glass no window behind it,
/// so the card fades in by itself and samples the window every frame. Closing, Rune plays only
/// the removed holder's exit, so the holder fades out with everything in it; the glass then
/// keeps the view of the window it had on the last open frame (the compositor's retained view).
/// The holder draws nothing, so its sites mark its instant entrance `MotionIntent::CUT`.
pub fn glass_host_transition() -> Transition {
    if motion_reduced() {
        return Transition::asymmetric(Transition::identity(), Transition::opacity())
            .springs(SpringPair::new(MOTION_REDUCED, MOTION_REDUCED));
    }
    Transition::asymmetric(Transition::identity(), Transition::opacity())
        .springs(SpringPair::new(MOTION_SHEET, MOTION_FAST))
}

/// The dimming behind a glass card, fading on its own beside the card instead of with a parent.
pub fn scrim_layer(key: impl Into<String>, top: f32) -> El {
    el().key(key.into())
        .pin(Some(0.0), Some(top), Some(0.0), Some(0.0))
        .fill(crate::tokens::scrim_fill())
        .inert()
        .a11y_hidden()
        .transition(modal_scrim_transition())
}

pub fn sheet_transition() -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    let enter = Transition::offset(0.0, 12.0).combined(Transition::opacity());
    let exit = Transition::offset(0.0, 8.0).combined(Transition::opacity());
    Transition::asymmetric(enter, exit).springs(SpringPair::new(MOTION_SHEET, MOTION_FAST))
}

pub fn apply_sheet_motion(node: El) -> El {
    let (enter, exit) = if motion_reduced() {
        (ANIM_REDUCED, ANIM_REDUCED)
    } else {
        (ANIM_SHEET, ANIM_FAST)
    };
    node.transition(sheet_transition())
        .transition_motion(enter, exit)
}

pub fn drawer_transition(edge: Edge) -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    let (dx, dy) = match edge {
        Edge::Trailing => (24.0, 0.0),
        Edge::Leading => (-24.0, 0.0),
        Edge::Top => (0.0, -24.0),
        Edge::Bottom => (0.0, 24.0),
    };
    let enter = Transition::offset(dx, dy).combined(Transition::opacity());
    let exit = Transition::offset(dx, dy).combined(Transition::opacity());
    Transition::asymmetric(enter, exit).springs(SpringPair::new(MOTION_SHEET, MOTION_FAST))
}

pub fn apply_drawer_motion(node: El, edge: Edge) -> El {
    let (enter, exit) = if motion_reduced() {
        (ANIM_REDUCED, ANIM_REDUCED)
    } else {
        (ANIM_SHEET, ANIM_FAST)
    };
    node.transition(drawer_transition(edge))
        .transition_motion(enter, exit)
}

pub fn page_transition(dir: f32) -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    let dir = if dir.is_finite() { dir } else { 0.0 };
    let enter = if dir != 0.0 {
        Transition::offset(16.0 * dir, 0.0).combined(Transition::opacity())
    } else {
        Transition::opacity()
    };
    let exit = Transition::opacity();
    Transition::asymmetric(enter, exit).springs(SpringPair::new(MOTION_STANDARD, MOTION_FAST))
}

pub fn page_push_transition() -> Transition {
    page_transition(1.0)
}

pub fn page_back_transition() -> Transition {
    page_transition(-1.0)
}

pub fn apply_page_motion(node: El, dir: f32) -> El {
    let (enter, exit) = if motion_reduced() {
        (ANIM_REDUCED, ANIM_REDUCED)
    } else {
        (ANIM_STANDARD, ANIM_FAST)
    };
    node.transition(page_transition(dir))
        .transition_motion(enter, exit)
}

pub fn toast_transition() -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    let enter = Transition::offset(0.0, 8.0).combined(Transition::opacity());
    let exit = Transition::offset(0.0, 4.0).combined(Transition::opacity());
    Transition::asymmetric(enter, exit).springs(SpringPair::new(MOTION_STANDARD, MOTION_FAST))
}

pub fn art_fade_transition() -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    Transition::opacity().springs(SpringPair::new(MOTION_STANDARD, MOTION_FAST))
}

pub fn image_fade_in(node: El) -> El {
    let (enter, exit) = if motion_reduced() {
        (ANIM_REDUCED, ANIM_REDUCED)
    } else {
        (ANIM_STANDARD, ANIM_FAST)
    };
    node.transition(art_fade_transition())
        .transition_motion(enter, exit)
        .enter_in_instant()
}

pub fn skeleton_content_transition() -> Transition {
    let mut t = if motion_reduced() {
        let mut r = reduced_fade_transition();
        r.insertion.opacity_window = (0.50, 1.0);
        r.removal.opacity_window = (0.50, 1.0);
        r
    } else {
        Transition::opacity().springs(SpringPair::new(MOTION_STANDARD, MOTION_FAST))
    };
    if !motion_reduced() {
        t.insertion.opacity_window = (0.45, 1.0);
        t.removal.opacity_window = (0.30, 1.0);
    }
    t
}

pub fn list_item_transition() -> Transition {
    if motion_reduced() {
        return reduced_fade_transition();
    }
    Transition::opacity().springs(SpringPair::new(MOTION_STANDARD, MOTION_FAST))
}

pub fn list_item_motion(node: El) -> El {
    let (enter, exit) = if motion_reduced() {
        (ANIM_REDUCED, ANIM_REDUCED)
    } else {
        (ANIM_STANDARD, ANIM_FAST)
    };
    let node = node
        .transition(list_item_transition())
        .transition_motion(enter, exit);
    if motion_reduced() {
        node
    } else {
        node.offset_motion(ANIM_STANDARD)
    }
}

pub fn selection_pill(node: El, id: impl Into<String>) -> El {
    if motion_reduced() {
        node
    } else {
        node.matched(id).matched_in_place().motion(MOTION_STANDARD)
    }
}

/// Only the background travels. A second copy of the selected label would
/// slide over the other tabs and briefly draw two different names together.
pub fn nav_selection(key: impl Into<String>) -> El {
    let key = key.into();
    let pill = el()
        .key(key.clone())
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .radius(RADIUS_PILL)
        .inert()
        .a11y_hidden()
        .fill(crate::segment_selected_on_glass());
    selection_pill(pill, key)
}

pub fn hero_flight(node: El, id: impl Into<String>) -> El {
    if motion_reduced() {
        node.transition(art_fade_transition())
            .transition_motion(ANIM_REDUCED, ANIM_REDUCED)
    } else {
        node.matched(id).motion(MOTION_FLIGHT)
    }
}

pub fn sync_motion_wake(
    tx: &mut rune::Tx,
    key: rune::WakeKey,
    scheduled: &mut Option<f64>,
    due: Option<f64>,
) {
    if *scheduled == due {
        return;
    }
    *scheduled = due;
    if let Some(at) = due {
        tx.wake_at_key(key, at);
    } else {
        tx.cancel_wake(key);
    }
}

pub fn hover_mark_anim() -> (rune::Anim, rune::Anim) {
    if motion_reduced() {
        (ANIM_REDUCED, ANIM_REDUCED)
    } else {
        (ANIM_FAST, ANIM_FAST)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarSearch {
    Icon,
    Named,
    Shortcut,
}

impl BarSearch {
    pub fn fit(window: f32, available: f32) -> Self {
        if window >= 1060.0 && available >= Self::Shortcut.width() {
            Self::Shortcut
        } else if window >= 880.0 && available >= Self::Named.width() {
            Self::Named
        } else {
            Self::Icon
        }
    }

    pub fn width(self) -> f32 {
        match self {
            Self::Icon => CAPTION_BUTTON_WIDTH,
            Self::Named => 48.0 + crate::scaled(52.0),
            Self::Shortcut => 56.0 + crate::scaled(112.0),
        }
    }

    pub fn button(self, open: bool, ground: Ground, height: f32) -> El {
        let (enter, exit) = hover_mark_anim();
        let mut button = row()
            .key("search-capsule")
            .role("button")
            .label("Search (Ctrl+K)")
            .help(if open { "" } else { "Search (Ctrl+K)" })
            .expanded(open)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .size(self.width().max(height), height)
            .center_y()
            .radius(RADIUS_PILL)
            .hover(crate::glass_hover_fill())
            .press(crate::control_pressed())
            .press_color(pressed_ink())
            .hover_motion(enter, exit)
            .press_motion(enter, exit)
            .motion(MOTION_FAST)
            .child(crate::icon_search(CAPTION_GLYPH, FG).key("search-lens"));
        if self == Self::Icon {
            button = button.justify_center();
        } else {
            let font = if ground == Ground::Void {
                crate::type_label()
            } else {
                crate::glass_label_style(crate::type_label())
            };
            button = button
                .px(crate::SPACE_12)
                .gap(crate::SPACE_8)
                .child(
                    rune::text("Search")
                        .key("search-name")
                        .grow(1.0)
                        .min_w(0.0)
                        .font(font)
                        .color(FG),
                )
                .children((self == Self::Shortcut).then(|| {
                    rune::text("Ctrl+K")
                        .key("search-shortcut")
                        .font(crate::type_label())
                        .color(crate::fg_secondary())
                        .a11y_hidden()
                }));
        }
        crate::focus_rings_at(button, RADIUS_PILL, crate::BAR_FOCUS_RING_OFFSET)
    }
}

pub fn bar_tab(key: &'static str, label: &'static str, active: bool, content: El) -> El {
    let (enter, exit) = hover_mark_anim();
    let mut tab = el()
        .key(key)
        .role("tab")
        .label(label)
        .checked(active)
        .focus_selected(active)
        .focusable(true)
        .hit()
        .cursor(Cursor::Pointer)
        .press_on_down()
        .h(TOP_TAB_H)
        .radius(RADIUS_PILL)
        .fill(TRANSPARENT)
        .hover_motion(enter, exit)
        .press_motion(enter, exit)
        .motion(MOTION_FAST);
    tab = if active {
        tab.hover(TRANSPARENT)
            .press(crate::control_pressed())
            .child(nav_selection("nav-active-pill"))
    } else {
        tab.hover(crate::glass_hover_fill())
            .press(crate::control_pressed())
            .press_color(pressed_ink())
    };
    crate::focus_rings_at(
        tab.child(content),
        RADIUS_PILL,
        crate::BAR_FOCUS_RING_OFFSET,
    )
}

pub fn bar_capsule_sized(key: impl rune::IntoMemoKey, height: f32, ground: Ground) -> El {
    material(
        row()
            .key(key)
            .h(height)
            .px(CAPTION_CAPSULE_PAD)
            .gap(SPACE_4)
            .center_y(),
        Material::Bar,
        ground,
    )
}

pub fn bar_capsule(key: impl rune::IntoMemoKey, ground: Ground) -> El {
    bar_capsule_sized(key, TOP_BAR_CAPSULE_H, ground)
}

pub fn floating_panel(key: impl rune::IntoMemoKey, width: f32) -> El {
    material(
        rune::col().key(key).w(width).hit().cursor(Cursor::Default),
        Material::Smoke,
        Ground::Void,
    )
}

pub fn primary_button(key: &'static str, label: &'static str, icon: Option<El>) -> El {
    Btn::primary(key, label).icon_opt(icon).build()
}

pub fn quiet_button(
    key: impl Into<String>,
    label: impl Into<String>,
    icon: Option<El>,
    over_art: bool,
) -> El {
    Btn::quiet(key, label)
        .icon_opt(icon)
        .on_art(over_art)
        .build()
}

pub fn quiet_icon_button(
    key: &'static str,
    label: &'static str,
    size: f32,
    icon: El,
    over_art: bool,
) -> El {
    IconBtn::quiet(key, label, icon)
        .on_art(over_art)
        .size_px(size)
        .build()
}

fn clamp_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub fn progress_ring(size: f32, fraction: f32, color: Color, track: Color) -> El {
    let frac = clamp_fraction(fraction);
    let width = 2.5;
    let radius = (size * 0.5).max(width + 0.5);
    let track = if frac == 1.0 { color } else { track };
    let circle = if frac <= 0.001 || frac == 1.0 {
        el()
    } else {
        let stroke = width * 24.0 / size.max(1.0);
        let r = 12.0 - stroke * 0.5;
        let points = (0..=32)
            .map(|i| {
                let t = std::f32::consts::TAU * (frac * i as f32 / 32.0 - 0.25);
                [12.0 + r * t.cos(), 12.0 + r * t.sin()]
            })
            .collect::<Vec<_>>();
        canvas(
            Shape::new()
                .view_box(24.0, 24.0)
                .stroke(points, stroke, color),
        )
    };
    circle
        .size(size, size)
        .radius(RADIUS_PILL)
        .radial_gradient(
            [0.5, 0.5],
            radius,
            [
                (1.0 - (width + 0.5) / radius, TRANSPARENT),
                (1.0 - (width - 0.5) / radius, track),
            ],
        )
        .role("progressbar")
        .range_value(f64::from(frac), 0.0, 1.0)
}

pub fn progress_bar(width: f32, fraction: f32) -> El {
    let frac = clamp_fraction(fraction);
    let fill_w = if frac > 0.0 {
        (width * frac).max(PROGRESS_RADIUS).min(width)
    } else {
        0.0
    };
    el().w(width)
        .h(PROGRESS_H)
        .radius(PROGRESS_RADIUS)
        .clip_rounded(PROGRESS_RADIUS)
        .role("progressbar")
        .label("Progress")
        .range_value(f64::from(frac), 0.0, 1.0)
        .fill(track_fill())
        .child(
            el().w(fill_w)
                .h(PROGRESS_H)
                .radius(PROGRESS_RADIUS)
                .fill(FG),
        )
}

pub fn progress_bar_fill(fraction: f32) -> El {
    let frac = clamp_fraction(fraction);
    el().w_full()
        .h(PROGRESS_H)
        .radius(PROGRESS_RADIUS)
        .clip_rounded(PROGRESS_RADIUS)
        .role("progressbar")
        .label("Progress")
        .range_value(f64::from(frac), 0.0, 1.0)
        .fill(track_fill())
        .child(el().w_frac(frac).h_full().radius(PROGRESS_RADIUS).fill(FG))
}

pub fn progress_bar_indeterminate() -> El {
    let track = el()
        .w_full()
        .h(PROGRESS_H)
        .radius(PROGRESS_RADIUS)
        .clip_rounded(PROGRESS_RADIUS)
        .role("progressbar")
        .label("Progress")
        .fill(track_fill());
    let segment = el().w_frac(0.3).h_full().radius(PROGRESS_RADIUS).fill(FG);
    if motion_reduced() {
        return track.center().child(segment);
    }
    track.child(segment.key("progress-slide").looping(PROGRESS_SLIDE))
}

pub fn activity_bar(fraction: Option<f32>) -> El {
    match fraction {
        Some(f) => progress_bar_fill(f),
        None => progress_bar_indeterminate(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_search_preserves_the_icon_and_only_adds_text_that_fits() {
        for scale in [0.85, 1.0, 1.25, 1.5] {
            let _scale = crate::TextScaleScope::enter(scale);
            let full = BarSearch::Shortcut.width();
            let named = BarSearch::Named.width();
            assert_eq!(BarSearch::fit(640.0, full), BarSearch::Icon);
            assert_eq!(BarSearch::fit(960.0, full), BarSearch::Named);
            assert_eq!(BarSearch::fit(1280.0, full), BarSearch::Shortcut);
            assert_eq!(BarSearch::fit(1280.0, full - 1.0), BarSearch::Named);
            assert_eq!(BarSearch::fit(1280.0, named - 1.0), BarSearch::Icon);
        }
    }

    #[test]
    fn caption_style_matches_the_window_capsule() {
        let style = caption_style_at(1.0);
        assert_eq!(
            style,
            CaptionStyle::new()
                .button_width(28.0)
                .button_height(24.0)
                .gap(2.0)
                .trailing_inset(12.0)
                .top_inset(12.0)
                .radius(RADIUS_PILL)
                .hover_fill(TRANSPARENT)
                .press_fill(TRANSPARENT)
                .hover_symbol(FG)
                .press_symbol(pressed_ink())
                .close_hover_fill(TRANSPARENT)
                .close_press_fill(TRANSPARENT)
                .close_hover_symbol(bad())
                .close_press_symbol(bad().alpha(PRESSED_ALPHA))
                .glyph(caption_glyph)
        );
        let tb = exo_titlebar();
        assert_eq!(tb.height(), TOP_BAR_H);
        assert_eq!(tb.caption(), style);
        for g in [
            CaptionGlyph::Minimize,
            CaptionGlyph::Maximize,
            CaptionGlyph::Restore,
            CaptionGlyph::Close,
        ] {
            let mut rt = rune::Runtime::new(
                g,
                |glyph: &CaptionGlyph, _: &mut rune::Cx<CaptionGlyph>| {
                    el().w_full()
                        .h_full()
                        .center()
                        .child(caption_glyph(*glyph, FG).key("glyph"))
                },
                (40.0, 40.0),
                rune::Env::new(true, 1.0),
            );
            rt.frame(0.0);
            let (rect, _) = rt.presented("glyph").expect("glyph");
            assert_eq!([rect[2], rect[3]], [16.0, 16.0], "{g:?}");
        }
    }

    #[test]
    fn caption_glyphs_grow_with_the_zoomed_titlebar() {
        let measure = || {
            let mut rt = rune::Runtime::new(
                (),
                |_: &(), _: &mut rune::Cx<()>| {
                    el().w_full()
                        .h_full()
                        .center()
                        .child(caption_glyph(CaptionGlyph::Close, FG).key("glyph"))
                },
                (60.0, 60.0),
                rune::Env::new(true, 1.0),
            );
            rt.frame(0.0);
            rt.presented("glyph").expect("glyph").0[2]
        };
        for (zoom, size) in [(1.25, 20.0), (1.0, 16.0), (1.25, 20.0)] {
            let style = caption_style_at(zoom);
            assert_eq!(style, exo_titlebar_at(zoom).caption(), "{zoom}");
            assert!((measure() - size).abs() < 0.01, "zoom {zoom}");
        }
        caption_style_at(f32::NAN);
        assert!((measure() - CAPTION_GLYPH).abs() < 0.01);
    }

    #[test]
    fn popover_origin_matches_side_and_align() {
        assert_eq!(
            popover_origin(Side::Bottom, Align::Start),
            Vec2::new(0.0, 0.0)
        );
        assert_eq!(
            popover_origin(Side::Bottom, Align::Center),
            Vec2::new(0.5, 0.0)
        );
        assert_eq!(popover_origin(Side::Top, Align::End), Vec2::new(1.0, 1.0));
        assert_eq!(
            popover_origin(Side::Right, Align::Start),
            Vec2::new(0.0, 0.0)
        );
        assert_eq!(popover_origin(Side::Left, Align::End), Vec2::new(1.0, 1.0));
    }
}
