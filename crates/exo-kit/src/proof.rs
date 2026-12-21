#[allow(unused_imports)]
use crate::PixelsExt;
use crate::tokens::{FONT_FAMILIES, FONTS};
use rune::color::srgb_encode;
use rune::render::{Gpu, KIND_GLYPH, KIND_RECT, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};
use rune::{Color, Cx, El, Env, Runtime};
use std::path::{Path, PathBuf};

#[cfg(all(test, windows))]
pub(crate) fn gpu_test_guard() -> std::sync::MutexGuard<'static, ()> {
    // Concurrent DX12 draws can fault even when device creation is serialized.
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Proof {
    pub gpu: Gpu,
    renderer: Renderer,
    #[cfg(all(test, windows))]
    _exclusive: std::sync::MutexGuard<'static, ()>,
}

#[derive(Clone, Debug)]
pub struct TextContrast {
    pub words: String,
    pub path: String,
    pub rect: [f32; 4],
    pub ratio: f32,
    pub needs: f32,
    pub ground: [u8; 3],
}

const LARGE_TEXT: f32 = 24.0;

impl Default for Proof {
    fn default() -> Self {
        Self::new()
    }
}

impl Proof {
    pub fn new() -> Self {
        #[cfg(all(test, windows))]
        let exclusive = gpu_test_guard();
        let gpu = Gpu::headless();
        let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT.remove_srgb_suffix());
        renderer.set_srgb_blend(true);
        Self {
            gpu,
            renderer,
            #[cfg(all(test, windows))]
            _exclusive: exclusive,
        }
    }

    pub fn runtime<S: 'static>(
        state: S,
        view: fn(&S, &mut Cx<S>) -> El,
        size: (f32, f32),
        scale: f32,
    ) -> Runtime<S> {
        let text = rune::text::TextSystem::for_window(FONTS, FONT_FAMILIES);
        let mut rt = Runtime::with_text(state, view, size, Env::new(true, scale), text);
        as_window(&mut rt);
        rt
    }

    pub fn render<S: 'static>(&mut self, rt: &mut Runtime<S>, (w, h): (u32, u32)) -> Vec<u8> {
        assert!(
            rt.srgb_blend(),
            "a proof runtime must blend in sRGB like the window: call exo_kit::proof::as_window before its first frame"
        );
        let r = &mut self.renderer;
        r.set_srgb_blend(true);
        let target = Offscreen::with_format(&self.gpu.device, w, h, r.format());
        // Rune's own offscreen pass carries every layer effect the window draws.
        r.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        target.read(&self.gpu.device)
    }

    pub fn text_contrasts<S: 'static>(
        &mut self,
        rt: &mut Runtime<S>,
        (w, h): (u32, u32),
        top: f32,
    ) -> Vec<TextContrast> {
        // Element rects are in view points; instances and pixels are in device pixels.
        let k = rt.env().scale;
        let texts: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.opacity > 0.05)
            .filter(|e| e.text.as_deref().is_some_and(|t| !t.trim().is_empty()))
            .collect();
        let whole = std::mem::take(&mut rt.instances);
        rt.instances = whole.clone();
        for i in &mut rt.instances {
            let strike = i.params[1] == KIND_RECT
                && i.rect[3] <= 2.0 * k
                && texts.iter().any(|e| {
                    let r = e.rect.map(|v| v * k);
                    i.rect[0] >= r[0] - 1.0
                        && i.rect[0] + i.rect[2] <= r[0] + r[2] + 1.0
                        && i.rect[1] >= r[1]
                        && i.rect[1] <= r[1] + r[3]
                });
            if i.params[1] == KIND_GLYPH || strike {
                i.rect = [0.0; 4];
            }
        }
        let pixels = self.render(rt, (w, h));
        let glyphs: Vec<[f32; 4]> = whole
            .iter()
            .filter(|i| i.params[1] == KIND_GLYPH)
            .map(|i| i.rect)
            .collect();
        rt.instances = whole;

        texts
            .into_iter()
            .filter_map(|e| {
                let ink = e.text_color?;
                let style = e.text_style.as_ref()?;
                let device = e.rect.map(|v| v * k);
                let [x, y, rw, rh] = device;
                let [left, right] = inked(&glyphs, device).unwrap_or([x, x + rw]);
                let (x0, x1) = (left.max(0.0) as u32, right.min(w as f32) as u32);
                let (y0, y1) = (y.max(0.0) as u32, (y + rh).min(h as f32) as u32);
                if e.rect[1] < top || x1 <= x0 || y1 <= y0 {
                    return None;
                }
                let alpha = ink.a * e.opacity;
                let ink = [ink.r, ink.g, ink.b].map(|v| (srgb_encode(v) * 255.0).round() as u8);
                let (ratio, ground) = (y0..y1)
                    .flat_map(|py| (x0..x1).map(move |px| (px, py)))
                    .map(|(px, py)| {
                        let under = pixel(&pixels, w, px, py);
                        let under = [under[0], under[1], under[2]];
                        (contrast(srgb_over(ink, alpha, under), under), under)
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))?;
                Some(TextContrast {
                    words: e.text.unwrap_or_default(),
                    path: e.path,
                    rect: e.rect,
                    ratio,
                    needs: if style.size >= LARGE_TEXT { 3.0 } else { 4.5 },
                    ground,
                })
            })
            .collect()
    }

    pub fn mark_contrast<S: 'static>(
        &mut self,
        rt: &mut Runtime<S>,
        (w, h): (u32, u32),
        rect: [f32; 4],
        ink: Color,
    ) -> Option<(f32, [u8; 3])> {
        let [x, y, rw, rh] = to_device(rt, rect);
        let whole = std::mem::take(&mut rt.instances);
        rt.instances = whole.clone();
        for i in &mut rt.instances {
            let small = i.rect[2] <= rw + 2.0 && i.rect[3] <= rh + 2.0;
            let touches = i.rect[0] < x + rw
                && i.rect[0] + i.rect[2] > x
                && i.rect[1] < y + rh
                && i.rect[1] + i.rect[3] > y;
            if small && touches {
                i.rect = [0.0; 4];
            }
        }
        let pixels = self.render(rt, (w, h));
        rt.instances = whole;
        let alpha = ink.a;
        let ink = [ink.r, ink.g, ink.b].map(|v| (srgb_encode(v) * 255.0).round() as u8);
        let (x0, x1) = (x.max(0.0) as u32, (x + rw).min(w as f32) as u32);
        let (y0, y1) = (y.max(0.0) as u32, (y + rh).min(h as f32) as u32);
        (y0..y1)
            .flat_map(|py| (x0..x1).map(move |px| (px, py)))
            .map(|(px, py)| {
                let under = pixel(&pixels, w, px, py);
                let under = [under[0], under[1], under[2]];
                (contrast(srgb_over(ink, alpha, under), under), under)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    pub fn save<S: 'static>(
        &mut self,
        rt: &mut Runtime<S>,
        size: (u32, u32),
        path: &Path,
    ) -> Vec<u8> {
        let pixels = self.render(rt, size);
        write_png(path, size.0, size.1, &pixels).expect("save proof png");
        pixels
    }
}

fn inked(glyphs: &[[f32; 4]], [x, y, w, h]: [f32; 4]) -> Option<[f32; 2]> {
    glyphs
        .iter()
        .filter(|g| {
            let (cx, cy) = (g[0] + g[2] * 0.5, g[1] + g[3] * 0.5);
            cx >= x && cx <= x + w && cy >= y && cy <= y + h
        })
        .map(|g| [g[0].max(x), (g[0] + g[2]).min(x + w)])
        .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
}

/// A rect in view points as device pixels, the space of `Proof::render` and `Runtime::instances`:
/// the window's scale times the view's zoom.
pub fn to_device<S: 'static>(rt: &Runtime<S>, rect: [f32; 4]) -> [f32; 4] {
    let k = rt.env().scale;
    rect.map(|v| v * k)
}

