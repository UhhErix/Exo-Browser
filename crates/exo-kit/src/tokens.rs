use rune::color::srgb_decode;
use rune::{Anim, Color, Curve, Easing, Spring, TextStyle};
use std::cell::Cell;
use std::sync::LazyLock;

static SRGB_LUT: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|i| srgb_decode(i as f32 / 255.0)));

pub const EXO_SANS_FONT: &[u8] = include_bytes!("../assets/fonts/ExoLauncherSans-Variable.ttf");
pub const EXO_MONO_FONT: &[u8] = include_bytes!("../assets/fonts/ExoLauncherMono-Variable.ttf");

pub const FONTS: &[&[u8]] = &[EXO_SANS_FONT, EXO_MONO_FONT];
pub const FONT_FAMILIES: (&str, &str) = ("Exo Launcher Sans", "Exo Launcher Mono");

thread_local! {
    static TEXT_SCALE: Cell<f32> = const { Cell::new(1.0) };
    static REDUCED_MOTION_STATE: Cell<bool> = const { Cell::new(false) };
}

pub fn set_motion_reduced(on: bool) {
    REDUCED_MOTION_STATE.with(|cell| cell.set(on));
}

pub fn motion_reduced() -> bool {
    REDUCED_MOTION_STATE.with(Cell::get)
}

fn clamp_text_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(0.75, 1.5)
    } else {
        1.0
    }
}

pub fn set_text_scale(scale: f32) {
    TEXT_SCALE.with(|cell| cell.set(clamp_text_scale(scale)));
}

pub fn text_scale() -> f32 {
    TEXT_SCALE.with(Cell::get)
}

pub fn scaled(px: f32) -> f32 {
    px * text_scale()
}

#[must_use = "the text scale holds only while the scope is alive"]
pub struct TextScaleScope {
    previous: f32,
}

impl TextScaleScope {
    pub fn enter(scale: f32) -> Self {
        Self {
            previous: TEXT_SCALE.with(|cell| cell.replace(clamp_text_scale(scale))),
        }
    }
}

impl Drop for TextScaleScope {
    fn drop(&mut self) {
        TEXT_SCALE.with(|cell| cell.set(self.previous));
    }
}

pub const ICON_STROKE_AT_16: f32 = 1.5;
pub const ICON_STROKE_AT_20: f32 = 1.75;

pub const fn icon_stroke(size: f32) -> f32 {
    let slope = (ICON_STROKE_AT_20 - ICON_STROKE_AT_16) / 4.0;
    let weight = ICON_STROKE_AT_16 + slope * (size - 16.0);
    let small_limit = size * (ICON_STROKE_AT_16 / 16.0) * 1.125;
    if weight > small_limit {
        small_limit
    } else {
        weight
    }
}

pub fn srgb(r: u8, g: u8, b: u8, a: f32) -> Color {
    let lut = &*SRGB_LUT;
    Color {
        r: lut[r as usize],
        g: lut[g as usize],
        b: lut[b as usize],
        a,
    }
}

pub fn hex(rgb: u32, a: f32) -> Color {
    srgb(
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
        a,
    )
}

pub const BG: Color = Color::BLACK;
pub const FG: Color = Color::WHITE;
pub const PRIMARY_FG: Color = Color::BLACK;
pub const TRANSPARENT: Color = Color::TRANSPARENT;

pub fn fg_secondary() -> Color {
    hex(0x8e8e96, 1.0)
}

pub fn fg_secondary_on_glass() -> Color {
    crate::glass::inactive_ink_on_glass()
}

/// Labels drawn on a glass surface at 13 logical px or smaller use weight 600.
pub fn glass_label_style(style: TextStyle) -> TextStyle {
    let logical = style.size / text_scale().max(0.01);
    if logical <= 13.01 {
        TextStyle {
            weight: 600.0,
            ..style
        }
    } else {
        style
    }
}

pub fn fg_tertiary() -> Color {
    hex(0x7f7f87, 1.0)
}

pub fn fg_quiet() -> Color {
    hex(0xd8d8d8, 1.0)
}

pub fn chip_count_on_primary() -> Color {
    hex(0x555555, 1.0)
}

pub fn window_glyph_ink() -> Color {
    FG
}

pub fn fg_on_art() -> Color {
    FG.alpha(0.72)
}

pub fn lyric_ahead() -> Color {
    FG.alpha(0.52)
}

pub fn lyric_sung() -> Color {
    FG.alpha(0.36)
}

pub fn raised() -> Color {
    BG
}

pub fn control_fill() -> Color {
    TRANSPARENT
}

pub fn control_fill_raised() -> Color {
    TRANSPARENT
}

pub fn control_hover() -> Color {
    TRANSPARENT
}

pub fn control_pressed() -> Color {
    FG.alpha(0.08)
}

pub fn segment_selected() -> Color {
    hex(0x3a3a3a, 1.0)
}

pub fn selected_pill() -> Color {
    FG
}

pub fn selected_row_fill() -> Color {
    segment_selected().alpha(0.85)
}

pub fn selected_row_hover() -> Color {
    hex(0x303030, 0.85)
}

pub(crate) fn floating_row_selection() -> (Color, Color) {
    (hex(0x616161, 0.55), hex(0x494949, 0.55))
}

pub fn segment_selected_on_glass() -> Color {
    FG.alpha(0.21)
}

pub const ON_ART_BACKDROP: f32 = 0.16;
pub const ON_ART_VEIL: f32 = 0.03;
pub const ON_ART_SELECTED_BACKDROP: f32 = 0.19;
pub const ON_ART_SELECTED_VEIL: f32 = 0.31;
pub const SMOKE_BACKDROP: f32 = 0.18;
pub const HEADER_BACKDROP: f32 = 0.18;

pub fn on_art_veil() -> Color {
    FG.alpha(ON_ART_VEIL)
}

fn veiled_art(backdrop: f32, veil: f32) -> Color {
    let a = 1.0 - backdrop * (1.0 - veil);
    let ink = srgb_decode(veil / a);
    Color {
        r: ink,
        g: ink,
        b: ink,
        a,
    }
}

pub fn on_art_fill() -> Color {
    veiled_art(ON_ART_BACKDROP, ON_ART_VEIL)
}

