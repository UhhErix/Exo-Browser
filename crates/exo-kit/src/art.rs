#[allow(unused_imports)]
use crate::PixelsExt;
use crate::components::hover_mark_anim;
use crate::focus::focus_rings_at;
use crate::tokens::{
    ART_RING_GAP, ART_RING_WIDTH, BG, COVER_RATIO, FG, FOCUS_RING_OFFSET, MOTION_STANDARD,
    RADIUS_COVER, SPACE_4, SPACE_12, TRANSPARENT, art_ring, cover_veil, fg_on_art, fg_secondary,
    hex, placeholder_fill, type_detail, type_display, type_row_title,
};
use rune::color::srgb_encode;
use rune::{Cursor, El, Pixels, SurfaceFit, Tx, col, el, text};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

pub fn art_selection(node: El, selected: bool) -> El {
    if selected {
        node.outline(ART_RING_WIDTH, ART_RING_GAP, art_ring())
    } else {
        node
    }
}

pub fn art_image(art: Option<&Pixels>, radius: f32) -> El {
    let base = el().w_full().h_full().radius(radius).clip_rounded(radius);
    match art {
        Some(px) => base.pixels_fit(px, SurfaceFit::Fill),
        None => base.fill(placeholder_fill()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lift {
    Deck,
    Grid,
}

pub struct CoverTile {
    key: String,
    title: String,
    art: El,
    width: f32,
    ratio: f32,
    selected: bool,
    lift: Lift,
    veil: bool,
    meta: Option<String>,
    play: Option<El>,
    label: Option<String>,
    picked: Option<bool>,
    offset_x: f32,
}

impl CoverTile {
    pub fn new(key: impl Into<String>, title: impl Into<String>, art: El) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            art,
            width: 150.0,
            ratio: COVER_RATIO,
            selected: false,
            lift: Lift::Grid,
            veil: true,
            meta: None,
            play: None,
            label: None,
            picked: None,
            offset_x: 0.0,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn ratio(mut self, ratio: f32) -> Self {
        self.ratio = ratio;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn lift(mut self, lift: Lift) -> Self {
        self.lift = lift;
        self
    }

    pub fn veil(mut self, veil: bool) -> Self {
        self.veil = veil;
        self
    }

    pub fn meta(mut self, meta: impl Into<String>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    pub fn play(mut self, play: El) -> Self {
        self.play = Some(play);
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn picked(mut self, picked: Option<bool>) -> Self {
        self.picked = picked;
        self
    }

    pub fn offset_x(mut self, dx: f32) -> Self {
        self.offset_x = dx;
        self
    }

    pub fn build(self) -> El {
        self.assemble(|surface| surface)
    }

    pub fn on_press<S: 'static>(self, f: impl Fn(&mut S) + 'static) -> El {
        self.assemble(|surface| surface.on_press(f))
    }

    pub fn on_press_tx<S: 'static>(self, f: impl Fn(&mut S, &mut Tx) + 'static) -> El {
        self.assemble(|surface| surface.on_press(f))
    }

    pub fn build_with(self, wire: impl FnOnce(El) -> El) -> El {
        self.assemble(wire)
    }

    fn assemble(self, wire: impl FnOnce(El) -> El) -> El {
        let h = self.width * self.ratio;
        let (enter, exit) = hover_mark_anim();
        let mut veil_layer = None;
        if self.veil {
            let caption = col()
                .pin(Some(14.0), None, Some(14.0), Some(14.0))
                .child(
                    text(self.title.clone())
                        .font(type_row_title())
                        .color(FG)
                        .w_full()
                        .wrap(),
                )
                .children(self.meta.clone().map(|m| {
                    text(m)
                        .font(type_detail())
                        .color(fg_on_art())
                        .mt(SPACE_4)
                        .truncate()
                }))
                .children(self.play.map(|p| el().w_full().mt(SPACE_12).child(p)));
            veil_layer = Some(
                el().key(format!("{}-veil", self.key))
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .radius(RADIUS_COVER)
                    .clip_rounded(RADIUS_COVER)
                    .linear_gradient(
                        std::f32::consts::PI,
                        [
                            (0.0, TRANSPARENT),
                            (0.38, TRANSPARENT),
                            (0.92, cover_veil()),
                        ],
                    )
                    .group_opacity(
                        if self.selected && self.lift == Lift::Grid {
                            1.0
                        } else {
                            0.0
                        },
                        1.0,
                    )
                    .child(caption),
            );
        }
        let ring_at = if self.selected {
            ART_RING_GAP + ART_RING_WIDTH + FOCUS_RING_OFFSET
        } else {
            ART_RING_GAP
        };
        let mut surface = el()
            .key(self.key.clone())
            .role("button")
            .label(self.label.unwrap_or_else(|| self.title.clone()))
            .w_full()
            .h_full()
            .radius(RADIUS_COVER)
            .hit()
            .focusable(true)
            .cursor(Cursor::Pointer)
            .child(self.art.w_full().h_full());
        if let Some(on) = self.picked {
            surface = surface.checked(on);
        }
        let surface = focus_rings_at(wire(surface), RADIUS_COVER, ring_at);
        let tile = el()
            .key(format!("{}-tile", self.key))
            .role("group")
            .label(self.title)
            .size(self.width, h)
            .radius(RADIUS_COVER)
            .hover_group()
            .hover_motion(enter, exit)
            .offset(self.offset_x, 0.0)
            .motion(MOTION_STANDARD)
            .offset_motion(MOTION_STANDARD)
            .child(surface)
            .children(veil_layer);
        art_selection(tile, self.selected)
    }
}

pub fn cover_min_w(window_w: f32) -> f32 {
    (window_w * 0.10).clamp(150.0, 210.0)
}

pub fn fill_columns(width: f32, min_w: f32, gap: f32) -> (usize, f32) {
    let width = if width.is_finite() {
        width.max(1.0)
    } else {
        1.0
    };
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    if !min_w.is_finite() || min_w <= 0.0 {
        return (1, width);
    }
    let step = min_w.max(1.0) + gap;
    if !step.is_finite() || step <= 0.0 {
        return (1, width);
    }
    let max_cols = (width.floor() as usize).max(1);
    let raw = (width + gap) / step;
    let count = if raw.is_finite() && raw >= 1.0 {
        (raw.floor() as usize).clamp(1, max_cols)
    } else {
        1
    };
    let each = (width - (count - 1) as f32 * gap) / count as f32;
    let each = if each.is_finite() { each.max(1.0) } else { 1.0 };
    (count, each)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArtTone {
    pub haze: f32,
    pub text: f32,
    pub floor: f32,
}

impl ArtTone {
    pub const BRIGHTEST: Self = Self {
        haze: 255.0,
        text: 255.0,
        floor: 255.0,
    };
}

const TONE_CACHE: usize = 64;
const GRID_COLUMNS: usize = 64;
const GRID_ROWS: usize = 36;

#[derive(Clone, Debug)]
pub struct ArtGrid {
    columns: usize,
    rows: usize,
    aspect: (f32, f32),
    cells: Rc<[[f32; 3]]>,
}

impl ArtGrid {
    pub fn mean(
        &self,
        rect: [f32; 4],
        anchor: (f32, f32),
        point: (f32, f32),
        reach: f32,
    ) -> [f32; 3] {
        if self.columns == 0 || self.rows == 0 || self.aspect.0 <= 0.0 || self.aspect.1 <= 0.0 {
            return [0.0; 3];
        }
        let [x, y, w, h] = rect;
        let scale = (w / self.aspect.0).max(h / self.aspect.1);
        let drawn = (self.aspect.0 * scale, self.aspect.1 * scale);
        let origin = (x + (w - drawn.0) * anchor.0, y + (h - drawn.1) * anchor.1);
        let reach = if reach.is_finite() {
            reach.max(0.0)
        } else {
            0.0
        };
        let cell = |at: f32, from: f32, span: f32, count: usize| -> usize {
            if !at.is_finite() || !from.is_finite() || !span.is_finite() || span <= 0.0 {
                return 0;
            }
            let raw = ((at - from) / span * count as f32).floor();
            if !raw.is_finite() || raw <= 0.0 {
                0
            } else {
                (raw as usize).min(count - 1)
            }
        };
        let x0 = cell(point.0 - reach, origin.0, drawn.0, self.columns);
        let x1 = cell(point.0 + reach, origin.0, drawn.0, self.columns).max(x0);
        let y0 = cell(point.1 - reach, origin.1, drawn.1, self.rows);
        let y1 = cell(point.1 + reach, origin.1, drawn.1, self.rows).max(y0);
        let mut sum = [0.0_f32; 3];
        let mut count = 0.0_f32;
        for row in y0..=y1 {
            for column in x0..=x1 {
                if let Some(&colour) = self.cells.get(row * self.columns + column) {
                    sum = std::array::from_fn(|i| sum[i] + colour[i]);
                    count += 1.0;
                }
            }
        }
        sum.map(|v| v / count.max(1.0))
    }
}
const HAZE_SATURATION: f32 = 1.35;
const FLOOR_FROM: f32 = 0.4;
const LOCKUP_TO: f32 = 0.65;
const SAMPLE_EVERY_PIXEL_TO: usize = 256;

struct Recent<K, V> {
    held: VecDeque<(K, V)>,
}

impl<K: PartialEq, V: Clone> Recent<K, V> {
    const fn new() -> Self {
        Self {
            held: VecDeque::new(),
        }
    }

    fn get_with<R>(&mut self, key: &K, f: impl FnOnce(&V) -> R) -> Option<R> {
        let at = self.held.iter().position(|(held, _)| held == key)?;
        let entry = self.held.remove(at)?;
        let out = f(&entry.1);
        self.held.push_back(entry);
        Some(out)
    }

    #[cfg(test)]
    fn get(&mut self, key: &K) -> Option<V> {
        self.get_with(key, Clone::clone)
    }

    fn put(&mut self, key: K, value: V, room: usize) {
        while self.held.len() >= room.max(1) {
            self.held.pop_front();
        }
        self.held.push_back((key, value));
    }
}

type Measured = Recent<(u64, u64), (ArtTone, ArtGrid)>;

fn measured_with<R>(art: &Pixels, f: impl FnOnce(&(ArtTone, ArtGrid)) -> R) -> Option<R> {
    thread_local! {
        static ART: RefCell<Measured> = const { RefCell::new(Measured::new()) };
    }
    let signature = art.signature();
    let mut f = Some(f);
    if let Some(known) = ART.with(|art| {
        art.borrow_mut()
            .get_with(&signature, |val| f.take().unwrap()(val))
    }) {
        return Some(known);
    }
    let (width, height, rgba) = art.to_rgba8();
    let (width, height) = (width as usize, height as usize);
    let known = measure_both(width, height, &rgba)?;
    let out = f.take().unwrap()(&known);
    ART.with(|art| art.borrow_mut().put(signature, known, TONE_CACHE));
    Some(out)
}

pub fn art_tone(art: &Pixels) -> ArtTone {
    measured_with(art, |&(tone, _)| tone).unwrap_or(ArtTone::BRIGHTEST)
}

pub fn art_grid(art: &Pixels) -> Option<ArtGrid> {
    measured_with(art, |(_, grid)| grid.clone())
}

fn peak_from_sums(sums: &[[f32; 4]], saturation: f32) -> f32 {
    sums.iter()
        .filter(|cell| cell[3] > 0.0)
        .map(|cell| {
            let rgb = [cell[0] / cell[3], cell[1] / cell[3], cell[2] / cell[3]];
            let grey = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            rgb.iter()
                .map(|v| (grey + (v - grey) * saturation).clamp(0.0, 255.0))
                .fold(0.0, f32::max)
        })
        .fold(0.0, f32::max)
}

fn measure_both(width: usize, height: usize, rgba: &[u8]) -> Option<(ArtTone, ArtGrid)> {
    let needed = width.checked_mul(height)?.checked_mul(4)?;
    if width == 0 || height == 0 || rgba.len() < needed {
        return None;
    }
    let under = srgb_encode(BG.r) * 255.0;
    let step = if width > SAMPLE_EVERY_PIXEL_TO { 2 } else { 1 };
    let (g_cols, g_rows) = (GRID_COLUMNS.min(width), GRID_ROWS.min(height));
    let (h_cols, h_rows) = (8usize.min(width), 5usize.min(height));
    let (t_cols, t_rows) = (32usize.min(width), 18usize.min(height));
    let mut grid_sums = vec![[0.0_f32; 4]; g_cols * g_rows];
    let mut haze_sums = vec![[0.0_f32; 4]; h_cols * h_rows];
    let mut text_sums = vec![[0.0_f32; 4]; t_cols * t_rows];
    let mut floor_sums = vec![[0.0_f32; 4]; t_cols * t_rows];

    const INV_255: f32 = 1.0 / 255.0;
    let text_x_end = ((width as f32 * LOCKUP_TO).ceil() as usize).min(width);
    let floor_y_start = (height as f32 * FLOOR_FROM) as usize;
    let fuse_floor = floor_y_start.is_multiple_of(step);

    let x_map: Vec<(usize, usize, usize, usize)> = (0..width)
        .step_by(step)
        .map(|x| {
            (
                x,
                x * g_cols / width,
                x * h_cols / width,
                x * t_cols / width,
            )
        })
        .collect();

    for y in (0..height).step_by(step) {
        let g_row = y * g_rows / height * g_cols;
        let h_row = y * h_rows / height * h_cols;
        let t_row = y * t_rows / height * t_cols;
        let in_floor = fuse_floor && y >= floor_y_start;
        let row_off = y * width;
        for &(x, gx, hx, tx) in &x_map {
            let px = &rgba[(row_off + x) * 4..][..4];
            let (r, g, b) = if px[3] == 255 {
                (f32::from(px[0]), f32::from(px[1]), f32::from(px[2]))
            } else {
                let alpha = f32::from(px[3]) * INV_255;
                let inv = (1.0 - alpha) * under;
                (
                    alpha * f32::from(px[0]) + inv,
                    alpha * f32::from(px[1]) + inv,
                    alpha * f32::from(px[2]) + inv,
                )
            };

            let gc = &mut grid_sums[g_row + gx];
            gc[0] += r;
            gc[1] += g;
            gc[2] += b;
            gc[3] += 1.0;

            let hc = &mut haze_sums[h_row + hx];
            hc[0] += r;
            hc[1] += g;
            hc[2] += b;
            hc[3] += 1.0;

            if x < text_x_end {
                let tc = &mut text_sums[t_row + tx];
                tc[0] += r;
                tc[1] += g;
                tc[2] += b;
                tc[3] += 1.0;
            }
            if in_floor {
                let fc = &mut floor_sums[t_row + tx];
                fc[0] += r;
                fc[1] += g;
                fc[2] += b;
                fc[3] += 1.0;
            }
        }
    }

    if !fuse_floor {
        for y in (floor_y_start..height).step_by(step) {
            let t_row = y * t_rows / height * t_cols;
            let row_off = y * width;
            for &(x, _, _, tx) in &x_map {
                let px = &rgba[(row_off + x) * 4..][..4];
                let fc = &mut floor_sums[t_row + tx];
                if px[3] == 255 {
                    fc[0] += f32::from(px[0]);
                    fc[1] += f32::from(px[1]);
                    fc[2] += f32::from(px[2]);
                } else {
                    let alpha = f32::from(px[3]) * INV_255;
                    let inv = (1.0 - alpha) * under;
                    fc[0] += alpha * f32::from(px[0]) + inv;
                    fc[1] += alpha * f32::from(px[1]) + inv;
                    fc[2] += alpha * f32::from(px[2]) + inv;
                }
                fc[3] += 1.0;
            }
        }
    }

    let cells = grid_sums
        .iter()
        .map(|cell| {
            let count = cell[3].max(1.0);
            [cell[0] / count, cell[1] / count, cell[2] / count]
        })
        .collect();
    let grid = ArtGrid {
        columns: g_cols,
        rows: g_rows,
        aspect: (width as f32, height as f32),
        cells,
    };
    let tone = ArtTone {
        haze: peak_from_sums(&haze_sums, HAZE_SATURATION),
        text: peak_from_sums(&text_sums, 1.0),
        floor: peak_from_sums(&floor_sums, 1.0),
    };
    Some((tone, grid))
}

pub fn shade_for(peak: f32, cap: f32) -> f32 {
    let under = srgb_encode(BG.r) * 255.0;
    if peak <= cap {
        0.0
    } else {
        ((peak - cap) / (peak - under)).clamp(0.0, 1.0)
    }
}

pub fn missing_art_face(title: &str, compact: bool) -> El {
    let mark: String = title
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    let (font, ink) = if compact {
        (type_detail(), fg_secondary())
    } else {
        (type_display(), FG.alpha(0.4))
    };
    el().fill(hex(0x101010, 1.0))
        .center()
        .inert()
        .a11y_hidden()
        .child(text(mark).font(font).color(ink))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_art_cache_drops_only_the_one_used_longest_ago() {
        let mut cache = Recent::new();
        for key in 0..3 {
            cache.put(key, key * 10, 3);
        }
        assert_eq!(cache.get(&0), Some(0));
        cache.put(3, 30, 3);
        assert_eq!(cache.get(&1), None);
        for key in [0, 2, 3] {
            assert_eq!(cache.get(&key), Some(key * 10));
        }
    }

    #[test]
    fn s05_measure_both_rejects_overflow_and_short_buffers_and_art_grid_mean_is_total() {
        assert!(measure_both(usize::MAX, 2, &[0; 16]).is_none());
        assert!(measure_both(1 << 30, 1 << 30, &[0; 16]).is_none());
        assert!(measure_both(0, 10, &[0; 40]).is_none());
        assert!(measure_both(10, 0, &[0; 40]).is_none());
        assert!(measure_both(4, 4, &[0; 63]).is_none());
        let (tone, grid) = measure_both(4, 4, &[128; 64]).expect("valid 4x4 buffer");
        assert!(tone.haze.is_finite() && tone.text.is_finite() && tone.floor.is_finite());
        for bad in [
            [f32::NAN, 0.0, 100.0, 100.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -50.0, -50.0],
            [f32::INFINITY, f32::NEG_INFINITY, 100.0, 100.0],
        ] {
            let m = grid.mean(bad, (0.5, 0.5), (f32::NAN, 10.0), f32::INFINITY);
            assert!(m.iter().all(|v| v.is_finite()));
        }
    }
}
