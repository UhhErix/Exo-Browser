//! Liquid Glass: one adaptive glass surface for Exo's floating controls (ported from the
//! rune-liquid-glass study on Anomaly Rune fd70f13 to Exo's pinned Rune fork).
//!
//! Install [`compositor`] on the window (`App::effect_compositor`): that turns the material on
//! for views built on the same thread. [`crate::material`] then draws `Material::Bar` and
//! on-art `Material::Control` as Liquid Glass instead of black frost, and falls back to the
//! frost under Increase contrast ([`follow_system`]) and wherever no compositor runs (tests,
//! offscreen proofs). Bars and controls share the page capture. Floating panels sample again
//! at their own paint position, after the scrim or sheet they cover.
//!
//! The glass is clear and adds nothing of its own: no tint (over black it is black), no rim,
//! glint, glow or shadow. Glass never sits in glass; a selection inside a glass bar is a veil.
#![forbid(unsafe_code)]

mod adaptive;
mod compositor;
mod gpu;
mod optics;
mod regions;

pub use adaptive::{diffusion_footprint, max_rim_displacement, reach_margin};

pub use optics::{
    Look, inactive_ink_on_glass, inactive_ink_on_glass_for, look, set_diffusion_override, set_look,
    worst_backdrop_luminance,
};

use std::cell::Cell;

pub use compositor::GlassCompositor;

pub fn backdrop_captures_last_frame() -> u32 {
    compositor::captures()
}

/// Whether the last two tracked frames on this thread had identical glass and paint inputs.
/// Returns false unless the compositor opted into [`GlassCompositor::track_frame_identity`].
pub fn identical_to_last_frame() -> bool {
    compositor::last_identical()
}

/// How many diffusion chain textures this thread has allocated (proofs check reuse).
pub fn blur_texture_allocations() -> u32 {
    BLUR_TEXTURES.with(Cell::get)
}

pub fn reset_blur_texture_allocations() {
    BLUR_TEXTURES.with(|count| count.set(0));
}

pub(super) fn note_blur_texture() {
    BLUR_TEXTURES.with(|count| count.set(count.get() + 1));
}

