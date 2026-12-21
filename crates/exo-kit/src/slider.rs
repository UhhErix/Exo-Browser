use crate::components::hover_mark_anim;
use crate::controls::knob_shadow;
use crate::material::Ground;
use crate::tokens::{
    DISABLED_ALPHA, FG, MOTION_FAST, RADIUS_PILL, SLIDER_HIT, SLIDER_THUMB, SLIDER_TRACK,
    fg_tertiary, motion_reduced, on_art_fill, track_fill,
};
use rune::{Cursor, Drag, El, Live, Phase, el};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Across,
    Up,
}

fn unit(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn thumb_center(len: f32, at: f32) -> f32 {
    let r = SLIDER_THUMB * 0.5;
    at.clamp(r, (len - r).max(r))
}

fn grab_fraction(phase: Phase, pos: f32, len: f32, fraction: f32, grab: &mut f32) -> f32 {
    if !pos.is_finite() || !len.is_finite() || (phase != Phase::Down && !grab.is_finite()) {
        if phase == Phase::Down || !grab.is_finite() {
            *grab = 0.0;
        }
        return unit(fraction);
    }
    let len = len.max(1.0);
    if phase == Phase::Down {
        let at = len * unit(fraction);
        let on_thumb = (pos - thumb_center(len, at)).abs() <= SLIDER_THUMB * 0.5;
        *grab = if on_thumb { pos - at } else { 0.0 };
    }
    ((pos - *grab) / len).clamp(0.0, 1.0)
}

pub fn slider_drag_fraction(d: &mut Drag, fraction: f32) -> f32 {
    grab_fraction(d.phase, d.x, d.w, fraction, &mut d.data)
}

pub fn slider_drag_fraction_vertical(d: &mut Drag, fraction: f32) -> f32 {
    grab_fraction(d.phase, d.h - d.y, d.h, fraction, &mut d.data)
}

type LiveSlider = (Live<[f32; 4]>, Live<[f32; 2]>);

pub struct Slider {
    key: String,
    label: String,
    len: f32,
    fraction: f32,
    dragging: bool,
    disabled: bool,
    axis: Axis,
    reveal: bool,
    detent: Option<f32>,
    ground: Ground,
    live: Option<LiveSlider>,
}

impl Slider {
    pub fn new(key: impl Into<String>, label: impl Into<String>, len: f32, fraction: f32) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            len,
            fraction,
            dragging: false,
            disabled: false,
            axis: Axis::Across,
            reveal: false,
            detent: None,
            ground: Ground::current(),
            live: None,
        }
    }

    pub fn live(mut self, fill: &Live<[f32; 4]>, thumb: &Live<[f32; 2]>) -> Self {
        self.live = Some((fill.clone(), thumb.clone()));
        self
    }

    pub fn dragging(mut self, dragging: bool) -> Self {
        self.dragging = dragging;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn ground(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn reveal_thumb(mut self) -> Self {
        self.reveal = true;
        self
    }

    pub fn vertical(mut self) -> Self {
        self.axis = Axis::Up;
        self
    }

    pub fn detent(mut self, fraction: f32) -> Self {
        self.detent = Some(unit(fraction));
        self
    }

    pub fn build(self) -> El {
        slider_body(self)
    }
}

pub fn slider_track(
    key: impl Into<String>,
    label: impl Into<String>,
    width: f32,
    fraction: f32,
    dragging: bool,
    disabled: bool,
) -> El {
    Slider::new(key, label, width, fraction)
        .dragging(dragging)
        .disabled(disabled)
        .build()
}

fn slider_body(s: Slider) -> El {
    let Slider {
        key,
        label,
        len,
        fraction,
        dragging,
        disabled,
        axis,
        reveal,
        detent,
        ground,
        live,
    } = s;
    let len = len.max(SLIDER_THUMB);
    let filled = len * unit(fraction);
    let thumb_at = thumb_center(len, filled) - SLIDER_THUMB * 0.5;
    let bar_at = (SLIDER_HIT - SLIDER_TRACK) * 0.5;
    let thumb_side = (SLIDER_HIT - SLIDER_THUMB) * 0.5;
    let across = axis == Axis::Across;
    let glide = !dragging && !motion_reduced() && live.is_none();
    let glides = |node: El| {
        if glide {
            node.motion(MOTION_FAST)
        } else {
            node
        }
    };

    let fill = glides(el().radius(RADIUS_PILL).fill(FG));
    let fill = if across {
        fill.w(filled).h(SLIDER_TRACK)
    } else {
        fill.absolute(0.0, len - filled).w(SLIDER_TRACK).h(filled)
    };
    let fill = match live.as_ref() {
        Some((rect, _)) => fill.absolute(0.0, 0.0).live_rect(rect),
        None => fill,
    };
    let bar = el()
        .key("bar")
        .a11y_hidden()
        .radius(RADIUS_PILL)
        .clip_rounded(RADIUS_PILL)
        .fill(if ground.is_art() {
            on_art_fill()
        } else {
            track_fill()
        })
        .child(fill);
    let bar = if across {
        bar.absolute(0.0, bar_at).w(len).h(SLIDER_TRACK)
    } else {
        bar.absolute(bar_at, 0.0).w(SLIDER_TRACK).h(len)
    };

    let root = el()
        .key(key.clone())
        .role("slider")
        .label(label)
        .focusable(!disabled)
        .disabled(disabled)
        .hit()
        .radius(RADIUS_PILL)
        .cursor(if disabled {
            Cursor::NotAllowed
        } else {
            Cursor::Pointer
        });
    let root = if across {
        root.w(len).h(SLIDER_HIT)
    } else {
        root.w(SLIDER_HIT).h(len)
    };

    if disabled {
        return root.child(bar.dim(DISABLED_ALPHA));
    }

    let (x, y) = if across {
        (thumb_at, thumb_side)
    } else {
        (thumb_side, len - SLIDER_THUMB - thumb_at)
    };
    let thumb = glides(
        el().key("thumb")
            .a11y_hidden()
            .absolute(x, y)
            .size(SLIDER_THUMB, SLIDER_THUMB)
            .radius(RADIUS_PILL)
            .fill(FG)
            .box_shadow(knob_shadow())
            .scale(if dragging { 1.08 } else { 1.0 }),
    );
    let thumb = match live.as_ref() {
        Some((_, at)) => thumb.absolute(0.0, 0.0).live_offset(at),
        None => thumb,
    };
    let thumb = if reveal {
        thumb.group_opacity(if dragging { 1.0 } else { 0.0 }, 1.0)
    } else {
        thumb
    };

    let detent_mark = detent.map(|at| {
        let mark_fill = if ground.is_art() {
            on_art_fill()
        } else {
            fg_tertiary()
        };
        let mark = el()
            .key("detent")
            .a11y_hidden()
            .inert()
            .radius(RADIUS_PILL)
            .fill(mark_fill);
        if across {
            let mx = (len * unit(at) - 1.0).clamp(0.0, (len - 2.0).max(0.0));
            mark.absolute(mx, (SLIDER_HIT - 10.0) * 0.5).size(2.0, 10.0)
        } else {
            let my = (len * (1.0 - unit(at)) - 1.0).clamp(0.0, (len - 2.0).max(0.0));
            mark.absolute((SLIDER_HIT - 10.0) * 0.5, my).size(10.0, 2.0)
        }
    });

    let (enter, exit) = hover_mark_anim();
    crate::focus::focus_rings(root, RADIUS_PILL)
        .hover_group()
        .hover_motion(enter, exit)
        .child(bar)
        .children(detent_mark)
        .child(thumb)
}

pub fn slider_range<S: 'static>(
    track: El,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    enabled: bool,
    set: impl Fn(&mut S, f64) + Clone + 'static,
) -> El {
    let track = track.range_value(value, min, max).range_step(step);
    if !enabled {
        return track;
    }
    let stepped = set.clone();
    track
        .on_step(move |s: &mut S, delta, _| {
            stepped(s, slider_stepped(value, min, max, step, delta));
        })
        .on_set_value(move |s: &mut S, target, _| set(s, target))
}

