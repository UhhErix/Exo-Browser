#[allow(unused_imports)]
use crate::PixelsExt;
use crate::art::{ArtGrid, art_grid, art_tone, shade_for};
use crate::tokens::*;
use rune::color::{srgb_decode, srgb_encode};
use rune::{Color, El, HelpLook, Pixels, Shadow, SurfaceFit, Transition, el};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::OnceLock;

const WASH_CACHE_CAP: usize = 64;
const WASH_MAX_DIM: usize = 96;
const WASH_BLUR_RADIUS: usize = 6;

fn box_blur_h(src: &[[f32; 3]], dst: &mut [[f32; 3]], w: usize, h: usize, r: usize) {
    let inv_denom = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = y * w;
        let mut sum = [0.0f32; 3];
        for dx in -(r as isize)..=(r as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            let p = src[row + sx];
            sum[0] += p[0];
            sum[1] += p[1];
            sum[2] += p[2];
        }
        for x in 0..w {
            dst[row + x] = [sum[0] * inv_denom, sum[1] * inv_denom, sum[2] * inv_denom];
            let sub_x = (x as isize - r as isize).clamp(0, (w - 1) as isize) as usize;
            let add_x = (x as isize + r as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let p_sub = src[row + sub_x];
            let p_add = src[row + add_x];
            sum[0] += p_add[0] - p_sub[0];
            sum[1] += p_add[1] - p_sub[1];
            sum[2] += p_add[2] - p_sub[2];
        }
    }
}

