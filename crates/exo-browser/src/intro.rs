use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use exo_kit::intro::{
    self, INTRO_LAND, INTRO_TILE, IntroCue, IntroPhase, baked, placed,
};
use exo_kit::PixelsExt;
use rune::{Beat, Color, El, Icon, Pixels};

use crate::model::State;

/// Exact 11-degree slant shared by Exo's iconography.
const SLANT: f32 = 11.0 * std::f32::consts::PI / 180.0;
/// Maximum hold before handing over even if the engine hasn't finished cold-starting yet.
const MAX_HOLD: f64 = 1.6;
pub use exo_kit::{exo_browser_app_icon as browser_app_icon, exo_browser_mark as browser_mark};
use exo_kit::{BROWSER_PAGE, BROWSER_SIDEBAR};

struct Art {
    plate: Pixels,
}

thread_local! {
    static ART: RefCell<Option<Rc<Art>>> = const { RefCell::new(None) };
}

fn build_plate() -> Pixels {
    Pixels::from_png(include_bytes!("../assets/intro/plate.png")).expect("bundled intro plate")
}

fn art() -> Rc<Art> {
    ART.with_borrow_mut(|slot| {
        slot.get_or_insert_with(|| Rc::new(Art { plate: build_plate() })).clone()
    })
}

/// Generates the squircle plate ahead of the first animated frame.
pub fn warm() {
    let _ = art();
}

/// Releases the intro plate pixels once the handover completes.
pub fn release() {
    ART.with_borrow_mut(|slot| *slot = None);
}

/// Advances the intro phase on the UI poll clock and returns true when the view should rebuild.
pub fn tick(s: &mut State, now: f64, tx: &mut rune::Tx) -> bool {
    if !s.intro.covers() { return false }
    let started = match s.intro {
        IntroPhase::Playing { start } | IntroPhase::Holding { start } => Some(start),
        _ => None,
    };
    let overdue = started.is_some_and(|start| now >= start + INTRO_LAND + MAX_HOLD);
    let ready = s.store.is_some() || s.engine.is_some() || s.engine_error.is_some() || overdue;
    s.intro_ready_since = ready.then(|| s.intro_ready_since.unwrap_or(now));
    let cue = IntroCue {
        now,
        ready_since: s.intro_ready_since,
        visible: tx.window_visible(),
        reduced: s.settings.reduce_motion || s.system_reduced_motion.get(),
        skip: s.intro_skip,
    };
    let (next, wake) = s.intro.step(cue);
    let wake = wake.or(match next {
        IntroPhase::Holding { start } => Some(start + INTRO_LAND + MAX_HOLD),
        _ => None,
    });
    exo_kit::sync_motion_wake(tx, intro::INTRO_WAKE, &mut s.intro_wake, wake);
    s.intro_held |= matches!(next, IntroPhase::Holding { .. });
    let changed = next != s.intro;
    s.intro = next;
    if changed && next == IntroPhase::Done {
        release();
        s.show_pages(true);
    }
    changed
}

fn slab_track(i: usize) -> rune::Sequence {
    static SEQ: [OnceLock<Box<[Beat]>>; 2] = [const { OnceLock::new() }; 2];
    let from = [-80.0, 92.0][i];
    rune::Sequence::new(SEQ[i].get_or_init(|| intro::bake(INTRO_LAND, |t| intro::slide_pose(i, t, from))))
}

fn slab(index: usize, icon: &'static Icon, pushing: bool) -> El {
    placed(0.0, 0.0, INTRO_TILE, INTRO_TILE)
        .key(format!("intro-slab-{index}"))
        .sequence(if pushing { intro::glyph_push() } else { slab_track(index) })
        .child(
            placed(0.0, 0.0, INTRO_TILE, INTRO_TILE)
                .key(format!("intro-slab-{index}-art"))
                .center()
                .child(rune::icon(icon, INTRO_TILE).color(Color::WHITE)),
        )
}

fn plate(art: &Art, pushing: bool) -> El {
    static SEQ: OnceLock<Box<[Beat]>> = OnceLock::new();
    let seq = if pushing {
        intro::plate_push()
    } else {
        baked(&SEQ, INTRO_LAND, |t| intro::plate_pose(t, (0.0, 8.0)))
    };
    intro::plate(&art.plate, seq)
}