pub fn on_art_selected_fill() -> Color {
    veiled_art(ON_ART_SELECTED_BACKDROP, ON_ART_SELECTED_VEIL)
}

pub fn selected_dim_hover() -> Color {
    BG.alpha(0.08)
}

pub fn selected_dim_pressed() -> Color {
    BG.alpha(0.14)
}

pub fn on_art_hover() -> Color {
    FG.alpha(0.068)
}

pub fn on_art_pressed() -> Color {
    FG.alpha(0.09)
}

pub fn bar_fill() -> Color {
    FG.alpha(0.03)
}

pub fn bar_still() -> Color {
    BG
}

pub fn glass_edge() -> Color {
    FG.alpha(0.14)
}

pub fn ground_light() -> [(f32, Color); 3] {
    [
        (0.0, FG.alpha(0.20)),
        (0.42, FG.alpha(0.07)),
        (0.72, FG.alpha(0.0)),
    ]
}

pub const GROUND_LIGHT_RADIUS: [f32; 2] = [1500.0, 760.0];
pub const GROUND_LIGHT_RISE: f32 = 160.0;

pub fn smoke_tint() -> Color {
    BG.alpha(0.80)
}

pub fn smoke_still() -> Color {
    BG
}

pub fn header_still() -> Color {
    BG
}

pub fn on_art_still() -> Color {
    BG
}

pub fn header_glass_tint() -> Color {
    srgb(10, 10, 10, 0.72)
}

pub fn panel_tint() -> Color {
    FG.alpha(0.04)
}

pub fn panel_still() -> Color {
    hex(0x1c1c1c, 0.94)
}

pub fn panel_highlight() -> Color {
    FG.alpha(0.10)
}

pub fn quiet_on_glass() -> Color {
    FG.alpha(0.10)
}

/// Used by Exo Cinema (the kit is shared).
pub fn chip_on_glass() -> Color {
    FG.alpha(0.08)
}

pub fn hover_fill() -> Color {
    FG.alpha(0.08)
}

pub fn pressed_fill() -> Color {
    FG.alpha(0.12)
}

pub fn selected_fill() -> Color {
    FG.alpha(0.09)
}

pub fn selected_fill_raised() -> Color {
    FG.alpha(15.0 / 236.0)
}

pub fn placeholder_fill() -> Color {
    FG.alpha(0.06)
}

pub fn hairline() -> Color {
    FG.alpha(0.10)
}

pub fn hairline_strong() -> Color {
    FG.alpha(0.14)
}

pub fn track_fill() -> Color {
    hex(0x2a2a2e, 1.0)
}

pub fn fg_on_art_body() -> Color {
    FG.alpha(0.84)
}

pub const LEGIBLE_TEXT: f32 = 0.088;
pub const LEGIBLE_LARGE: f32 = 0.21;
pub const LEGIBLE_PANEL: f32 = 0.035;
pub const LEGIBLE_RAMP: f32 = 80.0;
pub const BAR_BACKDROP: f32 = 0.16;
pub const GLASS_BLUR: f32 = 9.5;
pub const GLASS_BLUR_ART: f32 = 19.5;
pub const GLASS_SATURATE: f32 = 1.5;
pub const AMBIENT_GROUND_CAP: f32 = 30.0;
pub const AMBIENT_FLOOR_AT: f32 = 0.70;
pub const AMBIENT_FADE_AT_MOST: f32 = 0.75;

pub fn switch_off_fill() -> Color {
    track_fill()
}

pub fn switch_off_knob() -> Color {
    FG
}

pub fn switch_on_knob() -> Color {
    BG
}

pub fn scrim_fill() -> Color {
    Color::BLACK.alpha(0.72)
}

pub fn shadow_contact() -> Color {
    Color::BLACK.alpha(0.35)
}

pub fn shadow_cover_lifted() -> Color {
    Color::BLACK.alpha(0.55)
}

pub fn cover_veil() -> Color {
    Color::BLACK.alpha(0.86)
}

pub fn scrollbar_thumb_fill() -> Color {
    FG.alpha(0.18)
}

pub fn scrollbar_thumb_hover_fill() -> Color {
    FG.alpha(0.34)
}

pub fn primary_hover_fill() -> Color {
    BG.alpha(0.10)
}

pub fn primary_press_fill() -> Color {
    BG.alpha(1.0 - PRESSED_ALPHA)
}

pub fn pressed_ink() -> Color {
    FG.alpha(PRESSED_ALPHA)
}

pub fn good() -> Color {
    hex(0x3ddc84, 1.0)
}

pub fn warn() -> Color {
    hex(0xffb224, 1.0)
}

pub fn bad() -> Color {
    hex(0xff4d4f, 1.0)
}

pub fn recording() -> Color {
    bad()
}

pub fn voice_speaking() -> Color {
    good()
}

pub fn palette_tile_fill() -> Color {
    TRANSPARENT
}
pub fn danger_hover_fill() -> Color {
    bad().alpha(0.10)
}

pub fn focus_ring_color() -> Color {
    hex(0xa9c4ff, 1.0)
}

pub fn focus_ring_contrast() -> Color {
    BG
}

pub fn art_ring() -> Color {
    FG
}

pub fn md_code_bg() -> Color {
    hex(0x1e1e1e, 1.0)
}

pub fn md_code_block_bg() -> Color {
    hex(0x131313, 1.0)
}

pub fn md_code_fg() -> Color {
    hex(0xcfcfcf, 1.0)
}

pub fn md_code_keyword() -> Color {
    FG
}

pub fn md_code_comment() -> Color {
    hex(0x808080, 1.0)
}

pub fn md_mention_bg() -> Color {
    FG.alpha(0.10)
}

pub fn md_mention_fg() -> Color {
    FG
}

pub fn md_link_fg() -> Color {
    FG
}

pub const FOCUS_RING_WIDTH: f32 = 2.0;
pub const FOCUS_RING_OFFSET: f32 = 3.0;
pub const BAR_FOCUS_RING_OFFSET: f32 = 3.0;
pub const ART_RING_WIDTH: f32 = 2.0;
pub const ART_RING_GAP: f32 = 3.0;