fn box_blur_v(src: &[[f32; 3]], dst: &mut [[f32; 3]], w: usize, h: usize, r: usize) {
    let inv_denom = 1.0 / (2 * r + 1) as f32;
    for x in 0..w {
        let mut sum = [0.0f32; 3];
        for dy in -(r as isize)..=(r as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            let p = src[sy * w + x];
            sum[0] += p[0];
            sum[1] += p[1];
            sum[2] += p[2];
        }
        for y in 0..h {
            dst[y * w + x] = [sum[0] * inv_denom, sum[1] * inv_denom, sum[2] * inv_denom];
            let sub_y = (y as isize - r as isize).clamp(0, (h - 1) as isize) as usize;
            let add_y = (y as isize + r as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let p_sub = src[sub_y * w + x];
            let p_add = src[add_y * w + x];
            sum[0] += p_add[0] - p_sub[0];
            sum[1] += p_add[1] - p_sub[1];
            sum[2] += p_add[2] - p_sub[2];
        }
    }
}

pub fn blurred_wash_pixels(art: &Pixels, saturate: f32) -> Pixels {
    blurred_haze_pixels(art, saturate, 1.0, 0.0, 0.0, 0.0)
}

fn blurred_haze_pixels(
    art: &Pixels,
    saturate: f32,
    alpha: f32,
    left_frac: f32,
    top_frac: f32,
    bottom_frac: f32,
) -> Pixels {
    let sat = if saturate.is_finite() {
        saturate.clamp(0.0, 3.0)
    } else {
        1.0
    };
    let a_q = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    let l_q = (left_frac.clamp(0.0, 1.0) * 255.0).round() as u8;
    let t_q = (top_frac.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b_q = (bottom_frac.clamp(0.0, 1.0) * 255.0).round() as u8;
    let key = (art.signature(), sat.to_bits(), [a_q, l_q, t_q, b_q]);
    type WashKey = ((u64, u64), u32, [u8; 4]);
    thread_local! {
        static WASH_LRU: RefCell<VecDeque<(WashKey, Pixels)>> =
            const { RefCell::new(VecDeque::new()) };
    }
    if let Some(hit) = WASH_LRU.with(|cache| {
        let mut c = cache.borrow_mut();
        let pos = c.iter().position(|(k, _)| *k == key)?;
        let entry = c.remove(pos)?;
        let out = entry.1.clone();
        c.push_back(entry);
        Some(out)
    }) {
        return hit;
    }

    let (sw_u32, sh_u32, rgba) = art.to_rgba8();
    let (sw, sh) = (sw_u32 as usize, sh_u32 as usize);
    let Some(needed) = sw.checked_mul(sh).and_then(|n| n.checked_mul(4)) else {
        return art.clone();
    };
    if sw == 0 || sh == 0 || rgba.len() < needed {
        return art.clone();
    }

    let aspect = (sw as f32 / sh as f32).clamp(0.25, 4.0);
    let (dw, dh) = if aspect >= 1.0 {
        let w = WASH_MAX_DIM.min(sw).max(4);
        let h = ((w as f32 / aspect).round() as usize)
            .clamp(4, WASH_MAX_DIM)
            .min(sh)
            .max(4);
        (w, h)
    } else {
        let h = WASH_MAX_DIM.min(sh).max(4);
        let w = ((h as f32 * aspect).round() as usize)
            .clamp(4, WASH_MAX_DIM)
            .min(sw)
            .max(4);
        (w, h)
    };

    const INV_255: f32 = 1.0 / 255.0;
    let mut sums = vec![[0.0f32; 4]; dw * dh];
    let step_x = (sw / (dw * 2)).max(1);
    let step_y = (sh / (dh * 2)).max(1);
    let dx_map: Vec<(usize, usize)> = (0..sw)
        .step_by(step_x)
        .map(|sx| (sx, sx * dw / sw))
        .collect();
    for sy in (0..sh).step_by(step_y) {
        let dy = sy * dh / sh;
        let srow = sy * sw;
        let drow = dy * dw;
        for &(sx, dx) in &dx_map {
            let px = &rgba[(srow + sx) * 4..][..4];
            let cell = &mut sums[drow + dx];
            if px[3] == 255 {
                cell[0] += f32::from(px[0]);
                cell[1] += f32::from(px[1]);
                cell[2] += f32::from(px[2]);
            } else {
                let a = f32::from(px[3]) * INV_255;
                cell[0] += f32::from(px[0]) * a;
                cell[1] += f32::from(px[1]) * a;
                cell[2] += f32::from(px[2]) * a;
            }
            cell[3] += 1.0;
        }
    }

    let mut buf: Vec<[f32; 3]> = sums
        .into_iter()
        .map(|c| {
            if c[3] > 0.0 {
                [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
            } else {
                [0.0; 3]
            }
        })
        .collect();
    let mut tmp = vec![[0.0f32; 3]; dw * dh];
    let rx = WASH_BLUR_RADIUS.min(dw.saturating_sub(1).max(1));
    let ry = WASH_BLUR_RADIUS.min(dh.saturating_sub(1).max(1));
    for _ in 0..3 {
        box_blur_h(&buf, &mut tmp, dw, dh, rx);
        box_blur_v(&tmp, &mut buf, dw, dh, ry);
    }

    let base_a = f32::from(a_q) / 255.0;
    let lf = f32::from(l_q) / 255.0;
    let tf = f32::from(t_q) / 255.0;
    let bf = f32::from(b_q) / 255.0;
    let mut out = Vec::with_capacity(dw * dh * 4);
    for y in 0..dh {
        let v = (y as f32 + 0.5) / dh as f32;
        let top_k = if tf > 0.0 {
            (v / tf).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let bot_k = if bf > 0.0 {
            ((1.0 - v) / bf).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let row_k = base_a * top_k * bot_k;
        for x in 0..dw {
            let [r, g, b] = buf[y * dw + x];
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let sr = (luma + (r - luma) * sat).clamp(0.0, 255.0).round() as u8;
            let sg = (luma + (g - luma) * sat).clamp(0.0, 255.0).round() as u8;
            let sb = (luma + (b - luma) * sat).clamp(0.0, 255.0).round() as u8;
            let u = (x as f32 + 0.5) / dw as f32;
            let left_k = if lf > 0.0 {
                (u / lf).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let px_a = (row_k * left_k * 255.0).clamp(0.0, 255.0).round() as u8;
            out.extend_from_slice(&[sr, sg, sb, px_a]);
        }
    }

    let pixels = Pixels::new();
    pixels.set(dw as u32, dh as u32, out);
    WASH_LRU.with(|cache| {
        let mut c = cache.borrow_mut();
        while c.len() >= WASH_CACHE_CAP {
            c.pop_front();
        }
        c.push_back((key, pixels.clone()));
    });
    pixels
}

fn ign(x: f32, y: f32) -> f32 {
    let dot = x * 0.067_110_56 + y * 0.005_837_15;
    (52.982_918 * dot.fract()).fract()
}

pub fn ground_light_pixels() -> &'static Pixels {
    static TEX: OnceLock<Pixels> = OnceLock::new();
    TEX.get_or_init(|| {
        const TEX_W: u32 = 540;
        const TEX_H: u32 = 100;
        const LOGICAL_W: f32 = 2160.0;
        const LOGICAL_H: f32 = 400.0;
        let stops = ground_light();
        let (s0, s1, s2) = (stops[0], stops[1], stops[2]);
        let [rx, ry] = GROUND_LIGHT_RADIUS;
        let mut rgba = Vec::with_capacity((TEX_W * TEX_H * 4) as usize);
        for py in 0..TEX_H {
            let ly = (py as f32 + 0.5) / TEX_H as f32 * LOGICAL_H;
            let dy = (ly + GROUND_LIGHT_RISE) / ry;
            for px in 0..TEX_W {
                let lx = ((px as f32 + 0.5) / TEX_W as f32 - 0.5) * LOGICAL_W;
                let dx = lx / rx;
                let t = (dx * dx + dy * dy).sqrt();
                let a = if t >= s2.0 {
                    0.0
                } else if t <= s1.0 {
                    let k = ((t - s0.0) / (s1.0 - s0.0)).clamp(0.0, 1.0);
                    s0.1.a + (s1.1.a - s0.1.a) * k
                } else {
                    let k = ((t - s1.0) / (s2.0 - s1.0)).clamp(0.0, 1.0);
                    let s = k * k * (3.0 - 2.0 * k);
                    s1.1.a + (s2.1.a - s1.1.a) * s
                };
                let alpha_u8 = if a <= 0.0002 {
                    0u8
                } else {
                    let tri =
                        ign(px as f32, py as f32) + ign(px as f32 + 17.0, py as f32 + 59.0) - 1.0;
                    (a * 255.0 + tri * 0.5).clamp(0.0, 255.0).round() as u8
                };
                rgba.extend_from_slice(&[255, 255, 255, alpha_u8]);
            }
        }
        let pixels = Pixels::new();
        pixels.set(TEX_W, TEX_H, rgba);
        pixels
    })
}

pub fn ground_light_el() -> El {
    rune::row()
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .w_full()
        .min_w(0.0)
        .h(400.0)
        .justify_center()
        .clip_rounded(0.0)
        .inert()
        .a11y_hidden()
        .child(
            el().w_full()
                .max_w(2160.0)
                .min_w(0.0)
                .h(400.0)
                .pixels_fit(ground_light_pixels(), SurfaceFit::Fill),
        )
}

thread_local! {
    static GROUND: std::cell::Cell<Ground> = const { std::cell::Cell::new(Ground::Void) };
}

#[must_use = "the ground holds only while the scope is alive"]
pub struct GroundScope {
    previous: Ground,
}

impl GroundScope {
    pub fn enter(ground: Ground) -> Self {
        Self {
            previous: GROUND.with(|g| g.replace(ground)),
        }
    }
}

impl Drop for GroundScope {
    fn drop(&mut self) {
        GROUND.with(|g| g.set(self.previous));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ground {
    Void,
    Raised,
    Art,
    Glass,
}

impl Ground {
    pub fn current() -> Self {
        GROUND.with(std::cell::Cell::get)
    }

    pub const fn from_media(over_art: bool) -> Self {
        if over_art { Self::Art } else { Self::Void }
    }

    pub const fn is_art(self) -> bool {
        matches!(self, Self::Art)
    }

    pub fn control_fill(self) -> Color {
        match self {
            Self::Void => control_fill(),
            Self::Raised => control_fill_raised(),
            Self::Art => on_art_fill(),
            Self::Glass => quiet_on_glass(),
        }
    }

    pub fn control_hover(self) -> Color {
        match self {
            Self::Art => on_art_hover(),
            Self::Glass => FG.alpha(0.05),
            _ => control_hover(),
        }
    }

    pub fn control_pressed(self) -> Color {
        match self {
            Self::Art => on_art_pressed(),
            Self::Glass => FG.alpha(0.09),
            _ => control_pressed(),
        }
    }

    pub fn selected_fill(self) -> Color {
        match self {
            Self::Void | Self::Raised => segment_selected(),
            Self::Art => on_art_selected_fill(),
            Self::Glass => segment_selected_on_glass(),
        }
    }

    pub fn selected_hover(self) -> Color {
        match self {
            Self::Void | Self::Raised => hover_fill(),
            Self::Art | Self::Glass => selected_dim_hover(),
        }
    }

    pub fn selected_pressed(self) -> Color {
        match self {
            Self::Void | Self::Raised => pressed_fill(),
            Self::Art | Self::Glass => selected_dim_pressed(),
        }
    }

    pub fn detail_ink(self) -> Color {
        match self {
            Self::Art => fg_quiet(),
            Self::Glass if crate::glass::liquid() => crate::glass::inactive_ink_on_glass(),
            Self::Glass => fg_secondary_on_glass(),
            Self::Void | Self::Raised => fg_secondary(),
        }
    }

    pub fn muted_ink(self) -> Color {
        match self {
            Self::Art => FG,
            Self::Glass if crate::glass::liquid() => crate::glass::inactive_ink_on_glass(),
            Self::Glass => fg_quiet(),
            Self::Void | Self::Raised => fg_secondary(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Radius(f32),
    Pill,
    Square,
}

impl Shape {
    pub const fn radius(self) -> f32 {
        match self {
            Self::Radius(r) => r,
            Self::Pill => RADIUS_PILL,
            Self::Square => 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaped {
    pub material: Material,
    pub shape: Shape,
    pub clip: bool,
}

impl Shaped {
    pub const fn clipped(mut self) -> Self {
        self.clip = true;
        self
    }

    pub const fn clips(self) -> bool {
        self.clip
            || matches!(
                self.material,
                Material::Smoke | Material::Dialog | Material::Raised | Material::Panel
            )
    }
}

impl From<Material> for Shaped {
    fn from(material: Material) -> Self {
        material.shaped(material.shape())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Smoke,
    Dialog,
    Raised,
    Panel,
    Control,
    Bar,
    Header,
}

impl Material {
    pub const fn shape(self) -> Shape {
        match self {
            Self::Smoke => Shape::Radius(RADIUS_FLOAT),
            Self::Dialog | Self::Raised | Self::Panel => Shape::Radius(RADIUS_RAISED),
            Self::Control | Self::Bar => Shape::Pill,
            Self::Header => Shape::Square,
        }
    }

    pub const fn radius(self) -> f32 {
        self.shape().radius()
    }

    pub const fn shaped(self, shape: Shape) -> Shaped {
        Shaped {
            material: self,
            shape,
            clip: false,
        }
    }

    pub const fn floats(self) -> bool {
        matches!(self, Self::Smoke | Self::Dialog)
    }

    pub fn blurs(self, ground: Ground) -> bool {
        self.glass(ground).is_some()
    }

    pub fn glass(self, _ground: Ground) -> Option<BackdropGlass> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropGlass {
    pub blur: f32,
    pub saturation: f32,
    pub backdrop: f32,
    pub tint: Color,
    pub still: Color,
}

impl BackdropGlass {
    pub fn fill(self) -> Color {
        frosted_fill(self.backdrop, self.tint)
    }

    pub fn apply(self, node: El) -> El {
        node.backdrop_blur(rune::BackdropBlur::new(self.blur).saturate(self.saturation))
            .fill(self.fill())
    }
}

pub fn glass_hover_fill() -> Color {
    hex(0x161618, 1.0)
}

pub(crate) fn frosted_fill(backdrop: f32, tint: Color) -> Color {
    let a = (1.0 - backdrop * (1.0 - tint.a)).clamp(0.0, 1.0);
    if a <= 1e-6 {
        return Color::TRANSPARENT;
    }
    let scale = tint.a / a;
    let ch = |c: f32| srgb_decode((srgb_encode(c) * scale).clamp(0.0, 1.0));
    Color {
        r: ch(tint.r),
        g: ch(tint.g),
        b: ch(tint.b),
        a,
    }
}

fn edge(color: Color) -> Shadow {
    Shadow {
        spread: 1.0,
        color,
        inset: true,
        ..Shadow::default()
    }
}

pub fn glass(node: El, ground: Ground) -> El {
    material(node, Material::Bar, ground)
}

pub fn material(node: El, surface: impl Into<Shaped>, ground: Ground) -> El {
    let surface = surface.into();
    let (m, r) = (surface.material, surface.shape.radius());
    let shaped = if surface.clips() {
        node.radius(r).clip_rounded(r)
    } else {
        node.radius(r)
    };
    match m {
        Material::Smoke | Material::Dialog if crate::glass::floats() => {
            crate::glass::floating_surface(shaped)
        }
        Material::Smoke | Material::Dialog => shaped.fill(BG).box_shadow(edge(hairline_strong())),
        Material::Raised => shaped.fill(BG).box_shadow(edge(hairline())),
        Material::Panel => shaped.fill(BG).box_shadow(edge(hairline_strong())),
        Material::Control => match ground {
            Ground::Art if crate::glass::liquid() => crate::glass::rounded_surface(shaped, true),
            Ground::Art if crate::glass::solid_fallback() => shaped.fill(bar_still()),
            Ground::Art => shaped.fill(BG).box_shadow(edge(hairline_strong())),
            _ => shaped.fill(ground.control_fill()),
        },
        Material::Bar => match ground {
            Ground::Art | Ground::Glass if crate::glass::liquid() => {
                crate::glass::rounded_surface(shaped, false)
            }
            Ground::Art | Ground::Glass if crate::glass::solid_fallback() => {
                shaped.fill(bar_still())
            }
            _ => shaped.fill(BG).box_shadow(edge(hairline_strong())),
        },
        Material::Header => shaped.fill(BG),
    }
}

pub(crate) fn still_toolbar(node: El) -> El {
    let r = Material::Smoke.radius();
    node.radius(r)
        .clip_rounded(r)
        .fill(BG)
        .box_shadow(edge(hairline()))
}

pub fn help_look() -> HelpLook {
    let tooltip_pad_y = (TOOLTIP_H - SPACE_16) * 0.5;
    HelpLook::system(true)
        .fill(smoke_still())
        .ink(FG)
        .ring(0.0, Color::TRANSPARENT)
        .radius(RADIUS_TOOLTIP)
        .padding(SPACE_12, tooltip_pad_y)
        .font(type_tooltip().lh(16.0))
        .gap(SPACE_8)
        .delay(HELP_DELAY)
        .skip_delay(HELP_SKIP_DELAY)
        .on_focus(true)
        .fade(
            f64::from(
                if motion_reduced() {
                    MOTION_REDUCED
                } else {
                    MOTION_FAST
                }
                .duration,
            ),
            f64::from(MOTION_REDUCED.duration),
            1.0,
        )
        .keycaps(
            Color::TRANSPARENT,
            fg_tertiary(),
            rune::TextStyle {
                weight: 500.0,
                ..type_tooltip()
            },
            false,
        )
        .keycap_shape(16.0, 0.0, 0.0, 6.0, 12.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeroHeight {
    Fraction(f32),
    Points(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmbientLayer {
    Whole,
    Haze,
    Stage,
}

pub struct Ambient<'a> {
    key: String,
    art: Option<&'a Pixels>,
    hero: HeroHeight,
    focus: (f32, f32),
    fade_from: f32,
    left_shade: f32,
    bottom_shade: f32,
    dim: f32,
    flight: Option<String>,
    darken: f32,
    left_end: f32,
    top_shade: f32,
    layer: AmbientLayer,
    content_from: Option<f32>,
    legible: Option<(f32, Reading)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub rect: [f32; 4],
    pub max_luminance: f32,
    pub in_panel: bool,
}

impl Reading {
    pub fn text(rect: [f32; 4]) -> Self {
        Self {
            rect,
            max_luminance: LEGIBLE_TEXT,
            in_panel: false,
        }
    }

    pub fn large(rect: [f32; 4]) -> Self {
        Self {
            max_luminance: LEGIBLE_LARGE,
            ..Self::text(rect)
        }
    }

    pub fn panels(rect: [f32; 4]) -> Self {
        Self {
            rect,
            max_luminance: LEGIBLE_PANEL,
            in_panel: true,
        }
    }

    fn shade(&self, under: [f32; 3]) -> f32 {
        let seen = |alpha: f32| {
            let mut c = shaded_by(under, alpha);
            if self.in_panel {
                let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                c = c.map(|v| {
                    let v = (grey + (v - grey) * PANEL_SATURATION).clamp(0.0, 255.0);
                    v + PANEL_VEIL * (255.0 - v)
                });
            }
            luminance(c)
        };
        if seen(0.0) <= self.max_luminance {
            return 0.0;
        }
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..12 {
            let middle = (low + high) * 0.5;
            if seen(middle) > self.max_luminance {
                low = middle;
            } else {
                high = middle;
            }
        }
        high
    }
}

const PANEL_SATURATION: f32 = 1.5;
const PANEL_VEIL: f32 = 0.07;
const HAZE_OUTSET: f32 = 120.0;
const HAZE_BLUR: f32 = 70.0;
const HAZE_SATURATE: f32 = 1.35;
const HAZE_REACH: f32 = HAZE_BLUR * 1.5;
const VEIL_BAND: f32 = 32.0;
const VEIL_BANDS: f32 = 13.0;
const SAMPLE_X: f32 = 20.0;
const SAMPLE_Y: f32 = 8.0;
const CONTENT_SHARE: f32 = 0.9;
const VEIL_MEMO_CAP: usize = 8;

#[derive(Clone, Copy, PartialEq)]
struct VeilKey {
    signature: (u64, u64),
    width: f32,
    page_h: f32,
    rect: [f32; 4],
    max_luminance: f32,
    in_panel: bool,
    darken: f32,
    left_shade: f32,
    left_end: f32,
    top_shade: f32,
    dim: f32,
    bottom_shade: f32,
    hero: HeroHeight,
    focus: (f32, f32),
    fade_from: f32,
}

thread_local! {
    static VEILS: std::cell::RefCell<Vec<(VeilKey, Veil)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn veil_memo(key: &VeilKey) -> Option<Veil> {
    VEILS.with(|veils| {
        let mut veils = veils.borrow_mut();
        let at = veils.iter().position(|(held, _)| held == key)?;
        let entry = veils.remove(at);
        let veil = entry.1.clone();
        veils.push(entry);
        Some(veil)
    })
}

fn store_veil_memo(key: VeilKey, veil: Veil) {
    VEILS.with(|veils| {
        let mut veils = veils.borrow_mut();
        veils.retain(|(held, _)| held != &key);
        while veils.len() >= VEIL_MEMO_CAP {
            veils.remove(0);
        }
        veils.push((key, veil));
    });
}

fn shaded_by(under: [f32; 3], alpha: f32) -> [f32; 3] {
    let ink = srgb_encode(BG.r) * 255.0;
    under.map(|v| v + alpha.clamp(0.0, 1.0) * (ink - v))
}

fn luminance(c: [f32; 3]) -> f32 {
    let [r, g, b] = c.map(|v| srgb_decode(v / 255.0));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn steps(from: f32, length: f32, every: f32) -> impl Iterator<Item = f32> {
    let count = (length / every).ceil().max(1.0) as usize;
    (0..=count).map(move |i| from + length * i as f32 / count as f32)
}

impl<'a> Ambient<'a> {
    pub fn new(key: impl Into<String>, art: Option<&'a Pixels>) -> Self {
        Self {
            key: key.into(),
            art,
            hero: HeroHeight::Fraction(0.86),
            focus: (0.5, 0.28),
            fade_from: 0.5,
            left_shade: 0.55,
            bottom_shade: 0.0,
            dim: 0.0,
            flight: None,
            darken: 0.64,
            left_end: 0.55,
            top_shade: 0.40,
            layer: AmbientLayer::Whole,
            content_from: None,
            legible: None,
        }
    }

    pub fn legible(mut self, width: f32, content: Reading) -> Self {
        self.legible = Some((width.max(1.0), content));
        self
    }

    fn hero_height(&self, page_h: f32) -> f32 {
        match self.hero {
            HeroHeight::Fraction(f) => (page_h * f).max(1.0),
            HeroHeight::Points(p) => p,
        }
    }

    fn colour(&self, grid: &ArtGrid, width: f32, page_h: f32, x: f32, y: f32) -> [f32; 3] {
        let haze = grid.mean(
            [
                -HAZE_OUTSET,
                -HAZE_OUTSET,
                width + HAZE_OUTSET * 2.0,
                page_h + HAZE_OUTSET * 2.0,
            ],
            (0.5, 0.5),
            (x, y.min(page_h)),
            HAZE_REACH,
        );
        let grey = 0.2126 * haze[0] + 0.7152 * haze[1] + 0.0722 * haze[2];
        let haze = haze.map(|v| (grey + (v - grey) * HAZE_SATURATE).clamp(0.0, 255.0));
        let mut c = shaded_by(haze, self.darken);
        let hero_h = self.hero_height(page_h);
        if y < hero_h {
            let sharp = grid.mean([0.0, 0.0, width, hero_h], self.focus, (x, y), 0.0);
            let fade = hero_h * (1.0 - self.fade_from);
            let shown = ((hero_h - y) / fade.max(1.0)).clamp(0.0, 1.0);
            c = std::array::from_fn(|i| c[i] + shown * (sharp[i] - c[i]));
        }
        let across = (x / width).clamp(0.0, 1.0);
        let (mid_at, mid) = (self.left_end * 0.5, self.left_shade * 0.5);
        let left = if across <= mid_at {
            self.left_shade + (mid - self.left_shade) * across / mid_at.max(0.001)
        } else {
            mid * (1.0 - (across - mid_at) / (self.left_end - mid_at).max(0.001)).max(0.0)
        };
        c = shaded_by(c, left);
        let top_h = (page_h * 0.18).max(60.0);
        c = shaded_by(c, self.top_shade * (1.0 - y / top_h).max(0.0));
        c = shaded_by(c, self.dim);
        if y <= page_h {
            let from = page_h * 0.55;
            let share = ((y - from) / (page_h - from).max(1.0)).clamp(0.0, 1.0);
            c = shaded_by(c, self.bottom_shade * share);
        }
        c
    }

    fn veil(&self, grid: &ArtGrid, width: f32, page_h: f32, content: Reading) -> Veil {
        let key = self.art.map(|art| VeilKey {
            signature: art.signature(),
            width,
            page_h,
            rect: content.rect,
            max_luminance: content.max_luminance,
            in_panel: content.in_panel,
            darken: self.darken,
            left_shade: self.left_shade,
            left_end: self.left_end,
            top_shade: self.top_shade,
            dim: self.dim,
            bottom_shade: self.bottom_shade,
            hero: self.hero,
            focus: self.focus,
            fade_from: self.fade_from,
        });
        if let Some(key) = &key
            && let Some(hit) = veil_memo(key)
        {
            return hit;
        }
        let veil = self.compute_veil(grid, width, page_h, content);
        if let Some(key) = key {
            store_veil_memo(key, veil.clone());
        }
        veil
    }

    fn compute_veil(&self, grid: &ArtGrid, width: f32, page_h: f32, content: Reading) -> Veil {
        let [x, from, w, _] = content.rect;
        let band = VEIL_BAND.max((page_h - from) / VEIL_BANDS);
        let need = |y: f32, h: f32| {
            let mut across: Vec<f32> = steps(x, w, SAMPLE_X)
                .map(|px| {
                    steps(y, h, SAMPLE_Y)
                        .map(|py| content.shade(self.colour(grid, width, page_h, px, py)))
                        .fold(0.0, f32::max)
                })
                .collect();
            across.sort_by(f32::total_cmp);
            across[((across.len() - 1) as f32 * CONTENT_SHARE) as usize]
        };
        let count = ((page_h - from) / band).ceil().max(1.0) as usize;
        let bands: Vec<f32> = (0..count)
            .map(|i| need(from + band * i as f32, band))
            .collect();
        let edges = (0..=count)
            .map(|i| {
                let before = i.checked_sub(1).map_or(0.0, |p| bands[p]);
                let after = bands.get(i).copied().unwrap_or(0.0);
                (from + band * i as f32, before.max(after))
            })
            .collect();
        let tail = if content.in_panel {
            let flat_tail = self.hero_height(page_h) <= page_h + 1.0
                && (page_h * 0.18).max(60.0) <= page_h + 1.0;
            need(page_h + 1.0, if flat_tail { VEIL_BAND } else { page_h })
        } else {
            0.0
        };
        Veil { edges, tail }
    }

    pub fn content_from(mut self, y: f32) -> Self {
        self.content_from = Some(y.max(0.0));
        self
    }

    pub fn flight(mut self, matched: Option<String>) -> Self {
        self.flight = matched;
        self
    }

    pub fn layer(mut self, layer: AmbientLayer) -> Self {
        self.layer = layer;
        self
    }

    pub fn darken(mut self, alpha: f32) -> Self {
        self.darken = alpha.clamp(0.0, 1.0);
        self
    }

    pub fn top_shade(mut self, alpha: f32) -> Self {
        self.top_shade = alpha.clamp(0.0, 1.0);
        self
    }

    pub fn dim(mut self, alpha: f32) -> Self {
        self.dim = alpha.clamp(0.0, 1.0);
        self
    }

    pub fn hero(mut self, hero: HeroHeight) -> Self {
        self.hero = hero;
        self
    }

    pub fn focus(mut self, x: f32, y: f32) -> Self {
        self.focus = (x, y);
        self
    }

    pub fn fade_from(mut self, fraction: f32) -> Self {
        self.fade_from = fraction.clamp(0.0, 1.0);
        self
    }

    pub fn left_shade(mut self, alpha: f32) -> Self {
        self.left_shade = alpha.clamp(0.0, 1.0);
        self
    }

    pub fn bottom_shade(mut self, alpha: f32) -> Self {
        self.bottom_shade = alpha.clamp(0.0, 1.0);
        self
    }

    pub fn build(self, page_h: f32) -> El {
        let full = || el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
        let layer = self.layer;
        let hero_h = match self.hero {
            HeroHeight::Fraction(f) => (page_h * f).max(1.0),
            HeroHeight::Points(p) => p,
        };
        let stage_only = layer == AmbientLayer::Stage;
        let haze_only = layer == AmbientLayer::Haze;
        let mut root = if stage_only {
            el().pin(Some(0.0), Some(0.0), Some(0.0), None)
                .h(hero_h)
                .key("ambient-stage")
        } else if haze_only {
            full().key("ambient")
        } else {
            full().key("ambient").fill(BG)
        }
        .inert()
        .a11y_hidden()
        .dissolve();
        let Some(art) = self.art else {
            return root;
        };
        let guard = self.legible.and_then(|(width, content)| {
            let grid = art_grid(art)?;
            Some(self.veil(&grid, width, page_h, content))
        });
        let tone = if self.legible.is_some() {
            None
        } else {
            Some(art_tone(art))
        };
        let darken = tone.map_or(self.darken, |tone| {
            self.darken.max(shade_for(tone.haze, AMBIENT_GROUND_CAP))
        });
        let mut stack = full()
            .key(match layer {
                AmbientLayer::Stage => format!("ambient-stage-{}", self.key),
                _ => format!("ambient-{}", self.key),
            })
            .transition(art_fade());
        if haze_only {
            let alpha = ((1.0 - darken) * (1.0 - self.dim)).clamp(0.0, 1.0);
            let left_frac = if self.left_shade > 0.0 {
                (self.left_end * self.left_shade * 0.5625).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let top_frac = if self.top_shade > 0.0 {
                (0.22 * self.top_shade)
                    .max(96.0 / page_h.max(1.0))
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let bottom_frac = if self.bottom_shade > 0.0 {
                (0.45 * self.bottom_shade).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let wash = blurred_haze_pixels(art, 1.35, alpha, left_frac, top_frac, bottom_frac);
            if let Some(veil) = guard {
                stack = stack
                    .child(full().pixels_fit(&wash, SurfaceFit::Fill))
                    .children(veil.layers(page_h));
                root = root.child(stack);
            } else {
                root = root.child(
                    full()
                        .key(format!("ambient-{}", self.key))
                        .pixels_fit(&wash, SurfaceFit::Fill)
                        .transition(art_fade()),
                );
            }
            return root;
        }
        if !stage_only {
            let wash = blurred_wash_pixels(art, 1.35);
            let haze = full()
                .clip_rounded(0.0)
                .child(full().pixels_fit(&wash, SurfaceFit::Fill));
            stack = stack.child(haze).child(full().fill(BG.alpha(darken)));
        }
        let shade_left = full().linear_gradient(
            std::f32::consts::FRAC_PI_2,
            [
                (0.0, BG.alpha(self.left_shade)),
                (self.left_end, BG.alpha(0.0)),
            ],
        );
        let shade_top = el()
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h((page_h * 0.18).max(60.0))
            .gradient(BG.alpha(self.top_shade), BG.alpha(0.0));
        let mut picture = el()
            .key(format!("ambient-hero-{}", self.key))
            .w_full()
            .h(hero_h)
            .pixels_fit(art, SurfaceFit::Fill)
            .surface_anchor_fraction(self.focus.0, self.focus.1);
        if let Some(id) = self.flight {
            picture = picture.matched(id).motion(MOTION_FLIGHT);
        }
        let (start, end) =
            ambient_fade_bounds(hero_h, self.fade_from, self.content_from, tone, darken);
        let sharp = el()
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h(end)
            .clip_fade_linear(0.0, 0.0, 0.0, end - start)
            .child(picture);
        stack = if stage_only {
            stack.child(sharp.child(shade_left).child(shade_top))
        } else {
            stack.child(sharp).child(shade_left).child(shade_top)
        };
        if self.dim > 0.0 {
            stack = stack.child(full().fill(BG.alpha(self.dim)));
        }
        if self.bottom_shade > 0.0 {
            stack = stack.child(
                el().pin(Some(0.0), None, Some(0.0), Some(0.0))
                    .h(page_h * 0.45)
                    .gradient(BG.alpha(0.0), BG.alpha(self.bottom_shade)),
            );
        }
        if let Some(veil) = guard {
            stack = stack.children(veil.layers(page_h));
        }
        root = root.child(stack);
        root
    }
}

pub fn ambient_fade_bounds(
    hero_h: f32,
    fade_from: f32,
    content_from: Option<f32>,
    tone: Option<crate::art::ArtTone>,
    darken: f32,
) -> (f32, f32) {
    let hero_h = if hero_h.is_finite() {
        hero_h.max(0.0)
    } else {
        0.0
    };
    let fade_from = if fade_from.is_finite() {
        fade_from.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let darken = if darken.is_finite() {
        darken.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut start = hero_h * fade_from;
    let mut end = hero_h;
    if let Some(tone) =
        tone.filter(|t| t.floor.is_finite() && t.haze.is_finite() && t.floor > AMBIENT_GROUND_CAP)
    {
        let from = content_from
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, hero_h))
            .unwrap_or(hero_h * AMBIENT_FLOOR_AT);
        start = start.min(from * AMBIENT_FADE_AT_MOST).clamp(0.0, hero_h);
        let under = srgb_encode(BG.r) * 255.0;
        let ground = tone.haze + darken * (under - tone.haze);
        let denom = tone.floor - ground;
        let room = if denom > 1e-4 {
            ((AMBIENT_GROUND_CAP - ground) / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if room < 1.0 {
            let lo = (start + 1.0).min(hero_h);
            let raw = (from - room * start) / (1.0 - room);
            end = if raw.is_finite() {
                raw.clamp(lo, hero_h)
            } else {
                hero_h
            };
        }
    }
    (start.min(end), end)
}

fn art_fade() -> Transition {
    crate::components::art_fade_transition()
}

#[derive(Clone, Debug, PartialEq)]
struct Veil {
    edges: Vec<(f32, f32)>,
    tail: f32,
}

impl Veil {
    fn layers(&self, page_h: f32) -> Vec<El> {
        let mut layers = Vec::new();
        let seen = |alpha: f32| alpha > 0.004;
        if !self.edges.iter().any(|&(_, alpha)| seen(alpha)) && !seen(self.tail) {
            return layers;
        }
        if let Some(&(from, _)) = self.edges.first() {
            let top = (from - LEGIBLE_RAMP).max(0.0);
            let height = (page_h - top).max(1.0);
            let stops: Vec<(f32, Color)> = std::iter::once((0.0, BG.alpha(0.0)))
                .chain(
                    self.edges
                        .iter()
                        .map(|&(y, alpha)| (((y - top) / height).min(1.0), BG.alpha(alpha))),
                )
                .collect();
            layers.push(
                el().key("ambient-veil")
                    .pin(Some(0.0), Some(top), Some(0.0), None)
                    .h(height)
                    .linear_gradient(std::f32::consts::PI, stops),
            );
        }
        if seen(self.tail) {
            layers.push(
                el().key("ambient-veil-tail")
                    .pin(Some(0.0), Some(page_h), Some(0.0), Some(0.0))
                    .fill(BG.alpha(self.tail)),
            );
        }
        layers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::render::{Instance, KIND_BACKDROP_BLUR};
    use rune::{Cx, Env, Runtime, row};

    fn probe(m: &(Material, Ground), _: &mut Cx<(Material, Ground)>) -> El {
        row().w_full().h_full().fill(BG).child(material(
            el().key("probe").size(200.0, 120.0).hit(),
            m.0,
            m.1,
        ))
    }

    fn blur_instances<S: 'static>(rt: &Runtime<S>) -> Vec<Instance> {
        rt.instances
            .iter()
            .copied()
            .filter(|i| i.params[1] == KIND_BACKDROP_BLUR)
            .collect()
    }

    #[test]
    fn floating_dispatch_on_every_ground() {
        use crate::glass;
        for m in [Material::Smoke, Material::Dialog] {
            for g in [Ground::Void, Ground::Raised, Ground::Art, Ground::Glass] {
                for (installed, contrast) in [(false, false), (true, false), (true, true)] {
                    if installed {
                        let _glass = glass::compositor();
                    }
                    glass::follow_system(contrast);
                    let mut rt = Runtime::new((m, g), probe, (400., 200.), Env::new(true, 1.));
                    rt.frame(0.);
                    let liquid = installed && !contrast;
                    assert_eq!(
                        rt.effect_slots().filter(|s| glass::is_floating(*s)).count(),
                        usize::from(liquid)
                    );
                    assert_eq!(blur_instances(&rt).len(), 0);
                    let node = rt
                        .elements()
                        .into_iter()
                        .find(|e| e.key.as_deref() == Some("probe"))
                        .unwrap();
                    if !liquid {
                        assert_eq!(node.fill, BG);
                    }
                    if liquid {
                        assert_eq!(node.fill.a, 0.);
                    }
                    glass::uninstall();
                    glass::follow_system(false);
                }
            }
        }
    }

    #[test]
    fn no_material_carries_liquid_glass_optics() {
        for (m, g) in [
            (Material::Smoke, Ground::Art),
            (Material::Dialog, Ground::Art),
            (Material::Control, Ground::Art),
            (Material::Bar, Ground::Art),
            (Material::Header, Ground::Art),
            (Material::Panel, Ground::Art),
        ] {
            assert!(m.glass(g).is_none(), "{m:?}");
            let mut rt = Runtime::new((m, g), probe, (400.0, 200.0), Env::new(true, 1.0));
            rt.frame(0.0);
            rt.pointer_move(60.0, 40.0);
            rt.frame(1.0 / 60.0);
            assert!(blur_instances(&rt).is_empty(), "{m:?}");
        }
    }

    #[test]
    fn smoke_is_the_floating_recipe() {
        assert!(Material::Smoke.glass(Ground::Art).is_none());
        let mut rt = Runtime::new(
            (Material::Smoke, Ground::Art),
            probe,
            (400.0, 200.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(blur_instances(&rt).is_empty());
        let node = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("probe"))
            .unwrap();
        assert_eq!(node.fill, BG);
        assert_eq!(Material::Smoke.radius(), RADIUS_RAISED);
        assert_eq!(Material::Dialog.radius(), RADIUS_RAISED);
    }

    #[test]
    fn only_floating_layers_blur_over_plain_black() {
        for (m, g) in [
            (Material::Bar, Ground::Glass),
            (Material::Bar, Ground::Art),
            (Material::Bar, Ground::Void),
            (Material::Control, Ground::Void),
            (Material::Control, Ground::Raised),
            (Material::Raised, Ground::Void),
            (Material::Smoke, Ground::Void),
            (Material::Dialog, Ground::Void),
            (Material::Panel, Ground::Void),
        ] {
            assert!(!m.blurs(g), "{m:?} on {g:?}");
            let mut rt = Runtime::new((m, g), probe, (400.0, 200.0), Env::new(true, 1.0));
            rt.frame(0.0);
            assert_eq!(blur_instances(&rt).len(), 0, "{m:?} on {g:?} must not blur");
        }
    }

    #[test]
    fn panel_is_the_glass_panel_over_art() {
        assert!(Material::Panel.glass(Ground::Art).is_none());
        let mut rt = Runtime::new(
            (Material::Panel, Ground::Art),
            probe,
            (400.0, 200.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(blur_instances(&rt).is_empty());
        let node = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("probe"))
            .unwrap();
        assert_eq!(node.fill, BG);
        assert_eq!(Material::Panel.radius(), RADIUS_RAISED);
        assert!(!Material::Panel.floats());
    }

    #[test]
    fn contrast_themes_fall_back_to_solid_fills() {
        let mut rt = Runtime::new(
            (Material::Smoke, Ground::Art),
            probe,
            (400.0, 200.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(blur_instances(&rt).is_empty());
        rt.set_system_reduced_transparency(true);
        rt.frame(1.0 / 60.0);
        assert!(blur_instances(&rt).is_empty());
        rt.set_system_reduced_transparency(false);
        rt.frame(2.0 / 60.0);
        assert!(blur_instances(&rt).is_empty());
    }

    fn shaped_probe(s: &Shaped, _: &mut Cx<Shaped>) -> El {
        row().w_full().h_full().fill(BG).child(material(
            el().key("probe").size(200.0, 120.0).hit(),
            *s,
            Ground::Art,
        ))
    }

    #[test]
    fn the_shape_is_part_of_the_material_and_never_silently_replaced() {
        for (surface, want) in [
            (Shaped::from(Material::Smoke), RADIUS_FLOAT),
            (
                Material::Smoke.shaped(Shape::Radius(RADIUS_RAISED)),
                RADIUS_RAISED,
            ),
            (Material::Control.shaped(Shape::Radius(12.0)), 12.0),
            (Material::Bar.shaped(Shape::Radius(22.0)), 22.0),
            (Material::Dialog.shaped(Shape::Square), 0.0),
        ] {
            let mut rt = Runtime::new(surface, shaped_probe, (400.0, 200.0), Env::new(true, 1.0));
            rt.frame(0.0);
            let rect = rt
                .instances
                .iter()
                .find(|i| (i.rect[2] - 200.0).abs() < 1.0 && (i.rect[3] - 120.0).abs() < 1.0)
                .expect("shaped surface rect");
            assert_eq!(rect.radii, [want; 4], "{surface:?}");
        }
        let flap = Material::Control
            .shaped(Shape::Radius(RADIUS_RAISED))
            .clipped();
        assert!(flap.clips() && !Shaped::from(Material::Control).clips());
        assert!(Shaped::from(Material::Raised).clips());
        assert_eq!(Material::Control.shape(), Shape::Pill);
        assert_eq!(Material::Header.shape(), Shape::Square);
        assert!(!Material::Smoke.blurs(Ground::Art));
        assert!(!Material::Smoke.blurs(Ground::Void));
        assert!(!Material::Dialog.blurs(Ground::Void));
        assert!(!Material::Dialog.blurs(Ground::Art));
    }

    fn material_calls(src: &str) -> Vec<(usize, &str, &str)> {
        let bytes = src.as_bytes();
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(found) = src[from..].find("material(") {
            let at = from + found;
            from = at + "material(".len();
            let head = &src[..at];
            let qualified = head.ends_with("exo_kit::") || head.ends_with("material::");
            let prev = head.chars().last().unwrap_or(' ');
            let joined = prev.is_alphanumeric() || prev == '_' || prev == '.';
            if joined || (prev == ':' && !qualified) || head.trim_end().ends_with("fn") {
                continue;
            }
            let (mut depth, mut i, mut comma, mut in_str) = (1i32, from, None, false);
            while i < bytes.len() && depth > 0 {
                match bytes[i] {
                    b'\\' if in_str => i += 1,
                    b'"' => in_str = !in_str,
                    b'(' | b'[' | b'{' if !in_str => depth += 1,
                    b')' | b']' | b'}' if !in_str => depth -= 1,
                    b',' if !in_str && depth == 1 && comma.is_none() => comma = Some(i),
                    _ => {}
                }
                i += 1;
            }
            if let Some(c) = comma {
                let line = src[..at].matches('\n').count() + 1;
                out.push((line, &src[from..c], &src[i..]));
            }
        }
        out
    }

    fn shapes_set_by_hand(node: &str, after: &str) -> bool {
        let mut depth = 0i32;
        for (i, c) in node.char_indices() {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                '.' if depth == 0 => {
                    let rest = &node[i..];
                    if [".radius(", ".clip_rounded(", ".corners(", ".clip_corners("]
                        .iter()
                        .any(|p| rest.starts_with(p))
                    {
                        return true;
                    }
                }
                _ => {}
            }
        }
        let after = after.trim_start();
        after.starts_with(".radius(") || after.starts_with(".clip_rounded(")
    }

    #[test]
    fn only_the_material_sets_a_surface_shape() {
        let kit = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut offenders = Vec::new();
        let mut seen = 0;
        // Every Exo app crate that draws with this kit: Launcher, Browser, Cinema (absent ones are skipped).
        for dir in [
            kit.join("src"),
            kit.join("../exo-ui/src"),
            kit.join("../exo-browser/src"),
            kit.join("../exo-cinema-ui/src"),
        ] {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let src = std::fs::read_to_string(&path).expect("read source");
                for (line, node, after) in material_calls(&src) {
                    seen += 1;
                    if shapes_set_by_hand(node, after) {
                        offenders.push(format!("{}:{line}", path.display()));
                    }
                }
            }
        }
        assert!(seen >= 20, "found {seen} material() calls");
        assert!(
            offenders.is_empty(),
            "give the shape to material() with Material::shaped, not .radius or .clip_rounded:\n{}",
            offenders.join("\n")
        );
        let call = "material";
        let probe = format!("{call}(\n row().radius(4.0).child(el()),\n Material::Smoke,\n g)");
        let calls = material_calls(&probe);
        assert_eq!(calls.len(), 1);
        assert!(shapes_set_by_hand(calls[0].1, calls[0].2));
        let nested = format!("{call}(row().child(el().radius(2.0)), Material::Smoke, g).raise()");
        let calls = material_calls(&nested);
        assert!(!shapes_set_by_hand(calls[0].1, calls[0].2));
        let after = format!("{call}(row(), Material::Smoke, g).radius(3.0)");
        let calls = material_calls(&after);
        assert!(shapes_set_by_hand(calls[0].1, calls[0].2));
    }

    #[test]
    fn controls_and_bars_dim_the_art_under_a_light_veil() {
        for m in [Material::Control, Material::Bar, Material::Header] {
            assert!(m.glass(Ground::Art).is_none(), "{m:?}");
            let mut rt = Runtime::new((m, Ground::Art), probe, (400.0, 200.0), Env::new(true, 1.0));
            rt.frame(0.0);
            assert!(blur_instances(&rt).is_empty(), "{m:?}");
            let node = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("probe"))
                .unwrap();
            assert_eq!(node.fill, BG, "{m:?}");
        }
    }

    #[test]
    fn ambient_haze_with_transparent_edge_art_is_opaque_and_continuous() {
        let (w, h) = (320u32, 180u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let u = x as f32 / w as f32;
                let alpha = if u < 0.25 {
                    0u8
                } else if u < 0.40 {
                    (((u - 0.25) / 0.15) * 255.0).round() as u8
                } else {
                    255u8
                };
                let r = (30.0 + u * 180.0).min(255.0) as u8;
                let g = (20.0 + (y as f32 / h as f32) * 140.0).min(255.0) as u8;
                let b = (40.0 + (1.0 - u) * 160.0).min(255.0) as u8;
                rgba.extend_from_slice(&[r, g, b, alpha]);
            }
        }
        let pixels = Pixels::new();
        pixels.set(w, h, rgba);
        fn view(art: &Pixels, _: &mut Cx<Pixels>) -> El {
            el().w_full()
                .h_full()
                .fill(BG)
                .child(
                    el().pin(Some(0.0), Some(0.0), Some(0.0), None)
                        .h(360.0)
                        .radial_gradient(
                            [0.5, -crate::tokens::GROUND_LIGHT_RISE / 360.0],
                            crate::tokens::GROUND_LIGHT_RADIUS,
                            crate::tokens::ground_light(),
                        ),
                )
                .child(
                    Ambient::new("haze-test", Some(art))
                        .layer(AmbientLayer::Haze)
                        .darken(0.55)
                        .left_shade(1.0)
                        .top_shade(1.0)
                        .bottom_shade(1.0)
                        .build(360.0),
                )
        }
        let mut proof = crate::proof::Proof::new();
        let mut rt = crate::proof::Proof::runtime(pixels, view, (640.0, 360.0), 1.0);
        crate::proof::settle(&mut rt);
        let out = proof.render(&mut rt, (640, 360));
        let mut max_step = 0i32;
        for y in 1..359 {
            for x in 1..639 {
                let idx = (y * 640 + x) * 4;
                assert_eq!(out[idx + 3], 255, "transparent pixel at ({x},{y})");
                let left = (y * 640 + (x - 1)) * 4;
                let up = ((y - 1) * 640 + x) * 4;
                for c in 0..3 {
                    let v = i32::from(out[idx + c]);
                    max_step = max_step
                        .max((v - i32::from(out[left + c])).abs())
                        .max((v - i32::from(out[up + c])).abs());
                }
            }
        }
        assert!(
            max_step <= 4,
            "discontinuity in blurred haze: max_step={max_step}"
        );
    }

    #[test]
    fn veil_is_memoised_for_identical_inputs() {
        VEILS.with(|veils| veils.borrow_mut().clear());
        let pixels =
            rune::Pixels::from_png(include_bytes!("../tests/fixtures/window-void-and-card.png"))
                .expect("fixture decodes");
        let grid = art_grid(&pixels).expect("fixture measures");
        let ambient = Ambient::new("veil-memo", Some(&pixels))
            .legible(200.0, Reading::panels([0.0, 300.0, 200.0, 300.0]));
        let (width, content) = ambient.legible.unwrap();
        let first = ambient.veil(&grid, width, 600.0, content);
        assert_eq!(VEILS.with(|veils| veils.borrow().len()), 1);
        let mut across: Vec<f32> = steps(content.rect[0], content.rect[2], SAMPLE_X)
            .map(|px| {
                steps(601.0, 600.0, SAMPLE_Y)
                    .map(|py| content.shade(ambient.colour(&grid, width, 600.0, px, py)))
                    .fold(0.0, f32::max)
            })
            .collect();
        across.sort_by(f32::total_cmp);
        let tail = across[((across.len() - 1) as f32 * CONTENT_SHARE) as usize];
        assert_eq!(first.tail, tail);
        let sentinel = Veil {
            edges: vec![(300.0, 0.25)],
            tail: 0.5,
        };
        VEILS.with(|veils| veils.borrow_mut()[0].1 = sentinel.clone());
        assert_eq!(ambient.veil(&grid, width, 600.0, content), sentinel);
        assert_ne!(ambient.veil(&grid, width, 601.0, content), sentinel);
        for step in 2..=12 {
            ambient.veil(&grid, width, 600.0 + step as f32, content);
        }
        assert_eq!(VEILS.with(|veils| veils.borrow().len()), VEIL_MEMO_CAP);
    }
}
