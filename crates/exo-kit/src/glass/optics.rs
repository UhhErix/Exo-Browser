use std::cell::Cell;

use rune::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    Calm,
    CalmSoft,
    CalmClear,
    #[default]
    Bold,
    /// Comparison look with a radius-wide bend, using the current refraction model.
    Deep,
}

impl Look {
    pub const ALL: [Look; 5] = [
        Self::Calm,
        Self::CalmSoft,
        Self::CalmClear,
        Self::Bold,
        Self::Deep,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Calm => "calm",
            Self::CalmSoft => "calm-soft",
            Self::CalmClear => "calm-clear",
            Self::Bold => "bold",
            Self::Deep => "deep",
        }
    }

    pub fn from_name(name: &str) -> Self {
        match name {
            "calm" => Self::Calm,
            "calm-soft" => Self::CalmSoft,
            "calm-clear" => Self::CalmClear,
            "deep" => Self::Deep,
            _ => Self::Bold,
        }
    }

    /// Rim bend band width in logical pixels; `None` keeps the old full-radius reference.
    pub fn band(self) -> Option<f32> {
        match self {
            Self::Calm | Self::CalmSoft => Some(16.0),
            Self::CalmClear => Some(12.0),
            Self::Bold => Some(20.0),
            Self::Deep => None,
        }
    }

    /// Gaussian-equivalent sigma in logical pixels before the device scale.
    pub fn diffusion(self) -> f32 {
        match self {
            Self::Calm => 10.0,
            Self::CalmSoft => 14.0,
            Self::CalmClear => 7.0,
            Self::Bold | Self::Deep => 12.0,
        }
    }

    pub fn knee(self) -> f32 {
        match self {
            Self::Calm => 0.10,
            Self::CalmSoft => 0.09,
            Self::CalmClear | Self::Bold | Self::Deep => 0.10,
        }
    }

    pub fn saturation(self) -> f32 {
        match self {
            Self::Calm => 1.25,
            Self::CalmSoft => 1.30,
            Self::CalmClear => 1.20,
            Self::Bold => 1.55,
            Self::Deep => 1.25,
        }
    }

    fn effective_diffusion(self) -> f32 {
        diffusion_override().unwrap_or_else(|| self.diffusion())
    }

    /// Downsample levels in the diffusion chain: the clear look stops at 1/4 and returns to 1/2.
    pub fn blur_levels(self) -> usize {
        if self.effective_diffusion() <= 8.0 {
            2
        } else {
            3
        }
    }

    pub fn final_divisor(self) -> f32 {
        if self.blur_levels() == 2 { 2.0 } else { 4.0 }
    }

    /// Rim bend band width in device pixels: `min(radius, band)`.
    pub fn bezel(self, width: f32, height: f32, radius: f32, scale: f32) -> f32 {
        let h = width.min(height);
        let r = radius.abs().min(h * 0.5);
        match self.band() {
            Some(band) => r.min(band * scale),
            None => r,
        }
    }

    fn peak(self) -> f32 {
        match self {
            Self::Bold => 0.72,
            _ => 0.55,
        }
    }

    pub(super) fn peak_at_pressure(self, press: f32) -> f32 {
        self.peak() * (1.0 + 0.15 * press)
    }

    fn slope_limit(self) -> f32 {
        0.85
    }

    // Only the three-level chain keeps the first downsample after the upsample.
    fn rim_detail(self) -> f32 {
        if self == Self::Bold && self.blur_levels() == 3 {
            0.28
        } else {
            0.0
        }
    }

    pub(super) fn floating_lens(self, scale: f32) -> [f32; 4] {
        let tent = if self.effective_diffusion() <= 0. {
            0.
        } else {
            (18.0 * scale / (self.final_divisor() * 3.0)).clamp(0.65, 2.5)
        };
        [self.saturation(), 0.035, tent, self.rim_detail()]
    }

    pub(super) fn lens(self, scale: f32) -> [f32; 4] {
        let sigma = self.effective_diffusion() * scale;
        let tent = if sigma <= 0.0 {
            0.0
        } else {
            (sigma / (self.final_divisor() * 3.0)).clamp(0.65, 2.5)
        };
        [self.saturation(), self.knee(), tent, self.rim_detail()]
    }

    fn ray(t: f64) -> f64 {
        let x = 1.0 - t;
        let height = (1.0 - x.powi(4)).sqrt().sqrt();
        let incidence = x.powi(3).atan2(height.powi(3));
        let refraction = (incidence.sin() / 1.5).asin();
        (incidence - refraction).tan()
    }

    fn displacement(self, press: f32) -> [f32; SAMPLES] {
        let peak = self.peak_at_pressure(press);
        let last = (SAMPLES - 1) as f64;
        let scale = f64::from(peak) / Self::ray(0.0);
        let max_step = f64::from(self.slope_limit()) / last;
        let mut previous = f64::from(peak);
        let mut curve: [f32; SAMPLES] = std::array::from_fn(|i| {
            let bend = Self::ray(i as f64 / last) * scale;
            previous = bend.clamp(previous - max_step, previous);
            previous as f32
        });
        // Reach zero with zero slope so the rim band ends without a kink.
        curve[SAMPLES - 1] = 0.0;
        curve[SAMPLES - 2] = 0.0;
        curve
    }

    pub(super) fn tables(self) -> [[f32; SAMPLES]; 2] {
        [self.displacement(0.0), self.displacement(1.0)]
    }
}