/// Full-window launch overlay from the first black frame until the portal hands over to the app.
pub fn overlay(s: &State, window: (f32, f32)) -> Option<El> {
    let phase = s.intro;
    if !phase.covers() { return None }
    let root = intro::intro_root("boot-intro", "Starting Exo Browser", phase);
    let root = if phase.holds_input() {
        root.hit().on_press(|s: &mut State| s.intro_skip = true)
    } else {
        root
    };
    if !phase.plays() {
        return Some(root.child(intro::intro_cover(phase, 1.0, false, None)));
    }
    let art = art();
    let pushing = matches!(phase, IntroPhase::Pushing { .. });
    let holding = matches!(phase, IntroPhase::Holding { .. });
    let breathing = holding || (pushing && s.intro_held);
    let scale = intro::intro_scale(window);
    let mut parts = vec![
        plate(&art, pushing),
        slab(0, &BROWSER_SIDEBAR, pushing),
        slab(1, &BROWSER_PAGE, pushing),
    ];
    if holding {
        parts.push(intro::face_scan(0.0, SLANT));
    }
    let tile = intro::intro_tile(phase, parts);
    Some(
        root.child(intro::intro_cover(phase, scale, breathing, Some(&art.plate)))
            .child(intro::intro_stage("intro-stage", scale, [tile])),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use exo_kit::intro::{INTRO_PUSH, INTRO_SETTLE, INTRO_WARM_FRAMES};

    #[test]
    fn plate_has_clean_squircle_alpha_and_bright_top_rim() {
        let px = build_plate();
        let (w, h, rgba) = px.to_rgba().unwrap();
        assert_eq!((w, h), (384, 384));
        // Corner pixel outside squircle is transparent; center pixel is opaque.
        assert_eq!(rgba[3], 0);
        let mid = ((h / 2) * w + (w / 2)) as usize * 4;
        assert_eq!(rgba[mid + 3], 255);
        // Top rim is brighter than center body.
        let top_rim = (2 * w + (w / 2)) as usize * 4;
        assert!(rgba[top_rim] > rgba[mid]);
    }

    #[test]
    #[ignore = "writes the startup intro's frames to EXO_PROOF_DIR"]
    fn render_intro_frames() {
        use exo_kit::proof::Proof;
        let mut s = State::from_session(None, Default::default());
        s.store = Some(exo_store::Store::open_in_memory());
        s.intro = IntroPhase::Waiting(0);
        let mut rt = Proof::runtime(s, crate::view::view, (1280.0, 720.0), 1.0);
        rt.poll = Some(tick);
        for _ in 0..=INTRO_WARM_FRAMES {
            rt.frame(1.0 / 60.0);
        }
        let dir = exo_kit::proof::out_dir("exo-browser-intro-frames");
        let fps = std::env::var("EXO_INTRO_FPS")
            .ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(30.0).clamp(1.0, 120.0);
        let mut proof = Proof::new();
        let frames = ((INTRO_LAND + INTRO_PUSH + 0.2) * fps).ceil() as usize;
        for k in 0..=frames {
            rt.frame(if k == 0 { 0.0 } else { 1.0 / fps });
            let ms = (k as f64 / fps * 1000.0).round() as u32;
            proof.save(&mut rt, (1280, 720), &dir.join(format!("1280x720-{ms:04}.png")));
        }
        assert_eq!(rt.state.intro, IntroPhase::Done);
    }

    #[test]
    fn slow_engine_has_a_deadline_and_clears_its_wake_after_handover() {
        let mut s = State::from_session(None, Default::default());
        s.intro = IntroPhase::Playing { start: 0.0 };
        let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (960.0, 640.0), 1.0);
        rt.poll = Some(tick);
        rt.frame(INTRO_LAND + 0.01);
        assert!(matches!(rt.state.intro, IntroPhase::Holding { .. }));
        assert_eq!(rt.state.intro_wake, Some(INTRO_LAND + MAX_HOLD));
        rt.frame(MAX_HOLD);
        rt.frame(INTRO_SETTLE + 0.01);
        assert!(matches!(rt.state.intro, IntroPhase::Pushing { .. }));
        rt.frame(INTRO_PUSH + 0.01);
        assert_eq!(rt.state.intro, IntroPhase::Done);
        assert!(rt.state.intro_wake.is_none());
    }

    #[test]
    fn reduced_motion_follows_either_preference_and_cancels_outstanding_intro_work() {
        for (local, system) in [(false, true), (true, false), (true, true)] {
            let mut s = State::from_session(None, Default::default());
            s.store = Some(exo_store::Store::open_in_memory());
            s.settings.reduce_motion = local;
            s.intro = IntroPhase::Playing { start: 0.0 };
            let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (960.0, 640.0), 1.0);
            rt.set_system_reduced_motion(system);
            rt.poll = Some(tick);
            rt.frame(1.0 / 60.0);
            rt.frame(INTRO_SETTLE + 0.01);
            assert!(exo_kit::motion_reduced());
            assert_eq!(rt.state.intro, IntroPhase::Done);
            assert!(rt.state.intro_wake.is_none());
            rt.update(|s, _| s.settings.reduce_motion = false);
            rt.frame(1.0 / 60.0);
            assert_eq!(exo_kit::motion_reduced(), system);
        }
    }

    #[test]
    fn skip_hands_over_as_soon_as_ready() {
        let mut s = State::from_session(None, Default::default());
        s.store = Some(exo_store::Store::open_in_memory());
        s.intro = IntroPhase::Playing { start: 0.0 };
        let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (960.0, 640.0), 1.0);
        rt.poll = Some(tick);
        rt.frame(1.0 / 60.0);
        rt.click("boot-intro");
        rt.frame(INTRO_SETTLE + 0.01);
        assert_eq!(rt.state.intro, IntroPhase::Done);
        assert!(rt.state.intro_wake.is_none());
    }

    #[test]
    fn intro_progresses_from_waiting_through_portal_to_done() {
        let mut s = State::from_session(None, Default::default());
        s.store = Some(exo_store::Store::open_in_memory());
        s.intro = IntroPhase::Waiting(0);
        let mut rt = exo_kit::proof::Proof::runtime(s, crate::view::view, (1280.0, 800.0), 1.0);
        rt.poll = Some(tick);
        for _ in 0..=INTRO_WARM_FRAMES {
            rt.frame(1.0 / 60.0);
        }
        assert!(matches!(rt.state.intro, IntroPhase::Playing { .. }));
        assert!(rt.presented("boot-intro").is_some());
        rt.frame(INTRO_LAND - 0.01);
        assert!(rt.state.intro.holds_input());
        rt.frame(0.02);
        assert!(matches!(rt.state.intro, IntroPhase::Pushing { .. }));
        assert!(!rt.state.intro.holds_input());
        rt.frame(INTRO_PUSH + 0.01);
        assert_eq!(rt.state.intro, IntroPhase::Done);
        assert!(rt.state.intro_wake.is_none());
        rt.frame(1.0 / 60.0);
        assert!(rt.presented("boot-intro").is_none());
    }
}
