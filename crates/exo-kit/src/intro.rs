use crate::tokens::{BG, MOTION_FAST};
use rune::{Beat, BlendMode, Color, El, Pixels, Sequence, SpringPair, SurfaceFit, Transition, el};
use std::sync::OnceLock;

/// The tile as authored. Every pose below is in these units; the stage scales them to the window.
pub const INTRO_TILE: f32 = 192.0;
pub use crate::tokens::intro_score as ease;
pub use ease::{INTRO_BREATH, INTRO_HIDDEN_GRACE, INTRO_LAND, INTRO_PUSH, INTRO_SETTLE};
/// Frames the window shows black before the clock starts, so a cold swapchain can't eat the opening.
pub const INTRO_WARM_FRAMES: u8 = 3;
/// Corner radius of the plate's face with continuous corners, matching the icon's squircle.
pub const INTRO_FACE_RADIUS: f32 = 44.0;
use ease::{BAKE_HZ, FRAME, mix};
/// Far enough that the plate-shaped hole clears the corners of a 32:9 window.
const PORTAL_REACH: f32 = 22.0;
const TILE_REACH: f32 = 1.16;
pub const INTRO_WAKE: rune::WakeKey = rune::WakeKey::new(0x0049_4e54_524f);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub opacity: f32,
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    pub rotate: f32,
}

impl Pose {
    pub const REST: Pose = Pose {
        opacity: 1.0,
        scale: 1.0,
        x: 0.0,
        y: 0.0,
        rotate: 0.0,
    };
}

/// Samples `pose` into linear keyframes dense enough that every curve plays on the render clock.
pub fn bake(len: f64, pose: impl Fn(f64) -> Pose) -> Box<[Beat]> {
    let steps = ((len * BAKE_HZ).ceil() as usize).max(1);
    (0..=steps)
        .map(|i| {
            let t = len * i as f64 / steps as f64;
            let p = pose(t);
            Beat::new(t)
                .opacity(p.opacity.clamp(0.0, 1.0))
                .scale(p.scale.max(0.0))
                .translate(p.x, p.y)
                .rotate(p.rotate)
                .easing(ease::LINEAR)
        })
        .collect()
}

/// A baked one-shot, sampled once per process.
pub fn baked(cell: &'static OnceLock<Box<[Beat]>>, len: f64, pose: fn(f64) -> Pose) -> Sequence {
    Sequence::new(cell.get_or_init(|| bake(len, pose)))
}

pub fn intro_root(key: &'static str, label: &'static str, phase: IntroPhase) -> El {
    let transition = if phase.holds_input() && !crate::motion_reduced() {
        Transition::asymmetric(Transition::none(), Transition::opacity())
            .springs(SpringPair::new(MOTION_FAST, MOTION_FAST))
    } else {
        Transition::none()
    };
    el().key(key)
        .role("status")
        .label(label)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(transition)
}

