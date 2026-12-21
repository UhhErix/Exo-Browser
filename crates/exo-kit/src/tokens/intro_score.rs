use rune::Easing;

pub const SOFT: Easing = Easing::cubic(0.42, 0.0, 0.58, 1.0);
pub const FLIGHT: Easing = Easing::cubic(0.18, 0.56, 0.23, 1.0);
pub const QUICK: Easing = Easing::cubic(0.21, 0.84, 0.29, 1.0);
pub const TURN: Easing = Easing::cubic(0.32, 0.0, 0.16, 1.0);
pub const SWEEP: Easing = Easing::cubic(0.35, 0.04, 0.37, 1.0);
pub const ZOOM: Easing = Easing::cubic(0.52, 0.0, 0.74, 0.54);

pub fn at(curve: Easing, t: f64, start: f64, len: f64) -> f32 {
    curve.eval(((t - start) / len).clamp(0.0, 1.0) as f32)
}

pub fn bell(t: f64, a: f64, b: f64, c: f64) -> f32 {
    if t < b {
        at(SOFT, t, a, b - a)
    } else {
        1.0 - at(SOFT, t, b, c - b)
    }
}

pub fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

pub const LINEAR: Easing = Easing::LINEAR;
pub const INTRO_LAND: f64 = 0.60;
pub const INTRO_PUSH: f64 = 0.24;
pub const INTRO_BREATH: f64 = 1.66;
pub const INTRO_SETTLE: f64 = 0.08;
pub const INTRO_HIDDEN_GRACE: f64 = 2.0;
pub const FRAME: f64 = 1.0 / 60.0;
pub const BAKE_HZ: f64 = 120.0;

pub struct Track(Easing, f64, f64);

impl Track {
    pub fn sample(&self, t: f64) -> f32 {
        at(self.0, t, self.1, self.2)
    }
}

pub struct Pulse(f64, f64, f64);

impl Pulse {
    pub fn sample(&self, t: f64) -> f32 {
        bell(t, self.0, self.1, self.2)
    }
}

pub const BREATH: Pulse = Pulse(0.0, INTRO_BREATH * 0.5, INTRO_BREATH);
pub const SCAN: Pulse = Pulse(0.30, 0.64, 1.02);
pub const SCAN_TRAVEL: Track = Track(SWEEP, 0.30, 0.72);
pub const PLATE_TURN: Track = Track(TURN, 0.05, 0.36);
pub const PLATE_IN: Track = Track(QUICK, 0.05, 0.25);
pub const PLATE_OUT: Track = Track(SOFT, 0.0, 0.10);
pub const GLYPH_OUT: Track = Track(SOFT, 0.0, 0.09);
pub const TILE_PUSH: Track = Track(TURN, 0.0, 0.12);
pub const LAND: Pulse = Pulse(0.32, 0.42, 0.58);
pub const PORTAL: Track = Track(ZOOM, 0.0, INTRO_PUSH);
pub const BAR_IN: Track = Track(QUICK, 0.0, 0.14);
pub const BAR_FLIGHT: Track = Track(FLIGHT, 0.0, 0.30);

pub fn bar_time(t: f64, i: usize) -> f64 {
    t - 0.045 * (i + 1) as f64
}

pub fn bar_brake(t: f64, i: usize) -> f32 {
    at(SOFT, t, BAR_FLIGHT.2, 0.14 - 0.018 * i as f64)
}