pub(super) fn note_blur_pass() {
    BLUR_PASSES.with(|count| count.set(count.get() + 1));
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn blur_draws_last_frame() -> u32 {
    BLUR_DRAWS.get()
}

pub(super) fn note_fallback_draw() {
    FALLBACK_DRAWS.with(|count| count.set(count.get() + 1));
}

pub(super) fn note_uniform_upload() {
    UNIFORM_UPLOADS.with(|count| count.set(count.get() + 1));
}

pub(super) fn note_render() {
    RENDERS.with(|count| count.set(count.get() + 1));
}

pub(super) fn note_glass_draw() {
    GLASS_DRAWS.with(|count| count.set(count.get() + 1));
}

pub(super) fn note_unsampled_floating() {
    UNSAMPLED_FLOATING.with(|count| count.set(count.get() + 1));
}

/// Floating glass the last compositor frame drew without sampling the window behind it (inside
/// a fading ancestor's layer, whose backdrop is empty) and with no retained view to fall back
/// on: what used to show as a black card.
pub fn unsampled_floating_last_frame() -> u32 {
    UNSAMPLED_FLOATING.with(Cell::get)
}

pub(super) fn note_retained_floating() {
    RETAINED_FLOATING.with(|count| count.set(count.get() + 1));
}

/// Floating glass the last compositor frame drew from the view of the window kept from an
/// earlier frame, because it faded inside a parent's layer.
pub fn retained_floating_last_frame() -> u32 {
    RETAINED_FLOATING.with(Cell::get)
}

pub(super) fn note_surfaces(total: u32, dark: u32) {
    SURFACES_TOTAL.with(|c| c.set(total));
    SURFACES_DARK.with(|c| c.set(dark));
    SURFACES_ACTIVE.with(|c| c.set(total.saturating_sub(dark)));
}

pub(super) fn note_blurred_area(area: f64) {
    BLURRED_AREA.with(|c| c.set(c.get() + area));
}

pub(super) fn note_reach() {
    REACHES.with(|c| c.set(c.get() + 1));
}

pub(super) fn note_default_pass() {
    DEFAULT_PASS.with(|c| c.set(true));
}

/// Reach rectangles worked out in the last compositor frame; none unless adaptive glass is on.
pub fn reach_evaluations_last_frame() -> u32 {
    REACHES.with(Cell::get)
}

/// Whether the last compositor frame had no glass and went through Rune's own pass.
pub fn default_pass_last_frame() -> bool {
    DEFAULT_PASS.with(Cell::get)
}

/// Blur chain passes encoded in the last compositor frame.
pub fn blur_passes_last_frame() -> u32 {
    BLUR_PASSES.with(Cell::get)
}

/// Glass draws that fell back to solid black in the last compositor frame.
pub fn fallback_draws_last_frame() -> u32 {
    FALLBACK_DRAWS.with(Cell::get)
}

/// Per-surface uniform buffer writes so far on this thread.
pub fn uniform_uploads() -> u32 {
    UNIFORM_UPLOADS.with(Cell::get)
}

/// Compositor render calls so far on this thread.
pub fn renders() -> u32 {
    RENDERS.with(Cell::get)
}

/// Glass surfaces the compositor drew in its last frame.
pub fn glass_draws_last_frame() -> u32 {
    GLASS_DRAWS.with(Cell::get)
}

pub fn surfaces_total_last_frame() -> u32 {
    SURFACES_TOTAL.with(Cell::get)
}

pub fn surfaces_dark_last_frame() -> u32 {
    SURFACES_DARK.with(Cell::get)
}

pub fn surfaces_active_last_frame() -> u32 {
    SURFACES_ACTIVE.with(Cell::get)
}

/// Sum of the source areas blurred by the page and floating captures in the last frame.
pub fn blurred_area_pixels_last_frame() -> f64 {
    BLURRED_AREA.with(Cell::get)
}

pub(super) fn reset_last_frame_stats() {
    BLUR_PASSES.with(|c| c.set(0));
    #[cfg(any(test, feature = "test-support"))]
    BLUR_DRAWS.set(0);
    FALLBACK_DRAWS.with(|c| c.set(0));
    GLASS_DRAWS.with(|c| c.set(0));
    UNSAMPLED_FLOATING.with(|c| c.set(0));
    RETAINED_FLOATING.with(|c| c.set(0));
    SURFACES_TOTAL.with(|c| c.set(0));
    SURFACES_DARK.with(|c| c.set(0));
    SURFACES_ACTIVE.with(|c| c.set(0));
    BLURRED_AREA.with(|c| c.set(0.0));
    REACHES.with(|c| c.set(0));
    DEFAULT_PASS.with(|c| c.set(false));
}

pub fn reset_frame_stats() {
    BLUR_PASSES.with(|c| c.set(0));
    #[cfg(any(test, feature = "test-support"))]
    BLUR_DRAWS.set(0);
    FALLBACK_DRAWS.with(|c| c.set(0));
    BLUR_TEXTURES.with(|c| c.set(0));
    UNIFORM_UPLOADS.with(|c| c.set(0));
    RENDERS.with(|c| c.set(0));
    GLASS_DRAWS.with(|c| c.set(0));
    UNSAMPLED_FLOATING.with(|c| c.set(0));
    SURFACES_TOTAL.with(|c| c.set(0));
    SURFACES_DARK.with(|c| c.set(0));
    SURFACES_ACTIVE.with(|c| c.set(0));
    BLURRED_AREA.with(|c| c.set(0.0));
    REACHES.with(|c| c.set(0));
    DEFAULT_PASS.with(|c| c.set(false));
}
use rune::{Cx, El};

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    static BLUR_TEXTURES: Cell<u32> = const { Cell::new(0) };
    #[cfg(any(test, feature = "test-support"))]
    static BLUR_DRAWS: Cell<u32> = const { Cell::new(0) };
    static BLUR_PASSES: Cell<u32> = const { Cell::new(0) };
    static FALLBACK_DRAWS: Cell<u32> = const { Cell::new(0) };
    static UNIFORM_UPLOADS: Cell<u32> = const { Cell::new(0) };
    static RENDERS: Cell<u32> = const { Cell::new(0) };
    static GLASS_DRAWS: Cell<u32> = const { Cell::new(0) };
    static UNSAMPLED_FLOATING: Cell<u32> = const { Cell::new(0) };
static RETAINED_FLOATING: Cell<u32> = const { Cell::new(0) };
    static SURFACES_TOTAL: Cell<u32> = const { Cell::new(0) };
    static SURFACES_DARK: Cell<u32> = const { Cell::new(0) };
    static SURFACES_ACTIVE: Cell<u32> = const { Cell::new(0) };
    static BLURRED_AREA: Cell<f64> = const { Cell::new(0.0) };
    static REACHES: Cell<u32> = const { Cell::new(0) };
    static DEFAULT_PASS: Cell<bool> = const { Cell::new(false) };
    static ADAPTIVE_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
    static PLAIN: Cell<bool> = const { Cell::new(false) };
    static CAPTURE_PLACED: Cell<bool> = const { Cell::new(false) };
    static LAST: Cell<Option<bool>> = const { Cell::new(None) };
    static SWITCHED: Cell<bool> = const { Cell::new(false) };
}