pub const RADIUS_PILL: f32 = 999.0;
pub const RADIUS_ART_CARD: f32 = 24.0;
pub const RADIUS_RAISED: f32 = 20.0;
pub const RADIUS_FLOAT: f32 = RADIUS_RAISED;
pub const RADIUS_TOOLTIP: f32 = 10.0;
pub const RADIUS_COVER: f32 = 8.0;
pub const RADIUS_FIELD: f32 = 12.0;
pub const RADIUS_SMALL: f32 = 8.0;
pub const RADIUS_SMALL_ART: f32 = 6.0;
pub const RADIUS_TAG: f32 = 6.0;

pub const SPACE_0: f32 = 0.0;
pub const SPACE_2: f32 = 2.0;
pub const SPACE_4: f32 = 4.0;
pub const SPACE_8: f32 = 8.0;
pub const SPACE_12: f32 = 12.0;
pub const SPACE_16: f32 = 16.0;
pub const SPACE_24: f32 = 24.0;
pub const SPACE_32: f32 = 32.0;
pub const SPACE_48: f32 = 48.0;
pub const SPACE_64: f32 = 64.0;
pub const SPACE_96: f32 = 96.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Space {
    None,
    S2,
    S4,
    S8,
    S12,
    S16,
    S24,
    S32,
    S48,
    S64,
    S96,
}

impl Space {
    pub const ALL: [Self; 11] = [
        Self::None,
        Self::S2,
        Self::S4,
        Self::S8,
        Self::S12,
        Self::S16,
        Self::S24,
        Self::S32,
        Self::S48,
        Self::S64,
        Self::S96,
    ];

    pub const INLINE: Self = Self::S8;
    pub const ACTION: Self = Self::S16;
    pub const SECTION_COMPACT: Self = Self::S32;
    pub const SECTION: Self = Self::S48;
    pub const LIST_ROW: Self = Self::None;
    pub const LIST_ROW_COMPACT: Self = Self::S4;
    pub const SHELF_TO_CONTENT: Self = Self::S16;
    pub const SPLIT: Self = Self::S48;

    pub const fn px(self) -> f32 {
        match self {
            Self::None => SPACE_0,
            Self::S2 => SPACE_2,
            Self::S4 => SPACE_4,
            Self::S8 => SPACE_8,
            Self::S12 => SPACE_12,
            Self::S16 => SPACE_16,
            Self::S24 => SPACE_24,
            Self::S32 => SPACE_32,
            Self::S48 => SPACE_48,
            Self::S64 => SPACE_64,
            Self::S96 => SPACE_96,
        }
    }
}

pub const TOP_BAR_H: f32 = 48.0;
pub const TOP_BAR_CAPSULE_H: f32 = 32.0;
pub const TOP_BAR_CAPSULE_Y: f32 = SPACE_8;
pub const TOP_BAR_X: f32 = SPACE_8;
pub const TOP_BAR_CAPSULE_GAP: f32 = SPACE_8;
pub const TOP_BAR_ROOM_INSET: f32 = TOP_BAR_H + SPACE_16;
pub const HOVER_MARK_H: f32 = 2.0;
pub const HOVER_MARK_W: f32 = 16.0;
pub const HOVER_MARK_W_ICON: f32 = 12.0;
pub const HOVER_MARK_W_ROW: f32 = 20.0;
pub const PRESSED_ALPHA: f32 = 0.72;
pub const ROOM_GUTTER: f32 = SPACE_64;
pub const ROOM_GUTTER_MIN: f32 = SPACE_24;
pub const PAGE_X: f32 = 40.0;

pub fn room_gutter(window_w: f32) -> f32 {
    if !window_w.is_finite() || window_w <= 0.0 {
        return ROOM_GUTTER;
    }
    if window_w >= 1280.0 {
        ROOM_GUTTER
    } else {
        (window_w * ROOM_GUTTER / 1280.0).clamp(ROOM_GUTTER_MIN, ROOM_GUTTER)
    }
}

pub fn page_x(window_w: f32) -> f32 {
    if !window_w.is_finite() {
        return PAGE_X;
    }
    let x = window_w.max(640.0) - 1280.0;
    let curve = 24.0 + 0.00625 * x + 0.000009765625 * x * x;
    if curve.is_finite() {
        curve.clamp(24.0, 48.0)
    } else {
        PAGE_X
    }
}