thread_local! {
    static LOOK: Cell<Look> = Cell::new(Look::from_name(
        std::env::var("EXO_GLASS_LOOK").as_deref().unwrap_or(""),
    ));
    static DIFFUSION_OVERRIDE: Cell<Option<f32>> = const { Cell::new(None) };
}

pub fn set_look(look: Look) {
    LOOK.set(look);
}

pub fn look() -> Look {
    LOOK.get()
}

/// Diffusion strength override for proofs/tests: `Some(0.0)` samples the capture directly at
/// 1:1 without the blur chain; `None` uses each look's diffusion.
pub fn set_diffusion_override(value: Option<f32>) {
    DIFFUSION_OVERRIDE.with(|slot| slot.set(value));
}

pub(super) fn direct_sampling() -> bool {
    diffusion_override().is_some_and(|value| value <= 0.0)
}

pub(super) fn diffusion_override() -> Option<f32> {
    DIFFUSION_OVERRIDE.with(Cell::get)
}

const SAMPLES: usize = 256;

/// Luminance of the brightest backdrop the soft knee lets through, in linear light.
pub fn worst_backdrop_luminance(knee: f32) -> f32 {
    knee + (1.0 - knee) / (1.0 + 16.0 * (1.0 - knee))
}

/// The dimmest white ink that still reads at 3.0:1 over the worst backdrop the knee allows.
pub fn inactive_ink_on_glass_for(knee: f32) -> Color {
    let worst = worst_backdrop_luminance(knee);
    let light = (3.0 * (worst + 0.05) - 0.05 + 0.005).clamp(0.0, 1.0);
    Color {
        r: light,
        g: light,
        b: light,
        a: 1.0,
    }
}