pub fn slider_stepped(value: f64, min: f64, max: f64, step: f64, delta: i32) -> f64 {
    let lo = if min.is_finite() {
        min
    } else if max.is_finite() {
        max
    } else {
        0.0
    };
    let hi = if max.is_finite() { max.max(lo) } else { lo };
    let base = if value.is_finite() { value } else { lo };
    let st = if step.is_finite() { step } else { 0.0 };
    let next = base + f64::from(delta) * st;
    if next.is_finite() {
        next.clamp(lo, hi)
    } else if next.is_sign_positive() {
        hi
    } else {
        lo
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::set_motion_reduced;
    use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime, col};

    #[derive(Default)]
    struct Probe {
        value: f32,
        dragging: bool,
        disabled: bool,
    }

    const W: f32 = 200.0;

    fn view(s: &Probe, _: &mut Cx<Probe>) -> El {
        let shown = s.value;
        let track = slider_track("probe", "Probe", W, shown, s.dragging, s.disabled).on_drag(
            move |s: &mut Probe, d, _| {
                s.value = slider_drag_fraction(d, shown);
                s.dragging = d.phase != Phase::Up;
            },
        );
        col()
            .padding(40.0)
            .child(el().key("before").focusable(true).size(20.0, 20.0))
            .child(slider_range(
                track,
                f64::from(shown),
                0.0,
                1.0,
                0.1,
                !s.disabled,
                |s: &mut Probe, v| s.value = v as f32,
            ))
    }

    fn runtime(probe: Probe) -> Runtime<Probe> {
        let mut rt = Runtime::new(probe, view, (400.0, 200.0), Env::new(true, 1.0));
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<Probe>) {
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn thumb_opacity(rt: &Runtime<Probe>) -> f32 {
        rt.presented("probe/thumb").expect("thumb").1
    }

    fn slider_rect(rt: &Runtime<Probe>) -> [f32; 4] {
        rt.presented("probe").expect("slider").0
    }

    fn half() -> Probe {
        Probe {
            value: 0.5,
            ..Probe::default()
        }
    }

    #[test]
    fn at_rest_the_bar_and_the_thumb_both_show() {
        let rt = runtime(half());
        assert!((thumb_opacity(&rt) - 1.0).abs() < 1e-3);
        let bar = rt.presented("probe/bar").expect("bar").0;
        assert_eq!(bar[3], SLIDER_TRACK);
        assert_eq!(bar[2], W);
        assert_eq!(slider_rect(&rt)[3], SLIDER_HIT);
        let thumb = rt.presented("probe/thumb").expect("thumb").0;
        assert_eq!(thumb[2], SLIDER_THUMB);
    }

    #[test]
    fn hover_does_not_move_the_layout() {
        let mut rt = runtime(half());
        let before = slider_rect(&rt);
        let (x, y) = rt.find("probe").expect("slider");
        rt.pointer_move(x - 60.0, y);
        settle(&mut rt);
        assert_eq!(slider_rect(&rt), before);
        let pose = rt.presented_pose("probe/thumb").expect("thumb pose");
        assert!((pose.scale() - 1.0).abs() < 1e-3);
    }

    #[test]
    fn keyboard_arrows_step() {
        let mut rt = runtime(half());
        let tab = || KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        };
        rt.key(tab());
        rt.key(tab());
        settle(&mut rt);
        rt.key(KeyEvent {
            key: Key::Right,
            mods: Mods::default(),
        });
        settle(&mut rt);
        assert!((rt.state.value - 0.6).abs() < 1e-4);
    }

    #[test]
    fn dragging_tracks_the_pointer_and_lifts_the_thumb() {
        let mut rt = runtime(half());
        let [left, top, _, h] = slider_rect(&rt);
        let y = top + h * 0.5;
        let on_thumb = left + W * 0.5 + 3.0;
        rt.pointer_move(on_thumb, y);
        rt.pointer_down(on_thumb, y);
        rt.frame(1.0 / 60.0);
        assert!((rt.state.value - 0.5).abs() < 1e-4);
        rt.pointer_move(on_thumb + 20.0, y + 80.0);
        settle(&mut rt);
        assert!((rt.state.value - 0.6).abs() < 1e-4);
        assert!(rt.state.dragging);
        let lifted = rt
            .presented_pose("probe/thumb")
            .expect("thumb pose")
            .scale();
        assert!(lifted > 1.0);
        rt.pointer_up(on_thumb + 20.0, y + 80.0);
        rt.pointer_move(on_thumb + 20.0, y + 80.0);
        settle(&mut rt);
        assert!(!rt.state.dragging);

        let on_track = left + W * 0.2;
        rt.pointer_move(on_track, y);
        rt.pointer_down(on_track, y);
        rt.frame(1.0 / 60.0);
        assert!((rt.state.value - 0.2).abs() < 1e-4);
        rt.pointer_up(on_track, y);
        settle(&mut rt);
    }

    #[test]
    fn disabled_dims_the_bar_and_never_shows_a_thumb() {
        let mut rt = runtime(Probe {
            disabled: true,
            ..half()
        });
        let (x, y) = rt.find("probe").expect("slider");
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert!(rt.presented("probe/thumb").is_none());
        assert!(rt.presented("probe/bar").is_some());
    }

    #[test]
    fn detent_marks_the_requested_fraction() {
        let mut rt = Runtime::new(
            half(),
            |s: &Probe, _| {
                col().padding(40.0).child(
                    Slider::new("probe", "Probe", W, s.value)
                        .detent(0.5)
                        .build(),
                )
            },
            (400.0, 200.0),
            Env::new(true, 1.0),
        );
        settle(&mut rt);
        let bar = rt.presented("probe/bar").expect("bar").0;
        let mark = rt.presented("probe/detent").expect("detent").0;
        let mark_cx = mark[0] + mark[2] * 0.5;
        let bar_mid = bar[0] + bar[2] * 0.5;
        assert!(
            (mark_cx - bar_mid).abs() <= 1.0,
            "detent sits at 50% mark: mark={mark:?} bar={bar:?}"
        );
    }

    #[test]
    fn drag_stays_in_range_and_preserves_the_value_without_finite_geometry() {
        let edges = [
            f32::NAN,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::MIN,
            -1.0,
            0.0,
            f32::MIN_POSITIVE,
            0.3,
            1.0,
            160.0,
            f32::MAX,
        ];
        for len in edges {
            for pos in edges {
                for value in edges {
                    for mut grab in edges {
                        for phase in [Phase::Down, Phase::Move, Phase::Up] {
                            let out = grab_fraction(phase, pos, len, value, &mut grab);
                            assert!(
                                (0.0..=1.0).contains(&out),
                                "pos={pos} len={len} value={value}: {out}"
                            );
                            assert!(grab.is_finite());
                            if !pos.is_finite() || !len.is_finite() {
                                assert_eq!(out, unit(value));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn grab_fraction_jumps_on_the_track_and_keeps_the_grab_on_the_thumb() {
        let mut grab = 0.0;
        assert_eq!(
            grab_fraction(Phase::Down, 50.0, 200.0, 0.5, &mut grab),
            0.25
        );
        assert_eq!(grab, 0.0);
        assert_eq!(
            grab_fraction(Phase::Move, 70.0, 200.0, 0.5, &mut grab),
            0.35
        );

        let mut grab = 0.0;
        assert_eq!(
            grab_fraction(Phase::Down, 105.0, 200.0, 0.5, &mut grab),
            0.5
        );
        assert_eq!(grab, 5.0);
        assert_eq!(
            grab_fraction(Phase::Move, 125.0, 200.0, 0.5, &mut grab),
            0.6
        );
        assert_eq!(grab_fraction(Phase::Up, 500.0, 200.0, 0.5, &mut grab), 1.0);

        let mut grab = 0.0;
        assert_eq!(grab_fraction(Phase::Down, 3.0, 200.0, 0.0, &mut grab), 0.0);
        assert_eq!(grab_fraction(Phase::Move, 23.0, 200.0, 0.0, &mut grab), 0.1);
        assert_eq!(
            grab_fraction(Phase::Move, -40.0, 200.0, 0.0, &mut grab),
            0.0
        );
    }

    fn fill_width(rt: &Runtime<Probe>) -> f32 {
        let bar = rt.presented("probe/bar").expect("bar").0;
        rt.instances
            .iter()
            .filter(|i| {
                i.rect[1] >= bar[1] - 0.5
                    && i.rect[3] <= bar[3] + 0.5
                    && (i.rect[0] - bar[0]).abs() <= 0.5
                    && i.fill[3] > 0.99
                    && i.fill[0] > 0.99
            })
            .map(|i| i.rect[2])
            .fold(0.0, f32::max)
    }

    #[test]
    fn the_fill_snaps_while_dragging_and_under_reduced_motion() {
        let mut rt = runtime(Probe {
            value: 0.2,
            ..Probe::default()
        });
        rt.update(|s, _| s.value = 0.8);
        rt.frame(2.0 / 60.0);
        assert!((fill_width(&rt) - W * 0.8).abs() > 1.0, "a step glides");

        set_motion_reduced(true);
        let mut rt = runtime(Probe {
            value: 0.2,
            ..Probe::default()
        });
        rt.set_system_reduced_motion(true);
        rt.update(|s, _| s.value = 0.8);
        rt.frame(2.0 / 60.0);
        rt.frame(3.0 / 60.0);
        assert!(
            (fill_width(&rt) - W * 0.8).abs() < 0.5,
            "reduced motion snaps"
        );
        set_motion_reduced(false);

        let mut rt = runtime(half());
        let [left, top, _, h] = slider_rect(&rt);
        let y = top + h * 0.5;
        let on_thumb = left + W * 0.5;
        rt.pointer_move(on_thumb, y);
        rt.pointer_down(on_thumb, y);
        rt.frame(2.0 / 60.0);
        rt.pointer_move(on_thumb + 40.0, y);
        rt.frame(3.0 / 60.0);
        assert!((rt.state.value - 0.7).abs() < 1e-4);
        assert!(rt.state.dragging);
        assert!(
            (fill_width(&rt) - W * 0.7).abs() < 0.5,
            "the fill follows the pointer with no lag: {}",
            fill_width(&rt)
        );
    }
    #[test]
    fn thumb_stays_inside_the_bar() {
        assert_eq!(thumb_center(200.0, 0.0), SLIDER_THUMB * 0.5);
        assert_eq!(thumb_center(200.0, 200.0), 200.0 - SLIDER_THUMB * 0.5);
        assert_eq!(thumb_center(200.0, 100.0), 100.0);
        assert_eq!(unit(f32::NAN), 0.0);
        assert_eq!(unit(2.0), 1.0);
    }

    #[test]
    fn stepped_value_math_is_unchanged() {
        assert!((slider_stepped(0.5, 0.0, 1.0, 0.05, 1) - 0.55).abs() < 1e-9);
        assert_eq!(slider_stepped(0.98, 0.0, 1.0, 0.05, 1), 1.0);
        assert_eq!(slider_stepped(0.02, 0.0, 1.0, 0.05, -1), 0.0);
        assert_eq!(slider_stepped(5.0, 10.0, 0.0, 1.0, 0), 10.0);
    }
}