pub const PAGE_TOP: f32 = 88.0;
pub const PAGE_TITLE_TOP: f32 = TOP_BAR_ROOM_INSET + SPACE_4;
pub const PAGE_TITLE_H: f32 = 74.0;
pub const PAGE_TITLE_WIDE_FROM: f32 = 700.0;
pub const TITLE_TO_CONTENT_GAP: f32 = SPACE_24;
pub const PAGE_BOTTOM: f32 = 36.0;
pub const DOCK_CLEARANCE: f32 = SPACE_96;
pub const SECTION_GAP: f32 = SPACE_48;
pub const SECTION_GAP_COMPACT: f32 = SPACE_32;
pub const COLUMN_GAP: f32 = 56.0;
pub const SPLIT_GAP: f32 = SPACE_48;
pub const SPLIT_STACK_BELOW: f32 = 960.0;
pub const CONTROL_GAP: f32 = SPACE_8;
pub const ACTION_GAP: f32 = SPACE_16;
pub const LABEL_VALUE_GAP: f32 = 10.0;
pub const SECTION_HEAD_H: f32 = 40.0;
pub const SECTION_HEAD_PAD: f32 = SPACE_12;
pub const SECTION_HEAD_TO_ROWS: f32 = SPACE_4;
pub const SHELF_HEAD_TO_CONTENT: f32 = SPACE_16;
pub const ROW_H: f32 = 72.0;
pub const ROW_FRIEND_H: f32 = 64.0;
pub const ROW_COMPACT_H: f32 = 44.0;
pub const ROW_DENSE_H: f32 = 36.0;
pub const ROW_MIN_H: f32 = 58.0;
pub const ROW_GAP: f32 = SPACE_24;
pub const LIST_ROW_GAP: f32 = SPACE_0;
pub const PASSIVE_VALUE_GAP: f32 = 14.0;
pub const LIST_ROW_PAD_X: f32 = SPACE_12;
pub const CARD_PAD: f32 = SPACE_16;
pub const CARD_PAD_LG: f32 = SPACE_24;
pub const FIELD_PAD_X: f32 = SPACE_12;
pub const FIELD_PAD_Y: f32 = SPACE_8;
pub const INSET_X: f32 = 20.0;
pub const GAP: f32 = 10.0;
/// Used by Exo Cinema (the kit is shared), like `CHIP_MIN_W`, `PRESS_SCALE` and `TOP_TAB_H`.
pub const CHIP_PAD_X: f32 = 15.0;
pub const CHIP_MIN_W: f32 = 48.0;
pub const SETTINGS_SHEET_W: f32 = 960.0;
pub const SETTINGS_SHEET_W_MAX: f32 = 1120.0;
pub const SETTINGS_SHEET_H_MAX: f32 = 840.0;
pub const SETTINGS_SHEET_GROWTH: f32 = 0.75;
pub const SETTINGS_SHEET_COMPACT_W: f32 = 720.0;
pub const SETTINGS_HEAD_H: f32 = 40.0;
pub const SETTINGS_SIDEBAR_PAD_LEFT: f32 = 20.0;
pub const SETTINGS_SIDEBAR_PAD_RIGHT: f32 = 20.0;
pub const SETTINGS_SIDEBAR_PAD_TOP: f32 = 32.0;
pub const SETTINGS_SIDEBAR_PAD_BOTTOM: f32 = 24.0;
pub const SETTINGS_SIDEBAR_GAP: f32 = 16.0;
pub const SETTINGS_CONTROL_COL_W: f32 = 176.0;
pub const SETTINGS_SHEET_TOP: f32 = 76.0;
pub const SETTINGS_SHEET_BOTTOM: f32 = 36.0;
pub const SETTINGS_SHEET_SIDE: f32 = 60.0;
pub const SETTINGS_SHEET_SIDE_COMPACT: f32 = 24.0;
pub const SETTINGS_NAV_H: f32 = 40.0;
pub const SETTINGS_SEARCH_H: f32 = 40.0;
pub const SETTINGS_FIELD_W: f32 = 280.0;
pub const QR_TILE: f32 = 160.0;
pub const NOTICE_W: f32 = 380.0;
pub const NOTICE_SCREEN_MARGIN: f32 = 20.0;
pub const ACHIEVEMENT_POPUP_H: f32 = 72.0;
pub const ACHIEVEMENT_ICON: f32 = 40.0;
pub const ACHIEVEMENT_HOLD_SECS: f64 = 5.0;
pub const SHEET_PAD: f32 = SPACE_32;
pub const SHEET_HEAD_X: f32 = SHEET_PAD;
pub const SHEET_HEAD_TOP: f32 = SHEET_PAD;
pub const SHEET_HEAD_BOTTOM: f32 = SPACE_12;
pub const SHEET_BODY_PAD_Y: f32 = SPACE_8;
pub const DRAWER_W: f32 = 560.0;
pub const DRAWER_PANEL_W: f32 = 400.0;
pub const DRAWER_PAD: f32 = SPACE_32;
pub const DRAWER_PANEL_PAD: f32 = SPACE_24;
pub const AVATAR_DOT_CUTOUT: f32 = 2.0;
pub const KEY_SHEET_W: f32 = 480.0;
pub const SETTINGS_CONTENT_PAD_END: f32 = SPACE_48;
pub const SETTINGS_SIDEBAR_W: f32 = 264.0;
pub const SETTINGS_CONTENT_PAD_X: f32 = SPACE_48;
pub const SETTINGS_COLUMN_MAX_W: f32 = 720.0;
pub const READING_MAX_W: f32 = 840.0;
pub const CONTENT_MAX_W: f32 = 1280.0;
pub const WIDE_MAX_W: f32 = 1920.0;
pub const GAME_WIDE_SPLIT_FROM: f32 = 1600.0;
pub const MUSIC_ITEM_ART_WIDE_MAX: f32 = 480.0;
pub const MUSIC_TRACK_TWO_COL_MIN_COUNT: usize = 13;
pub const SETTINGS_ROW_H: f32 = 64.0;
pub const SETTINGS_SLIDER_W: f32 = 200.0;
pub const SLIDER_VALUE_W: f32 = 48.0;
pub const CLOSE_OPTICAL_INSET: f32 = 10.0;
pub const PAGE_SCROLL_FADE_TOP: f32 = SPACE_16;
pub const PAGE_SCROLL_FADE_BOTTOM: f32 = 28.0;

pub const CONTROL_H: f32 = 36.0;
pub const CONTROL_H_HERO: f32 = 44.0;
pub const CONTROL_H_COMPACT: f32 = 30.0;
pub const CONTROL_PAD_X: f32 = 20.0;
pub const CONTROL_PAD_X_HERO: f32 = SPACE_24;
pub const CONTROL_PAD_X_COMPACT: f32 = 13.0;
pub const CONTROL_ICON_GAP: f32 = SPACE_8;
pub const INLINE_GAP: f32 = CONTROL_ICON_GAP;
pub const PRIMARY_HERO_PAD_X: f32 = 44.0;
pub const SEGMENT_PAD: f32 = 3.0;
pub const TAB_H: f32 = 38.0;
pub const TAB_GAP: f32 = 28.0;
pub const TAG_H: f32 = 20.0;

pub const SWITCH_W: f32 = 40.0;
pub const SWITCH_H: f32 = 24.0;
pub const SWITCH_KNOB: f32 = 18.0;
pub const SWITCH_KNOB_OFF: f32 = 14.0;
pub const SWITCH_OFF_RING: f32 = 1.5;
pub const SLIDER_TRACK: f32 = 2.0;
pub const SLIDER_THUMB: f32 = 14.0;
pub const SLIDER_HIT: f32 = 24.0;
pub const PROGRESS_H: f32 = 4.0;
pub const PROGRESS_RADIUS: f32 = 2.0;

pub const ROW_PAD_Y_OPEN: f32 = 16.0;
pub const ROW_MIN_H_OPEN: f32 = 51.0;
pub const OPEN_LINE_HEIGHT: f32 = 1.35;

pub const CHANGED_DOT: f32 = 6.0;
pub const CHANGED_DOT_GAP: f32 = 7.0;
pub const CHANGED_INLINE_GAP: f32 = 12.0;

pub const STATUS_DOT: f32 = 8.0;
pub const STATUS_DOT_GAP: f32 = 10.0;

