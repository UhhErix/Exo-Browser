//! Adaptive glass: decide on the CPU from the paint instance list which glass surfaces can see
//! anything but the window's pure black background, and derive their optical reach.

use rune::render::{Instance, Kind};

use super::Look;

/// Maximum rim displacement the pressed displacement table can pull from outside the shape:
/// the largest pressed table entry (its peak at `t = 0`) times the band width.
pub fn max_rim_displacement(look: Look, bezel: f32) -> f32 {
    bezel * look.peak_at_pressure(1.0)
}

/// Maximum support along either axis in window pixels. The first downsample
/// can have any phase because the texture bucket rounds up. Later levels
/// halve exactly. The upsample's extreme taps land at quarter phases.
pub fn diffusion_footprint(look: Look, scale: f32) -> f32 {
    let coarse = 2. * look.final_divisor();
    let down = 2. + 1.5 * (coarse - 2.);
    let up = 1.75 * coarse;
    let tent = (look.lens(scale)[2] + 1.) * look.final_divisor();
    down + up + tent
}

/// Include outline antialiasing and one coarsest texel of slack before grid rounding.
pub fn reach_margin(look: Look, scale: f32, bezel: f32) -> f32 {
    max_rim_displacement(look, bezel)
        + diffusion_footprint(look, scale)
        + 0.5
        + 2. * look.final_divisor()
}

pub(super) fn reach_for_shape(
    [x, y, w, h]: [f32; 4],
    bezel: f32,
    bridge: f32,
    scale: f32,
    look: Look,
) -> [f32; 4] {
    super::note_reach();
    // The smooth union subtracts bridge * weight * (1 - weight) from distance.
    let margin = reach_margin(look, scale, bezel) + bridge * 0.25;
    let grid = 2. * look.final_divisor();
    [
        ((x - margin) / grid).floor() * grid,
        ((y - margin) / grid).floor() * grid,
        ((x + w + margin) / grid).ceil() * grid,
        ((y + h + margin) / grid).ceil() * grid,
    ]
}

