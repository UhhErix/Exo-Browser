use exo_kit::PixelsExt;
use exo_kit::tokens::{scaled, set_text_scale, text_scale};
use exo_kit::{
    ArtTone, ConfirmDialog, MenuAnchor, MenuEntry, MenuItem, MenuRoomScope, ambient_fade_bounds,
    fill_columns, menu_height, place_in_room, slider_stepped,
};
use proptest::prelude::*;
use rune::{Align, Cx, El, Env, Key, KeyEvent, Mods, Runtime, Side, el};
use std::sync::atomic::{AtomicUsize, Ordering};

proptest! {
    #[test]
    fn prop_text_scale_stays_finite_clamped_and_thread_isolated(s in edge_f32_strategy()) {
        set_text_scale(s);
        let got = text_scale();
        let out = scaled(14.0);
        set_text_scale(1.0);
        prop_assert!(
            got.is_finite() && (0.75..=1.5).contains(&got),
            "set_text_scale({s:?}) left text_scale() = {got:?} outside [0.75, 1.5]"
        );
        prop_assert!(
            out.is_finite() && out > 0.0,
            "scaled(14.0) = {out:?} after set_text_scale({s:?})"
        );
    }
}

#[test]
fn prop_text_scale_parallel_threads_never_race() {
    let handles: Vec<_> = [0.75f32, 0.9, 1.0, 1.25, 1.5]
        .into_iter()
        .map(|target| {
            std::thread::spawn(move || {
                set_text_scale(target);
                for _ in 0..500 {
                    assert!(
                        (text_scale() - target).abs() < 1e-6,
                        "thread-local text_scale raced: expected {target}, got {}",
                        text_scale()
                    );
                    std::thread::yield_now();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}

fn edge_f32_strategy() -> impl Strategy<Value = f32> {
    prop_oneof![
        1 => Just(f32::NAN),
        1 => Just(f32::INFINITY),
        1 => Just(f32::NEG_INFINITY),
        1 => Just(0.0_f32),
        1 => Just(-0.0_f32),
        1 => Just(1e-5_f32),
        1 => Just(-1e-5_f32),
        2 => -1000.0_f32..10000.0_f32,
        2 => 0.0_f32..4000.0_f32,
    ]
}

fn edge_f64_strategy() -> impl Strategy<Value = f64> {
    prop_oneof![
        1 => Just(f64::NAN),
        1 => Just(f64::INFINITY),
        1 => Just(f64::NEG_INFINITY),
        1 => Just(f64::MAX),
        1 => Just(f64::MIN),
        1 => Just(0.0_f64),
        1 => Just(1e-9_f64),
        3 => -10000.0_f64..10000.0_f64,
    ]
}

proptest! {
    #[test]
    fn prop_shell01_fill_columns_bounds_and_width_commit_20cc7332(
        width in edge_f32_strategy(),
        min_w in edge_f32_strategy(),
        gap in edge_f32_strategy(),
    ) {
        let (count, each) = fill_columns(width, min_w, gap);
        prop_assert!(count >= 1, "SHELL-01 count must be >= 1, got {count}");
        prop_assert!(each.is_finite() && each >= 1.0, "SHELL-01 each must be finite >= 1, got {each}");
        if width.is_finite() {
            let max_cols = (width.max(1.0).floor() as usize).max(1);
            prop_assert!(
                count <= max_cols,
                "SHELL-01 count={count} exceeded max_cols={max_cols} for ({width}, {min_w}, {gap})"
            );
        }
        if width.is_finite()
            && min_w.is_finite()
            && gap.is_finite()
            && (1.0..=1e5).contains(&width)
            && min_w > 0.0
            && gap >= 0.0
            && count > 1
        {
            let total = count as f32 * each + (count - 1) as f32 * gap;
            prop_assert!(
                (total - width).abs() <= 1e-1,
                "SHELL-01 total={total} != width={width} for count={count}, each={each}, gap={gap}"
            );
        }
    }

    #[test]
    fn prop_shell01_fill_columns_cancelling_min_w_and_gap_commit_20cc7332(
        width in 1.0_f32..4000.0_f32,
        gap in 0.0_f32..200.0_f32,
    ) {
        let (count, each) = fill_columns(width, -gap, gap);
        prop_assert_eq!(count, 1);
        prop_assert!(each.is_finite() && each >= 1.0);
    }

    #[test]
    fn prop_shell03_slider_stepped_total_finite_and_monotone_commit_86d74eca(
        value in edge_f64_strategy(),
        min in edge_f64_strategy(),
        max in edge_f64_strategy(),
        step in edge_f64_strategy(),
        delta in prop_oneof![Just(i32::MIN), Just(i32::MAX), -100i32..=100i32],
    ) {
        let r = slider_stepped(value, min, max, step, delta);
        prop_assert!(r.is_finite(), "SHELL-03 non-finite {r} for ({value}, {min}, {max}, {step}, {delta})");
        if min.is_finite() && max.is_finite() && min <= max {
            prop_assert!(
                (min..=max).contains(&r),
                "SHELL-03 {r} outside [{min}, {max}] for ({value}, {step}, {delta})"
            );
            if value.is_finite()
                && step.is_finite()
                && step > 0.0
                && delta > 0
                && (min..=max).contains(&value)
                && (value + f64::from(delta) * step).is_finite()
            {
                prop_assert!(r >= value, "SHELL-03 positive step decreased {value} -> {r}");
            }
        }
    }

    #[test]
    fn prop_shell05_s01_place_in_room_total_and_inside_room_commit_d4093530(
        ax in edge_f32_strategy(),
        ay in edge_f32_strategy(),
        menu_w in edge_f32_strategy(),
        menu_h in edge_f32_strategy(),
        room_top in 0.0_f32..200.0_f32,
        room_span in -20.0_f32..2000.0_f32,
        use_element in any::<bool>(),
        side_top in any::<bool>(),
        align_idx in 0u8..3u8,
    ) {
        let room_bottom = room_top + room_span;
        let _room = MenuRoomScope::enter(room_top, room_bottom);
        let align = match align_idx {
            0 => Align::Start,
            1 => Align::Center,
            _ => Align::End,
        };
        let anchor = if use_element {
            MenuAnchor::Element {
                key: "trigger".into(),
                side: if side_top { Side::Top } else { Side::Bottom },
                align,
                gap: 6.0,
            }
        } else {
            MenuAnchor::Point(ax, ay)
        };
        let placed = place_in_room(anchor, menu_w, menu_h, |_| {
            Some([ax, ay, 80.0, 32.0])
        });
        if let MenuAnchor::Point(px, py) = placed {
            prop_assert!(px.is_finite() && py.is_finite(), "SHELL-05/S-01 non-finite ({px}, {py})");
            if room_span > 0.0 && menu_h.is_finite() && menu_h >= 0.0 && menu_h <= room_span {
                let top_y = py + 1.0;
                prop_assert!(
                    top_y >= room_top - 1e-2 && top_y + menu_h <= room_bottom + 1e-2,
                    "SHELL-05/S-01 top_y={top_y} h={menu_h} outside [{room_top}, {room_bottom}]"
                );
            }
        }
    }

    #[test]
    fn prop_shell05_menu_height_positive_and_monotone_commit_d4093530(
        kinds in proptest::collection::vec(0u8..4u8, 0..24),
    ) {
        let mut entries: Vec<MenuEntry<()>> = Vec::new();
        let mut prev = menu_height(&entries);
        prop_assert!(prev > 0.0 && prev.is_finite());
        for (i, k) in kinds.into_iter().enumerate() {
            let entry = match k {
                0 => MenuEntry::Separator,
                1 => MenuEntry::Section(format!("S{i}")),
                2 => MenuEntry::Row(el().h(28.0), 28.0),
                _ => MenuEntry::item(MenuItem::new(format!("k{i}"), format!("Item {i}"))),
            };
            entries.push(entry);
            let next = menu_height(&entries);
            prop_assert!(next > prev && next.is_finite(), "menu_height not monotone: {prev} -> {next}");
            prev = next;
        }
    }

    #[test]
    fn prop_s02_ambient_fade_bounds_total_and_ordered(
        hero_h in edge_f32_strategy(),
        fade_from in edge_f32_strategy(),
        content_from in proptest::option::of(edge_f32_strategy()),
        has_tone in any::<bool>(),
        haze in edge_f32_strategy(),
        floor in edge_f32_strategy(),
        darken in edge_f32_strategy(),
    ) {
        let tone = has_tone.then_some(ArtTone {
            haze,
            text: floor,
            floor,
        });
        let (start, end) = ambient_fade_bounds(hero_h, fade_from, content_from, tone, darken);
        prop_assert!(
            start.is_finite() && end.is_finite(),
            "S-02 non-finite ({start}, {end})"
        );
        prop_assert!(start >= 0.0 && start <= end, "S-02 invalid range ({start}, {end})");
        if hero_h.is_finite() {
            prop_assert!(
                end <= hero_h.max(0.0) + 1e-3,
                "S-02 end={end} > hero_h={hero_h}"
            );
        }
    }
}

#[derive(Default)]
struct ConfirmProbe {
    confirmed: usize,
    cancelled: usize,
}

static WINDOW_ENTER_LEAKS: AtomicUsize = AtomicUsize::new(0);

fn confirm_probe_view(_: &ConfirmProbe, _: &mut Cx<ConfirmProbe>) -> El {
    el().w_full().h_full().child(
        ConfirmDialog::new(
            "cd-prop",
            "Delete?",
            "Delete",
            |s: &mut ConfirmProbe, _| s.cancelled += 1,
            |s: &mut ConfirmProbe, _| s.confirmed += 1,
        )
        .build(),
    )
}

fn probe_window_on_key(_: &mut ConfirmProbe, ev: &KeyEvent, _: &mut rune::Tx) -> bool {
    if ev.key == Key::Enter {
        WINDOW_ENTER_LEAKS.fetch_add(1, Ordering::Relaxed);
    }
    false
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn prop_shell08_confirm_dialog_swallows_repeat_enter_commit_e723a9c7(
        tab_steps in 0usize..4usize,
        repeats in 1usize..8usize,
    ) {
        WINDOW_ENTER_LEAKS.store(0, Ordering::Relaxed);
        let mut rt = Runtime::new(
            ConfirmProbe::default(),
            confirm_probe_view,
            (800.0, 600.0),
            Env::new(true, 1.0),
        );
        rt.on_key = Some(probe_window_on_key);
        rt.frame(0.0);
        rt.settle_all();
        for _ in 0..tab_steps {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
        }
        for _ in 0..repeats {
            rt.repeat_key(KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
        }
        prop_assert_eq!(
            rt.state.confirmed,
            0,
            "SHELL-08 repeat Enter must never trigger confirm"
        );
        prop_assert_eq!(
            rt.state.cancelled,
            0,
            "SHELL-08 repeat Enter must never trigger cancel"
        );
        prop_assert_eq!(
            WINDOW_ENTER_LEAKS.load(Ordering::Relaxed),
            0,
            "SHELL-08 repeat Enter must never leak to window keymap"
        );
    }

    #[test]
    fn prop_v5_blurred_wash_pixels_stays_bounded_opaque_and_handles_non_finite_saturate(
        w in 4u32..160u32,
        h in 4u32..160u32,
        sat in edge_f32_strategy(),
        alpha in 0u8..=255u8,
    ) {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for i in 0..(w * h) {
            let v = (i % 251) as u8;
            rgba.extend_from_slice(&[v, v.wrapping_mul(3), v.wrapping_mul(7), alpha]);
        }
        let px = rune::Pixels::new();
        px.set(w, h, rgba);
        let wash = exo_kit::blurred_wash_pixels(&px, sat);
        let (ww, wh, bytes) = wash.to_rgba8();
        prop_assert!((4..=96).contains(&ww), "wash width {ww} out of 4..=96");
        prop_assert!((4..=96).contains(&wh), "wash height {wh} out of 4..=96");
        prop_assert_eq!(bytes.len(), (ww * wh * 4) as usize);
        prop_assert!(
            bytes.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
            "blurred_wash_pixels must always output opaque pixels"
        );
    }
}

#[test]
fn v5_ground_light_pixels_stays_pure_black_outside_radius_and_dithers_top() {
    let (w, h, bytes) = exo_kit::ground_light_pixels().to_rgba8();
    assert_eq!((w, h), (540, 100));
    let top_center = bytes[((w / 2) * 4 + 3) as usize];
    assert!(
        (30..=55).contains(&top_center),
        "top center alpha {top_center} out of expected 0.20 range"
    );
    for x in 0..w {
        let bottom_alpha = bytes[(((h - 1) * w + x) * 4 + 3) as usize];
        assert_eq!(
            bottom_alpha, 0,
            "bottom row x={x} must stay pure black void"
        );
    }
}