pub const SHEET_W: f32 = 560.0;

pub const MENU_ROW_H: f32 = 36.0;
pub const MENU_ROW_PAD_X: f32 = SPACE_12;
pub const MENU_ROW_GAP: f32 = 11.0;
pub const MENU_PAD: f32 = SPACE_8;
pub const TOOLTIP_H: f32 = 30.0;
pub const TOAST_H: f32 = 52.0;
pub const TOAST_PAD_X: f32 = SPACE_16;
pub const TOAST_PAD_Y: f32 = SPACE_12;
pub const PENDING_BAR_H: f32 = 52.0;
pub const PALETTE_QUERY_H: f32 = 64.0;
pub const PALETTE_FOOT_H: f32 = 44.0;
pub const PALETTE_ROW_H: f32 = 56.0;
pub const PALETTE_SECTION_H: f32 = 32.0;
pub const PALETTE_W: f32 = 608.0;
pub const PALETTE_W_MAX: f32 = 752.0;
pub const PALETTE_GROWTH: f32 = 0.44;
pub const PALETTE_MAX_H_MAX: f32 = 672.0;
pub const PALETTE_TOP_GAP: f32 = 28.0;
pub const PALETTE_TILE: f32 = 40.0;
pub const PALETTE_COVER_W: f32 = 26.0;
pub const PALETTE_COVER_H: f32 = 40.0;
pub const RADIUS_PALETTE_TILE: f32 = RADIUS_TAG;
pub const DIALOG_MAX_W: f32 = 400.0;
pub const UPDATE_SHEET_W: f32 = 420.0;

pub const COVER_RATIO: f32 = 1.5;
pub const GRID_GAP_X: f32 = 18.0;

pub const SCROLLBAR_W: f32 = 4.0;
pub const SCROLLBAR_HOVER_W: f32 = 6.0;
pub const SCROLLBAR_MIN_THUMB: f32 = 28.0;

pub const EXO_MAX_BACKDROP_BLURS: usize = 16;
pub const PRESS_SCALE: f32 = 1.0;
pub const DISABLED_ALPHA: f32 = 0.4;

pub const EASE_STANDARD: Easing = Easing::cubic(0.2, 0.0, 0.0, 1.0);

pub const MOTION_FAST: Spring = Spring::new(0.14, 0.0);
pub const MOTION_POPOVER: Spring = MOTION_FAST;
pub const MOTION_STANDARD: Spring = Spring::new(0.22, 0.0);
pub const MOTION_SHEET: Spring = MOTION_STANDARD;
pub const MOTION_FLIGHT: Spring = Spring::new(0.26, 0.0);
pub const MOTION_REDUCED: Spring = Spring::new(0.10, 0.0);

pub const ANIM_FAST: Anim = Curve::tween_proportional(MOTION_FAST.duration, EASE_STANDARD);
pub const ANIM_POPOVER: Anim = ANIM_FAST;
pub const ANIM_STANDARD: Anim = Curve::tween_proportional(MOTION_STANDARD.duration, EASE_STANDARD);
pub const ANIM_SHEET: Anim = ANIM_STANDARD;
pub const ANIM_REDUCED: Anim =
    Curve::tween_proportional(MOTION_REDUCED.duration, Easing::EASE_IN_OUT);

pub const OVERLAY_EXIT: std::time::Duration = std::time::Duration::from_millis(100);
pub const OVERLAY_SETTLE: std::time::Duration = std::time::Duration::from_millis(200);
pub(crate) const HELP_DELAY: f64 = 0.45;
pub(crate) const HELP_SKIP_DELAY: f64 = 0.4;
pub(crate) const ANSWER_SHAKE: &[rune::Beat] = &[
    rune::Beat::new(0.0),
    rune::Beat::new(0.07).translate(-4.0, 0.0),
    rune::Beat::new(0.14).translate(4.0, 0.0),
    rune::Beat::new(0.21).translate(-2.0, 0.0),
    rune::Beat::new(0.28),
];

pub mod intro_score;

pub const MOTION_IN: Spring = MOTION_STANDARD;
pub const MOTION_OUT: Spring = MOTION_FAST;
pub const ACTIVITY_PERIOD: f32 = 1.2;
/// Busy marks step at a set rate, not on every display frame: a spinner drawn at a 540 Hz
/// display's rate kept a quarter of a core busy. At its size 60 steps a second turn smoothly; a
/// bar moving across gets more.
pub(crate) const SPINNER_ROTATION: rune::LoopSpec =
    rune::LoopSpec::rotation(ACTIVITY_PERIOD as f64).fps(60.0);
pub(crate) const PROGRESS_SLIDE: rune::LoopSpec =
    rune::LoopSpec::slide(ACTIVITY_PERIOD as f64, [-1.0, 0.0], [3.4, 0.0]).fps(120.0);

pub fn swap_transition(offset_y: f32) -> rune::Transition {
    let mut t = if offset_y != 0.0 {
        rune::Transition::offset(0.0, offset_y).combined(rune::Transition::opacity())
    } else {
        rune::Transition::opacity()
    }
    .springs(rune::SpringPair::new(MOTION_STANDARD, MOTION_FAST));
    t.insertion.opacity_window = (0.45, 1.0);
    t.removal.opacity_window = (0.30, 1.0);
    t
}

pub fn swap_pane(node: rune::El, offset_y: f32, reduced: bool) -> rune::El {
    if reduced {
        node.transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT)
    } else {
        node.transition(swap_transition(offset_y))
    }
}

pub const OT_UI: &str = "'calt' 1, 'ss01' 1, 'cv06' 1, 'cv09' 1, 'cv13' 1";
pub const OT_TABULAR: &str = "'tnum' 1, 'calt' 1, 'ss01' 1, 'cv06' 1, 'cv09' 1, 'cv13' 1, 'cv15' 1";
pub const OT_MONO: &str = "'zero' 1";

fn sans(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(scaled(size), weight).features(OT_UI)
}

fn tracked_sans(size: f32, weight: f32, em: f32) -> TextStyle {
    let style = sans(size, weight);
    style.tracking(em * style.size)
}

pub fn type_display() -> TextStyle {
    tracked_sans(76.0, 700.0, -0.03).lh(scaled(74.0))
}