pub fn window_renderer(gpu: &Gpu) -> Renderer {
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT.remove_srgb_suffix());
    renderer.set_srgb_blend(true);
    renderer
}

pub fn as_window<S: 'static>(rt: &mut Runtime<S>) {
    rt.set_srgb_blend(true);
}

pub fn settle<S: 'static>(rt: &mut Runtime<S>) {
    for i in 0..4 {
        rt.frame(f64::from(i) / 60.0);
        rt.settle_all();
    }
}

pub fn out_dir(fallback: &str) -> PathBuf {
    let dir = std::env::var_os("EXO_PROOF_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(fallback));
    std::fs::create_dir_all(&dir).expect("create proof dir");
    dir
}

pub fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

pub fn luminance(c: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let s = f32::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn srgb_over(fg: [u8; 3], alpha: f32, bg: [u8; 3]) -> [u8; 3] {
    std::array::from_fn(|c| {
        (alpha * f32::from(fg[c]) + (1.0 - alpha) * f32::from(bg[c])).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{BG, FG, hex};
    use rune::{el, row};

    const VOID: [u8; 3] = [7, 7, 7];
    const PATCHES: [(Color, [u8; 3], f32, [u8; 3]); 6] = [
        (FG, [255, 255, 255], 0.07, VOID),
        (FG, [255, 255, 255], 0.025, VOID),
        (FG, [255, 255, 255], 0.10, VOID),
        (FG, [255, 255, 255], 0.12, VOID),
        (Color::BLACK, [0, 0, 0], 0.32, [128, 128, 128]),
        (Color::BLACK, [0, 0, 0], 0.60, [200, 80, 40]),
    ];

    fn patch_view(_: &(), _: &mut Cx<()>) -> El {
        row()
            .w_full()
            .h_full()
            .fill(BG)
            .children(PATCHES.iter().map(|&(fg, _, alpha, under)| {
                el().size(40.0, 40.0)
                    .fill(hex(
                        (u32::from(under[0]) << 16)
                            | (u32::from(under[1]) << 8)
                            | u32::from(under[2]),
                        1.0,
                    ))
                    .child(el().size(40.0, 40.0).fill(fg.alpha(alpha)))
            }))
    }

    fn smoke_view(_: &(), _: &mut Cx<()>) -> El {
        row()
            .w_full()
            .h_full()
            .fill(hex(0x070707, 1.0))
            .child(el().size(40.0, 40.0).fill(hex(0x1e1e1e, 0.70)))
            .child(el().size(40.0, 40.0).fill(FG.alpha(0.025)))
    }

    fn render_patches(proof: &mut Proof, linear: bool) -> Vec<u8> {
        let mut rt = Proof::runtime((), patch_view, (240.0, 40.0), 1.0);
        if linear {
            rt.set_srgb_blend(false);
        }
        settle(&mut rt);
        if linear {
            let mut r = Renderer::new(&proof.gpu.device, rune::render::OFFSCREEN_FORMAT_LINEAR);
            r.set_srgb_blend(false);
            r.prepare(
                &proof.gpu.device,
                &proof.gpu.queue,
                &mut rt.text.atlas,
                &rt.instances,
                (240, 40),
            );
            let target = Offscreen::with_format(&proof.gpu.device, 240, 40, r.format());
            let mut enc = proof.gpu.device.create_command_encoder(&Default::default());
            r.draw(&mut enc, &target.view, rt.clear_color());
            target.copy(&mut enc);
            proof.gpu.queue.submit([enc.finish()]);
            target.read(&proof.gpu.device)
        } else {
            proof.render(&mut rt, (240, 40))
        }
    }

    #[test]
    fn translucent_fills_come_out_at_the_srgb_blend_the_window_draws() {
        let mut proof = Proof::new();
        let pixels = render_patches(&mut proof, false);
        for (i, &(_, fg, alpha, under)) in PATCHES.iter().enumerate() {
            let got = pixel(&pixels, 240, i as u32 * 40 + 20, 20);
            let want = srgb_over(fg, alpha, under);
            for c in 0..3 {
                assert!(
                    got[c].abs_diff(want[c]) <= 1,
                    "patch {i}: {alpha} over {under:?} drew {got:?}, the window draws {want:?}"
                );
            }
            assert_eq!(got[3], 255);
        }
        let white_7 = pixel(&pixels, 240, 20, 20);
        assert!(
            (23..=25).contains(&white_7[0]),
            "white 7% over #070707 is 24.4 in sRGB, drew {white_7:?}"
        );
    }

    #[test]
    fn the_old_linear_path_would_fail_the_same_check() {
        let mut proof = Proof::new();
        let pixels = render_patches(&mut proof, true);
        let got = pixel(&pixels, 240, 20, 20);
        assert!(
            got[0] > 60,
            "linear-light proofs drew white 7% over Void at {got:?}; the check must tell the paths apart"
        );
    }

    #[test]
    fn proof_pixels_match_a_real_window_capture() {
        let fixture =
            rune::Pixels::from_png(include_bytes!("../tests/fixtures/window-void-and-card.png"))
                .expect("fixture decodes");
        let (fw, fh) = fixture.size();
        let real = fixture.rgba();
        let real_void = pixel(&real, fw, fw / 4, fh / 2);
        let real_card = pixel(&real, fw, fw * 3 / 4, fh / 2);
        assert_eq!(&real_void[..3], &VOID);

        let mut proof = Proof::new();
        let mut rt = Proof::runtime((), smoke_view, (80.0, 40.0), 1.0);
        settle(&mut rt);
        let pixels = proof.render(&mut rt, (80, 40));
        let card = pixel(&pixels, 80, 60, 20);
        for c in 0..3 {
            assert!(
                card[c].abs_diff(real_card[c]) <= 1,
                "white 2.5% over Void: proof {card:?}, real window {real_card:?}"
            );
        }
        let smoke = pixel(&pixels, 80, 20, 20);
        let want = srgb_over([30, 30, 30], 0.70, VOID);
        assert!(
            (0..3).all(|c| smoke[c].abs_diff(want[c]) <= 1),
            "Smoke tint over Void drew {smoke:?}, CSS draws {want:?}"
        );
    }

    fn fixture(bytes: &[u8]) -> (Vec<u8>, u32) {
        let px = rune::Pixels::from_png(bytes).expect("fixture decodes");
        (px.rgba().to_vec(), px.size().0)
    }

    fn mean(px: &[u8], w: u32, xs: std::ops::Range<u32>, ys: &[std::ops::Range<u32>]) -> [u8; 3] {
        let mut sum = [0u32; 3];
        let mut n = 0;
        for y in ys.iter().flat_map(|r| r.clone()) {
            for x in xs.clone() {
                let p = pixel(px, w, x, y);
                (0..3).for_each(|c| sum[c] += u32::from(p[c]));
                n += 1;
            }
        }
        sum.map(|s| (s as f32 / n as f32).round() as u8)
    }

    const CAPTURED_VEIL: f32 = 0.08;

    fn captured_bar_glass() -> crate::material::BackdropGlass {
        crate::material::BackdropGlass {
            blur: 30.0,
            saturation: 1.4,
            backdrop: 1.0,
            tint: crate::tokens::FG.alpha(CAPTURED_VEIL),
            still: crate::tokens::bar_still(),
        }
    }

    fn glass_over_view(under: &[u8; 3], _: &mut Cx<[u8; 3]>) -> El {
        el().w_full()
            .h_full()
            .fill(crate::tokens::srgb(under[0], under[1], under[2], 1.0))
            .child(
                captured_bar_glass()
                    .apply(el().absolute(20.0, 20.0).size(140.0, 36.0).radius(18.0)),
            )
    }

    #[test]
    fn proof_glass_matches_a_real_window_capture_of_a_bar_over_art() {
        let (real, w) = fixture(include_bytes!("../tests/fixtures/window-bar-over-art.png"));
        let backdrop = mean(&real, w, 40..60, &[2..9, 47..69]);
        let capsule = pixel(&real, w, 50, 28);
        let mut proof = Proof::new();
        let mut rt = Proof::runtime(backdrop, glass_over_view, (180.0, 76.0), 1.0);
        settle(&mut rt);
        let pixels = proof.render(&mut rt, (180, 76));
        let drawn = pixel(&pixels, 180, 90, 38);
        for c in 0..3 {
            assert!(
                drawn[c].abs_diff(capsule[c]) <= 2,
                "bar glass over {backdrop:?}: proof {drawn:?}, real window {capsule:?}"
            );
        }
        assert!(
            capsule[0] > backdrop[0] + 12,
            "the capture's capsule reads above the art: {capsule:?} over {backdrop:?}"
        );
    }

    fn sheet_view(_: &(), _: &mut Cx<()>) -> El {
        el().w_full()
            .h_full()
            .fill(hex(0x070707, 1.0))
            .child(
                el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(crate::tokens::srgb(4, 4, 4, 0.62)),
            )
            .child(
                el().absolute(0.0, 0.0)
                    .size(50.0, 57.0)
                    .fill(hex(0x131313, 1.0)),
            )
    }

    #[test]
    fn proof_raised_sheet_and_dimmed_room_match_a_real_window_capture() {
        let (real, w) = fixture(include_bytes!(
            "../tests/fixtures/window-sheet-over-dimmed-room.png"
        ));
        let real_sheet = pixel(&real, w, 20, 20);
        let real_dim = pixel(&real, w, 80, 80);
        let mut proof = Proof::new();
        let mut rt = Proof::runtime((), sheet_view, (100.0, 100.0), 1.0);
        settle(&mut rt);
        let pixels = proof.render(&mut rt, (100, 100));
        let sheet = pixel(&pixels, 100, 20, 20);
        let dim = pixel(&pixels, 100, 80, 80);
        for c in 0..3 {
            assert!(
                sheet[c].abs_diff(real_sheet[c]) <= 1,
                "raised sheet: proof {sheet:?}, real window {real_sheet:?}"
            );
            assert!(
                dim[c].abs_diff(real_dim[c]) <= 1,
                "Void under the scrim: proof {dim:?}, real window {real_dim:?}"
            );
        }
    }
}
