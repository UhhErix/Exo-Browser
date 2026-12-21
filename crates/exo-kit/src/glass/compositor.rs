mod plan;

use std::cell::RefCell;

use bytemuck::{Pod, Zeroable};
use rune::render::EffectPhase;
use rune::{EffectCompositor, EffectSlot, PaintFrame};

use super::gpu::Optics;
use super::{BLEED, CAPTURE, Look, PAIR, PARTNER, PRESS, SINGLE};

/// Window-local effect compositor. GPU resources survive frames but never
/// cross Rune's device generation boundary.
#[derive(Default)]
pub struct GlassCompositor {
    gpu: Option<Optics>,
    surfaces: Vec<Surface>,
    uniforms: Vec<Params>,
    uploaded: Vec<Params>,
    drew: bool,
    views: [Option<CardView>; CARD_LIMIT],
    coverage: super::adaptive::Coverage,
    track_identity: bool,
    last_frame: Option<Box<FrameSnapshot>>,
}

#[derive(PartialEq)]
struct FrameSnapshot {
    device: rune::compose::DeviceKey,
    format: rune::wgpu::TextureFormat,
    size: (u32, u32),
    scale: f32,
    viewport: (f32, f32),
    fade: [f32; 2],
    clear: [f32; 4],
    srgb: bool,
    atlas: u64,
    images: u64,
    paint: Vec<u8>,
    filters: Vec<rune::render::BackdropFilterDraw>,
    diffusion: Option<f32>,
    surfaces: Vec<Surface>,
    uniforms: Vec<Params>,
    look: Look,
}

// One dynamic uniform page per draw. All shape and clip geometry is in
// window pixels; only the final projection depends on the render target.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Zeroable, Pod)]
pub(super) struct Params {
    bounds: [f32; 4],
    first: [f32; 4],
    radii: [f32; 4],
    second: [f32; 4],
    radii2: [f32; 4],
    clip: [f32; 4],
    fade: [u32; 4],
    optics: [f32; 4],
    touch: [f32; 4],
    target: [f32; 4],
    display: [f32; 4],
    lens: [f32; 4],
    source: [f32; 4],
    spare: [[u32; 4]; 3],
}

// Dynamic uniform offsets step one 256-byte page per draw.
const _: () = assert!(size_of::<Params>() == 256);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Surface {
    index: u32,
    start: usize,
    end: usize,
    card: Option<CardKey>,
    chain: usize,
    reach: Option<[f32; 4]>,
}

// The page and the two planes of a drawer with a confirmation dialog.
// A duplicate or extra key can still sample live, but cannot borrow another card's view.
pub(super) const CARD_LIMIT: usize = 4;
type CardKey = [u32; 3];

#[derive(Clone, Copy, Default)]
struct CardView {
    key: CardKey,
    source: Option<[f32; 4]>,
    levels: usize,
}

fn assign_views(surfaces: &mut [Surface], views: &mut [Option<CardView>; CARD_LIMIT]) {
    let unique =
        |key| key != [0; 3] && surfaces.iter().filter(|s| s.card == Some(key)).count() == 1;
    for view in &mut *views {
        if view.is_some_and(|v| !unique(v.key)) {
            *view = None;
        }
    }
    for key in surfaces.iter().filter_map(|s| s.card) {
        if unique(key)
            && !views.iter().flatten().any(|v| v.key == key)
            && let Some(empty) = views.iter_mut().find(|v| v.is_none())
        {
            *empty = Some(CardView {
                key,
                ..Default::default()
            });
        }
    }
    for surface in surfaces {
        if let Some(key) = surface.card {
            surface.chain = views
                .iter()
                .position(|v| v.is_some_and(|v| v.key == key))
                .map_or(CARD_LIMIT + 1, |i| i + 1);
        }
    }
}