/// Inactive ink on glass for the current look.
pub fn inactive_ink_on_glass() -> Color {
    inactive_ink_on_glass_for(look().knee())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_rays_never_fold_even_when_pressed() {
        for look in Look::ALL {
            let [rest, pressed] = look.tables();
            let peak = look.peak();
            let limit = look.slope_limit();
            assert_eq!(rest.len(), 256);
            for (table, expected) in [(rest, peak), (pressed, peak * 1.15)] {
                assert_eq!(table[0], expected);
                assert_eq!(table[255], 0.);
                assert_eq!(table[254], 0.);
                assert_eq!((table[254] - table[255]).abs(), 0.0);
                for pair in table.windows(2) {
                    let slope = (pair[0] - pair[1]) * 255.;
                    assert!(
                        (0.0..=limit + 0.00002).contains(&slope),
                        "{look:?} {pair:?}: {slope}"
                    );
                }
            }
            assert!(pressed.iter().zip(rest).all(|(a, b)| *a >= b));
        }
        assert!((Look::ray(0.0) - 1.25_f64.sqrt()).abs() < 1e-10);
        assert!((Look::ray(0.5) - 0.044).abs() < 0.001);
    }

    #[test]
    fn glass_bezel_uses_device_dimensions_and_band_width() {
        for scale in [1., 1.5, 2.] {
            for (w, h, r) in [
                (200.0_f32, 48.0_f32, 999.0_f32),
                (36.0, 36.0, 18.0),
                (320.0, 120.0, 24.0),
                (56.0, 12.0, 6.0),
            ] {
                let corner = r.min(w.min(h) * 0.5) * scale;
                for look in Look::ALL {
                    let expected = match look.band() {
                        Some(band) => corner.min(band * scale),
                        None => corner,
                    };
                    let actual = look.bezel(w * scale, h * scale, r * scale, scale);
                    assert!((actual - expected).abs() < 0.0001, "{look:?} {actual}");
                    assert_eq!(look.bezel(h * scale, w * scale, -r * scale, scale), actual);
                }
            }
        }
    }

    #[test]
    fn glass_looks_are_the_calm_ladder() {
        assert_eq!(Look::default(), Look::Bold);
        assert_eq!(Look::from_name("calm"), Look::Calm);
        assert_eq!(Look::from_name("calm-soft"), Look::CalmSoft);
        assert_eq!(Look::from_name("calm-clear"), Look::CalmClear);
        assert_eq!(Look::from_name("deep"), Look::Deep);
        assert_eq!(Look::from_name("bold"), Look::Bold);
        assert_eq!(Look::from_name("deep-soft"), Look::Bold);
        assert_eq!(Look::from_name("deep-clear"), Look::Bold);
        assert_eq!(Look::from_name("rim"), Look::Bold);
        assert_eq!(Look::from_name("slab"), Look::Bold);
        assert_eq!(Look::from_name("drop"), Look::Bold);
        assert_eq!(Look::from_name("deep-single"), Look::Bold);
        assert_eq!(Look::from_name(""), Look::Bold);
        for (look, band, diffusion, knee, saturation) in [
            (Look::Calm, Some(16.0), 10.0, 0.10, 1.25),
            (Look::CalmSoft, Some(16.0), 14.0, 0.09, 1.30),
            (Look::CalmClear, Some(12.0), 7.0, 0.10, 1.20),
            (Look::Bold, Some(20.0), 12.0, 0.10, 1.55),
            (Look::Deep, None, 12.0, 0.10, 1.25),
        ] {
            assert_eq!(look.band(), band);
            assert_eq!(look.diffusion(), diffusion);
            assert_eq!(look.knee(), knee);
            assert_eq!(look.saturation(), saturation);
            assert_eq!(
                look.name(),
                match look {
                    Look::Calm => "calm",
                    Look::CalmSoft => "calm-soft",
                    Look::CalmClear => "calm-clear",
                    Look::Bold => "bold",
                    Look::Deep => "deep",
                }
            );
        }
    }

    #[test]
    fn glass_diffusion_override_keeps_the_lens_geometry_unblurred() {
        set_diffusion_override(Some(0.0));
        let lens = Look::Calm.lens(1.0);
        assert_eq!(lens[2], 0.0);
        assert_eq!(Look::CalmClear.floating_lens(1.0)[2], 0.0);
        assert_eq!(lens, [1.25, 0.10, 0.0, 0.0]);
        for strength in [0.0, 7.0] {
            set_diffusion_override(Some(strength));
            assert_eq!(Look::Bold.lens(1.0)[3], 0.0);
            assert_eq!(Look::Bold.floating_lens(1.0)[3], 0.0);
        }
        set_diffusion_override(None);
        assert!(Look::Calm.lens(1.0)[2] > 0.0);
        for look in Look::ALL {
            assert_eq!(look.lens(1.0)[3] > 0.0, look == Look::Bold);
            assert_eq!(look.floating_lens(1.0)[3], look.lens(1.0)[3]);
        }
    }

    #[test]
    fn glass_inactive_ink_holds_three_to_one_over_the_knee_worst_case() {
        for look in Look::ALL {
            let worst = worst_backdrop_luminance(look.knee());
            let expected = look.knee() + (1.0 - look.knee()) / (1.0 + 16.0 * (1.0 - look.knee()));
            assert_eq!(worst, expected);
            assert!(worst < 0.16);
            let ink = inactive_ink_on_glass_for(look.knee());
            assert_eq!((ink.r, ink.g, ink.b, ink.a), (ink.r, ink.r, ink.r, 1.0));
            let contrast = (ink.r + 0.05) / (worst + 0.05);
            assert!((3.0..3.05).contains(&contrast), "{look:?}: {contrast}");
            let white = (1.0 + 0.05) / (worst + 0.05);
            assert!(white >= 4.5, "{look:?}: white {white}");
        }
    }
}
