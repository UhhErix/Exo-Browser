use crate::components::{apply_sheet_motion, glass_host_transition, scrim_layer};
use crate::material::{Ground, Material, material};
use crate::scrollbar::ExoScrollBar;
use crate::tokens::{
    BG, CLOSE_OPTICAL_INSET, SETTINGS_COLUMN_MAX_W, SETTINGS_CONTENT_PAD_END,
    SETTINGS_CONTENT_PAD_X, SETTINGS_HEAD_H, SETTINGS_SHEET_BOTTOM, SETTINGS_SHEET_COMPACT_W,
    SETTINGS_SHEET_GROWTH, SETTINGS_SHEET_H_MAX, SETTINGS_SHEET_SIDE, SETTINGS_SHEET_SIDE_COMPACT,
    SETTINGS_SHEET_TOP, SETTINGS_SHEET_W, SETTINGS_SHEET_W_MAX, SETTINGS_SIDEBAR_GAP,
    SETTINGS_SIDEBAR_PAD_BOTTOM, SETTINGS_SIDEBAR_PAD_LEFT, SETTINGS_SIDEBAR_PAD_RIGHT,
    SETTINGS_SIDEBAR_PAD_TOP, SETTINGS_SIDEBAR_W, SPACE_12, SPACE_16, TOP_BAR_H, hairline, scaled,
    swap_pane,
};
use rune::{Cursor, El, ScrollFade, ScrollSpec, col, el, row, text};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub enum SettingsIcon {
    General,
    Library,
    Gamepad,
    About,
    Playback,
    Server,
    Appearance,
    Tabs,
    Privacy,
    Extensions,
}

impl SettingsIcon {
    fn draw(self, active: bool, compact: bool) -> El {
        use crate::icons::*;
        type Draw = fn(f32, rune::Color) -> El;
        let (outline, filled): (Draw, Draw) = match self {
            Self::General => (icon_sliders, icon_sliders_filled),
            Self::Library => (icon_library, icon_library_filled),
            Self::Gamepad => (icon_gamepad, icon_controller_filled),
            Self::About => (icon_info, icon_info_filled),
            Self::Playback => (icon_film, icon_film_filled),
            Self::Server => (icon_server, icon_server_filled),
            Self::Appearance => (icon_monitor, icon_monitor_filled),
            Self::Tabs => (icon_copy, icon_copy_filled),
            Self::Privacy => (icon_shield, icon_shield_filled),
            Self::Extensions => (icon_apps, icon_apps_filled),
        };
        let draw = if active { filled } else { outline };
        let ink = match (compact, active) {
            (true, true) => crate::PRIMARY_FG,
            (_, true) | (true, _) => crate::FG,
            _ => crate::fg_secondary(),
        };
        draw(scaled(if compact { 16.0 } else { 18.0 }).round(), ink).a11y_hidden()
    }
}

#[derive(Clone, Copy)]
pub struct SettingsNav {
    prefix: &'static str,
    compact: bool,
}

impl SettingsNav {
    pub fn new(prefix: &'static str, width: f32) -> Self {
        Self {
            prefix,
            compact: settings_sheet_is_compact(width),
        }
    }