pub(super) fn union_reach(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

pub(super) fn intersects(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

// A black capture can still cover a coloured destination. Check the intervening
// paint in painter order. The caller checks earlier glass using its actual quads.
pub(super) fn destination_is_black(
    instances: &[Instance],
    capture: Option<u32>,
    draw: u32,
    bounds: [f32; 4],
) -> bool {
    let Some(paint) = capture.and_then(|i| instances.get(i as usize + 1..draw as usize)) else {
        return false;
    };
    paint.iter().all(|instance| {
        if matches!(
            instance.effect_mark(),
            Some(super::SINGLE | super::PAIR | super::PARTNER | super::PRESS)
        ) {
            // A later capture can overwrite Rune's shared direct-sampling texture.
            return instance.params[0] == 0. || !super::optics::direct_sampling();
        }
        if matches!(
            instance.kind(),
            None | Some(Kind::Layer | Kind::LayerEnd | Kind::Effect | Kind::BackdropBlur)
        ) {
            return false;
        }
        instance.damage_quad_bounds().is_some_and(|(x, y, r, b)| {
            let rect = [x, y, r, b];
            rect.into_iter().all(f32::is_finite) && !intersects(rect, bounds)
        })
    })
}

fn has_colour(c: [f32; 4]) -> bool {
    c[3] != 0.0 && c[..3] != [0.0; 3]
}

fn may_add_colour(i: &Instance, kind: Kind) -> bool {
    match kind {
        Kind::Rect => has_colour(i.fill) || (i.params[0] != 0.0 && has_colour(i.border)),
        Kind::Shadow | Kind::Inset | Kind::Segment | Kind::Triangle => has_colour(i.fill),
        Kind::Image | Kind::Glyph => i.fill[3] != 0.0,
        // Gradients can have additional stops; texture colours aren't in the instance.
        _ => true,
    }
}

#[derive(Default)]
pub(super) struct Coverage {
    paint: Vec<[f32; 4]>,
    bounded: bool,
}

impl Coverage {
    pub fn prepare(&mut self, black: bool, instances: &[Instance], capture: Option<u32>) {
        self.paint.clear();
        self.bounded = false;
        let Some(source) = capture
            .filter(|_| black)
            .and_then(|end| instances.get(..end as usize))
        else {
            return;
        };
        let mut depth = 0u32;
        for instance in source {
            let Some(kind) = instance.kind() else { return };
            match kind {
                Kind::Layer => {
                    // Only plain source-over opacity can leave child bounds unchanged.
                    if instance.layer_transform().is_some()
                        || instance.params[0] != 0.0
                        || instance.params[2] != 0.0
                        || instance.params[3] != 0.0
                    {
                        return;
                    }
                    depth += 1;
                    continue;
                }
                Kind::LayerEnd => {
                    let Some(next) = depth.checked_sub(1) else {
                        return;
                    };
                    depth = next;
                    continue;
                }
                Kind::Effect | Kind::BackdropBlur => return,
                _ if !may_add_colour(instance, kind) => continue,
                _ => {}
            }
            let Some([l, t, r, b]) = instance.quad_bounds() else {
                return;
            };
            let [cl, ct, cr, cb] = instance.clip;
            if ![l, t, r, b, cl, ct, cr, cb].into_iter().all(f32::is_finite) || l > r || t > b {
                return;
            }
            // Rune expands the primitive for rotation, shadow and softening. Preserve
            // fractional clip coverage and a pixel of rasterization slack.
            let rect = [
                l.max(cl) - 1.,
                t.max(ct) - 1.,
                r.min(cr) + 1.,
                b.min(cb) + 1.,
            ];
            if rect[0] < rect[2] && rect[1] < rect[3] {
                self.paint.push(rect);
            }
        }
        self.bounded = depth == 0;
    }

    pub fn dark(&self, reaches: &[[f32; 4]]) -> bool {
        self.bounded
            && !reaches.is_empty()
            && reaches.iter().all(|&r| {
                r.into_iter().all(f32::is_finite) && !self.paint.iter().any(|&p| intersects(p, r))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::render::{Instance, KIND_EFFECT, KIND_GRADIENT, KIND_IMAGE, KIND_RECT, NO_CLIP};

    fn surface_is_dark(
        black: bool,
        instances: &[Instance],
        capture: Option<u32>,
        reaches: &[[f32; 4]],
    ) -> bool {
        let mut coverage = Coverage::default();
        coverage.prepare(black, instances, capture);
        coverage.dark(reaches)
    }

    #[test]
    fn expanded_quads_and_uncertain_inputs_stay_active() {
        use rune::render::{KIND_GLYPH, KIND_SHADOW};
        let reach = [[10., 10., 80., 80.]];
        for (kind, sigma) in [(KIND_GRADIENT, 7.), (KIND_SHADOW, 4.)] {
            let mut ink = rect_instance(kind, [90., 20., 20., 40.], [1.; 4], NO_CLIP);
            ink.params[2] = sigma;
            assert!(!surface_is_dark(true, &[ink], Some(1), &reach));
        }
        let mut glyph = rect_instance(KIND_GLYPH, [90., 8., 8., 76.], [1.; 4], NO_CLIP);
        glyph.params[0] = std::f32::consts::FRAC_PI_2;
        assert!(!surface_is_dark(true, &[glyph], Some(1), &reach));
        let mut ink = rect_instance(KIND_RECT, [90., 8., 8., 76.], [1.; 4], NO_CLIP);
        ink.rect[0] = f32::NAN;
        assert!(!surface_is_dark(true, &[ink], Some(1), &reach));
        assert!(!surface_is_dark(true, &[], Some(1), &reach));
        let mut coverage = Coverage::default();
        coverage.prepare(true, &[glyph], Some(1));
        assert!(!coverage.dark(&reach));
        coverage.prepare(true, &[], Some(0));
        assert!(coverage.dark(&reach));
        assert!(!coverage.dark(&[[f32::NAN; 4]]));
    }

    fn rect_instance(kind: f32, rect: [f32; 4], fill: [f32; 4], clip: [f32; 4]) -> Instance {
        Instance {
            rect,
            radii: [0.0; 4],
            fill,
            border: [0.0; 4],
            params: [0.0, kind, 0.0, 0.0],
            uv: [0.0; 4],
            clip,
            fade: [0; 4],
        }
    }

    #[test]
    fn adaptive_reach_matches_rim_table_and_diffusion_chain() {
        for look in Look::ALL {
            let pressed = look.tables()[1];
            let peak = pressed.iter().fold(0.0_f32, |max, &value| max.max(value));
            let bezel = look.bezel(480.0, 56.0, 28.0, 1.0);
            assert!((max_rim_displacement(look, bezel) - bezel * peak).abs() < 1e-6);
            let coarse = if look.blur_levels() == 2 { 4. } else { 8. };
            let down = if coarse == 4. { 2. + 3. } else { 2. + 3. + 6. };
            let expected = down + 1.75 * coarse + (look.lens(1.)[2] + 1.) * coarse * 0.5;
            assert!((diffusion_footprint(look, 1.) - expected).abs() < 1e-4);
            for scale in [1., 1.25, 1.5, 2.] {
                let shape = [100.25, 45.45, 156., 56.];
                let bridge = 29.12;
                let reach = reach_for_shape(shape, bezel, bridge, scale, look);
                let pad =
                    peak * bezel + diffusion_footprint(look, scale) + 0.5 + coarse + bridge * 0.25;
                assert!(reach[0] <= shape[0] - pad && reach[1] <= shape[1] - pad);
                assert!(
                    reach[2] >= shape[0] + shape[2] + pad && reach[3] >= shape[1] + shape[3] + pad
                );
                assert!(reach.into_iter().all(|edge| edge % coarse == 0.));
            }
        }
    }

    #[test]
    fn adaptive_unknown_kind_inside_reach_is_coloured() {
        let reach = [0.0, 0.0, 100.0, 100.0];
        let unknown = rect_instance(99.0, [20.0, 20.0, 10.0, 10.0], [0.0; 4], NO_CLIP);
        assert!(
            !surface_is_dark(true, &[unknown], Some(1), &[reach]),
            "unknown kind inside reach was treated as dark"
        );
        let outside = rect_instance(99.0, [200.0, 20.0, 10.0, 10.0], [0.0; 4], NO_CLIP);
        assert!(!surface_is_dark(true, &[outside], Some(1), &[reach]));
    }

    #[test]
    fn adaptive_clipped_and_zero_alpha_instances_are_dark() {
        let reach = [0.0, 0.0, 100.0, 100.0];
        let white = [1.0, 1.0, 1.0, 1.0];
        let zero = rect_instance(KIND_RECT, [20.0, 20.0, 10.0, 10.0], [0.0; 4], NO_CLIP);
        assert!(surface_is_dark(true, &[zero], Some(1), &[reach]));
        let clipped = rect_instance(
            KIND_RECT,
            [20.0, 20.0, 10.0, 10.0],
            white,
            [300.0, 300.0, 400.0, 400.0],
        );
        assert!(surface_is_dark(true, &[clipped], Some(1), &[reach]));
        let black = rect_instance(
            KIND_RECT,
            [20.0, 20.0, 10.0, 10.0],
            [0.0, 0.0, 0.0, 1.0],
            NO_CLIP,
        );
        assert!(surface_is_dark(true, &[black], Some(1), &[reach]));
        let white = rect_instance(KIND_RECT, [20.0, 20.0, 10.0, 10.0], white, NO_CLIP);
        assert!(!surface_is_dark(true, &[white], Some(1), &[reach]));
        let clear_white = rect_instance(KIND_RECT, [20.0, 20.0, 10.0, 10.0], [1.0; 4], NO_CLIP);
        assert!(!surface_is_dark(false, &[clear_white], Some(1), &[reach]));
        let gradient = rect_instance(
            KIND_GRADIENT,
            [20.0, 20.0, 10.0, 10.0],
            [0.0, 0.0, 0.0, 1.0],
            NO_CLIP,
        );
        let mut gradient = gradient;
        gradient.uv = [1.0, 1.0, 1.0, 1.0];
        assert!(!surface_is_dark(true, &[gradient], Some(1), &[reach]));
        let image_zero = rect_instance(
            KIND_IMAGE,
            [20.0, 20.0, 10.0, 10.0],
            [1.0, 1.0, 1.0, 0.0],
            NO_CLIP,
        );
        assert!(surface_is_dark(true, &[image_zero], Some(1), &[reach]));
        let image = rect_instance(
            KIND_IMAGE,
            [20.0, 20.0, 10.0, 10.0],
            [1.0, 1.0, 1.0, 1.0],
            NO_CLIP,
        );
        assert!(!surface_is_dark(true, &[image], Some(1), &[reach]));
        let effect = rect_instance(KIND_EFFECT, [20.0, 20.0, 10.0, 10.0], [0.0; 4], NO_CLIP);
        assert!(!surface_is_dark(true, &[effect], Some(1), &[reach]));
    }
}