thread_local! {
    /// The glass this thread's compositor drew in its last frame, in window pixels.
    static DRAWN: RefCell<Vec<[f32; 4]>> = const { RefCell::new(Vec::new()) };
    static CAPTURES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static IDENTICAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn last_identical() -> bool {
    IDENTICAL.with(std::cell::Cell::get)
}

impl GlassCompositor {
    /// Opt into exact paint comparisons for [`super::identical_to_last_frame`].
    pub fn track_frame_identity(mut self) -> Self {
        self.track_identity = true;
        self
    }

    fn record_identity(&mut self, f: &PaintFrame<'_>, retained: bool) {
        IDENTICAL.set(false);
        if !self.track_identity {
            return;
        }
        // Resources with independent content or a separate layer plan cannot be
        // identified from paint instances. Never treat such a frame as unchanged.
        if retained
            || !f.core.surfaces().is_empty()
            || !f.core.element_shaders().is_empty()
            || !f.core.layer_masks().is_empty()
            || !f.core.layer_motion_blurs().is_empty()
            || !f.core.layer_scroll_fade_blurs().is_empty()
            || !f.core.layer_drop_shadows().is_empty()
            || !f.core.effect_backdrops().is_empty()
            || f.effect_slots()
                .any(|s| !matches!(s.mark, CAPTURE | SINGLE | PAIR | PARTNER | PRESS))
        {
            self.last_frame = None;
            return;
        }
        let frame = FrameSnapshot {
            device: f.device_key(),
            format: f.format,
            size: f.size,
            scale: f.scale(),
            viewport: f.viewport(),
            fade: f.fade_stops(),
            clear: f.clear_color(),
            srgb: f.srgb_blend(),
            atlas: f.ui.layers.atlas_content_gen,
            images: f.ui.layers.page_bindings.image_mutation_gen(),
            paint: bytemuck::cast_slice(f.instances()).to_vec(),
            filters: f.core.backdrop_filters().to_vec(),
            diffusion: super::optics::diffusion_override(),
            surfaces: self.surfaces.clone(),
            uniforms: self.uniforms.clone(),
            look: super::look(),
        };
        IDENTICAL.set(self.last_frame.as_deref() == Some(&frame));
        self.last_frame = Some(Box::new(frame));
    }
}

/// The rounded rects (window pixels) of the glass the compositor on this thread drew in its last
/// frame: what a proof checks the glass against.
pub(super) fn drawn() -> Vec<[f32; 4]> {
    DRAWN.with_borrow(Clone::clone)
}

pub(super) fn captures() -> u32 {
    CAPTURES.with(std::cell::Cell::get)
}

fn bounds([x, y, w, h]: [f32; 4], margin: f32) -> [f32; 4] {
    [x - margin, y - margin, x + w + margin, y + h + margin]
}

fn area(b: [f32; 4]) -> f32 {
    (b[2] - b[0]) * (b[3] - b[1])
}

impl Params {
    fn new<'a>(
        slot: EffectSlot<'a>,
        frame: &PaintFrame<'_>,
        slots: &mut std::iter::Peekable<impl Iterator<Item = EffectSlot<'a>>>,
    ) -> Self {
        let scale = frame.scale().max(0.01);
        let [a, b] = frame.fade_stops();
        let press = slots
            .next_if(|s| s.mark == PRESS)
            .map_or(0., |s| s.opacity.clamp(0., 1.));
        let rect = slot.rect;
        let radii = slot.instance.radii;
        let look = super::look();
        let bezel = look.bezel(rect[2], rect[3], radii[0], scale);
        let bounds = bounds(rect, BLEED * scale);
        Self {
            bounds,
            first: rect,
            radii,
            lens: if super::is_floating(slot) {
                look.floating_lens(scale)
            } else {
                look.lens(scale)
            },
            clip: slot.instance.clip,
            fade: slot.instance.fade,
            optics: [scale, 0.0, slot.opacity, 0.0],
            touch: [bezel, 0.0, press, 0.0],
            display: [a, b, frame.srgb_blend() as u8 as f32, 0.0],
            ..Self::zeroed()
        }
    }

    // Avoid shading a mostly empty, window-sized quad once the bodies part.
    // Keep one continuous field until the outlines are disjoint.
    fn join(&mut self, other: &Self) -> bool {
        let [x, y, r, b] = self.bounds;
        let [u, v, s, t] = other.bounds;
        let union = [x.min(u), y.min(v), r.max(s), b.max(t)];
        if (r < u || s < x || b < v || t < y)
            && area(union) > 1.15 * (area(self.bounds) + area(other.bounds))
        {
            return false;
        }
        self.bounds = union;
        self.second = other.first;
        self.radii2 = other.radii;
        self.touch[1] = other.touch[0];
        self.touch[3] = other.touch[2];
        let size = self.first[2]
            .min(self.first[3])
            .min(other.first[2])
            .min(other.first[3]);
        self.optics[1] = (size * 0.52).min(self.optics[0] * 62.0);
        true
    }
}

// Rune splits the pass and copies before calling the backdrop hook. Only disarm
// our own prepared request, preserving the paint list, indices and other effects.
struct Prepared<'a> {
    ui: &'a mut rune::render::Renderer,
    restore: Option<(usize, f32)>,
}