/// The compositor for a window that shows Liquid Glass. Building it turns the material on for
/// views built on this thread, so install it on the window whose view runs here.
pub fn compositor() -> GlassCompositor {
    INSTALLED.with(|on| on.set(true));
    GlassCompositor::default()
}

/// Turns the material off again on this thread (a proof that built [`compositor`] puts it back).
pub fn uninstall() {
    INSTALLED.with(|on| on.set(false));
    set_diffusion_override(None);
}

/// Only `EXO_GLASS_ADAPTIVE=1` opts in. Proofs override the process default per thread.
pub fn set_adaptive_override(value: Option<bool>) {
    ADAPTIVE_OVERRIDE.with(|slot| slot.set(value));
}

pub(super) fn adaptive_enabled() -> bool {
    ADAPTIVE_OVERRIDE.with(Cell::get).unwrap_or_else(|| {
        static ENV_DEFAULT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ENV_DEFAULT.get_or_init(|| {
            std::env::var_os("EXO_GLASS_ADAPTIVE").is_some_and(|value| value == "1")
        })
    })
}

/// Follow the system each frame: Increase contrast puts the frost back. Windows' Transparency
/// effects switch doesn't: this glass shows the app's own page, never the desktop.
pub fn follow_system(increased_contrast: bool) {
    PLAIN.with(|plain| plain.set(increased_contrast));
    let now = liquid();
    if LAST
        .with(|last| last.replace(Some(now)))
        .is_some_and(|before| before != now)
    {
        SWITCHED.with(|switched| switched.set(true));
    }
}

/// Just after the material switched at run time, an empty element that drops every cached
/// subtree (`rune::memo`) built with the other material when it mounts. Add it to the view's root.
pub fn switch_marker<S: 'static>() -> Option<El> {
    SWITCHED.with(Cell::get).then(|| {
        rune::el()
            .key("glass-material-switched")
            .size(0.0, 0.0)
            .on_mount(|_: &mut S, tx| {
                SWITCHED.with(|switched| switched.set(false));
                tx.invalidate_memos_by_prefix("");
            })
    })
}

/// Whether glass draws as Liquid Glass on this thread (else the frosted material).
pub fn liquid() -> bool {
    INSTALLED.with(Cell::get) && !PLAIN.with(Cell::get)
}

/// Increase contrast while a compositor is installed: glass surfaces are solid `bar_still`.
pub fn solid_fallback() -> bool {
    INSTALLED.with(Cell::get) && PLAIN.with(Cell::get)
}

/// Exo's glass for a rounded surface. Bars and controls share the backdrop capture
/// taken by the first `frame_capture()` painted before it; when `interactive` a press deepens
/// the lens, except under reduced motion. Only while [`liquid`].
pub fn surface(el: El, interactive: bool) -> El {
    rounded_surface(el, interactive)
}

pub fn page_toolbar(node: El, page: crate::Ground) -> El {
    use crate::{Ground, Material, material};
    if page == Ground::Void || solid_fallback() {
        return crate::material::still_toolbar(node);
    }
    if !liquid() {
        return material(node, Material::Smoke, Ground::Void);
    }
    material(node, Material::Bar, page).effect_backdrop(false)
}

pub fn begin_frame() {
    CAPTURE_PLACED.set(false);
}

pub fn frame_capture() -> El {
    if liquid() && !CAPTURE_PLACED.replace(true) {
        rune::el()
            .key("glass-frame-capture")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .inert()
            .a11y_hidden()
            .effect(CAPTURE)
            .effect_backdrop(true)
    } else {
        rune::el()
    }
}

/// Whether this effect slot is one of Exo's glass surfaces.
pub fn is_glass_surface(slot: rune::EffectSlot<'_>) -> bool {
    matches!(slot.mark, SINGLE | PAIR | PARTNER)
}

/// The one overlay layer painted after the frame's capture where controls painted earlier in the
/// content stream mount their glass copies.
pub const GLASS_OVERLAY: rune::OverlayTarget = rune::OverlayTarget::new("exo-glass-controls");

/// Lays out a placeholder in flow and mounts `control` at the same rect on the overlay layer that
/// paints after the frame capture. `height` is the control's fixed height.
pub fn portal_above_capture(
    anchor_key: String,
    width: f32,
    height: f32,
    control: El,
    visible: bool,
) -> El {
    let anchor = rune::el().key(anchor_key.clone()).size(width, height);
    let mut content = control
        .anchored(anchor_key, rune::Side::Top, rune::Align::Start, -height)
        .anchored_unscaled();
    if !visible {
        content = content.opacity(0.0).inert().a11y_hidden();
    }
    anchor.portal(GLASS_OVERLAY, content)
}