pub fn type_home_title(window_w: f32) -> TextStyle {
    let w = if window_w.is_finite() && window_w > 0.0 {
        window_w
    } else {
        1920.0
    };
    let s = tracked_sans((w * 76.0 / 1920.0).clamp(40.0, 76.0), 700.0, -0.03);
    s.lh(s.size)
}

pub fn type_verse(width: f32, height: f32) -> TextStyle {
    let size = (width / 39.0).min(height / 21.0).clamp(24.0, 52.0);
    tracked_sans(size, 640.0, -0.03).lh(scaled((size * 1.13).ceil()))
}

pub fn type_hero_title() -> TextStyle {
    tracked_sans(48.0, 700.0, -0.025).lh(scaled(52.0))
}

pub fn type_page_title() -> TextStyle {
    tracked_sans(32.0, 620.0, -0.025).lh(scaled(36.0))
}

pub fn type_page_title_compact() -> TextStyle {
    tracked_sans(22.0, 600.0, -0.02)
}

pub fn type_palette_query() -> TextStyle {
    tracked_sans(20.0, 500.0, -0.01).lh(scaled(28.0))
}

pub fn type_title() -> TextStyle {
    tracked_sans(20.0, 580.0, -0.015).lh(scaled(26.0))
}

pub fn type_dialog_title() -> TextStyle {
    type_title()
}

pub fn type_panel_title() -> TextStyle {
    tracked_sans(16.0, 570.0, -0.01)
}

pub fn type_section() -> TextStyle {
    sans(13.0, 500.0).lh(scaled(16.0))
}

pub fn type_row_title() -> TextStyle {
    sans(15.0, 500.0).lh(scaled(20.0))
}

pub fn type_body() -> TextStyle {
    sans(14.0, 400.0).lh(scaled(20.0))
}

pub fn type_body_on_art() -> TextStyle {
    sans(14.0, 500.0)
}

pub fn type_control() -> TextStyle {
    sans(14.0, 550.0).lh(scaled(20.0))
}

pub fn type_control_hero() -> TextStyle {
    sans(15.0, 600.0).lh(scaled(20.0))
}

pub fn type_menu() -> TextStyle {
    sans(14.0, 500.0).lh(scaled(20.0))
}

pub fn type_label() -> TextStyle {
    sans(13.0, 500.0).lh(scaled(16.0))
}

pub fn type_caption() -> TextStyle {
    sans(12.0, 500.0).lh(scaled(16.0))
}

pub fn type_detail() -> TextStyle {
    sans(13.0, 400.0)
}

pub fn type_tag() -> TextStyle {
    sans(12.0, 600.0)
}

pub fn type_count() -> TextStyle {
    sans(12.0, 700.0)
}

pub fn type_tooltip() -> TextStyle {
    sans(12.0, 500.0)
}

pub fn type_mono() -> TextStyle {
    TextStyle::new(scaled(13.0), 400.0)
        .lh(scaled(18.0))
        .mono()
        .features(OT_MONO)
}

pub fn type_tabular(style: TextStyle) -> TextStyle {
    style.features(OT_TABULAR)
}