pub fn slide_pose(index: usize, t: f64, from: f32) -> Pose {
    let local = ease::bar_time(t, index);
    let fly = ease::BAR_FLIGHT.sample(local);
    let over = -from.signum() * 2.5;
    Pose {
        opacity: ease::BAR_IN.sample(local),
        x: if fly < 1.0 {
            mix(from, over, fly)
        } else {
            mix(over, 0.0, ease::bar_brake(local, index))
        },
        ..Pose::REST
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum IntroPhase {
    Waiting(u8),
    Playing {
        start: f64,
    },
    Holding {
        start: f64,
    },
    Pushing {
        start: f64,
    },
    #[default]
    Done,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct IntroCue {
    pub now: f64,
    /// When the app behind the cover became ready to show, if it is.
    pub ready_since: Option<f64>,
    pub visible: bool,
    pub reduced: bool,
    pub skip: bool,
}

impl IntroPhase {
    pub fn covers(self) -> bool {
        self != Self::Done
    }

    /// The intro takes clicks and keys until the push starts; from then on they reach the app.
    pub fn holds_input(self) -> bool {
        matches!(
            self,
            Self::Waiting(_) | Self::Playing { .. } | Self::Holding { .. }
        )
    }

    pub fn plays(self) -> bool {
        matches!(
            self,
            Self::Playing { .. } | Self::Holding { .. } | Self::Pushing { .. }
        )
    }

    /// The next phase for `cue`, and when to look again.
    pub fn step(self, cue: IntroCue) -> (Self, Option<f64>) {
        let ready = cue
            .ready_since
            .is_some_and(|at| cue.now >= at + INTRO_SETTLE);
        match self {
            Self::Done => (Self::Done, None),
            _ if cue.reduced || (cue.skip && ready) => (Self::Done, None),
            Self::Waiting(_) if !cue.visible => {
                let until = cue.ready_since.map(|at| at + INTRO_HIDDEN_GRACE);
                if until.is_some_and(|at| cue.now >= at) {
                    (Self::Done, None)
                } else {
                    (self, until)
                }
            }
            Self::Waiting(seen) if seen < INTRO_WARM_FRAMES => {
                (Self::Waiting(seen + 1), Some(cue.now + FRAME))
            }
            Self::Waiting(_) => (Self::Playing { start: cue.now }, Some(cue.now + INTRO_LAND)),
            Self::Playing { start } if cue.now < start + INTRO_LAND => {
                (self, Some(start + INTRO_LAND))
            }
            Self::Playing { start } | Self::Holding { start } if !ready => (
                Self::Holding { start },
                cue.ready_since.map(|at| at + INTRO_SETTLE),
            ),
            Self::Playing { .. } | Self::Holding { .. } => {
                (Self::Pushing { start: cue.now }, Some(cue.now + INTRO_PUSH))
            }
            Self::Pushing { start } if cue.now >= start + INTRO_PUSH => (Self::Done, None),
            Self::Pushing { start } => (self, Some(start + INTRO_PUSH)),
        }
    }
}

/// How many tile units one point of window is, keeping the tile between a laptop and a wall look.
pub fn intro_scale((w, h): (f32, f32)) -> f32 {
    (0.24 * w.min(h)).clamp(160.0, 320.0) / INTRO_TILE
}

/// An element at `(x, y)` in tile units, `w` by `h`. Intro parts show whole the frame they
/// mount: their sequences own every fade.
pub fn placed(x: f32, y: f32, w: f32, h: f32) -> El {
    el().absolute(x, y)
        .size(w, h)
        .transition(Transition::none())
}

/// A window-filling layer whose centred tile box draws `parts` at the window's scale.
pub fn intro_stage(key: &str, scale: f32, parts: impl IntoIterator<Item = El>) -> El {
    el().key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(Transition::none())
        .center()
        .child(
            el().key(format!("{key}-tile"))
                .transition(Transition::none())
                .size(INTRO_TILE, INTRO_TILE)
                .scale(scale)
                .children(parts),
        )
}

fn room_breath() -> El {
    static SEQ: OnceLock<Box<[Beat]>> = OnceLock::new();
    let breath = SEQ.get_or_init(|| {
        bake(INTRO_BREATH, |t| {
            let h = ease::BREATH.sample(t);
            Pose {
                opacity: 0.32 * h,
                scale: 1.0 + 0.11 * h,
                y: -14.0 * h,
                ..Pose::REST
            }
        })
    });
    placed(-80.0, -80.0, 352.0, 352.0)
        .key("intro-breath")
        .radial_gradient(
            [0.5, 0.5],
            176.0,
            [(0.0, Color::WHITE.alpha(0.18)), (1.0, Color::TRANSPARENT)],
        )
        .sequence(Sequence::new(breath).repeating())
}

pub fn face_scan(turn: f32, lean: f32) -> El {
    static SEQ: OnceLock<Box<[Beat]>> = OnceLock::new();
    let scan = SEQ.get_or_init(|| bake(INTRO_BREATH, scan_pose));
    sheen("intro-scan", turn, lean, Sequence::new(scan).repeating())
}

fn scan_pose(t: f64) -> Pose {
    Pose {
        opacity: 0.85 * ease::SCAN.sample(t),
        x: mix(-270.0, 270.0, ease::SCAN_TRAVEL.sample(t)),
        ..Pose::REST
    }
}

fn sheen(key: &'static str, turn: f32, lean: f32, seq: Sequence) -> El {
    let band = placed(21.0, -114.0, 150.0, 420.0)
        .key(format!("{key}-band"))
        .rotate(lean)
        .linear_gradient(
            std::f32::consts::FRAC_PI_2,
            [
                (0.0, Color::TRANSPARENT),
                (0.30, Color::WHITE.alpha(0.05)),
                (0.47, Color::WHITE.alpha(0.20)),
                (0.53, Color::WHITE.alpha(0.07)),
                (0.70, Color::TRANSPARENT),
            ],
        )
        .sequence(seq);
    placed(0.0, 0.0, INTRO_TILE, INTRO_TILE)
        .key(key)
        .radius(INTRO_FACE_RADIUS)
        .continuous_corners()
        .clip_rounded(INTRO_FACE_RADIUS)
        .child(
            placed(0.0, 0.0, INTRO_TILE, INTRO_TILE)
                .key(format!("{key}-turn"))
                .rotate(turn)
                .child(band),
        )
}

/// The plate gathering out of the dark behind the glyph, drifting in from `(dx, dy)` tile units.
pub fn plate_pose(t: f64, (dx, dy): (f32, f32)) -> Pose {
    let turn = ease::PLATE_TURN.sample(t);
    let scale = mix(0.90, 1.0, turn);
    Pose {
        opacity: ease::PLATE_IN.sample(t),
        scale,
        x: dx * (1.0 - turn),
        y: dy * (1.0 - turn),
        ..Pose::REST
    }
}

/// The plate layer on its way in (`arrive`) or out (`plate_push`).
pub fn plate(plate: &Pixels, seq: Sequence) -> El {
    placed(0.0, 0.0, INTRO_TILE, INTRO_TILE)
        .key("intro-plate")
        .pixels_fit(plate, SurfaceFit::Fill)
        .sequence(seq)
}

/// The plate fading out as the push starts, so the app shows through its shape.
pub fn plate_push() -> Sequence {
    static SEQ: OnceLock<Box<[Beat]>> = OnceLock::new();
    baked(&SEQ, INTRO_PUSH, |t| Pose {
        opacity: 1.0 - ease::PLATE_OUT.sample(t),
        ..Pose::REST
    })
}

/// A glyph piece dissolving as the push starts, gone before the hole is wider than the icon.
pub fn glyph_push() -> Sequence {
    static SEQ: OnceLock<Box<[Beat]>> = OnceLock::new();
    baked(&SEQ, INTRO_PUSH, |t| Pose {
        opacity: 1.0 - ease::GLYPH_OUT.sample(t),
        ..Pose::REST
    })
}

/// The whole tile: a lock-in pulse as it lands, then a flight through the viewer on the push.
pub fn intro_tile(phase: IntroPhase, parts: impl IntoIterator<Item = El>) -> El {
    static PULSE: OnceLock<Box<[Beat]>> = OnceLock::new();
    static PUSH: OnceLock<Box<[Beat]>> = OnceLock::new();
    let seq = if matches!(phase, IntroPhase::Pushing { .. }) {
        baked(&PUSH, INTRO_PUSH, |t| Pose {
            scale: mix(1.0, TILE_REACH, ease::TILE_PUSH.sample(t)),
            ..Pose::REST
        })
    } else {
        baked(&PULSE, INTRO_LAND, |t| Pose {
            scale: 1.0 + 0.018 * ease::LAND.sample(t),
            ..Pose::REST
        })
    };
    placed(0.0, 0.0, INTRO_TILE, INTRO_TILE)
        .key("intro-tile-group")
        .sequence(seq)
        .children(parts)
}

/// The plate-shaped hole the app shows through, growing with the tile as it flies past.
pub fn portal(plate: &Pixels) -> El {
    static SEQ: OnceLock<Box<[Beat]>> = OnceLock::new();
    placed(0.0, 0.0, INTRO_TILE, INTRO_TILE)
        .key("intro-portal")
        .pixels_fit(plate, SurfaceFit::Fill)
        .blend_mode(BlendMode::DstOut)
        .sequence(baked(&SEQ, INTRO_PUSH, |t| Pose {
            scale: mix(0.965, PORTAL_REACH, ease::PORTAL.sample(t)),
            ..Pose::REST
        }))
}

/// The black the intro plays on, with its lights, solid from the window's first frame. Once the
/// push starts it draws as one layer, so the portal can cut through it and the lights alike to
/// the app beneath.
pub fn intro_cover(phase: IntroPhase, scale: f32, breathing: bool, plate: Option<&Pixels>) -> El {
    let pushing = matches!(phase, IntroPhase::Pushing { .. });
    let portal = plate.filter(|_| pushing).map(portal);
    let cover = el()
        .key("intro-cover")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(Transition::none())
        .fill(BG)
        .children((breathing || portal.is_some()).then(|| {
            intro_stage(
                "intro-lights",
                scale,
                breathing.then(room_breath).into_iter().chain(portal),
            )
        }));
    if pushing {
        cover.layer_opacity(0.999)
    } else {
        cover
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(now: f64) -> IntroCue {
        IntroCue {
            now,
            visible: true,
            ..IntroCue::default()
        }
    }

    fn run(mut phase: IntroPhase, cues: impl IntoIterator<Item = IntroCue>) -> IntroPhase {
        for c in cues {
            phase = phase.step(c).0;
        }
        phase
    }

    #[test]
    fn warm_frames_pass_before_the_clock_starts() {
        let mut phase = IntroPhase::Waiting(0);
        for i in 0..INTRO_WARM_FRAMES {
            phase = phase.step(cue(f64::from(i) * FRAME)).0;
            assert!(matches!(phase, IntroPhase::Waiting(_)));
        }
        assert_eq!(phase.step(cue(0.1)).0, IntroPhase::Playing { start: 0.1 });
    }

    #[test]
    fn a_ready_app_waits_for_the_landing_then_pushes() {
        let ready = IntroCue {
            ready_since: Some(0.0),
            ..cue(0.5)
        };
        let playing = IntroPhase::Playing { start: 0.2 };
        assert_eq!(playing.step(ready), (playing, Some(0.2 + INTRO_LAND)));
        let landed = IntroCue {
            now: 0.2 + INTRO_LAND,
            ..ready
        };
        assert_eq!(
            playing.step(landed).0,
            IntroPhase::Pushing {
                start: 0.2 + INTRO_LAND
            }
        );
    }

    #[test]
    fn pieces_finish_in_place_before_the_window_takes_input() {
        for index in 0..3 {
            for from in [-96.0, 96.0] {
                assert_eq!(slide_pose(index, 0.0, from).opacity, 0.0);
                assert_eq!(slide_pose(index, INTRO_LAND, from), Pose::REST);
            }
        }
        assert_eq!(plate_pose(INTRO_LAND, (6.0, 8.0)), Pose::REST);
        assert_eq!(ease::LAND.sample(INTRO_LAND), 0.0);
        assert_eq!(ease::GLYPH_OUT.sample(INTRO_PUSH), 1.0);
        assert_eq!(ease::PLATE_OUT.sample(INTRO_PUSH), 1.0);
    }

    #[test]
    fn a_slow_app_holds_until_it_has_settled() {
        let playing = IntroPhase::Playing { start: 0.0 };
        let holding = playing.step(cue(INTRO_LAND)).0;
        assert_eq!(holding, IntroPhase::Holding { start: 0.0 });
        let just_ready = IntroCue {
            ready_since: Some(3.0),
            ..cue(3.0)
        };
        assert_eq!(
            holding.step(just_ready),
            (holding, Some(3.0 + INTRO_SETTLE))
        );
        let settled = IntroCue {
            now: 3.0 + INTRO_SETTLE,
            ..just_ready
        };
        assert_eq!(
            holding.step(settled).0,
            IntroPhase::Pushing {
                start: 3.0 + INTRO_SETTLE
            }
        );
    }

    #[test]
    fn the_push_ends_the_intro() {
        let pushing = IntroPhase::Pushing { start: 2.0 };
        assert_eq!(pushing.step(cue(2.0 + INTRO_PUSH * 0.5)).0, pushing);
        assert_eq!(pushing.step(cue(2.0 + INTRO_PUSH)).0, IntroPhase::Done);
        assert!(IntroPhase::Playing { start: 0.0 }.holds_input());
        assert!(
            !pushing.holds_input(),
            "the app takes input as soon as it shows"
        );
        assert!(!IntroPhase::Done.holds_input());
    }

    #[test]
    fn reduce_motion_and_skips_end_it_at_once() {
        let reduced = IntroCue {
            reduced: true,
            ..cue(0.0)
        };
        assert_eq!(
            IntroPhase::Playing { start: 0.0 }.step(reduced).0,
            IntroPhase::Done
        );
        let skip = IntroCue {
            skip: true,
            ready_since: Some(0.0),
            ..cue(0.4)
        };
        assert_eq!(
            IntroPhase::Playing { start: 0.0 }.step(skip).0,
            IntroPhase::Done
        );
        let early = IntroCue {
            skip: true,
            ..cue(0.4)
        };
        assert!(matches!(
            IntroPhase::Playing { start: 0.0 }.step(early).0,
            IntroPhase::Playing { .. }
        ));
    }

    #[test]
    fn a_hidden_start_waits_to_be_seen_and_gives_up_in_the_tray() {
        let warm = IntroPhase::Waiting(INTRO_WARM_FRAMES);
        let hidden = IntroCue {
            visible: false,
            ready_since: Some(0.0),
            ..cue(1.0)
        };
        assert_eq!(warm.step(hidden), (warm, Some(INTRO_HIDDEN_GRACE)));
        assert_eq!(
            IntroPhase::Waiting(0).step(hidden).1,
            Some(INTRO_HIDDEN_GRACE)
        );
        assert_eq!(
            run(warm, [hidden, cue(1.2)]),
            IntroPhase::Playing { start: 1.2 }
        );
        let in_tray = IntroCue {
            now: INTRO_HIDDEN_GRACE,
            ..hidden
        };
        assert_eq!(run(warm, [in_tray]), IntroPhase::Done);
        let loading = IntroCue {
            visible: false,
            ..cue(5.0)
        };
        assert_eq!(run(warm, [loading]), warm);
    }

    #[test]
    fn the_waiting_scan_starts_and_ends_dark_so_it_loops_without_a_seam() {
        assert!(scan_pose(0.0).opacity.abs() < 1e-6);
        assert!(scan_pose(INTRO_BREATH).opacity.abs() < 1e-6);
        assert_eq!(scan_pose(0.0).x, -270.0, "it starts off the face");
        assert!(
            scan_pose(0.64).opacity > 0.8,
            "the scan is plainly visible mid-breath"
        );
    }

    #[test]
    fn baked_tracks_start_at_zero_and_land_on_their_last_pose() {
        let beats = bake(INTRO_PUSH, |t| Pose {
            x: t as f32,
            ..Pose::REST
        });
        assert_eq!(beats[0].at, 0.0);
        assert_eq!(beats.last().unwrap().at, INTRO_PUSH);
        assert!(beats.windows(2).all(|w| w[1].at > w[0].at));
        assert_eq!(beats.last().unwrap().translate, [INTRO_PUSH as f32, 0.0]);
    }
}