    pub fn item<S: 'static>(
        self,
        key: &'static str,
        label: &'static str,
        icon: SettingsIcon,
        active: bool,
        on_press: impl Fn(&mut S) + 'static,
    ) -> El {
        let glyph = icon.draw(active, self.compact).key(format!("{key}-icon"));
        if self.compact {
            return crate::Chip::new(format!("{key}-compact"), label, active)
                .icon(glyph)
                .role("tab")
                .on_press(on_press);
        }
        let prefix = self.prefix;
        let (enter, exit) = crate::hover_mark_anim();
        let mut item = el()
            .key(key)
            .role("tab")
            .label(label)
            .checked(active)
            .focus_selected(active)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .press_on_down()
            .w_full()
            .min_h(scaled(crate::SETTINGS_NAV_H))
            .radius(crate::RADIUS_PILL)
            .fill(crate::TRANSPARENT)
            .hover(crate::TRANSPARENT)
            .press(if active {
                crate::control_pressed()
            } else {
                crate::TRANSPARENT
            })
            .hover_motion(enter, exit)
            .press_motion(enter, exit)
            .motion(crate::MOTION_FAST)
            .on_press(on_press);
        if !active {
            item = item
                .hover(crate::glass_hover_fill())
                .press_color(crate::pressed_ink());
        }
        let base_row = row()
            .key(format!("{key}-row"))
            .w_full()
            .min_h(scaled(crate::SETTINGS_NAV_H))
            .px(scaled(SPACE_12))
            .py(crate::SPACE_4)
            .gap(scaled(crate::SPACE_8))
            .center_y()
            .child(glyph)
            .child(
                text(label)
                    .font(crate::type_control())
                    .color(if active {
                        crate::FG
                    } else {
                        crate::fg_secondary()
                    })
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
        item = item
            .motion_intent(rune::MotionIntent::COMPOSITE)
            .children(active.then(|| crate::nav_selection(format!("{prefix}-nav-pill"))))
            .child(base_row);
        crate::focus_rings_at(item, crate::RADIUS_PILL, crate::BAR_FOCUS_RING_OFFSET)
    }

    pub fn list(self, items: impl IntoIterator<Item = El>) -> El {
        let list = if self.compact {
            row()
                .key(format!("{}-compact-nav", self.prefix))
                .gap(crate::CONTROL_GAP)
                .flex_wrap()
        } else {
            col()
                .key(format!("{}-nav", self.prefix))
                .gap(crate::SPACE_4)
        };
        list.role("tablist")
            .label("Sections")
            .focus_group()
            .w_full()
            .children(items)
    }
}

pub fn settings_version(key: &'static str, label: String) -> El {
    el().key(key).w_full().px(scaled(SPACE_12)).child(
        text(label)
            .font(crate::type_detail())
            .color(crate::fg_secondary())
            .w_full()
            .wrap(),
    )
}

pub fn settings_footer(version: Option<El>) -> El {
    col().w_full().gap(crate::SPACE_4).children(version).child(
        row()
            .w_full()
            .px(scaled(SPACE_12))
            .pt(crate::SPACE_4)
            .gap(crate::SPACE_8)
            .center_y()
            .a11y_hidden()
            .child(
                text("Esc")
                    .font(rune::TextStyle {
                        weight: 600.0,
                        ..crate::type_caption()
                    })
                    .color(crate::FG),
            )
            .child(
                text("close")
                    .font(crate::type_caption())
                    .color(crate::fg_tertiary()),
            ),
    )
}

/// The sidebar's title row: the same size as the page title beside it.
pub fn settings_sidebar_head(key: impl Into<String>, title: &'static str) -> El {
    row()
        .w_full()
        .h(scaled(crate::SETTINGS_HEAD_H))
        .px(scaled(SPACE_12))
        .center_y()
        .child(
            text(title)
                .key(key.into())
                .font(crate::type_page_title_compact())
                .color(crate::FG)
                .truncate(),
        )
}

pub fn settings_sheet_size(window_w: f32, window_h: f32) -> (f32, f32) {
    let side = (scaled(SETTINGS_SHEET_SIDE_COMPACT)
        + (window_w - scaled(SETTINGS_SHEET_COMPACT_W)) * 0.25)
        .clamp(
            scaled(SETTINGS_SHEET_SIDE_COMPACT),
            scaled(SETTINGS_SHEET_SIDE),
        );
    let top = scaled(SETTINGS_SHEET_TOP).max(TOP_BAR_H);
    let bottom = scaled(SETTINGS_SHEET_BOTTOM);
    let want_w = if window_w.is_finite() && window_w > 0.0 {
        (window_w * SETTINGS_SHEET_GROWTH)
            .clamp(scaled(SETTINGS_SHEET_W), scaled(SETTINGS_SHEET_W_MAX))
    } else {
        scaled(SETTINGS_SHEET_W_MAX)
    };
    let want_h = scaled(SETTINGS_SHEET_H_MAX);
    let room_w = if window_w.is_finite() && window_w > 0.0 {
        (window_w - 2.0 * side).max(0.0)
    } else {
        want_w
    };
    let room_h = if window_h.is_finite() && window_h > 0.0 {
        (window_h - top - bottom).max(0.0)
    } else {
        want_h
    };
    (want_w.min(room_w).max(1.0), want_h.min(room_h).max(1.0))
}