// A floating plane sees everything painted up to its slot, including modal dimming.
pub(crate) fn floating_surface(el: El) -> El {
    use std::hash::{DefaultHasher, Hash, Hasher};
    // Three exactly representable integers carry the key through Rune's effect data.
    let id = el.key_ref().map_or(0, |key| {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    });
    let data = [
        1.,
        (id & 0xff_ffff) as f32,
        ((id >> 24) & 0xff_ffff) as f32,
        (id >> 48) as f32,
    ];
    rounded_surface(el, false)
        .effect_data(data)
        .effect_backdrop(true)
        .effect_fallback_border(0., crate::TRANSPARENT)
}

pub fn floats() -> bool {
    liquid()
}

pub fn is_floating(slot: rune::EffectSlot<'_>) -> bool {
    slot.mark == SINGLE && slot.data[0] == 1.
}

pub fn floating_ink(original: rune::Color) -> rune::Color {
    if floats() {
        if original == crate::fg_tertiary() {
            inactive_ink_on_glass_for(0.035)
        } else {
            crate::fg_quiet()
        }
    } else {
        original
    }
}

pub fn rounded_surface(el: El, interactive: bool) -> El {
    let mut glass = LiquidGlass {
        still: crate::motion_reduced() || !interactive,
        ..LiquidGlass::default()
    };
    if interactive {
        glass = glass.interactive();
    }
    el.liquid_glass(glass)
}

/// The rounded rects (window pixels) of the glass this thread's compositor drew in its last
/// frame, for proofs: where glass is, and that no glass sits in other glass.
pub fn drawn_last_frame() -> Vec<[f32; 4]> {
    compositor::drawn()
}

const CAPTURE: u32 = 0x474c_4100;
const SINGLE: u32 = CAPTURE + 1;
const PAIR: u32 = CAPTURE + 2;
const PARTNER: u32 = CAPTURE + 3;
// Past the outline the glass draws only its antialiased edge.
const BLEED: f32 = 2.0;
const PRESS: u32 = CAPTURE + 4;

fn press_signal(control: El) -> (El, El) {
    let energy = rune::Live::new(0.0_f32);
    let signal = rune::el()
        .absolute(2., 2.)
        .size(1., 1.)
        .a11y_hidden()
        .child(
            rune::el()
                .size(1., 1.)
                .effect(PRESS)
                .effect_applies_opacity(true)
                .live_opacity(energy.smooth(crate::MOTION_FAST)),
        );
    let control = control.on_pressing_change_any(move |down, tx| {
        energy.set(if down { 1.0 } else { 0.0 });
        tx.live_only();
    });
    (control, signal)
}

pub fn icon_plate(button: El, size: f32, _icon: f32) -> El {
    let plate = rounded_surface(
        rune::el().size(size, size).radius(crate::RADIUS_PILL),
        false,
    );
    if crate::motion_reduced() {
        return plate.child(button);
    }
    let (button, signal) = press_signal(button);
    plate.child(signal).child(button)
}

/// Describes how a surface participates in the scene. Its optical properties
/// come from the pixels behind it, the shape and the current interaction.
#[derive(Clone, Copy, Debug, Default)]
pub struct LiquidGlass {
    interactive: bool,
    still: bool,
    opaque: bool,
}

impl LiquidGlass {
    /// In an application, use this constructor on each view update so that
    /// changes to the OS accessibility preferences take effect immediately.
    pub fn new<S>(cx: &Cx<S>) -> Self {
        Self {
            still: cx.is_reduced_motion(),
            opaque: cx.system_increased_contrast(),
            ..Self::default()
        }
    }

    /// Disable the press response.
    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.still = reduced;
        self
    }

    /// Apply spring-loaded touch feedback without taking over the control's action.
    pub fn interactive(mut self) -> Self {
        self.interactive = true;
        self
    }

    /// Put all the glass in `build` on one optical plane. Use the supplied
    /// material for its descendants. Keep these in one render layer without
    /// intermediate backdrop effects; a separate plane needs a fresh capture.
    pub fn container(self, host: El, build: impl FnOnce(El, Self) -> El) -> El {
        if self.opaque {
            return build(host, self);
        }
        build(host, self)
    }

    /// Place two siblings in one smooth union, preserving separate hit targets
    /// and springs. Add them together via `El::children` within the same clip.
    pub fn pair(self, first: El, second: El) -> [El; 2] {
        [self.apply(first, PAIR), self.apply(second, PARTNER)]
    }

    fn apply(self, el: El, mark: u32) -> El {
        if self.opaque {
            return el
                .fill(crate::tokens::bar_still())
                .border(1.0, crate::tokens::glass_edge());
        }
        let active = self.interactive && !self.still;
        let mut el = el
            .effect(mark)
            .effect_bleed(BLEED)
            .effect_applies_opacity(true)
            // CPU frames while the GPU starts: the still black bar it replaces.
            .effect_fallback(crate::tokens::bar_still())
            .effect_fallback_border(1.0, crate::tokens::glass_edge());
        if active {
            let (button, signal) = press_signal(el);
            el = button.child(signal);
        }
        el
    }
}