impl<'a> Prepared<'a> {
    fn new(ui: &'a mut rune::render::Renderer, need_page: bool) -> Self {
        let mut restore = None;
        if !need_page
            && let Some((i, (_, effect))) = ui
                .core
                .effects
                .iter_mut()
                .enumerate()
                .find(|(_, (_, effect))| effect.effect_mark() == Some(CAPTURE))
        {
            restore = Some((i, std::mem::take(&mut effect.params[0])));
        }
        Self { ui, restore }
    }
}

impl Drop for Prepared<'_> {
    fn drop(&mut self) {
        if let Some((i, flag)) = self.restore {
            self.ui.core.effects[i].1.params[0] = flag;
        }
    }
}

fn draw_dark_frame(f: &mut PaintFrame<'_>) {
    let clear = f.clear_color();
    f.prepare_ui();
    Prepared::new(f.ui, false)
        .ui
        .draw_with_backdrop(f.encoder, f.target, clear, &mut |_, _| {});
}

impl EffectCompositor for GlassCompositor {
    fn render(&mut self, f: &mut PaintFrame<'_>) {
        if self
            .gpu
            .as_ref()
            .is_some_and(|gpu| gpu.key != f.device_key() || gpu.format != f.format)
        {
            self.release_gpu();
        }
        CAPTURES.with(|count| count.set(0));
        super::reset_last_frame_stats();
        super::note_render();
        let plan::FramePlan {
            look,
            total_surfaces,
            has_page,
            has_cards,
            regions,
        } = self.plan(f);
        self.drew = !self.surfaces.is_empty();
        if !self.drew {
            self.views = Default::default();
            if let Some(gpu) = &mut self.gpu {
                gpu.release_unused_chains([false; CARD_LIMIT + 2]);
                gpu.release_sources();
            }
            if total_surfaces == 0 && f.effect_slot(CAPTURE).is_none() {
                super::note_default_pass();
                f.draw_ui();
            } else {
                draw_dark_frame(f);
            }
            self.record_identity(f, false);
            return;
        }

        let bytes = self.uniforms.len() * size_of::<Params>();
        if self.gpu.is_none() {
            self.uploaded.clear();
            self.last_frame = None;
            self.gpu = Some(rune::marks::timed(
                ("exo.glass.optics.begin", "exo.glass.optics.end"),
                || Optics::new(f),
            ));
        }
        let gpu = self.gpu.as_mut().unwrap();
        gpu.select(f.queue, look);
        if bytes as u64 > gpu.buffer.size() {
            self.uploaded.clear();
            self.last_frame = None;
            IDENTICAL.set(false);
            gpu.reserve(f.device, bytes);
        }
        let clear = f.clear_color();
        f.prepare_ui();
        let prepared = Prepared::new(f.ui, has_page);
        let backdrops = &prepared.ui.core.backdrops;
        let mut page = None;
        let mut floating_sampled = None;
        let mut used_retained = false;
        let direct = super::optics::direct_sampling();
        let levels = look.blur_levels();
        let mut previous = std::mem::take(&mut self.views);
        let mut in_use = [false; CARD_LIMIT + 2];
        in_use[0] = has_page && !direct;
        if has_cards && !direct {
            assign_views(&mut self.surfaces, &mut previous);
            for surface in &self.surfaces {
                in_use[surface.chain] = true;
            }
        }
        gpu.release_unused_chains(in_use);
        prepared
            .ui
            .draw_with_backdrop(f.encoder, f.target, clear, &mut |phase, site| {
                if !matches!(site.mark, CAPTURE | SINGLE | PAIR) {
                    return;
                }
                let surface = self
                    .surfaces
                    .binary_search_by_key(&site.index, |s| s.index)
                    .ok()
                    .map(|i| &self.surfaces[i]);
                let floating = surface.is_some_and(|s| s.card.is_some());
                let chain = surface.map_or(0, |s| s.chain);
                match phase {
                    EffectPhase::Backdrop(encoder) => {
                        if (site.mark == CAPTURE || (floating && !site.in_layer))
                            && let Some(backdrop) = site.backdrop
                        {
                            let tex = backdrop.texture();
                            let [x, y] = backdrops
                                .iter()
                                .find(|bd| bd.view == *backdrop)
                                .map_or([0, 0], |bd| bd.origin);
                            let source =
                                [x as f32, y as f32, tex.width() as f32, tex.height() as f32];
                            let diffuse_regions = if floating {
                                let mut card_regions = super::regions::BlurRegions::default();
                                if let Some(reach) = surface.and_then(|s| s.reach) {
                                    let local = [
                                        reach[0] - x as f32,
                                        reach[1] - y as f32,
                                        reach[2] - x as f32,
                                        reach[3] - y as f32,
                                    ];
                                    card_regions.include(local, tex.height());
                                }
                                card_regions
                            } else {
                                regions
                            };
                            let area =
                                gpu.diffuse(f.device, encoder, backdrop, diffuse_regions, chain);
                            super::note_blurred_area(area);
                            CAPTURES.with(|count| count.set(count.get() + 1));
                            if floating {
                                floating_sampled = Some((site.index, source));
                                if !direct && chain <= CARD_LIMIT {
                                    self.views[chain - 1] =
                                        previous[chain - 1].map(|view| CardView {
                                            source: Some(source),
                                            levels,
                                            ..view
                                        });
                                }
                            } else {
                                page = Some(source);
                            }
                        }
                    }
                    EffectPhase::Draw(pass) => {
                        let Some(surface) = surface else { return };
                        let target = [
                            site.origin[0],
                            site.origin[1],
                            site.size[0] as f32,
                            site.size[1] as f32,
                        ];
                        super::note_glass_draw();
                        let source = if !floating {
                            page
                        } else if let Some((_, rect)) =
                            floating_sampled.filter(|(i, _)| *i == site.index)
                        {
                            Some(rect)
                        } else if site.in_layer
                            && !direct
                            && chain <= CARD_LIMIT
                            && let Some(view) = previous[chain - 1]
                            && view.levels == levels
                            && view.source.is_some()
                        {
                            self.views[chain - 1] = Some(view);
                            super::note_retained_floating();
                            used_retained = true;
                            view.source
                        } else {
                            super::note_unsampled_floating();
                            None
                        };
                        if source.is_none() {
                            super::note_fallback_draw();
                        }
                        for (offset, uniform) in self.uniforms[surface.start..surface.end]
                            .iter_mut()
                            .enumerate()
                        {
                            uniform.target = target;
                            uniform.source = source.unwrap_or([0., 0., 1., 1.]);
                            uniform.optics[3] = u8::from(source.is_none()) as f32;
                            gpu.draw(pass, site.format, surface.start + offset, chain);
                        }
                    }
                }
            });
        drop(prepared);
        if page.is_none() && floating_sampled.is_none() {
            gpu.release_sources();
        }
        // The encoder hasn't been submitted. Upload dynamic offsets only when they changed.
        if self.uniforms != self.uploaded {
            f.queue
                .write_buffer(&gpu.buffer, 0, bytemuck::cast_slice(&self.uniforms));
            self.uploaded.clear();
            self.uploaded.extend_from_slice(&self.uniforms);
            super::note_uniform_upload();
        }
        self.record_identity(f, used_retained);
    }