pub struct SettingsPage {
    pub key: String,
    pub title: String,
    pub action: Option<El>,
    pub body: El,
}

pub struct SettingsSheetPad {
    pub sidebar_w: f32,
    pub sidebar_pad_left: f32,
    pub sidebar_pad_right: f32,
    pub sidebar_pad_top: f32,
    pub sidebar_pad_bottom: f32,
    pub sidebar_gap: f32,
    pub column_max_w: f32,
    pub head_h: f32,
    pub head_pad_x: f32,
    pub head_pad_end: f32,
    pub body_pad_x: f32,
    pub body_pad_end: f32,
    pub body_pad_top: f32,
    pub body_pad_bottom: f32,
    pub centered: bool,
    pub divider_below_head: bool,
}

impl Default for SettingsSheetPad {
    fn default() -> Self {
        Self {
            sidebar_w: SETTINGS_SIDEBAR_W,
            sidebar_pad_left: SETTINGS_SIDEBAR_PAD_LEFT,
            sidebar_pad_right: SETTINGS_SIDEBAR_PAD_RIGHT,
            sidebar_pad_top: SETTINGS_SIDEBAR_PAD_TOP,
            sidebar_pad_bottom: SETTINGS_SIDEBAR_PAD_BOTTOM,
            sidebar_gap: SETTINGS_SIDEBAR_GAP,
            column_max_w: SETTINGS_COLUMN_MAX_W,
            head_h: SETTINGS_HEAD_H,
            head_pad_x: SETTINGS_CONTENT_PAD_X,
            head_pad_end: SETTINGS_CONTENT_PAD_END,
            body_pad_x: SETTINGS_CONTENT_PAD_X,
            body_pad_end: SETTINGS_CONTENT_PAD_END,
            body_pad_top: 22.0,
            body_pad_bottom: 30.0,
            centered: false,
            divider_below_head: false,
        }
    }
}

pub struct SettingsSheet<S: 'static> {
    pub prefix: &'static str,
    pub key: String,
    pub label: &'static str,
    pub size: (f32, f32),
    pub head: El,
    pub search: El,
    pub nav: El,
    pub foot: Option<El>,
    pub page: SettingsPage,
    pub close: El,
    pub pad: SettingsSheetPad,
    pub reduce_motion: bool,
    pub on_scrim: Rc<dyn Fn(&mut S)>,
    pub on_escape: Rc<dyn Fn(&mut S)>,
}

pub fn settings_sheet_is_compact(width: f32) -> bool {
    width < scaled(SETTINGS_SHEET_COMPACT_W)
}