pub trait GlassExt {
    /// Render glass inside this element's rounded outline and beneath its children.
    fn liquid_glass(self, material: LiquidGlass) -> Self;
}

impl GlassExt for El {
    fn liquid_glass(self, material: LiquidGlass) -> Self {
        material.apply(self, SINGLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ground, Material, material};
    use rune::{Env, Runtime, el};

    #[test]
    fn glass_button_only_deepens_on_press_and_honours_system_preferences() {
        for (reduce, contrast) in [(false, false), (true, false), (false, true)] {
            let mut rt = Runtime::new(
                0,
                |_: &i32, cx| {
                    el().size(48., 48.)
                        .radius(24.)
                        .hit()
                        .liquid_glass(LiquidGlass::new(cx).interactive())
                        .on_press(|s: &mut i32| *s += 1)
                },
                (48., 48.),
                Env::new(true, 1.),
            );
            rt.set_system_reduced_motion(reduce);
            rt.set_system_increased_contrast(contrast);
            rt.frame(0.);
            rt.pointer_move(24., 24.);
            rt.settle_all();
            rt.frame(1.);
            if contrast {
                assert!(rt.effect_slot(SINGLE).is_none());
                assert!(!rt.instances().is_empty());
            } else {
                let slot = rt.effect_slot(SINGLE).expect("glass button");
                assert_eq!(slot.scale, 1.);
                assert!(
                    rt.effect_slot(PRESS)
                        .is_none_or(|signal| signal.opacity < 0.01)
                );
            }
            rt.pointer_down(24., 24.);
            for _ in 0..48 {
                rt.frame(1.0 / 60.0);
            }
            if !contrast {
                let slot = rt.effect_slot(SINGLE).unwrap();
                assert_eq!(slot.scale, 1.);
                assert_eq!(slot.rect, [0., 0., 48., 48.]);
                assert_eq!(
                    rt.effect_slot(PRESS).map(|signal| signal.opacity > 0.5),
                    (!reduce).then_some(true)
                );
            }
            rt.pointer_up(24., 24.);
            for _ in 0..48 {
                rt.frame(1.0 / 60.0);
            }
            assert_eq!(rt.state, 1);
            if !contrast && !reduce {
                assert!(
                    rt.effect_slot(PRESS)
                        .is_none_or(|signal| signal.opacity < 0.01)
                );
            }
        }
    }

    #[test]
    fn glass_bar_and_control_share_one_capture_but_only_the_control_reacts() {
        let _compositor = compositor();
        follow_system(false);
        let mut rt = Runtime::new(
            (),
            |_, _| {
                begin_frame();
                let bar = material(el().size(160., 48.), Material::Bar, Ground::Glass);
                let button = material(el().size(48., 48.), Material::Control, Ground::Art);
                rune::col().child(frame_capture()).child(
                    rune::row()
                        .child(bar)
                        .child(button.on_press(|_: &mut ()| {})),
                )
            },
            (240., 60.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let slots: Vec<_> = rt.effect_slots().collect();
        assert_eq!(slots.len(), 3);
        assert_eq!(slots.iter().filter(|s| s.backdrop).count(), 1);
        assert_eq!(slots[0].mark, CAPTURE);
        assert_eq!([slots[1].mark, slots[2].mark], [SINGLE, SINGLE]);
        rt.pointer_move(184., 24.);
        rt.pointer_down(184., 24.);
        for _ in 0..48 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rt.effect_slot(PRESS)
                .is_some_and(|signal| signal.opacity > 0.5)
        );
        follow_system(true);
        rt.invalidate();
        rt.frame(1.);
        assert!(rt.effect_slots().next().is_none());
        follow_system(false);
        uninstall();
    }

    #[test]
    fn an_unchanged_glass_frame_can_be_skipped() {
        use rune::EffectCompositor;
        assert!(compositor().stable_when_unchanged());
        uninstall();
    }
}