    fn release_gpu(&mut self) {
        self.gpu = None;
        self.views = Default::default();
        self.uploaded.clear();
        self.last_frame = None;
        self.drew = false;
        IDENTICAL.set(false);
    }

    // A frame without glass (Increase contrast, a window without a bar) is Rune's own frame,
    // so a due timer that would draw the same instances can still skip it.
    fn draws_own(&self) -> bool {
        self.drew
    }

    fn stable_when_unchanged(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod scissor_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_continuing_unique_cards_can_reuse_a_capture() {
        let surface = |key| Surface {
            index: 1,
            start: 0,
            end: 1,
            card: Some([key, 0, 0]),
            chain: 0,
            reach: None,
        };
        let kept = |key| {
            Some(CardView {
                key: [key, 0, 0],
                source: Some([0., 0., 320., 180.]),
                levels: 3,
            })
        };
        let mut views = [kept(1), kept(2), None, None];
        let mut cards = [surface(2), surface(3)];
        assign_views(&mut cards, &mut views);
        assert_eq!((cards[0].chain, cards[1].chain), (2, 1));
        assert!(views[1].unwrap().source.is_some());
        assert!(views[0].unwrap().source.is_none());
        let mut ambiguous = [surface(2), surface(2), surface(0)];
        assign_views(&mut ambiguous, &mut views);
        assert!(views.iter().all(Option::is_none));
        assert!(ambiguous.iter().all(|s| s.chain > CARD_LIMIT));
    }
}