fn sidebar(
    prefix: &'static str,
    pad: &SettingsSheetPad,
    head: El,
    search: El,
    nav: El,
    foot: Option<El>,
) -> El {
    col()
        .key(format!("{prefix}-sidebar"))
        .w(scaled(pad.sidebar_w))
        .h_full()
        .min_h(0.0)
        .pt(scaled(pad.sidebar_pad_top))
        .pb(scaled(pad.sidebar_pad_bottom))
        .gap(scaled(pad.sidebar_gap))
        .child(
            col()
                .w_full()
                .pl(scaled(pad.sidebar_pad_left))
                .pr(scaled(pad.sidebar_pad_right))
                .gap(scaled(pad.sidebar_gap))
                .child(head)
                .child(search),
        )
        .child(
            col()
                .key(format!("{prefix}-sections-scroll"))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_fade(ScrollFade::strength(8.0).with_end(ScrollFade::strength(12.0)))
                .child(
                    col()
                        .w_full()
                        .pl(scaled(pad.sidebar_pad_left))
                        .pr(scaled(pad.sidebar_pad_right).max(SPACE_16))
                        .child(nav),
                )
                .exo_scroll_bar(),
        )
        .children(foot.map(|v| {
            col()
                .w_full()
                .pl(scaled(pad.sidebar_pad_left))
                .pr(scaled(pad.sidebar_pad_right))
                .child(v)
        }))
}