pub fn app_icon_fill() -> Color {
    BG
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::color::srgb_encode;

    #[test]
    fn page_gutter_follows_the_window_and_lands_on_the_three_numbers() {
        for (w, want) in [
            (640.0, 24.0),
            (1280.0, 24.0),
            (1920.0, 32.0),
            (2560.0, 48.0),
            (3440.0, 48.0),
            (3840.0, 48.0),
        ] {
            assert!(
                (page_x(w) - want).abs() <= 0.5,
                "page_x({w}) = {}",
                page_x(w)
            );
        }
        let mut last = 0.0;
        for w in (400..=3840).step_by(40) {
            let gutter = page_x(w as f32);
            assert!(gutter + 0.01 >= last, "the gutter shrinks at {w}");
            last = gutter;
        }
    }

    #[test]
    fn embedded_fonts_resolve_regular_italic_weights_and_mono() {
        let _guard = rune::text::with_fonts(FONTS, FONT_FAMILIES);
        let (reg_adv, _, reg_mono) = rune::text::ascii_metrics(TextStyle::new(14.0, 400.0))
            .expect("Exo Launcher Sans regular");
        assert!(!reg_mono);
        let narrow = reg_adv[(b'i' - 32) as usize];
        let wide = reg_adv[(b'W' - 32) as usize];
        assert!((wide - narrow).abs() > 1.0);
        let (mono_adv, _, is_mono) = rune::text::ascii_metrics(TextStyle::new(14.0, 400.0).mono())
            .expect("Exo Launcher Mono");
        assert!(is_mono);
        assert!((mono_adv[(b'i' - 32) as usize] - mono_adv[(b'W' - 32) as usize]).abs() < 0.05);
        let bold = rune::text::primary_extents(TextStyle::new(14.0, 700.0)).expect("weight 700");
        assert!(bold.0 > 0.0);
    }

    #[test]
    fn colour_tokens_are_the_stage_values() {
        let enc = |c: Color| [c.r, c.g, c.b].map(|v| (srgb_encode(v) * 255.0).round() as u8);
        assert_eq!(enc(BG), [0, 0, 0]);
        assert_eq!(enc(raised()), [0; 3]);
        assert_eq!(control_fill().a, 0.0);
        assert_eq!(control_fill_raised().a, 0.0);
        assert_eq!(enc(segment_selected()), [0x3a; 3]);
        assert_eq!(selected_pill(), FG);
        assert_eq!(enc(fg_secondary()), [0x8e, 0x8e, 0x96]);
        assert_eq!(enc(fg_tertiary()), [0x7f, 0x7f, 0x87]);
        assert_eq!(enc(track_fill()), [0x2a, 0x2a, 0x2e]);
        assert_eq!(enc(good()), [0x3d, 0xdc, 0x84]);
        assert_eq!(enc(warn()), [0xff, 0xb2, 0x24]);
        assert_eq!(enc(bad()), [0xff, 0x4d, 0x4f]);
        assert_eq!(hairline().a, 0.10);
        assert_eq!(hairline_strong().a, 0.14);
        assert_eq!(scrim_fill().a, 0.72);
        assert_eq!(smoke_tint().a, 0.80);
        assert_eq!(bar_fill().a, 0.03);
        assert_eq!(glass_edge().a, 0.14);
        assert_eq!(ground_light()[0].1.a, 0.20);
        assert_eq!(ground_light()[2], (0.72, FG.alpha(0.0)));
        assert_eq!(PRIMARY_FG, Color::BLACK);
        assert_eq!(BG.a, 1.0);
        assert!(hover_fill().a < selected_fill().a);
        assert!(control_hover().a < control_pressed().a);
        assert_eq!(enc(raised()), [0; 3]);
        assert_eq!(control_fill().a, 0.0);
        assert_eq!(enc(fg_secondary()), [0x8e, 0x8e, 0x96]);
        assert_eq!(FOCUS_RING_OFFSET, 3.0);
        let lum = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        for ink in [fg_secondary(), fg_tertiary()] {
            assert!((lum(ink) + 0.05) / (lum(BG) + 0.05) >= 4.5);
        }
        assert!(on_art_hover().a < on_art_pressed().a);
    }

    #[test]
    fn room_gutter_is_sixty_four_from_1280_and_clamps_monotonically() {
        assert_eq!(room_gutter(1280.0), 64.0);
        assert_eq!(room_gutter(1920.0), 64.0);
        assert_eq!(room_gutter(2560.0), 64.0);
        assert_eq!(room_gutter(f32::NAN), 64.0);
        assert_eq!(room_gutter(480.0), 24.0);
        assert_eq!(room_gutter(800.0), 40.0);
        let mut last = 0.0;
        for w in (320..=3840).step_by(40) {
            let g = room_gutter(w as f32);
            assert!(g + 0.001 >= last, "room_gutter shrank at {w}");
            assert!((ROOM_GUTTER_MIN..=ROOM_GUTTER).contains(&g));
            last = g;
        }
    }

    #[test]
    fn type_tabular_enables_tnum_feature() {
        let styled = type_tabular(type_body());
        assert_eq!(styled.features, OT_TABULAR);
        assert!(styled.features.contains("'tnum' 1"));
    }

    #[test]
    fn srgb_lut_matches_srgb_decode_bit_for_bit() {
        for v in 0u8..=255 {
            let c = srgb(v, v, v, 0.5);
            let want = srgb_decode(f32::from(v) / 255.0);
            assert_eq!(c.r.to_bits(), want.to_bits(), "channel at {v}");
            assert_eq!(c.g.to_bits(), want.to_bits());
            assert_eq!(c.b.to_bits(), want.to_bits());
            assert_eq!(c.a.to_bits(), 0.5_f32.to_bits());
        }
    }

    #[test]
    fn on_art_fill_is_the_veil_over_the_darkened_backdrop() {
        let art = on_art_fill();
        let white_part = art.a * srgb_encode(art.r);
        assert!((white_part - ON_ART_VEIL).abs() < 1e-4);
        assert!((art.a - (1.0 - ON_ART_BACKDROP * (1.0 - ON_ART_VEIL))).abs() < 1e-6);
    }

    #[test]
    fn type_scale_matches_the_design() {
        let cases = [
            (type_display(), 76.0, 700.0),
            (type_hero_title(), 48.0, 700.0),
            (type_home_title(1920.0), 76.0, 700.0),
            (type_page_title(), 32.0, 620.0),
            (type_page_title_compact(), 22.0, 600.0),
            (type_title(), 20.0, 580.0),
            (type_label(), 13.0, 500.0),
            (type_caption(), 12.0, 500.0),
            (type_section(), 13.0, 500.0),
            (type_row_title(), 15.0, 500.0),
            (type_body(), 14.0, 400.0),
            (type_detail(), 13.0, 400.0),
            (type_control(), 14.0, 550.0),
            (type_control_hero(), 15.0, 600.0),
            (type_panel_title(), 16.0, 570.0),
        ];
        for (style, size, weight) in cases {
            assert_eq!((style.size, style.weight), (size, weight));
            assert!(style.size >= 12.0, "nothing under 12 px");
        }
        assert!((type_display().tracking - 76.0 * -0.03).abs() < 1e-4);
        assert_eq!(type_display().line_height, 74.0);
        assert_eq!(type_hero_title().line_height, 52.0);
        assert_eq!(type_page_title().line_height, 36.0);
        assert_eq!(type_title().line_height, 26.0);
        assert_eq!(type_row_title().line_height, 20.0);
        assert_eq!(type_body().line_height, 20.0);
        assert_eq!(type_control().line_height, 20.0);
        assert_eq!(type_control_hero().line_height, 20.0);
        assert_eq!(type_label().line_height, 16.0);
        assert_eq!(type_caption().line_height, 16.0);
        for style in [
            type_label(),
            type_tag(),
            type_count(),
            type_tooltip(),
            type_mono(),
        ] {
            assert!(style.size >= 12.0);
        }
    }

    #[test]
    fn title_tracking_follows_the_scaled_font_size() {
        for scale in [0.75, 0.9, 1.0, 1.14, 1.5] {
            let _scope = TextScaleScope::enter(scale);
            for (style, em) in [
                (type_display(), -0.03),
                (type_home_title(640.0), -0.03),
                (type_home_title(1440.0), -0.03),
                (type_home_title(3440.0), -0.03),
                (type_verse(1280.0, 720.0), -0.03),
                (type_hero_title(), -0.025),
                (type_page_title(), -0.025),
                (type_page_title_compact(), -0.02),
                (type_palette_query(), -0.01),
                (type_title(), -0.015),
                (type_panel_title(), -0.01),
                (type_body(), 0.0),
            ] {
                assert_eq!(style.tracking.to_bits(), (em * style.size).to_bits());
                assert_eq!(style.features, OT_UI);
            }
        }
    }

    #[test]
    fn nested_text_scale_scopes_restore() {
        let _reset_app = TextScaleScope::enter(1.0);

        {
            let _app = TextScaleScope::enter(1.14);
            assert!((text_scale() - 1.14).abs() < 1e-6);
            assert!((type_body().size - 14.0 * 1.14).abs() < 1e-4);

            {
                let _pinned = TextScaleScope::enter(1.0);
                assert_eq!(text_scale(), 1.0);
                assert_eq!(scaled(48.0), 48.0);
                assert_eq!(type_body().size, 14.0);
                assert_eq!(type_control().size, 14.0);
                assert_eq!(scaled(48.0), 48.0);
            }
            assert!((text_scale() - 1.14).abs() < 1e-6);
        }
        assert_eq!(text_scale(), 1.0);

        let _nan_app = TextScaleScope::enter(f32::NAN);
        assert_eq!(text_scale(), 1.0);
    }

    #[test]
    fn motion_tokens_obey_300ms_cap_and_zero_bounce() {
        assert_eq!(MOTION_FAST, Spring::new(0.14, 0.0));
        assert_eq!(MOTION_STANDARD, Spring::new(0.22, 0.0));
        assert_eq!(MOTION_SHEET, Spring::new(0.22, 0.0));
        assert_eq!(MOTION_FLIGHT, Spring::new(0.26, 0.0));
        assert_eq!(MOTION_REDUCED, Spring::new(0.10, 0.0));
        for spring in [
            MOTION_FAST,
            MOTION_POPOVER,
            MOTION_STANDARD,
            MOTION_SHEET,
            MOTION_FLIGHT,
            MOTION_REDUCED,
            MOTION_IN,
            MOTION_OUT,
        ] {
            assert_eq!(spring.bounce, 0.0);
            assert!(
                spring.duration <= 0.30,
                "motion token exceeds 300ms cap: {spring:?}"
            );
        }
        for anim in [ANIM_FAST, ANIM_STANDARD, ANIM_SHEET, ANIM_REDUCED] {
            assert!(anim.curve.logical_duration() <= 0.30);
        }
    }

    #[test]
    fn icon_stroke_is_a_kit_parameter() {
        assert_eq!(icon_stroke(16.0), 1.5);
        assert_eq!(icon_stroke(20.0), 1.75);
        assert_eq!(icon_stroke(12.0), 1.25);
        assert_eq!(icon_stroke(14.0), 1.375);
        assert_eq!(icon_stroke(24.0), 2.0);
        assert_eq!(icon_stroke(32.0), 2.5);
        assert_eq!(icon_stroke(48.0), 3.5);
        assert_eq!(icon_stroke(18.0), 1.625);
    }

    #[test]
    fn spacing_scale_and_relationships_are_monotonic_and_unified() {
        let px_values: Vec<f32> = Space::ALL.iter().map(|s| s.px()).collect();
        assert_eq!(
            px_values,
            vec![0.0, 2.0, 4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 64.0, 96.0]
        );
        for pair in px_values.windows(2) {
            assert!(
                pair[0] < pair[1],
                "spacing scale must be strictly increasing"
            );
        }
        assert_eq!(TOP_BAR_ROOM_INSET, 64.0);
        assert_eq!(PAGE_TITLE_TOP, 68.0);
        assert_eq!(TITLE_TO_CONTENT_GAP, 24.0);
        assert_eq!(SECTION_GAP, SPACE_48);
        assert_eq!(SECTION_GAP_COMPACT, 32.0);
        assert_eq!(SECTION_HEAD_PAD, 12.0);
        assert_eq!(SECTION_HEAD_TO_ROWS, 4.0);
        assert_eq!(SHELF_HEAD_TO_CONTENT, 16.0);
        assert_eq!(ROW_GAP, 24.0);
        assert_eq!(LIST_ROW_GAP, 0.0);
        assert_eq!(INLINE_GAP, 8.0);
        assert_eq!(CONTROL_ICON_GAP, INLINE_GAP);
        assert_eq!(CONTROL_GAP, 8.0);
        assert_eq!(ACTION_GAP, 16.0);
        assert_eq!(CARD_PAD, 16.0);
        assert_eq!(CARD_PAD_LG, 24.0);
        assert_eq!(SHEET_PAD, 32.0);
        assert_eq!(DRAWER_PAD, 32.0);
        assert_eq!(DRAWER_PANEL_PAD, 24.0);
        assert_eq!(MENU_PAD, 8.0);
        assert_eq!(FIELD_PAD_X, 12.0);
        assert_eq!(FIELD_PAD_Y, 8.0);
        assert_eq!(PAGE_BOTTOM, 36.0);
        assert_eq!(DOCK_CLEARANCE, 96.0);
        assert_eq!(ROOM_GUTTER, 64.0);
        assert_eq!(ROOM_GUTTER_MIN, 24.0);
        assert_eq!(SPLIT_STACK_BELOW, 960.0);
        assert_eq!(SPLIT_GAP, 48.0);
        assert_eq!(READING_MAX_W, 840.0);
        assert_eq!(CONTENT_MAX_W, 1280.0);
        assert_eq!(WIDE_MAX_W, 1920.0);
        assert_eq!(Space::INLINE.px(), INLINE_GAP);
        assert_eq!(Space::ACTION.px(), ACTION_GAP);
        assert_eq!(Space::SECTION_COMPACT.px(), SECTION_GAP_COMPACT);
        assert_eq!(Space::LIST_ROW.px(), LIST_ROW_GAP);
        assert_eq!(Space::SHELF_TO_CONTENT.px(), SHELF_HEAD_TO_CONTENT);
        assert_eq!(Space::SPLIT.px(), SPLIT_GAP);
    }

    proptest::proptest! {
        #[test]
        fn prop_page_x_is_monotone_and_bounded(w1 in 100.0f32..3840.0, dw in 0.0f32..1920.0) {
            let g1 = page_x(w1);
            let g2 = page_x(w1 + dw);
            proptest::prop_assert!(g1.is_finite() && g2.is_finite());
            proptest::prop_assert!((ROOM_GUTTER_MIN..=ROOM_GUTTER).contains(&g1));
            proptest::prop_assert!(g2 + 1e-4 >= g1);
        }

        #[test]
        fn prop_floating_ink_preserves_three_tier_contrast_hierarchy(lum in 0.0f32..0.25) {
            let primary = crate::glass::floating_ink(FG);
            let secondary = crate::glass::floating_ink(fg_secondary());
            let tertiary = crate::glass::floating_ink(fg_tertiary());
            let inactive = crate::glass::inactive_ink_on_glass_for(lum);
            proptest::prop_assert!(primary.a >= secondary.a && secondary.a >= tertiary.a);
            proptest::prop_assert!(inactive.a.is_finite() && inactive.a > 0.0 && inactive.a <= 1.0);
        }
    }
}