fn pane(
    prefix: &'static str,
    pad: &SettingsSheetPad,
    page: SettingsPage,
    close: El,
    compact_nav: Option<(El, El)>,
    reduce_motion: bool,
    width: f32,
) -> El {
    let compact = compact_nav.is_some();
    let inset = |v: f32| {
        if compact {
            scaled(v).min(crate::SPACE_24)
        } else {
            scaled(v).min((width * 0.08).max(SPACE_16))
        }
    };
    let (mut search, tabs) = compact_nav.unzip();
    let field = if width >= scaled(520.0) {
        search
            .take()
            .map(|bar| el().w((width * 0.38).min(scaled(248.0))).child(bar))
    } else {
        None
    };
    let header = row()
        .key(format!("{prefix}-page-title"))
        .w_full()
        .h(scaled(pad.head_h))
        .pl(inset(pad.head_pad_x))
        .pr(inset(pad.head_pad_end).max(crate::SPACE_24))
        .gap(SPACE_12)
        .center_y()
        .child(swap_pane(
            el().key(format!("{prefix}-page-title-{}", page.key))
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(page.title)
                        .key(format!("{prefix}-page-title-text"))
                        .font(crate::tokens::type_page_title_compact())
                        .color(crate::tokens::FG)
                        .truncate(),
                ),
            0.0,
            reduce_motion,
        ))
        .children(field)
        .children(page.action)
        .child(close.mr(-CLOSE_OPTICAL_INSET));
    let column = col()
        .key(format!("{prefix}-column"))
        .w_full()
        .max_w(scaled(pad.column_max_w))
        .child(page.body);
    let column = if let Some(nav) = tabs {
        col()
            .w_full()
            .gap(SPACE_12)
            .children(search)
            .child(nav)
            .child(column)
    } else {
        column
    };
    let content = if pad.centered {
        row().w_full().justify_center().child(column)
    } else {
        col().w_full().child(column)
    };
    let scroll = col()
        .key(format!("{prefix}-scroll"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_fade(ScrollFade::strength(12.0).with_end(ScrollFade::strength(24.0)))
        .child(
            col()
                .w_full()
                .pl(inset(pad.body_pad_x))
                .pr(inset(pad.body_pad_end).max(crate::SPACE_24))
                .pt(if compact {
                    SPACE_12
                } else {
                    scaled(pad.body_pad_top)
                })
                .pb(scaled(pad.body_pad_bottom))
                .child(content),
        )
        .exo_scroll_bar();
    col()
        .key(format!("{prefix}-pane"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(
            el().w_full()
                .pt(if compact {
                    SPACE_16
                } else {
                    scaled(pad.sidebar_pad_top)
                })
                .child(header),
        )
        .children(
            pad.divider_below_head
                .then(|| el().w_full().h(1.0).fill(crate::tokens::hairline())),
        )
        .child(swap_pane(
            col()
                .key(format!("{prefix}-pane-{}", page.key))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(scroll),
            6.0,
            reduce_motion,
        ))
}

pub fn settings_sheet<S: 'static>(spec: SettingsSheet<S>) -> El {
    let prefix = spec.prefix;
    let (w, h) = spec.size;
    let compact = settings_sheet_is_compact(w);
    let (rail, tabs, pane_w) = if compact {
        (None, Some((spec.search, spec.nav)), w)
    } else {
        let left = sidebar(
            prefix,
            &spec.pad,
            spec.head,
            spec.search,
            spec.nav,
            spec.foot,
        );
        (Some(left), None, w - scaled(spec.pad.sidebar_w) - 1.0)
    };
    let body = apply_sheet_motion(
        row()
            .key(spec.key)
            .role("dialog")
            .label(spec.label)
            .w(w)
            .h(h)
            .items_start()
            .hit()
            .on_press(|_: &mut S| {})
            .cursor(Cursor::Default)
            .children(rail)
            .children(
                (!compact && !crate::glass::liquid())
                    .then(|| el().w(1.0).h_full().fill(hairline()).a11y_hidden()),
            )
            .child(pane(
                prefix,
                &spec.pad,
                spec.page,
                spec.close,
                tabs,
                spec.reduce_motion,
                pane_w,
            )),
    );
    let on_scrim = spec.on_scrim;
    let on_escape = spec.on_escape;
    el().key(format!("{prefix}-layer"))
        .pin(Some(0.0), Some(TOP_BAR_H), Some(0.0), Some(0.0))
        .pt((scaled(SETTINGS_SHEET_TOP) - TOP_BAR_H).max(0.0))
        .pb(scaled(SETTINGS_SHEET_BOTTOM))
        .center()
        .transition(glass_host_transition())
        // Invisible holder: it appears at once, the card and dim inside fade themselves.
        .motion_intent(rune::MotionIntent::CUT)
        .modal(false, move |s: &mut S| on_escape(s))
        .modal_live(["top-bar"])
        .child(scrim_layer(format!("{prefix}-dim"), -TOP_BAR_H))
        .child(
            el().key(format!("{prefix}-scrim"))
                .role("none")
                .a11y_hidden()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(BG.alpha(0.01))
                .hit()
                .on_press(move |s: &mut S| on_scrim(s)),
        )
        .child({
            let _over_page = crate::GroundScope::enter(Ground::Void);
            material(body, Material::Dialog, Ground::Void)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_grows_with_the_window_and_stops_at_its_comfortable_max() {
        let small = settings_sheet_size(1280.0, 800.0);
        assert!((small.0 - SETTINGS_SHEET_W).abs() <= 0.5, "{small:?}");
        assert!(
            (small.1 - (800.0 - SETTINGS_SHEET_TOP - SETTINGS_SHEET_BOTTOM)).abs() <= 0.5,
            "{small:?}"
        );
        let big = settings_sheet_size(2560.0, 1440.0);
        assert!(
            (big.0 - SETTINGS_SHEET_W_MAX).abs() <= 0.5
                && (big.1 - SETTINGS_SHEET_H_MAX).abs() <= 0.5,
            "{big:?}"
        );
        let mut last = 0.0;
        for w in 320..=3840 {
            let (width, _) = settings_sheet_size(w as f32, 1440.0);
            assert!(width + 0.5 >= last, "the sheet narrows at {w}");
            assert!(width <= SETTINGS_SHEET_W_MAX + 0.5, "width {width} at {w}");
            last = width;
        }
    }

    #[test]
    fn sheet_fits_the_smallest_window_and_breaks_to_compact() {
        let (w, h) = settings_sheet_size(640.0, 400.0);
        assert!(w <= 640.0 - 2.0 * SETTINGS_SHEET_SIDE_COMPACT + 0.5, "{w}");
        assert!(
            h <= 400.0 - SETTINGS_SHEET_TOP - SETTINGS_SHEET_BOTTOM + 0.5,
            "{h}"
        );
        assert!(w >= 320.0, "the smallest sheet keeps a usable pane: {w}");
        assert!(settings_sheet_is_compact(w));
        assert!(!settings_sheet_is_compact(
            settings_sheet_size(1280.0, 800.0).0
        ));
    }
}
