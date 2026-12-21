use crate::button::{Btn, BtnKind, Chip, IconBtn, chip_row};
use crate::controls::{Segmented, Switch, search_field};
use crate::icons::{
    icon_check, icon_chevron_right, icon_heart, icon_heart_outline, icon_play, icon_refresh,
    icon_search, icon_trash,
};
use crate::layout::{ListRow, modal_host, section_head};
use crate::material::{Ground, Material, material};
use crate::menu::{ContextMenuSpec, MenuAnchor, MenuEntry, MenuItem, context_menu_layers};
use crate::proof::{Proof, settle};
use crate::scrollbar::ExoScrollBar;
use crate::select::{
    SelectMenuSpec, SelectOption, SelectTrigger, select_menu_layers, select_trigger,
};
use crate::tokens::*;
use rune::render::{KIND_BACKDROP_BLUR, KIND_RECT};
use rune::{Align, Color, Cx, El, Key, KeyEvent, Mods, Runtime, TextEdit, col, el, row, text};
use std::rc::Rc;

fn runtime<S: 'static>(state: S, view: fn(&S, &mut Cx<S>) -> El, size: (f32, f32)) -> Runtime<S> {
    let mut rt = Proof::runtime(state, view, size, 1.0);
    settle(&mut rt);
    rt
}

fn settle_at<S: 'static>(rt: &mut Runtime<S>, t: &mut f64) {
    *t += 1.0 / 60.0;
    rt.frame(*t);
    rt.settle_all();
    *t += 1.0 / 60.0;
    rt.frame(*t);
}

fn rect<S: 'static>(rt: &Runtime<S>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing presented key {key}"))
        .0
}

fn fill_of<S: 'static>(rt: &Runtime<S>, key: &str) -> Color {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
        .fill
}

fn glass_draws<S: 'static>(rt: &Runtime<S>) -> usize {
    rt.instances
        .iter()
        .filter(|i| i.params[1] == KIND_BACKDROP_BLUR)
        .count()
}

fn has_a11y<S: 'static>(rt: &Runtime<S>, name: &str, role: &str) -> bool {
    rt.accessibility_tree()
        .nodes
        .iter()
        .any(|(_, n)| n.label() == Some(name) && format!("{:?}", n.role()) == role)
}

#[derive(Default)]
struct BtnProbe {
    hits: Vec<&'static str>,
}

fn btn_view(_: &BtnProbe, cx: &mut Cx<BtnProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(12.0)
        .child(
            row()
                .gap(8.0)
                .child(
                    Btn::primary("b-primary", "Save")
                        .icon(icon_check(16.0, PRIMARY_FG))
                        .on_press(|s: &mut BtnProbe| s.hits.push("primary")),
                )
                .child(Btn::primary("b-hero", "Play").hero().build())
                .child(
                    Btn::quiet("b-quiet", "Rescan")
                        .on_press(|s: &mut BtnProbe| s.hits.push("quiet")),
                )
                .child(Btn::quiet("b-art", "Details").on_art(true).build())
                .child(Btn::destructive("b-destroy", "Reset Exo…").build())
                .child(Btn::plain("b-plain", "Cancel").build())
                .child(Btn::quiet("b-compact", "Retry").compact().build()),
        )
        .child(
            row()
                .gap(8.0)
                .child(
                    Btn::quiet("b-disabled", "Disabled")
                        .disabled(true)
                        .on_press(|s: &mut BtnProbe| s.hits.push("disabled")),
                )
                .child(
                    Btn::primary("b-busy", "Saving")
                        .busy(true)
                        .on_press(|s: &mut BtnProbe| s.hits.push("busy")),
                )
                .child(
                    IconBtn::quiet("i-refresh", "Refresh devices", icon_refresh(16.0, FG))
                        .on_press(|s: &mut BtnProbe| s.hits.push("icon")),
                ),
        )
}

#[test]
fn buttons_have_stage_sizes_fills_and_press_gating() {
    let mut rt = runtime(BtnProbe::default(), btn_view, (1000.0, 300.0));
    for k in [
        "b-primary",
        "b-quiet",
        "b-art",
        "b-destroy",
        "b-plain",
        "b-disabled",
        "b-busy",
    ] {
        assert_eq!(rect(&rt, k)[3], CONTROL_H, "{k} height");
    }
    assert_eq!(rect(&rt, "b-hero")[3], CONTROL_H_HERO);
    assert_eq!(rect(&rt, "b-compact")[3], CONTROL_H_COMPACT);
    let i = rect(&rt, "i-refresh");
    assert_eq!((i[2], i[3]), (CONTROL_H, CONTROL_H));

    assert_eq!(fill_of(&rt, "b-primary"), FG);
    assert_eq!(fill_of(&rt, "b-quiet"), control_fill());
    assert_eq!(
        fill_of(&rt, "b-destroy"),
        control_fill(),
        "destructive sits on the quiet fill, never a red fill"
    );
    assert_eq!(fill_of(&rt, "b-plain"), TRANSPARENT);
    assert_eq!(
        glass_draws(&rt),
        0,
        "buttons stay transparent over art without grey glass fills"
    );

    let (px, py) = rt.find("b-primary").expect("primary");
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    rt.frame(1.0);
    assert!(
        (rt.presented_pose("b-primary").expect("pose").scale() - 1.0).abs() < 1e-4,
        "stage buttons press without scaling"
    );
    rt.pointer_up(px, py);
    rt.frame(1.1);
    for k in ["b-disabled", "b-busy"] {
        let r = rect(&rt, k);
        rt.pointer_down(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
        rt.pointer_up(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
        rt.frame(1.2);
    }
    assert_eq!(rt.state.hits, vec!["primary"]);
    assert!(has_a11y(&rt, "Save", "Button"));
    assert!(has_a11y(&rt, "Refresh devices", "Button"));
    let tree = rt.accessibility_tree();
    let busy = &tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Saving"))
        .expect("busy")
        .1;
    assert!(busy.is_busy() && busy.is_disabled());
}

#[test]
fn icon_buttons_always_carry_their_name_as_a_tooltip() {
    let rt = runtime(BtnProbe::default(), btn_view, (1000.0, 300.0));
    let tree = rt.elements();
    let help = tree
        .iter()
        .find(|e| e.path.ends_with("i-refresh"))
        .and_then(|e| e.help.clone());
    assert_eq!(help.as_deref(), Some("Refresh devices"));
}

#[derive(Default)]
struct ToggleProbe {
    on: bool,
}

fn toggle_view(s: &ToggleProbe, cx: &mut Cx<ToggleProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    row()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(8.0)
        .child(
            IconBtn::quiet("tg-icon", "Mute", crate::icons::icon_mic(16.0, FG))
                .checked_icon(crate::icons::icon_mic_off(16.0, FG).key("tg-icon-twin"))
                .checked(s.on)
                .on_press(|st: &mut ToggleProbe| st.on = !st.on),
        )
        .child(
            IconBtn::plain(
                "tg-state-only",
                "Favorite",
                crate::icons::icon_star(16.0, warn()),
            )
            .checked(s.on)
            .build(),
        )
        .child(
            Btn::quiet("tg-quiet-state-only", "Saved")
                .icon(crate::icons::icon_check(16.0, good()).key("tg-saved-glyph"))
                .checked(s.on)
                .build(),
        )
        .child(
            Btn::quiet("tg-btn", "Pinned")
                .icon(crate::icons::icon_pin(16.0, FG))
                .checked(s.on)
                .build(),
        )
        .child(
            IconBtn::quiet("tg-broadcast", "Camera", crate::icons::icon_video(16.0, FG))
                .checked_icon(crate::icons::icon_video_filled(16.0, FG).key("tg-broadcast-twin"))
                .broadcast_look()
                .checked(s.on)
                .build(),
        )
        .child(
            IconBtn::destructive(
                "tg-danger",
                "Silenced",
                crate::icons::icon_mic_off(16.0, bad()).key("tg-danger-glyph"),
            )
            .checked(s.on)
            .build(),
        )
}

#[test]
fn plain_failure_alerts_keep_their_glyph_and_match_the_ground() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        let failed = crate::Answer::failed("Try again", "Refresh failed");
        col().w_full().h_full().children(
            [
                ("art", Ground::Art),
                ("glass", Ground::Glass),
                ("page", Ground::Void),
            ]
            .map(|(key, ground)| {
                Btn::plain(key, "Refresh")
                    .ground(ground)
                    .answer(Some(&failed))
                    .build()
            }),
        )
    }
    let rt = runtime((), view, (600.0, 300.0));
    let nodes = rt.elements();
    for (button, expected) in [("art", FG), ("glass", FG), ("page", bad())] {
        for part in ["warning", "answer-warning"] {
            let key = format!("{button}-{part}");
            let n = nodes
                .iter()
                .find(|n| n.key.as_deref() == Some(&key))
                .unwrap();
            assert_eq!(n.text_color, Some(expected), "{key}");
        }
    }
}

#[test]
fn a_checked_quiet_control_draws_selected_with_its_filled_twin() {
    let mut rt = runtime(ToggleProbe::default(), toggle_view, (600.0, 120.0));
    assert_eq!(
        fill_of(&rt, "tg-icon"),
        control_fill(),
        "off is the quiet fill"
    );
    assert_eq!(fill_of(&rt, "tg-btn"), control_fill());
    assert_eq!(fill_of(&rt, "tg-state-only"), TRANSPARENT);
    assert_eq!(fill_of(&rt, "tg-broadcast"), control_fill());
    assert!(
        rt.presented("tg-icon-twin").is_none(),
        "off draws the outline icon"
    );
    let ink_of = |rt: &Runtime<ToggleProbe>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key}"))
            .text_color
    };
    assert_eq!(
        ink_of(&rt, "tg-saved-glyph"),
        Some(good()),
        "a caller's icon color is kept while off"
    );
    let (x, y) = rt.find("tg-icon").expect("toggle");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let mut t = 1.0;
    settle_at(&mut rt, &mut t);
    assert!(rt.state.on);
    for key in ["tg-icon", "tg-btn", "tg-state-only", "tg-quiet-state-only"] {
        assert_eq!(
            fill_of(&rt, key),
            TRANSPARENT,
            "{key}: on stays transparent with no grey fill"
        );
    }
    assert_eq!(
        ink_of(&rt, "tg-saved-glyph"),
        Some(good()),
        "an on toggle preserves the caller's glyph color"
    );
    assert_eq!(
        ink_of(&rt, "tg-icon-twin"),
        Some(FG),
        "on draws the twin in white on grey"
    );
    assert_eq!(
        fill_of(&rt, "tg-broadcast"),
        FG,
        "a broadcast toggle that is on is white"
    );
    assert_eq!(
        ink_of(&rt, "tg-broadcast-twin"),
        Some(PRIMARY_FG),
        "the glyph turns black on white"
    );
    assert_eq!(
        fill_of(&rt, "tg-danger"),
        control_fill(),
        "a destructive control keeps its own look"
    );
    assert_eq!(ink_of(&rt, "tg-danger-glyph"), Some(bad()));
    let label = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "text")
        .find(|e| e.text.as_deref() == Some("Pinned"))
        .expect("label");
    assert_eq!(label.text_color, Some(FG));
    // The a11y item carries more fields than the pressed flag (its rect, and
    // its text when it has one), so find the item and read the flag rather
    // than matching one exact run of fields.
    let a11y = rt.a11y_json();
    let nodes: serde_json::Value = serde_json::from_str(&a11y).expect("a11y is JSON");
    let icon = nodes
        .as_array()
        .expect("the a11y tree is a list")
        .iter()
        .find(|node| node["p"] == "#0/tg-icon")
        .expect("the icon toggle in the a11y tree");
    assert_eq!(
        icon["pr"], "true",
        "a checked toggle reports pressed: {a11y}"
    );
    assert!(
        a11y.split("},{")
            .any(|item| item.contains(r##""p":"#0/tg-icon""##) && item.contains(r##""t":"Mute""##)),
        "the pressed flag belongs to the toggle's own item: {a11y}"
    );
    rt.pointer_move(x, y);
    settle_at(&mut rt, &mut t);
    let hovered = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("tg-icon"))
        .expect("toggle");
    assert!(hovered.hover > 0.5, "an on control still answers hover");
    rt.pointer_move(590.0, 110.0);
    let focused_on = |rt: &Runtime<ToggleProbe>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("tg-icon"))
            .expect("toggle")
    };
    for _ in 0..8 {
        let now = focused_on(&rt);
        if now.focused && now.focus_visible {
            break;
        }
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        settle_at(&mut rt, &mut t);
    }
    let focused = focused_on(&rt);
    assert!(
        focused.focused && focused.focus_visible,
        "keyboard focus shows its ring"
    );
    assert_eq!(focused.fill, TRANSPARENT, "focus stays transparent");
}

const GROUNDS: [Ground; 4] = [Ground::Void, Ground::Raised, Ground::Art, Ground::Glass];

struct GroundProbe {
    ground: Ground,
    under: Color,
}

fn ground_toggles(s: &GroundProbe, cx: &mut Cx<GroundProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let ground = s.ground;
    let icon = |kind: BtnKind, key: &str| {
        IconBtn::new(
            kind,
            key.to_string(),
            "Favorite",
            icon_heart_outline(16.0, FG),
        )
        .checked_icon(icon_heart(16.0, FG))
        .ground(ground)
    };
    let word = |kind: BtnKind, key: &str| {
        Btn::new(kind, key.to_string(), "Following")
            .icon(icon_heart_outline(16.0, FG))
            .checked_icon(icon_heart(16.0, FG))
            .ground(ground)
    };
    let (quiet, plain) = (BtnKind::Quiet, BtnKind::Plain);
    col()
        .w_full()
        .h_full()
        .fill(s.under)
        .padding(24.0)
        .gap(16.0)
        .child(
            row()
                .gap(12.0)
                .child(icon(quiet, "gt-quiet-icon-rest").build())
                .child(icon(quiet, "gt-quiet-icon-off").checked(false).build())
                .child(icon(quiet, "gt-quiet-icon-on").checked(true).build())
                .child(icon(plain, "gt-plain-icon-rest").build())
                .child(icon(plain, "gt-plain-icon-off").checked(false).build())
                .child(icon(plain, "gt-plain-icon-on").checked(true).build()),
        )
        .child(
            row()
                .gap(12.0)
                .child(word(quiet, "gt-quiet-word-rest").build())
                .child(word(quiet, "gt-quiet-word-off").checked(false).build())
                .child(word(quiet, "gt-quiet-word-on").checked(true).build())
                .child(word(plain, "gt-plain-word-rest").build())
                .child(word(plain, "gt-plain-word-off").checked(false).build())
                .child(word(plain, "gt-plain-word-on").checked(true).build()),
        )
        .child(
            row()
                .gap(12.0)
                .child(icon(quiet, "gt-busy-on").checked(true).busy(true).build())
                .child(
                    icon(quiet, "gt-disabled-on")
                        .checked(true)
                        .disabled(true)
                        .build(),
                )
                .child(
                    icon(quiet, "gt-broadcast-on")
                        .broadcast_look()
                        .checked(true)
                        .build(),
                ),
        )
}

fn element<S: 'static>(rt: &Runtime<S>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

#[test]
fn a_checked_toggle_stays_transparent_on_every_ground_and_broadcast_fills_white() {
    for ground in GROUNDS {
        let probe = GroundProbe { ground, under: BG };
        let mut rt = runtime(probe, ground_toggles, (900.0, 220.0));
        for face in ["icon", "word"] {
            for kind in ["quiet", "plain"] {
                let at = |state: &str| format!("gt-{kind}-{face}-{state}");
                let rest = element(&rt, &at("rest")).fill;
                let off = element(&rt, &at("off")).fill;
                let on = element(&rt, &at("on")).fill;
                assert_eq!(off, rest, "{ground:?} {kind} {face}: off matches rest");
                assert_eq!(off, TRANSPARENT, "{ground:?} {kind} {face}");
                assert_eq!(
                    on, TRANSPARENT,
                    "{ground:?} {kind} {face}: on has no grey fill"
                );
                assert_ne!(on, FG, "{ground:?} {kind} {face}: on is never white");
            }
        }
        assert_eq!(
            glass_draws(&rt),
            0,
            "{ground:?}: resting buttons never blur or draw grey glass"
        );
        assert_eq!(
            element(&rt, "gt-busy-on").fill,
            TRANSPARENT,
            "{ground:?} busy"
        );
        let disabled = element(&rt, "gt-disabled-on");
        assert_eq!(disabled.fill, TRANSPARENT, "{ground:?} disabled");
        assert!(
            !disabled.focusable,
            "{ground:?}: a disabled toggle is not focusable"
        );
        assert_eq!(element(&rt, "gt-broadcast-on").fill, FG, "{ground:?}");
        let mut t = 1.0;
        let (x, y) = rt.find("gt-plain-icon-on").expect("toggle");
        rt.pointer_move(x, y);
        settle_at(&mut rt, &mut t);
        let hovered = element(&rt, "gt-plain-icon-on");
        assert!(hovered.hover > 0.5, "{ground:?}: on still answers hover");
        assert_eq!(
            hovered.fill, TRANSPARENT,
            "{ground:?}: hover uses 2 px mark, not grey fill"
        );
        rt.pointer_down(x, y);
        settle_at(&mut rt, &mut t);
        let pressed = element(&rt, "gt-plain-icon-on");
        assert!(pressed.press > 0.5, "{ground:?}: on still answers a press");
        assert_eq!(
            pressed.fill, TRANSPARENT,
            "{ground:?}: press uses opacity, not grey fill"
        );
        rt.pointer_up(x, y);
        rt.update(|_, tx| tx.focus("gt-plain-icon-on", true));
        settle_at(&mut rt, &mut t);
        let focused = element(&rt, "gt-plain-icon-on");
        assert!(
            focused.focused && focused.focus_visible,
            "{ground:?}: the ring shows"
        );
        assert_eq!(
            focused.fill, TRANSPARENT,
            "{ground:?}: focus stays transparent"
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum Beneath {
    Void,
    Raised,
    Art,
    Smoke,
    Bar,
}

const BENEATH: [(Beneath, Ground); 5] = [
    (Beneath::Void, Ground::Void),
    (Beneath::Raised, Ground::Raised),
    (Beneath::Art, Ground::Art),
    (Beneath::Smoke, Ground::Glass),
    (Beneath::Bar, Ground::Glass),
];

type Paint = Box<dyn Fn([f32; 3]) -> [f32; 3]>;

struct ToggleStack {
    off: Paint,
    on: [(&'static str, Paint); 3],
}

fn toggle_stack(beneath: Beneath, ground: Ground) -> ToggleStack {
    let under = move || -> Box<dyn Fn([f32; 3]) -> [f32; 3]> {
        match beneath {
            Beneath::Void => Box::new(|_| encoded(BG)),
            Beneath::Raised => Box::new(|_| encoded(raised())),
            Beneath::Art => Box::new(|b| b),
            Beneath::Smoke => {
                let r = recipe(Material::Smoke, Ground::Art);
                Box::new(move |b| r.through(b))
            }
            Beneath::Bar => {
                let r = recipe(Material::Bar, Ground::Art);
                Box::new(move |b| r.through(b))
            }
        }
    };
    let off: Box<dyn Fn([f32; 3]) -> [f32; 3]> = match beneath {
        Beneath::Art => {
            let r = recipe(Material::Control, Ground::Art);
            Box::new(move |b| r.through(b))
        }
        _ => {
            let u = under();
            Box::new(move |b| over(ground.control_fill(), u(b)))
        }
    };
    let layered = |tops: Vec<Color>| -> Box<dyn Fn([f32; 3]) -> [f32; 3]> {
        let u = under();
        Box::new(move |b| {
            tops.iter()
                .fold(over(ground.selected_fill(), u(b)), |fill, &top| {
                    over(top, fill)
                })
        })
    };
    ToggleStack {
        off,
        on: [
            ("rest", layered(vec![])),
            ("hover", layered(vec![ground.selected_hover()])),
            (
                "pressed",
                layered(vec![ground.selected_hover(), ground.selected_pressed()]),
            ),
        ],
    }
}

#[test]
fn an_on_toggle_reads_on_every_ground_and_stands_apart_from_an_off_one() {
    let mut failures = Vec::new();
    for (beneath, ground) in BENEATH {
        let stack = toggle_stack(beneath, ground);
        let mut ink = [f32::MAX; 3];
        let mut apart = f32::MAX;
        for backdrop in worst_backdrops() {
            for (i, (state, floor)) in stack.on.iter().enumerate() {
                let c = contrast(encoded(FG), floor(backdrop));
                ink[i] = ink[i].min(c);
                if c < 4.5 {
                    failures.push(format!(
                        "{beneath:?} {state} over {backdrop:?}: words and icon at {c:.2}:1"
                    ));
                }
            }
            let (on, off) = (stack.on[0].1(backdrop), (stack.off)(backdrop));
            let c = contrast(on, off);
            apart = apart.min(c);
            if luminance(on) <= luminance(off) || c < 1.1 {
                failures.push(format!(
                    "{beneath:?} over {backdrop:?}: on {on:.0?} does not stand above off {off:.0?}"
                ));
            }
        }
        println!(
            "toggle on {beneath:?} ({ground:?}): ink rest {:.2} hover {:.2} pressed {:.2}, on:off at least {apart:.2}",
            ink[0], ink[1], ink[2]
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn toggle_proof_view(s: &(Beneath, Color), cx: &mut Cx<(Beneath, Color)>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let (beneath, under) = *s;
    let ground = BENEATH
        .iter()
        .find(|(b, _)| std::mem::discriminant(b) == std::mem::discriminant(&beneath))
        .expect("beneath")
        .1;
    let pair = row()
        .gap(12.0)
        .padding(12.0)
        .child(
            IconBtn::quiet("tp-icon", "Favorite", icon_heart_outline(16.0, FG))
                .checked_icon(icon_heart(16.0, FG).key("tp-glyph"))
                .ground(ground)
                .checked(true)
                .build(),
        )
        .child(
            Btn::quiet("tp-word", "Following")
                .ground(ground)
                .checked(true)
                .build(),
        );
    let pair = match beneath {
        Beneath::Void => pair,
        Beneath::Art => pair.fill(BG.alpha(0.68)),
        Beneath::Raised => pair.fill(raised()),
        Beneath::Smoke => material(pair, Material::Smoke, Ground::Art),
        Beneath::Bar => material(pair, Material::Bar, Ground::Art),
    };
    col()
        .w_full()
        .h_full()
        .fill(under)
        .padding(24.0)
        .items_start()
        .child(pair)
}

#[test]
fn rendered_toggles_that_are_on_keep_words_at_4_5_and_icons_at_3() {
    let mut proof = Proof::new();
    for (beneath, _) in BENEATH {
        let backdrops: &[Color] = match beneath {
            Beneath::Void => &[BG],
            Beneath::Raised => &[BG],
            _ => &[
                Color::WHITE,
                BG,
                srgb(128, 128, 128, 1.0),
                srgb(200, 80, 40, 1.0),
            ],
        };
        let mut worst = [f32::MAX; 2];
        for &under in backdrops {
            for state in ["rest", "hover", "pressed"] {
                let mut rt = runtime((beneath, under), toggle_proof_view, (320.0, 120.0));
                let mut t = 1.0;
                let mut marks = Vec::new();
                for key in ["tp-icon", "tp-word"] {
                    let (x, y) = rt.find(key).expect("toggle");
                    if state != "rest" {
                        rt.pointer_move(x, y);
                    }
                    if state == "pressed" {
                        rt.pointer_down(x, y);
                    }
                    settle_at(&mut rt, &mut t);
                    if key == "tp-icon" {
                        let glyph = rect(&rt, "tp-glyph");
                        marks.push(
                            proof
                                .mark_contrast(&mut rt, (320, 120), glyph, FG)
                                .expect("glyph pixels")
                                .0,
                        );
                    } else {
                        marks.extend(
                            proof
                                .text_contrasts(&mut rt, (320, 120), 0.0)
                                .iter()
                                .map(|c| c.ratio),
                        );
                    }
                    rt.pointer_up(x, y);
                    rt.pointer_move(-10.0, -10.0);
                    settle_at(&mut rt, &mut t);
                }
                let [icon, words] = marks[..] else {
                    panic!("{beneath:?} {state}: measured {marks:?}");
                };
                assert!(
                    icon >= 3.0,
                    "{beneath:?} {state} over {under:?}: icon {icon:.2}"
                );
                assert!(
                    words >= 4.5,
                    "{beneath:?} {state} over {under:?}: words {words:.2}"
                );
                worst = [worst[0].min(icon), worst[1].min(words)];
            }
        }
        println!(
            "rendered toggle on {beneath:?}: icon at least {:.2}, words at least {:.2}",
            worst[0], worst[1]
        );
    }
}

#[derive(Default)]
struct ChipProbe {
    picked: usize,
}

fn chip_view(s: &ChipProbe, _: &mut Cx<ChipProbe>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .child(chip_row([
            Chip::new("c-0", "All", s.picked == 0).on_press(|st: &mut ChipProbe| st.picked = 0),
            Chip::new("c-1", "Installed", s.picked == 1)
                .count("21")
                .on_press(|st: &mut ChipProbe| st.picked = 1),
            Chip::new("c-2", "Locked", false)
                .disabled(true)
                .on_press(|st: &mut ChipProbe| st.picked = 2),
        ]))
}

#[test]
fn active_chip_is_white_and_others_take_the_control_fill() {
    let mut rt = runtime(ChipProbe::default(), chip_view, (600.0, 120.0));
    assert_eq!(fill_of(&rt, "c-0"), FG);
    assert_eq!(fill_of(&rt, "c-1"), control_fill());
    assert_eq!(rect(&rt, "c-1")[3], CONTROL_H);
    let (x, y) = rt.find("c-1").expect("c-1");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0);
    assert_eq!(rt.state.picked, 1);
    assert!(has_a11y(&rt, "Installed 21", "Tab"));
    let (x, y) = rt.find("c-2").expect("c-2");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.1);
    assert_eq!(rt.state.picked, 1, "a disabled chip never fires");
}

fn rows_view(_: &(), _: &mut Cx<()>) -> El {
    let long = "Automatically synchronize spatial audio equalization profiles across every connected USB DAC and wireless headset";
    col().w_full().h_full().fill(BG).padding(24.0).child(
        el().w(460.0)
            .child(
                col()
                    .w_full()
                    .child(section_head(
                        "Audio devices",
                        Some(Btn::quiet("rs-action", "Rescan").build()),
                    ))
                    .child(el().h(SECTION_HEAD_TO_ROWS))
                    .children([
                        ListRow::new("Short row")
                            .key("row-short")
                            .control(Btn::quiet("ctrl-short", "Test").build())
                            .build(),
                        ListRow::new(long)
                            .key("row-long")
                            .detail(Some(
                                "Exo reapplies the profile without interrupting audio.",
                            ))
                            .control(Btn::primary("ctrl-apply", "Apply").build())
                            .build(),
                        ListRow::new("Polling rate")
                            .key("row-changed")
                            .changed(Some("Changed from 1000 Hz"))
                            .control(Switch::new("ctrl-sw", "Polling", true).build())
                            .build(),
                    ])
                    .key("rows-card"),
            )
            .child(row().child(Btn::primary("ref-apply", "Apply").build())),
    )
}

#[test]
fn rows_are_open_with_a_hairline_below_and_controls_keep_their_place() {
    let rt = runtime((), rows_view, (800.0, 600.0));
    let card = rect(&rt, "rows-card");
    let short = rect(&rt, "row-short");
    assert!(short[3] >= ROW_MIN_H - 0.5, "{short:?}");
    let ctrl = rect(&rt, "ctrl-short");
    assert!(((ctrl[0] + ctrl[2]) - (card[0] + card[2])).abs() <= 1.0);
    let long = rect(&rt, "row-long");
    assert!(long[3] > ROW_MIN_H + 16.0, "long title wraps: {long:?}");
    let label = rect(&rt, "row-long-label");
    let apply = rect(&rt, "ctrl-apply");
    assert!(label[0] + label[2] <= apply[0] - ROW_GAP + 1.0);
    let sub = rect(&rt, "row-long-sub");
    assert!(
        sub[0] + sub[2] <= apply[0] - ROW_GAP + 1.0,
        "the detail never runs under the control: {sub:?} {apply:?}"
    );
    let reference = rect(&rt, "ref-apply");
    assert!(
        (apply[2] - reference[2]).abs() <= 0.5,
        "a row's control keeps its natural width: {apply:?} vs {reference:?}"
    );
    assert!(((apply[0] + apply[2]) - (card[0] + card[2])).abs() <= 1.0);
    let hairline_below = rt.instances.iter().any(|i| {
        (i.rect[1] - (short[1] + short[3] - 1.0)).abs() <= 1.0
            && i.rect[3] <= 1.01
            && (i.fill[3] - hairline().a).abs() < 0.02
    });
    assert!(hairline_below, "row draws a 7% hairline below itself");
    assert!(rt.presented("row-changed-sub").is_some());
}

#[derive(Default)]
struct SwitchProbe {
    on: bool,
    disabled_hits: usize,
}

fn switch_view(s: &SwitchProbe, _: &mut Cx<SwitchProbe>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(12.0)
        .child(Switch::new("sw", "Standard", s.on).on_press(|st: &mut SwitchProbe| st.on = !st.on))
        .child(
            Switch::new("sw-dis", "Locked", true)
                .disabled(true)
                .on_press(|st: &mut SwitchProbe| st.disabled_hits += 1),
        )
        .child(
            Switch::new("sw-cmp", "Compact", false)
                .compact()
                .on_press(|st: &mut SwitchProbe| st.on = !st.on),
        )
}

#[test]
fn switch_is_44_by_26_and_disabled_never_fires() {
    let mut rt = runtime(SwitchProbe::default(), switch_view, (400.0, 200.0));
    let r = rect(&rt, "sw");
    assert_eq!((r[2], r[3]), (SWITCH_W, SWITCH_H));
    assert!(
        rect(&rt, "sw-cmp")[3] >= 24.0,
        "a compact switch keeps a 24 px hit"
    );
    let (x, y) = rt.find("sw").expect("sw");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0);
    assert!(
        (rt.presented_pose("sw").expect("pose").scale() - 1.0).abs() < 1e-4,
        "stage switch presses without scaling"
    );
    rt.pointer_up(x, y);
    rt.frame(1.05);
    assert!(rt.state.on);
    let d = rect(&rt, "sw-dis");
    rt.pointer_move(d[0] + 4.0, d[1] + 4.0);
    rt.pointer_down(d[0] + 4.0, d[1] + 4.0);
    rt.frame(1.1);
    let scale = rt.presented_pose("sw-dis").expect("pose").scale();
    assert!(
        (scale - 1.0).abs() < 1e-4,
        "a disabled switch never scales: {scale}"
    );
    rt.pointer_up(d[0] + 4.0, d[1] + 4.0);
    rt.frame(1.15);
    assert_eq!(rt.state.disabled_hits, 0);
    let tree = rt.accessibility_tree();
    let node = |name: &str| {
        tree.nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name) && format!("{:?}", n.role()) == "Switch")
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| panic!("switch {name}"))
    };
    assert_eq!(format!("{:?}", node("Standard").toggled()), "Some(True)");
    assert!(!node("Standard").is_disabled());
    assert!(node("Locked").is_disabled());
}

fn room_menu_entries(n: usize) -> Vec<MenuEntry<usize>> {
    let mut entries = vec![MenuEntry::item(
        MenuItem::new("rm-sub", "More").submenu(
            (0..n)
                .map(|i| MenuEntry::item(MenuItem::new(format!("rs-{i}"), format!("Sub {i}"))))
                .collect(),
        ),
    )];
    for i in 0..n {
        if i % 5 == 4 {
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::item(MenuItem::new(
            format!("rm-{i}"),
            format!("Item {i}"),
        )));
    }
    entries
}

fn room_menu_view(n: &usize, _: &mut Cx<usize>) -> El {
    let _room = crate::menu::MenuRoomScope::enter(48.0, 652.0);
    el().w_full()
        .h_full()
        .fill(BG)
        .key("room-row")
        .child(
            el().key("room-anchor")
                .absolute(600.0, 560.0)
                .size(10.0, 10.0),
        )
        .children(context_menu_layers(ContextMenuSpec {
            id: "room".into(),
            anchor: MenuAnchor::Point(600.0, 560.0),
            width: 220.0,
            open_submenu: Some(0),
            return_focus: None,
            gamepad_focus: false,
            entries: room_menu_entries(*n),
            on_dismiss: Rc::new(|_: &mut usize, _| {}),
            on_submenu: Rc::new(|_: &mut usize, _, _| {}),
        }))
}

#[test]
fn menu_height_is_exact_and_a_room_scope_keeps_menus_and_submenus_inside_it() {
    for n in [4usize, 9, 30] {
        let rt = runtime(n, room_menu_view, (1040.0, 660.0));
        let (menu, _) = rt.presented("room-menu").expect("menu");
        let entries = room_menu_entries(n);
        let want = crate::menu::menu_height(&entries);
        if want <= 652.0 - 48.0 {
            assert!(
                (menu[3] - want).abs() <= 0.5,
                "{n} entries: estimated {want}, laid out {}",
                menu[3]
            );
        }
        for key in ["room-menu", "room-submenu"] {
            let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("{key}"));
            assert!(
                r[1] >= 48.0 - 0.5 && r[1] + r[3] <= 652.0 + 0.5,
                "{n} entries: {key} at {r:?} leaves the room 48..652"
            );
            assert!(r[0] >= 7.5 && r[0] + r[2] <= 1040.0 - 7.5, "{key} at {r:?}");
        }
    }
}

#[derive(Default)]
struct MenuProbe {
    menu_open: bool,
    select_open: bool,
    picked: String,
    trigger_hits: usize,
}

fn menu_view(s: &MenuProbe, cx: &mut Cx<MenuProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let mut root = col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .child(select_trigger(
            SelectTrigger::new("sel", "Display mode", "Borderless").open(s.select_open),
            |st: &mut MenuProbe, _| st.select_open = !st.select_open,
        ))
        .child(select_trigger(
            SelectTrigger::new("sel-scale", "Sort", "Recent"),
            |st: &mut MenuProbe, _| st.trigger_hits += 1,
        ));
    if s.menu_open {
        root = root.children(context_menu_layers(ContextMenuSpec {
            id: "ctx".into(),
            anchor: MenuAnchor::Point(40.0, 120.0),
            width: 200.0,
            open_submenu: None,
            return_focus: None,
            gamepad_focus: false,
            entries: vec![
                MenuEntry::Section("Game".into()),
                MenuEntry::item(
                    MenuItem::new("mi-play", "Play")
                        .icon(icon_play(16.0, FG))
                        .hint("Enter")
                        .on_select(|st: &mut MenuProbe, _| st.picked = "play".into()),
                ),
                MenuEntry::item(MenuItem::new("mi-fav", "Favorite").checked(true)),
                MenuEntry::Separator,
                MenuEntry::item(
                    MenuItem::new("mi-del", "Uninstall")
                        .icon(icon_trash(16.0, bad()))
                        .danger(),
                ),
                MenuEntry::item(MenuItem::new("mi-off", "Unavailable").disabled(true)),
            ],
            on_dismiss: Rc::new(|st: &mut MenuProbe, _| st.menu_open = false),
            on_submenu: Rc::new(|_: &mut MenuProbe, _, _| {}),
        }));
    }
    if s.select_open {
        root = root.children(select_menu_layers(SelectMenuSpec {
            id: "sl".into(),
            trigger_key: "sel".into(),
            selected: "borderless".into(),
            options: vec![
                SelectOption::new("full", "Fullscreen"),
                SelectOption::new("borderless", "Borderless"),
            ],
            width: 184.0,
            align: Align::Start,
            gamepad_focus: false,
            on_select: Rc::new(|st: &mut MenuProbe, v, _| st.picked = v.into()),
            on_dismiss: Rc::new(|st: &mut MenuProbe, _| st.select_open = false),
        }));
    }
    root
}

#[test]
fn menus_are_smoke_with_34_rows_and_keep_their_keyboard_paths() {
    let mut rt = runtime(
        MenuProbe {
            menu_open: true,
            ..MenuProbe::default()
        },
        menu_view,
        (800.0, 500.0),
    );
    for k in ["mi-play", "mi-fav", "mi-del", "mi-off"] {
        assert_eq!(rect(&rt, k)[3], MENU_ROW_H, "{k}");
    }
    assert_eq!(
        glass_draws(&rt),
        0,
        "menus over void use the solid black sheet with no blur"
    );
    let tree = rt.accessibility_tree();
    let fav = &tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Favorite"))
        .expect("fav")
        .1;
    assert_eq!(format!("{:?}", fav.toggled()), "Some(True)");
    let mut t = 1.0;
    let off = rect(&rt, "mi-off");
    rt.pointer_down(off[0] + off[2] * 0.5, off[1] + off[3] * 0.5);
    rt.pointer_up(off[0] + off[2] * 0.5, off[1] + off[3] * 0.5);
    settle_at(&mut rt, &mut t);
    assert!(rt.state.picked.is_empty(), "a disabled row never fires");
    let before = rt.instances.len();
    rt.update(|_, tx| tx.focus("mi-play", true));
    settle_at(&mut rt, &mut t);
    assert!(
        rt.instances.len() > before,
        "keyboard focus draws a visible row fill"
    );
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    settle_at(&mut rt, &mut t);
    assert_eq!(rt.state.picked, "play");
    assert!(!rt.state.menu_open);

    let (kx, ky) = rt.find("sel-scale").expect("sel-scale");
    rt.pointer_move(kx, ky);
    rt.pointer_down(kx, ky);
    t += 0.5;
    rt.frame(t);
    assert!(
        (rt.presented_pose("sel-scale").expect("pose").scale() - 1.0).abs() < 1e-4,
        "the select trigger lowers opacity instead of scaling on press"
    );
    rt.pointer_up(kx, ky);
    settle_at(&mut rt, &mut t);
    assert_eq!(rt.state.trigger_hits, 1);
    let (sx, sy) = rt.find("sel").expect("sel");
    rt.pointer_down(sx, sy);
    rt.pointer_up(sx, sy);
    settle_at(&mut rt, &mut t);
    assert!(rt.state.select_open);
    assert_eq!(rect(&rt, "sl-opt-full")[3], MENU_ROW_H);
    assert_eq!(rect(&rt, "sel")[3], CONTROL_H);
    let before = rt.instances.len();
    rt.update(|_, tx| tx.focus("sl-opt-full", true));
    settle_at(&mut rt, &mut t);
    assert!(
        rt.instances.len() > before,
        "keyboard focus on a select option draws a visible indicator"
    );
}

#[derive(Default)]
struct ModalProbe {
    open: bool,
    short: bool,
}

fn modal_view(s: &ModalProbe, cx: &mut Cx<ModalProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let mut root = el().w_full().h_full().fill(BG).child(
        row()
            .key("top-bar")
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h(TOP_BAR_H),
    );
    if s.open {
        root = root.child(
            modal_host("m", |st: &mut ModalProbe| st.open = false)
                .title("Long dialog")
                .width(560.0)
                .children((0..if s.short { 2 } else { 40 }).map(|i| {
                    el().key(format!("m-row-{i}"))
                        .w_full()
                        .h(44.0)
                        .child(text(format!("Item {i}")).font(type_body()).color(FG))
                }))
                .build(),
        );
    }
    root
}

#[test]
fn raised_sheet_clamps_inside_the_window_and_closes_on_escape() {
    let mut rt = runtime(ModalProbe::default(), modal_view, (1280.0, 800.0));
    rt.update(|s, _| s.open = true);
    settle(&mut rt);
    let card = rect(&rt, "m");
    assert!(
        card[1] >= TOP_BAR_H && card[1] + card[3] <= 800.0,
        "{card:?}"
    );
    assert_eq!(glass_draws(&rt), 0, "a raised sheet never blurs");
    assert_eq!(fill_of(&rt, "m"), raised());
    assert!(has_a11y(&rt, "Long dialog", "Dialog"));
    let elements = rt.elements();
    let mut up = elements.iter().position(|e| e.focused);
    let mut inside = false;
    while let Some(i) = up {
        inside |= elements[i].key.as_deref() == Some("m");
        up = elements[i].parent;
    }
    assert!(inside, "opening the sheet moves focus into it");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert!(!rt.state.open);
    rt.update(|s, _| {
        s.open = true;
        s.short = true;
    });
    settle(&mut rt);
    let short = rect(&rt, "m");
    assert!(
        short[3] < 360.0,
        "a short sheet keeps its natural height: {short:?}"
    );
}

#[test]
fn modal_open_and_close_pass_the_motion_gate() {
    use rune::motion_gate::Run;
    for reduce in [false, true] {
        let mut rt = runtime(ModalProbe::default(), modal_view, (1280.0, 800.0));
        rt.set_system_reduced_motion(reduce);
        let mut run = Run::new(rt, 120.0);
        run.idle(0.5);
        run.step();
        run.act("open", |r| r.update(|s, _| s.open = true));
        run.play(0.5);
        run.act("close", |r| r.update(|s, _| s.open = false));
        run.play(0.5);
        let pops: Vec<_> = run
            .finish()
            .into_iter()
            .filter(|f| matches!(f.kind, "pop-in" | "pop-out"))
            .collect();
        assert!(pops.is_empty(), "reduce_motion={reduce}: {pops:?}");
    }
}

#[derive(Default)]
struct SearchProbe {
    query: TextEdit,
    submitted: Vec<String>,
}

fn search_view(s: &SearchProbe, _: &mut Cx<SearchProbe>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(12.0)
        .child(
            search_field("sf", &s.query, "Search your games")
                .width(260.0)
                .on_submit(|st: &mut SearchProbe| st.submitted.push(st.query.text.clone()))
                .on_edit(|st: &mut SearchProbe| &mut st.query)
                .key("sf-box"),
        )
}

#[test]
fn search_pill_is_34_high_submits_and_clears() {
    let mut rt = runtime(
        SearchProbe {
            query: TextEdit::new("Hades"),
            submitted: Vec::new(),
        },
        search_view,
        (600.0, 400.0),
    );
    assert_eq!(rect(&rt, "sf-box")[3], CONTROL_H);
    rt.update(|_, tx| tx.focus("sf", true));
    settle(&mut rt);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.submitted, vec!["Hades"]);
    let clear = rect(&rt, "sf-clear");
    rt.pointer_down(clear[0] + clear[2] * 0.5, clear[1] + clear[3] * 0.5);
    rt.pointer_up(clear[0] + clear[2] * 0.5, clear[1] + clear[3] * 0.5);
    settle(&mut rt);
    assert!(rt.state.query.text.is_empty());
}

#[test]
fn room_content_clears_the_window_controls_only_when_scrolled() {
    let mut proof = Proof::new();
    for scale in [1.0, 1.25, 2.0] {
        let mut rt = Proof::runtime(
            (),
            |_, _| {
                el().w_full().h_full().fill(BG).child(
                    col()
                        .key("room")
                        .w_full()
                        .h_full()
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .scroll_fade(crate::room_scroll_fade())
                        .child(el().w_full().h(640.0).fill(FG)),
                )
            },
            (320.0, 240.0),
            scale,
        );
        let size = ((320.0 * scale) as u32, (240.0 * scale) as u32);
        let ink =
            |px: &[u8], y: f32| crate::proof::pixel(px, size.0, size.0 / 2, (y * scale) as u32)[0];
        for offset in [0.0, 120.0, 0.0] {
            rt.update(|_, tx| tx.scroll_to_instant("room", 0.0, offset));
            settle(&mut rt);
            let px = proof.render(&mut rt, size);
            if offset == 0.0 {
                assert!(ink(&px, 8.0) >= 250);
            } else {
                assert!(ink(&px, TOP_BAR_H * 0.5) < 8);
                assert!(ink(&px, TOP_BAR_H) < 64);
                assert!(ink(&px, TOP_BAR_H + SPACE_8) > 128);
            }
            assert!(ink(&px, TOP_BAR_ROOM_INSET) >= 250);
            assert_eq!(glass_draws(&rt), 0);
        }
    }
}

#[test]
fn a_focused_empty_search_field_draws_no_placeholder_under_the_caret() {
    let size = (600u32, 400u32);
    let mut rt = runtime(
        SearchProbe {
            query: TextEdit::new(""),
            submitted: Vec::new(),
        },
        search_view,
        (600.0, 400.0),
    );
    let mut proof = Proof::new();
    let bx = rect(&rt, "sf-box");
    let ink = |px: &[u8]| -> usize {
        let x0 = (bx[0] + 50.0) as u32;
        let x1 = (bx[0] + bx[2] - 14.0) as u32;
        let y0 = (bx[1] + 9.0) as u32;
        let y1 = (bx[1] + bx[3] - 9.0) as u32;
        (y0..y1)
            .map(|y| {
                (x0..x1)
                    .filter(|&x| crate::proof::pixel(px, size.0, x, y)[1] > 70)
                    .count()
            })
            .sum()
    };
    let idle = proof.render(&mut rt, size);
    let idle_ink = ink(&idle);
    rt.update(|_, tx| tx.focus("sf", true));
    settle(&mut rt);
    let focused = proof.render(&mut rt, size);
    let focused_ink = ink(&focused);
    assert!(
        idle_ink > 30,
        "an idle field shows its placeholder: {idle_ink} ink pixels"
    );
    assert!(
        focused_ink < 12,
        "a focused empty field must not paint its placeholder under the caret: {focused_ink} ink pixels"
    );
}

fn luminance(c: [f32; 3]) -> f32 {
    let lin = |v: f32| {
        let s = v / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn encoded(c: Color) -> [f32; 3] {
    [c.r, c.g, c.b].map(|v| rune::color::srgb_encode(v) * 255.0)
}

fn over(c: Color, under: [f32; 3]) -> [f32; 3] {
    let fg = encoded(c);
    std::array::from_fn(|i| c.a * fg[i] + (1.0 - c.a) * under[i])
}

#[derive(Clone, Copy, Debug)]
struct GlassRecipe {
    tone: [f32; 4],
    tint: [f32; 4],
}

fn recipe_view(s: &(Material, Ground), _: &mut Cx<(Material, Ground)>) -> El {
    el().w_full()
        .h_full()
        .fill(BG)
        .child(material(el().size(120.0, 60.0), s.0, s.1))
}

fn recipe(m: Material, ground: Ground) -> GlassRecipe {
    assert!(
        m.glass(ground).is_none(),
        "{m:?} on {ground:?} must not blur"
    );
    let rt = runtime((m, ground), recipe_view, (200.0, 120.0));
    assert!(
        !rt.instances
            .iter()
            .any(|i| i.params[1] == KIND_BACKDROP_BLUR),
        "{m:?} on {ground:?} emitted backdrop blur"
    );
    GlassRecipe {
        tone: [1.0, 1.0, 1.0, 0.0],
        tint: [0.0, 0.0, 0.0, 1.0],
    }
}

impl GlassRecipe {
    fn through(self, backdrop: [f32; 3]) -> [f32; 3] {
        let [k, q, sat, _] = self.tone;
        let c = backdrop.map(|v| ((v / 255.0) * k - 0.5) * q + 0.5);
        let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let c = c.map(|v| (l + (v - l) * sat).clamp(0.0, 1.0));
        std::array::from_fn(|i| (c[i] * (1.0 - self.tint[3]) + self.tint[i]) * 255.0)
    }
}

fn worst_backdrops() -> Vec<[f32; 3]> {
    let mut out = vec![[255.0; 3], encoded(BG), [0.0; 3]];
    let steps = [0.0, 64.0, 128.0, 191.0, 255.0];
    for r in steps {
        for g in steps {
            for b in steps {
                out.push([r, g, b]);
            }
        }
    }
    out
}

struct Surface {
    name: &'static str,
    floor: Box<dyn Fn([f32; 3]) -> [f32; 3]>,
    levels: Vec<(&'static str, Color)>,
}

fn text_levels() -> [(&'static str, Color); 6] {
    [
        ("primary", FG),
        ("secondary", fg_secondary()),
        ("tertiary", fg_tertiary()),
        ("good", good()),
        ("warn", warn()),
        ("bad", bad()),
    ]
}

fn stage_surfaces() -> Vec<Surface> {
    let smoke = recipe(Material::Smoke, Ground::Art);
    let dialog = recipe(Material::Dialog, Ground::Art);
    let header = recipe(Material::Header, Ground::Art);
    let control = recipe(Material::Control, Ground::Art);
    let bar = recipe(Material::Bar, Ground::Art);
    let all = text_levels().to_vec();
    let primary = vec![("primary", FG)];
    let on_glass = vec![("primary", FG), ("muted", Ground::Glass.muted_ink())];
    let on_bar = vec![
        ("primary", FG),
        ("quiet", fg_quiet()),
        ("glyph", window_glyph_ink()),
        ("detail", Ground::Art.detail_ink()),
    ];
    let on_hovered_bar = vec![("primary", FG), ("quiet", fg_quiet())];
    let on_rows = vec![("primary", FG), ("secondary", fg_secondary())];
    let solid = |c: Color| Box::new(move |_: [f32; 3]| encoded(c)) as Box<dyn Fn(_) -> _>;
    let on = |under: Box<dyn Fn([f32; 3]) -> [f32; 3]>, top: Color| {
        Box::new(move |b: [f32; 3]| over(top, under(b))) as Box<dyn Fn(_) -> _>
    };
    let glass = |r: GlassRecipe| Box::new(move |b: [f32; 3]| r.through(b)) as Box<dyn Fn(_) -> _>;
    vec![
        Surface {
            name: "Void",
            floor: solid(BG),
            levels: all.clone(),
        },
        Surface {
            name: "raised sheet",
            floor: solid(raised()),
            levels: all.clone(),
        },
        Surface {
            name: "control on Void",
            floor: solid(control_fill()),
            levels: vec![
                ("primary", FG),
                ("secondary", fg_secondary()),
                ("tertiary", fg_tertiary()),
            ],
        },
        Surface {
            name: "hovered control on Void",
            floor: on(solid(control_fill()), control_hover()),
            levels: vec![("primary", FG), ("muted", Ground::Void.muted_ink())],
        },
        Surface {
            name: "hovered control on raised",
            floor: on(solid(control_fill_raised()), control_hover()),
            levels: vec![("primary", FG), ("muted", Ground::Raised.muted_ink())],
        },
        Surface {
            name: "Smoke",
            floor: glass(smoke),
            levels: all.clone(),
        },
        Surface {
            name: "Smoke dialog over art",
            floor: glass(dialog),
            levels: all.clone(),
        },
        Surface {
            name: "hovered row in Smoke",
            floor: on(glass(smoke), hover_fill()),
            levels: on_rows.clone(),
        },
        Surface {
            name: "hovered danger row in Smoke",
            floor: on(glass(smoke), danger_hover_fill()),
            levels: vec![("bad", bad())],
        },
        Surface {
            name: "control on Smoke",
            floor: on(glass(smoke), Ground::Glass.control_fill()),
            levels: on_glass.clone(),
        },
        Surface {
            name: "hovered control on Smoke",
            floor: on(
                on(glass(smoke), Ground::Glass.control_fill()),
                Ground::Glass.control_hover(),
            ),
            levels: on_glass.clone(),
        },
        Surface {
            name: "destructive control on Smoke",
            floor: on(glass(smoke), danger_hover_fill()),
            levels: vec![("bad", bad())],
        },
        Surface {
            name: "hovered destructive control on Smoke",
            floor: on(on(glass(smoke), danger_hover_fill()), primary_hover_fill()),
            levels: vec![("bad", bad())],
        },
        Surface {
            name: "tooltip",
            floor: on(Box::new(|b| b), smoke_still()),
            levels: vec![("primary", FG), ("keycap", fg_tertiary())],
        },
        Surface {
            name: "scroll header glass",
            floor: glass(header),
            levels: vec![
                ("primary", FG),
                ("secondary", fg_secondary()),
                ("tertiary", fg_tertiary()),
            ],
        },
        Surface {
            name: "on-art control",
            floor: glass(control),
            levels: primary.clone(),
        },
        Surface {
            name: "hovered on-art control",
            floor: on(glass(control), on_art_hover()),
            levels: primary.clone(),
        },
        Surface {
            name: "pressed on-art control",
            floor: on(glass(control), on_art_pressed()),
            levels: primary.clone(),
        },
        Surface {
            name: "on-art fill without blur",
            floor: on(Box::new(|b| b), on_art_fill()),
            levels: primary.clone(),
        },
        Surface {
            name: "bar capsule over art",
            floor: glass(bar),
            levels: on_bar,
        },
        Surface {
            name: "hovered bar tab over art",
            floor: on(glass(bar), hover_fill()),
            levels: on_hovered_bar,
        },
    ]
}

#[test]
fn selected_tracks_and_commands_keep_light_text_over_a_quiet_fill() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        col()
            .w_full()
            .h_full()
            .child(
                crate::media::MediaRow::new("playing", "Silver Path")
                    .selected(true)
                    .playing_lead(true)
                    .sub_text("Ember Foundry")
                    .duration("3:58")
                    .passive(),
            )
            .child(crate::media::MediaRow::new("waiting", "Moonlit Erebus").passive())
            .child(crate::menu::palette_sheet(
                "chosen-sheet",
                600.0,
                el(),
                crate::menu::palette_row_with_action(
                    "chosen",
                    el(),
                    "Open settings",
                    Some("General".into()),
                    Some("Go"),
                    true,
                ),
            ))
    }
    let rt = runtime((), view, (640.0, 400.0));
    let fill = selected_row_fill();
    assert_eq!(fill_of(&rt, "waiting"), TRANSPARENT);
    assert_eq!(fill_of(&rt, "playing"), fill);
    assert_eq!(fill_of(&rt, "palette-selected-pill-bg"), fill);
    assert_eq!(selected_pill(), FG);
    assert!(contrast(over(fill, encoded(BG)), encoded(BG)) > 1.5);
    assert!(luminance(over(fill, encoded(BG))) < 0.05);
    let nodes = rt.elements();
    assert_eq!(
        nodes
            .iter()
            .filter(|n| n.text.as_deref() == Some("Enter"))
            .count(),
        1
    );
    for (words, expected) in [
        ("Silver Path", FG),
        ("Ember Foundry", fg_quiet()),
        ("3:58", fg_quiet()),
        ("Open settings", FG),
        ("General", fg_quiet()),
        ("Go", FG),
        ("Enter", FG),
        ("Esc", FG),
    ] {
        let label = nodes
            .iter()
            .find(|n| n.text.as_deref() == Some(words))
            .unwrap();
        assert_eq!(label.text_color, Some(expected), "{words}");
        for backdrop in worst_backdrops() {
            let resting = over(fill, backdrop);
            let pressed_track = over(selected_dim_pressed(), resting);
            let hovered_command = over(selected_row_hover(), backdrop);
            for surface in [resting, pressed_track, hovered_command] {
                assert!(
                    contrast(encoded(expected), surface) >= 4.5,
                    "{words} over {backdrop:?}"
                );
            }
        }
    }
}

#[test]
fn every_text_level_a_surface_carries_reads_at_4_5_over_white_art_and_void() {
    let mut failures = Vec::new();
    for surface in stage_surfaces() {
        for backdrop in worst_backdrops() {
            let floor = (surface.floor)(backdrop);
            for (level, ink) in &surface.levels {
                let c = contrast(encoded(*ink), floor);
                if c < 4.5 {
                    failures.push(format!(
                        "{level} on {} over {backdrop:?} (floor {floor:.0?}): {c:.2}:1",
                        surface.name
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let white = [255.0; 3];
    for surface in stage_surfaces() {
        let floor = (surface.floor)(white);
        let steps: Vec<f32> = surface
            .levels
            .iter()
            .filter(|(l, _)| matches!(*l, "primary" | "secondary" | "tertiary"))
            .map(|(_, ink)| contrast(encoded(*ink), floor))
            .collect();
        assert!(
            steps.windows(2).all(|w| w[0] > w[1]),
            "levels step down on {}",
            surface.name
        );
    }
    assert!(contrast(encoded(PRIMARY_FG), encoded(FG)) >= 15.0);
    assert!(contrast(encoded(PRIMARY_FG), over(primary_hover_fill(), encoded(FG))) >= 12.0);
    assert!(contrast(encoded(PRIMARY_FG), over(primary_press_fill(), encoded(FG))) >= 10.0);
}

#[test]
fn markdown_and_status_tokens_read_on_their_surfaces() {
    let block = encoded(md_code_block_bg());
    let inline = over(md_code_bg(), encoded(BG));
    assert!(contrast(encoded(md_code_comment()), block) >= 4.5);
    assert!(contrast(encoded(md_code_fg()), block) >= 7.0);
    assert!(contrast(encoded(md_code_fg()), inline) >= 7.0);
    assert!(contrast(encoded(md_code_keyword()), block) >= 7.0);
    assert!(contrast(encoded(md_mention_fg()), over(md_mention_bg(), encoded(BG))) >= 4.5);
    assert!(contrast(encoded(md_link_fg()), encoded(BG)) >= 7.0);
    for (name, c) in [
        ("voice speaking", voice_speaking()),
        ("recording", recording()),
    ] {
        assert!(contrast(encoded(c), encoded(BG)) >= 4.5, "{name}");
    }
}

fn material_over_view(s: &(Material, Ground, Color), _: &mut Cx<(Material, Ground, Color)>) -> El {
    el().w_full().h_full().fill(s.2).child(material(
        el().key("probe").absolute(20.0, 20.0).size(200.0, 120.0),
        s.0,
        s.1,
    ))
}

#[test]
fn glass_recipes_render_their_modelled_colour_on_the_gpu() {
    let mut proof = Proof::new();
    for (m, g) in [
        (Material::Smoke, Ground::Art),
        (Material::Control, Ground::Art),
        (Material::Bar, Ground::Art),
        (Material::Header, Ground::Art),
    ] {
        let model = recipe(m, g);
        for under in [Color::WHITE, BG, srgb(200, 80, 40, 1.0)] {
            let mut rt = Proof::runtime((m, g, under), material_over_view, (240.0, 160.0), 1.0);
            settle(&mut rt);
            let px = proof.render(&mut rt, (240, 160));
            let inside = crate::proof::pixel(&px, 240, 120, 80);
            let want = model.through(encoded(under));
            for c in 0..3 {
                assert!(
                    (f32::from(inside[c]) - want[c]).abs() <= 2.5,
                    "{m:?} over {:?} drew {inside:?}, the model says {want:.1?}",
                    encoded(under)
                );
            }
        }
    }
}

struct LiveShowcase {
    ground: Ground,
    art: Option<rune::Pixels>,
    cover: rune::Pixels,
}

fn live_showcase_view(s: &LiveShowcase, _: &mut Cx<LiveShowcase>) -> El {
    let ground = s.ground;
    let mut body = col()
        .w_full()
        .h_full()
        .padding(24.0)
        .gap(16.0)
        .child(
            row()
                .gap(CONTROL_GAP)
                .child(
                    Btn::quiet("g-hero-details", "Details")
                        .hero()
                        .ground(ground)
                        .build(),
                )
                .child(Btn::quiet("g-sessions", "Sessions").ground(ground).build())
                .child(select_trigger(
                    SelectTrigger::new("g-select", "Display mode", "Borderless").ground(ground),
                    |_: &mut LiveShowcase, _| {},
                ))
                .child(
                    Segmented::new("g-dpi", "DPI", "800", |_: &mut LiveShowcase, _, _| {})
                        .option("400", "400")
                        .option("800", "800")
                        .ground(ground)
                        .build(),
                ),
        )
        .child(
            row()
                .gap(CONTROL_GAP)
                .child(
                    crate::layout::Toast::new("g-toast-ok", "Saved")
                        .icon(icon_check(16.0, good()))
                        .build(),
                )
                .child(
                    crate::art::CoverTile::new(
                        "g-cover-a",
                        "Game",
                        crate::art::art_image(Some(&s.cover), RADIUS_COVER),
                    )
                    .width(120.0)
                    .selected(true)
                    .build(),
                ),
        );
    if ground == Ground::Void {
        body = body.fill(BG);
    }
    match &s.art {
        Some(art) => el()
            .w_full()
            .h_full()
            .child(crate::material::Ambient::new("g-amb", Some(art)).build(900.0))
            .child(body),
        None => body,
    }
}

fn live_showcase_runtime(ground: Ground) -> Runtime<LiveShowcase> {
    let s = LiveShowcase {
        ground,
        art: (ground == Ground::Art).then(|| synthetic_art(320, 180)),
        cover: synthetic_cover(0),
    };
    runtime(s, live_showcase_view, (1280.0, 900.0))
}

fn synthetic_art(w: u32, h: u32) -> rune::Pixels {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let tx = x as f32 / w as f32;
            let ty = y as f32 / h as f32;
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = (210.0 - 80.0 * ty + 30.0 * tx) as u8;
            rgba[i + 1] = (190.0 - 110.0 * ty) as u8;
            rgba[i + 2] = (150.0 - 120.0 * ty + 40.0 * (1.0 - tx)) as u8;
            rgba[i + 3] = 255;
        }
    }
    let px = rune::Pixels::new();
    px.set(w, h, rgba);
    px
}

fn synthetic_cover(seed: u32) -> rune::Pixels {
    let (w, h) = (60u32, 90u32);
    let base = [[64, 92, 158], [200, 180, 40], [150, 40, 50], [40, 90, 80]][seed as usize % 4];
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let k = 1.0 - y as f32 / h as f32 * 0.6;
            let i = ((y * w + x) * 4) as usize;
            for c in 0..3 {
                rgba[i + c] = (base[c] as f32 * k) as u8;
            }
            rgba[i + 3] = 255;
        }
    }
    let px = rune::Pixels::new();
    px.set(w, h, rgba);
    px
}

#[test]
fn gallery_glass_stays_inside_the_blur_budget_and_off_void_controls() {
    let mut proof = Proof::new();
    let near = |a: [f32; 4], b: [f32; 4]| (0..4).all(|i| (a[i] - b[i]).abs() <= 1.0);
    for ground in [Ground::Void, Ground::Art] {
        let mut rt = live_showcase_runtime(ground);
        proof.render(&mut rt, (1280, 900));
        let shapes: Vec<[f32; 4]> = rt
            .instances
            .iter()
            .filter(|i| i.params[1] == KIND_BACKDROP_BLUR)
            .map(|i| i.rect)
            .collect();
        assert!(
            shapes.len() <= EXO_MAX_BACKDROP_BLURS,
            "{ground:?} backdrop blur count: {}",
            shapes.len()
        );
        let controls: Vec<(String, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                [
                    "button",
                    "switch",
                    "slider",
                    "radiogroup",
                    "combobox",
                    "tab",
                ]
                .contains(&e.role)
                    && e.key.as_deref().is_some_and(|k| k.starts_with("g-"))
            })
            .filter_map(|e| {
                let k = e.key.clone()?;
                Some((k.clone(), rect(&rt, &k)))
            })
            .collect();
        assert!(!controls.is_empty());
        let control_shapes: Vec<&String> = controls
            .iter()
            .filter(|(_, r)| shapes.iter().any(|s| near(*s, *r)))
            .map(|(k, _)| k)
            .collect();
        match ground {
            Ground::Void => {
                assert!(
                    control_shapes.is_empty(),
                    "controls blur over Void: {control_shapes:?}"
                );
                let toast = rect(&rt, "g-toast-ok");
                assert!(
                    !shapes.iter().any(|s| near(*s, toast)),
                    "Void: toast at {toast:?} should use the solid sheet, not blur"
                );
            }
            Ground::Art => {
                assert!(
                    control_shapes.is_empty(),
                    "controls stay transparent over Art without grey glass: {control_shapes:?}"
                );
            }
            _ => {}
        }
    }
}

fn ring_around(inner: [f32; 4], gap: f32, width: f32) -> [f32; 4] {
    let g = gap + width;
    [
        inner[0] - g,
        inner[1] - g,
        inner[2] + 2.0 * g,
        inner[3] + 2.0 * g,
    ]
}

#[test]
fn gallery_emits_no_border_outside_rings_and_dividers() {
    for ground in [Ground::Void, Ground::Art] {
        let rt = live_showcase_runtime(ground);
        let ring = ring_around(rect(&rt, "g-cover-a-tile"), ART_RING_GAP, ART_RING_WIDTH);
        let mut offenders = Vec::new();
        for inst in &rt.instances {
            let width = inst.params[0];
            if inst.params[1] != KIND_RECT || width <= 0.0 || inst.border[3] <= 0.0 {
                continue;
            }
            let selection_ring = (width - ART_RING_WIDTH).abs() < 0.15
                && (0..4).all(|i| (inst.rect[i] - ring[i]).abs() <= 1.5);
            if !selection_ring {
                offenders.push((inst.params[1], inst.rect, width, inst.border));
            }
        }
        assert!(
            offenders.is_empty(),
            "{ground:?}: elements drew borders: {offenders:?}"
        );
    }
}

#[test]
fn section_head_is_a_label_on_a_ten_percent_hairline() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        col().w_full().h_full().fill(BG).padding(24.0).child(
            section_head("Health", Some(Btn::quiet("sh-act", "Check again").build())).key("sh"),
        )
    }
    let rt = runtime((), view, (600.0, 200.0));
    let sh = rect(&rt, "sh");
    let line = rt.instances.iter().any(|i| {
        (i.rect[1] - (sh[1] + sh[3] - 1.0)).abs() <= 1.0
            && i.rect[3] <= 1.01
            && (i.fill[3] - hairline_strong().a).abs() < 0.02
    });
    assert!(line, "section header sits on a 10% hairline");
    let _ = Ground::Void;
}

fn progress_probe_view(_: &(), _: &mut Cx<()>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(16.0)
        .child(crate::components::progress_bar(200.0, 0.5).key("pb-fixed"))
        .child(
            el().w(300.0)
                .child(crate::components::progress_bar_fill(0.4).key("pb-frac-300")),
        )
        .child(
            el().w(500.0)
                .child(crate::components::activity_bar(Some(0.25)).key("pb-frac-500")),
        )
        .child(
            el().w(400.0)
                .child(crate::components::activity_bar(None).key("pb-indet")),
        )
}

#[test]
fn progress_bar_fraction_fills_parent_width_and_uses_track_fill() {
    let rt = runtime((), progress_probe_view, (600.0, 240.0));
    let fixed = rect(&rt, "pb-fixed");
    assert_eq!((fixed[2], fixed[3]), (200.0, PROGRESS_H));
    assert_eq!(fill_of(&rt, "pb-fixed"), track_fill());
    let fill_of_width = |r: [f32; 4], w: f32| {
        rt.instances.iter().any(|i| {
            (i.rect[0] - r[0]).abs() <= 0.75
                && (i.rect[1] - r[1]).abs() <= 0.75
                && (i.rect[3] - PROGRESS_H).abs() <= 0.75
                && (i.rect[2] - w).abs() <= 1.0
        })
    };
    let r300 = rect(&rt, "pb-frac-300");
    assert_eq!((r300[2], r300[3]), (300.0, PROGRESS_H));
    assert!(fill_of_width(r300, 120.0), "0.4 of 300 px draws 120 px");
    let r500 = rect(&rt, "pb-frac-500");
    assert!(fill_of_width(r500, 125.0), "0.25 of 500 px draws 125 px");
    assert_eq!(rect(&rt, "pb-indet")[2], 400.0);
    assert!(has_a11y(&rt, "Progress", "ProgressIndicator"));
}

#[derive(Default)]
struct SizeProbe {
    hits: usize,
}

fn icon_size_view(_: &SizeProbe, _: &mut Cx<SizeProbe>) -> El {
    row()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(12.0)
        .child(
            IconBtn::primary("play-40", "Play", icon_play(18.0, PRIMARY_FG))
                .size_px(40.0)
                .on_press(|s: &mut SizeProbe| s.hits += 1),
        )
        .child(
            IconBtn::primary("play-44", "Play big", icon_play(20.0, PRIMARY_FG))
                .size_px(44.0)
                .disabled(true)
                .on_press(|s: &mut SizeProbe| s.hits += 10),
        )
}

#[test]
fn icon_btn_size_px_renders_custom_diameter_and_gates_disabled() {
    let mut rt = runtime(SizeProbe::default(), icon_size_view, (400.0, 160.0));
    let r40 = rect(&rt, "play-40");
    let r44 = rect(&rt, "play-44");
    assert_eq!((r40[2], r40[3]), (40.0, 40.0));
    assert_eq!((r44[2], r44[3]), (44.0, 44.0));
    for r in [r40, r44] {
        rt.pointer_down(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
        rt.pointer_up(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
        settle(&mut rt);
    }
    assert_eq!(rt.state.hits, 1);
}

#[test]
fn list_row_derives_text_keys_from_row_key_and_keeps_unkeyed_keys() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        col().w_full().h_full().fill(BG).padding(24.0).child(
            col()
                .w_full()
                .child(section_head("Audio", None))
                .child(el().h(SECTION_HEAD_TO_ROWS))
                .children([
                    ListRow::new("Volume")
                        .key("aud-output-vol")
                        .detail(Some("Speakers"))
                        .build(),
                    ListRow::new("Volume")
                        .key("aud-mic-vol")
                        .detail(Some("Microphone"))
                        .build(),
                    ListRow::new("Legacy row")
                        .detail(Some("Unkeyed subtitle"))
                        .build(),
                ]),
        )
    }
    let rt = runtime((), view, (800.0, 400.0));
    let out_l = rect(&rt, "aud-output-vol-label");
    let mic_l = rect(&rt, "aud-mic-vol-label");
    assert!(rt.presented("aud-output-vol-sub").is_some());
    assert!(rt.presented("aud-mic-vol-sub").is_some());
    assert!(mic_l[1] > out_l[1] + 20.0);
    assert!(rt.presented("set-label-Volume").is_none());
    assert!(rt.presented("set-label-Legacy row").is_some());
    assert!(rt.presented("set-sub-Legacy row").is_some());
}

#[derive(Default)]
struct CoverProbe {
    opened: usize,
    played: usize,
}

fn cover_view(_: &CoverProbe, cx: &mut Cx<CoverProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let art = || el().w_full().h_full().fill(placeholder_fill());
    row()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(40.0)
        .gap(40.0)
        .child(el().key("before").focusable(true).size(10.0, 10.0))
        .child(
            crate::art::CoverTile::new("cover", "Elden Ring", art())
                .width(150.0)
                .selected(true)
                .play(
                    Btn::primary("cover-play", "Play").on_press(|s: &mut CoverProbe| s.played += 1),
                )
                .on_press(|s: &mut CoverProbe| s.opened += 1),
        )
}

#[test]
fn cover_tile_is_a_group_whose_art_and_play_are_sibling_controls() {
    let mut rt = runtime(CoverProbe::default(), cover_view, (600.0, 400.0));
    let tree = rt.accessibility_tree();
    let role = |name: &str| {
        tree.nodes
            .iter()
            .filter(|(_, n)| n.label() == Some(name))
            .map(|(id, n)| (*id, format!("{:?}", n.role())))
            .collect::<Vec<_>>()
    };
    let roles: Vec<String> = role("Elden Ring").into_iter().map(|(_, r)| r).collect();
    assert!(roles.contains(&"Group".to_string()), "{roles:?}");
    assert!(roles.contains(&"Button".to_string()), "{roles:?}");
    let surface = rt
        .elements()
        .into_iter()
        .position(|e| e.key.as_deref() == Some("cover"))
        .expect("cover surface");
    let play = rt
        .elements()
        .into_iter()
        .position(|e| e.key.as_deref() == Some("cover-play"))
        .expect("play");
    let elements = rt.elements();
    let mut up = elements[play].parent;
    while let Some(p) = up {
        assert_ne!(p, surface, "Play must not sit inside the cover's button");
        up = elements[p].parent;
    }
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    settle(&mut rt);
    let focused: Vec<Option<String>> = rt
        .elements()
        .into_iter()
        .filter(|e| e.focused)
        .map(|e| e.key)
        .collect();
    assert_eq!(
        focused,
        vec![Some("cover".to_string())],
        "Tab reaches the cover"
    );
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.opened, 1, "Space opens the focused cover");
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    settle(&mut rt);
    let focused: Vec<Option<String>> = rt
        .elements()
        .into_iter()
        .filter(|e| e.focused)
        .map(|e| e.key)
        .collect();
    assert_eq!(
        focused,
        vec![Some("cover-play".to_string())],
        "Play is its own Tab stop after the cover"
    );
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert_eq!((rt.state.opened, rt.state.played), (1, 1));
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    settle(&mut rt);
    let tile = rect(&rt, "cover-tile");
    let selection = ART_RING_GAP + ART_RING_WIDTH;
    let rings: Vec<[f32; 4]> = rt
        .instances
        .iter()
        .filter(|i| i.params[1] == KIND_RECT && i.params[0] > 0.0 && i.border[3] > 0.5)
        .map(|i| i.rect)
        .collect();
    let outside = |g: f32| {
        rings.iter().any(|r| {
            (r[0] - (tile[0] - g)).abs() <= 1.5 && (r[2] - (tile[2] + 2.0 * g)).abs() <= 3.0
        })
    };
    assert!(outside(selection), "the selection ring stays: {rings:?}");
    assert!(
        outside(selection + FOCUS_RING_OFFSET + FOCUS_RING_WIDTH),
        "the focus ring sits outside the selection ring: {rings:?}"
    );
}

struct FieldProbe {
    name: TextEdit,
    query: TextEdit,
}

fn field_view(s: &FieldProbe, _: &mut Cx<FieldProbe>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(12.0)
        .child(crate::controls::text_field(
            rune::text_input(&s.name, type_body())
                .key("tf")
                .label("Collection name")
                .single_line(),
        ))
        .child(search_field("sf", &s.query, "Search your games").build())
}

#[test]
fn text_fields_expose_one_named_textbox_each() {
    let rt = runtime(
        FieldProbe {
            name: TextEdit::new(""),
            query: TextEdit::new(""),
        },
        field_view,
        (500.0, 200.0),
    );
    let tree = rt.accessibility_tree();
    let boxes: Vec<Option<String>> = tree
        .nodes
        .iter()
        .filter(|(_, n)| {
            ["TextInput", "SearchInput", "MultilineTextInput"]
                .contains(&format!("{:?}", n.role()).as_str())
        })
        .map(|(_, n)| n.label().map(str::to_string))
        .collect();
    assert_eq!(
        boxes,
        vec![
            Some("Collection name".to_string()),
            Some("Search your games".to_string())
        ],
        "{boxes:?}"
    );
}

#[test]
fn reduced_motion_uses_100ms_opacity_fade_only() {
    set_motion_reduced(true);
    let reduced = [
        crate::components::popover_transition_for(rune::Side::Bottom, Align::End),
        crate::components::sheet_transition(),
        crate::components::sheet_transition(),
        crate::components::modal_scrim_transition(),
        crate::components::drawer_transition(rune::Edge::Trailing),
        crate::components::page_push_transition(),
        crate::components::page_back_transition(),
        crate::components::toast_transition(),
        crate::components::art_fade_transition(),
        crate::components::skeleton_content_transition(),
        crate::components::list_item_transition(),
    ];
    set_motion_reduced(false);
    let want = rune::SpringPair::new(MOTION_REDUCED, MOTION_REDUCED);
    for t in reduced {
        assert_eq!(t.springs, want);
        assert_eq!(t.insertion.offset, rune::Vec2::ZERO);
        assert_eq!(t.removal.offset, rune::Vec2::ZERO);
        assert_eq!(t.insertion.scale, 1.0);
        assert_eq!(t.removal.scale, 1.0);
    }
    let normal_sheet = crate::components::sheet_transition();
    assert_eq!(
        normal_sheet.springs,
        rune::SpringPair::new(MOTION_SHEET, MOTION_FAST)
    );
    assert_eq!(normal_sheet.insertion.offset, rune::Vec2::new(0.0, 12.0));
    assert_eq!(normal_sheet.insertion.scale, 1.0);
    let normal_drawer = crate::components::drawer_transition(rune::Edge::Trailing);
    assert_eq!(
        normal_drawer.springs,
        rune::SpringPair::new(MOTION_SHEET, MOTION_FAST)
    );
    assert_eq!(normal_drawer.insertion.offset, rune::Vec2::new(24.0, 0.0));
}

#[derive(Default)]
struct FocusProbe {
    on: bool,
}

fn focus_view(s: &FocusProbe, cx: &mut Cx<FocusProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    row()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(40.0)
        .gap(40.0)
        .child(el().key("before").focusable(true).size(10.0, 10.0))
        .child(Switch::new("sw", "Pill", s.on).on_press(|st: &mut FocusProbe| st.on = !st.on))
}

fn keyboard_ring(i: &rune::render::Instance) -> bool {
    i.params[1] == KIND_RECT
        && (i.params[0] - FOCUS_RING_WIDTH).abs() < 0.01
        && i.border
            .iter()
            .zip([169.0, 196.0, 255.0, 255.0])
            .all(|(v, target)| (v * 255.0 - target).abs() < 0.5)
}

#[test]
fn focus_rings_follow_the_control_shape_with_a_dark_inner_ring() {
    let mut rt = runtime(FocusProbe::default(), focus_view, (400.0, 160.0));
    for _ in 0..2 {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
    }
    settle(&mut rt);
    let sw = rect(&rt, "sw");
    let ring_at = |g: f32| {
        rt.instances.iter().find(|i| {
            i.params[1] == KIND_RECT
                && i.params[0] > 0.0
                && i.border[3] > 0.5
                && (i.rect[0] - (sw[0] - g)).abs() <= 1.0
                && (i.rect[2] - (sw[2] + 2.0 * g)).abs() <= 1.0
        })
    };
    let outer = ring_at(FOCUS_RING_OFFSET + FOCUS_RING_WIDTH).expect("keyboard focus ring");
    assert!(keyboard_ring(outer), "focus: {:?}", outer.border);
    assert!(
        outer.radii[0] >= outer.rect[3] * 0.5 - 0.5,
        "a pill switch gets a pill ring: {:?} {:?}",
        outer.radii,
        outer.rect
    );
    let dark = ring_at(FOCUS_RING_OFFSET).expect("dark inner ring");
    assert!(dark.border[0] < 0.05, "dark: {:?}", dark.border);
}

fn dialog_view(g: &Ground, _: &mut Cx<Ground>) -> El {
    el().w_full().h_full().fill(BG).child(
        crate::layout::ConfirmDialog::new(
            "dlg",
            "Uninstall?",
            "Uninstall",
            |_: &mut Ground, _| {},
            |_: &mut Ground, _| {},
        )
        .ground(*g)
        .card(),
    )
}

#[test]
fn dialogs_blur_the_room_behind_them_and_never_plain_black() {
    let over_art = runtime(Ground::Art, dialog_view, (600.0, 300.0));
    assert_eq!(glass_draws(&over_art), 0);
    let over_void = runtime(Ground::Void, dialog_view, (600.0, 300.0));
    assert_eq!(glass_draws(&over_void), 0);
}

#[test]
fn controls_built_inside_a_raised_scope_take_the_raised_fill() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        let raised_btn = {
            let _ground = crate::material::GroundScope::enter(Ground::Raised);
            Btn::quiet("in-sheet", "Reset").build()
        };
        col()
            .w_full()
            .h_full()
            .fill(BG)
            .padding(24.0)
            .gap(12.0)
            .child(raised_btn)
            .child(Btn::quiet("on-page", "Reset").build())
    }
    let rt = runtime((), view, (400.0, 200.0));
    assert_eq!(fill_of(&rt, "in-sheet"), control_fill_raised());
    assert_eq!(fill_of(&rt, "on-page"), control_fill());
}

#[derive(Default)]
struct KeyProbe {
    hits: usize,
}

fn key_view(_: &KeyProbe, cx: &mut Cx<KeyProbe>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(12.0)
        .child(Btn::primary("k-save", "Save").on_press(|s: &mut KeyProbe| s.hits += 1))
        .child(
            row()
                .gap(8.0)
                .child(Btn::primary("k-ref", "Save").build())
                .child(crate::components::primary_button("k-alias", "Save", None))
                .child(
                    IconBtn::quiet("k-icon-ref", "Refresh", icon_refresh(16.0, FG))
                        .size_px(28.0)
                        .build(),
                )
                .child(crate::components::quiet_icon_button(
                    "k-icon-alias",
                    "Refresh",
                    28.0,
                    icon_refresh(16.0, FG),
                    false,
                )),
        )
}

#[test]
fn return_activates_a_focused_control_once_and_leaves_shortcuts_alone() {
    let mut rt = runtime(BtnProbe::default(), btn_view, (1000.0, 300.0));
    for (key, expected) in [
        ("b-primary", "primary"),
        ("b-quiet", "quiet"),
        ("i-refresh", "icon"),
    ] {
        rt.update(|_, tx| tx.focus(key, true));
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(key));
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods {
                ctrl: true,
                ..Default::default()
            },
        });
        settle(&mut rt);
        assert!(rt.state.hits.is_empty());
        rt.key(Key::Enter.into());
        settle(&mut rt);
        rt.repeat_key(Key::Enter.into());
        settle(&mut rt);
        assert_eq!(std::mem::take(&mut rt.state.hits), [expected]);
    }
    for blocked in ["b-disabled", "b-busy"] {
        rt.update(|_, tx| tx.focus(blocked, true));
        settle(&mut rt);
        assert_ne!(rt.presented_focus_key(), Some(blocked));
    }

    let mut menu = runtime(MenuProbe::default(), menu_view, (600.0, 400.0));
    menu.update(|_, tx| tx.focus("sel-scale", true));
    settle(&mut menu);
    menu.key(Key::Enter.into());
    settle(&mut menu);
    menu.repeat_key(Key::Enter.into());
    settle(&mut menu);
    assert_eq!(menu.state.trigger_hits, 1);
}

#[test]
fn focused_buttons_press_on_space_and_the_aliases_are_the_kit_button() {
    let mut rt = runtime(KeyProbe::default(), key_view, (600.0, 200.0));
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    settle(&mut rt);
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.hits, 1, "Space presses the focused button");
    for (alias, kit) in [("k-alias", "k-ref"), ("k-icon-alias", "k-icon-ref")] {
        let (a, k) = (rect(&rt, alias), rect(&rt, kit));
        assert_eq!((a[2], a[3]), (k[2], k[3]), "{alias} matches {kit}");
        assert_eq!(fill_of(&rt, alias), fill_of(&rt, kit), "{alias} fill");
    }
}

#[derive(Default)]
struct ClearProbe {
    query: TextEdit,
    cleared: usize,
}

fn clear_view(s: &ClearProbe, _: &mut Cx<ClearProbe>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(12.0)
        .child(
            search_field("cq", &s.query, "Search music")
                .placeholder("Search")
                .clear_key("cq-custom-clear")
                .width(260.0)
                .on_edit_with_clear(
                    |st: &mut ClearProbe| &mut st.query,
                    |st: &mut ClearProbe| {
                        st.query.text.clear();
                        st.query.sync_invariants();
                        st.cleared += 1;
                    },
                ),
        )
        .child(crate::layout::status_dot(crate::layout::Tone::Good, 10.0, None).key("dot"))
}

#[test]
fn search_takes_a_custom_clear_and_status_dot_holds_its_size() {
    let mut rt = runtime(
        ClearProbe {
            query: TextEdit::new("Daft Punk"),
            ..ClearProbe::default()
        },
        clear_view,
        (600.0, 500.0),
    );
    let clear = rect(&rt, "cq-custom-clear");
    assert!(clear[2] >= 24.0 && clear[3] >= 24.0, "{clear:?}");
    rt.pointer_down(clear[0] + clear[2] * 0.5, clear[1] + clear[3] * 0.5);
    rt.pointer_up(clear[0] + clear[2] * 0.5, clear[1] + clear[3] * 0.5);
    settle(&mut rt);
    assert!(rt.state.query.text.is_empty());
    assert_eq!(rt.state.cleared, 1);
    let dot = rect(&rt, "dot");
    assert_eq!((dot[2], dot[3]), (10.0, 10.0));
}

fn hover_rows_view(_: &(), _: &mut Cx<()>) -> El {
    col().w_full().h_full().fill(BG).padding(40.0).child(
        el().w(500.0).child(
            col()
                .w_full()
                .child(section_head("Library", None))
                .child(el().h(SECTION_HEAD_TO_ROWS))
                .children(
                    ["Show hidden games", "Group by store", "Compact covers"]
                        .iter()
                        .enumerate()
                        .map(|(i, label)| {
                            ListRow::new(*label)
                                .key(format!("hr-{i}"))
                                .interactive(true)
                                .build()
                        }),
                ),
        ),
    )
}

#[test]
fn row_hover_highlight_keeps_its_place_and_an_even_inset() {
    let mut rt = runtime((), hover_rows_view, (700.0, 400.0));
    let mut t = 1.0;
    for i in 0..3 {
        let key = format!("hr-{i}-surface");
        let outer = rect(&rt, &format!("hr-{i}"));
        let before = rect(&rt, &key);
        rt.pointer_move(before[0] + before[2] * 0.25, before[1] + before[3] * 0.5);
        settle_at(&mut rt, &mut t);
        let after = rect(&rt, &key);
        assert!(
            (0..4).all(|c| (after[c] - before[c]).abs() < 0.25),
            "hovering {key} moved its highlight: {before:?} -> {after:?}"
        );
        assert!(
            (outer[0] - after[0] - LIST_ROW_PAD_X).abs() < 0.5,
            "{outer:?} {after:?}"
        );
        assert!(
            ((after[0] + after[2]) - (outer[0] + outer[2]) - LIST_ROW_PAD_X).abs() < 0.5,
            "{outer:?} {after:?}"
        );
    }
}

#[derive(Default)]
struct StageProbe {
    picked: u32,
}

fn stage_view(_: &StageProbe, _: &mut Cx<StageProbe>) -> El {
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .padding(24.0)
        .gap(16.0)
        .child(
            ListRow::new("Graphics link")
                .open()
                .key("sp-row")
                .warning(Some("Running below its top speed"))
                .below(Some(el().key("sp-below").w_full().h(20.0)))
                .build(),
        )
        .child(
            Segmented::new("sp-seg", "Fan mode", "auto", |s: &mut StageProbe, _, _| {
                s.picked += 1
            })
            .option("auto", "Auto")
            .option("manual", "Manual")
            .disabled(true)
            .build(),
        )
}

fn stage_runtime() -> Runtime<StageProbe> {
    runtime(StageProbe::default(), stage_view, (600.0, 420.0))
}

fn click(rt: &mut Runtime<StageProbe>, key: &str, at: f64) {
    let r = rect(rt, key);
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(at);
}

#[test]
fn open_rows_say_the_warning_in_amber_with_the_extra_line_below() {
    let rt = stage_runtime();
    let row_rect = rect(&rt, "sp-row");
    assert!(row_rect[3] >= ROW_MIN_H_OPEN);
    let warning = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("sp-row-warning"))
        .expect("warning line");
    assert!(warning.rect[1] > rect(&rt, "sp-row-label")[1]);
    assert!(rect(&rt, "sp-below")[1] >= warning.rect[1] + warning.rect[3] - 0.5);
}

#[test]
fn disabled_segments_never_fire() {
    let mut rt = stage_runtime();
    click(&mut rt, "sp-seg-manual", 1.0);
    assert_eq!(rt.state.picked, 0);
}

#[test]
fn truncated_row_stays_one_line_with_trailing_value() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        col().w_full().h_full().fill(BG).padding(24.0).child(
            el().w(300.0).child(
                ListRow::new("A game with a name far too long for one line of a narrow column")
                    .key("long")
                    .truncate()
                    .value(el().key("long-value").size(60.0, 20.0))
                    .build(),
            ),
        )
    }
    let rt = runtime((), view, (400.0, 200.0));
    let row = rect(&rt, "long");
    let value = rect(&rt, "long-value");
    assert!(row[3] < 70.0, "a truncated row stays one line: {row:?}");
    assert!((value[0] + value[2] - (row[0] + row[2])).abs() <= 0.5);
}

#[test]
fn fill_columns_ends_exactly_on_the_width() {
    for width in [400.0_f32, 762.0, 1200.0, 1840.0] {
        let (count, each) = crate::art::fill_columns(width, 150.0, GRID_GAP_X);
        assert!(count >= 1);
        assert!((count as f32 * each + (count - 1) as f32 * GRID_GAP_X - width).abs() < 0.01);
        assert!(count == 1 || each >= 150.0);
    }
    assert_eq!(crate::art::fill_columns(10.0, 150.0, GRID_GAP_X).0, 1);
}

#[derive(Default)]
struct V5KitProbe {
    tab: String,
    selected_row: usize,
    drawer_closed: usize,
    edit: TextEdit,
    shelf_clicks: usize,
}

#[test]
fn v5_pill_tabs_select_and_stay_white_pill_on_glass() {
    fn view(s: &V5KitProbe, _: &mut Cx<V5KitProbe>) -> El {
        let tabs = crate::controls::PillTabs::new(
            "v5-tabs",
            "Sections",
            if s.tab.is_empty() { "home" } else { &s.tab },
            |st: &mut V5KitProbe, v, _| st.tab = v.into(),
        )
        .tab("home", "Home")
        .tab_count("new", "New", "12")
        .tab_attention("inbox", "Inbox", 3)
        .build();
        col()
            .w_full()
            .h_full()
            .fill(BG)
            .padding(24.0)
            .child(crate::components::bar_capsule_sized("v5-dock", 56.0, Ground::Glass).child(tabs))
    }
    let mut rt = runtime(V5KitProbe::default(), view, (800.0, 200.0));
    let pill = element(&rt, "v5-tabs-pill-bg");
    assert_eq!(pill.fill, FG);
    let (x, y) = rt.find("v5-tabs-new").expect("new tab");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let mut t = 1.0;
    settle_at(&mut rt, &mut t);
    assert_eq!(rt.state.tab, "new");
    let pill = element(&rt, "v5-tabs-pill-bg");
    assert_eq!(pill.fill, FG);
    let dock = rect(&rt, "v5-dock");
    assert_eq!(dock[3], 56.0);
}

#[test]
fn v5_selectable_row_densities_and_states() {
    fn view(s: &V5KitProbe, _: &mut Cx<V5KitProbe>) -> El {
        col()
            .w(420.0)
            .h_full()
            .fill(BG)
            .padding(24.0)
            .gap(4.0)
            .child(
                crate::layout::SelectableRow::standard("r-std", "Cyberpunk 2077")
                    .subtitle("Played 17 hr ago")
                    .selected(s.selected_row == 0)
                    .on_press(|st: &mut V5KitProbe| st.selected_row = 0),
            )
            .child(
                crate::layout::SelectableRow::friend("r-friend", "Ada Lovelace")
                    .subtitle("In game")
                    .selected(s.selected_row == 1)
                    .on_press(|st: &mut V5KitProbe| st.selected_row = 1),
            )
            .child(
                crate::layout::SelectableRow::compact("r-compact", "Direct message")
                    .selected(s.selected_row == 2)
                    .on_press(|st: &mut V5KitProbe| st.selected_row = 2),
            )
            .child(
                crate::layout::SelectableRow::dense("r-dense", "# general")
                    .selected(s.selected_row == 3)
                    .on_press(|st: &mut V5KitProbe| st.selected_row = 3),
            )
            .child(
                crate::layout::SelectableRow::compact("r-disabled", "Locked channel")
                    .disabled(true)
                    .on_press(|st: &mut V5KitProbe| st.selected_row = 99),
            )
    }
    let mut rt = runtime(V5KitProbe::default(), view, (500.0, 500.0));
    assert_eq!(rect(&rt, "r-std")[3], ROW_H);
    assert_eq!(rect(&rt, "r-friend")[3], ROW_FRIEND_H);
    assert_eq!(rect(&rt, "r-compact")[3], ROW_COMPACT_H);
    assert_eq!(rect(&rt, "r-dense")[3], ROW_DENSE_H);
    assert_eq!(fill_of(&rt, "r-std"), FG);
    assert_eq!(fill_of(&rt, "r-friend"), TRANSPARENT);
    let (x, y) = rt.find("r-friend").expect("friend row");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let mut t = 1.0;
    settle_at(&mut rt, &mut t);
    assert_eq!(rt.state.selected_row, 1);
    assert_eq!(fill_of(&rt, "r-friend"), FG);
    let dis = rect(&rt, "r-disabled");
    rt.pointer_down(dis[0] + dis[2] * 0.5, dis[1] + dis[3] * 0.5);
    rt.pointer_up(dis[0] + dis[2] * 0.5, dis[1] + dis[3] * 0.5);
    settle_at(&mut rt, &mut t);
    assert_eq!(rt.state.selected_row, 1);
}

#[test]
fn v5_avatar_tag_empty_loading_and_skeleton() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        col()
            .w_full()
            .h_full()
            .fill(BG)
            .padding(24.0)
            .gap(12.0)
            .child(
                crate::badge::Avatar::new("Ada", 32.0)
                    .key("v5-avatar")
                    .status(Some(crate::layout::Tone::Good))
                    .build(),
            )
            .child(
                crate::badge::Tag::new("APP")
                    .key("v5-tag")
                    .icon(icon_check(12.0, fg_secondary()))
                    .build(),
            )
            .child(
                crate::layout::EmptyState::new(
                    "Nothing here yet",
                    "Add a game or connect a store to begin.",
                )
                .key("v5-empty")
                .action(Btn::primary("v5-empty-cta", "Add a game").build())
                .build(),
            )
            .child(
                crate::layout::LoadingState::new("v5-loading", "Opening Apple Music...")
                    .skeleton(crate::layout::Skeleton::row(ROW_COMPACT_H))
                    .build(),
            )
    }
    let rt = runtime((), view, (640.0, 480.0));
    assert_eq!(rect(&rt, "v5-avatar")[2], 32.0);
    assert_eq!(rect(&rt, "v5-tag")[3], TAG_H);
    assert_eq!(fill_of(&rt, "v5-tag"), BG);
    assert!(rt.presented("v5-empty").is_some());
    assert!(rt.presented("v5-loading").is_some());
    let has_ellipsis = rt
        .elements()
        .iter()
        .any(|e| e.text.as_deref() == Some("Opening Apple Music\u{2026}"));
    assert!(
        has_ellipsis,
        "LoadingState normalizes ASCII ... to ellipsis"
    );
}

#[test]
fn v5_side_drawer_overlay_and_panel_and_text_field() {
    fn view(s: &V5KitProbe, _: &mut Cx<V5KitProbe>) -> El {
        el().w_full().h_full().fill(BG).child(
            crate::layout::SideDrawer::overlay(
                "v5-drawer",
                "Downloads",
                |st: &mut V5KitProbe, _| st.drawer_closed += 1,
            )
            .child(
                crate::controls::TextField::new("v5-input", &s.edit, "Filter")
                    .pill()
                    .placeholder("Filter downloads")
                    .on_edit(|st: &mut V5KitProbe| &mut st.edit),
            )
            .build(),
        )
    }
    let mut rt = runtime(V5KitProbe::default(), view, (1280.0, 800.0));
    let dr = rect(&rt, "v5-drawer");
    assert_eq!(dr[2], DRAWER_W);
    assert_eq!(fill_of(&rt, "v5-drawer"), BG);
    let (x, y) = rt.find("v5-drawer-close").expect("close button");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let mut t = 1.0;
    settle_at(&mut rt, &mut t);
    assert_eq!(rt.state.drawer_closed, 1);
}

#[test]
fn v5_shelf_head_section_head_count_and_emoji_icons() {
    fn view(_: &V5KitProbe, _: &mut Cx<V5KitProbe>) -> El {
        let icons: Vec<El> = [
            "Frequently used",
            "Favorites",
            "Smileys and people",
            "Animals and nature",
            "Food and drink",
            "Travel and places",
            "Activities",
            "Objects",
            "Symbols",
            "Flags",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, cat)| crate::icons::emoji_category_icon(cat, 18.0, FG).key(format!("v5-cat-{i}")))
        .collect();
        col()
            .w(500.0)
            .h_full()
            .fill(BG)
            .padding(24.0)
            .gap(12.0)
            .child(crate::layout::shelf_head("Manage", None))
            .child(crate::layout::shelf_head_link(
                "v5-shelf-link",
                "Your playlists",
                |st: &mut V5KitProbe, _| st.shelf_clicks += 1,
            ))
            .child(crate::layout::section_head_count("Installed", Some("18")))
            .child(row().gap(8.0).children(icons))
    }
    let mut rt = runtime(V5KitProbe::default(), view, (600.0, 360.0));
    let (x, y) = rt.find("v5-shelf-link").expect("shelf link");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let mut t = 1.0;
    settle_at(&mut rt, &mut t);
    assert_eq!(rt.state.shelf_clicks, 1);
    for i in 0..10 {
        assert!(rt.presented(&format!("v5-cat-{i}")).is_some());
    }
}

struct V5GalleryState {
    edit_under: TextEdit,
    edit_pill: TextEdit,
    search: TextEdit,
    select_open: bool,
}

impl Default for V5GalleryState {
    fn default() -> Self {
        let mut edit_under = TextEdit::default();
        edit_under.text = "steam_user".into();
        edit_under.sync_invariants();
        Self {
            edit_under,
            edit_pill: TextEdit::default(),
            search: TextEdit::default(),
            select_open: true,
        }
    }
}

fn v5_gallery_frame(title: &str, vw: f32, body: El) -> El {
    let g = room_gutter(vw);
    col()
        .w_full()
        .h_full()
        .fill(BG)
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), None)
                .h(480.0)
                .radial_gradient(
                    [0.5, -GROUND_LIGHT_RISE / 480.0],
                    GROUND_LIGHT_RADIUS,
                    ground_light(),
                )
                .inert()
                .a11y_hidden(),
        )
        .child(
            col()
                .w_full()
                .h_full()
                .px(g)
                .pt(48.0)
                .pb(36.0)
                .gap(28.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(text(title.to_string()).font(type_page_title()).color(FG))
                        .child(
                            text(format!("gutter {g:.0} px"))
                                .font(type_tabular(type_caption()))
                                .color(fg_tertiary()),
                        ),
                )
                .child(body),
        )
}

fn v5_buttons_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let vw = cx.window_size().0;
    let body = col()
        .w_full()
        .gap(24.0)
        .child(crate::layout::section_head_count(
            "Primary, plain, destructive, icon, chip",
            Some("6 states"),
        ))
        .child(
            row()
                .gap(20.0)
                .center_y()
                .child(
                    Btn::primary("gal-btn-primary", "Play")
                        .hero()
                        .icon(icon_play(18.0, PRIMARY_FG))
                        .build(),
                )
                .child(Btn::primary("gal-btn-primary-std", "Save").build())
                .child(Btn::plain("gal-btn-plain", "Game page").build())
                .child(Btn::destructive("gal-btn-destroy", "Uninstall").build())
                .child(IconBtn::plain("gal-icon-plain", "Refresh", icon_refresh(20.0, FG)).build())
                .child(
                    IconBtn::primary("gal-icon-primary", "Play", icon_play(18.0, PRIMARY_FG))
                        .build(),
                ),
        )
        .child(crate::layout::section_head_count(
            "Selected and disabled",
            Some("ink-3 / track ring"),
        ))
        .child(
            row()
                .gap(20.0)
                .center_y()
                .child(
                    Btn::primary("gal-btn-primary-dis", "Sign in")
                        .disabled(true)
                        .build(),
                )
                .child(
                    Btn::plain("gal-btn-plain-dis", "Unavailable")
                        .disabled(true)
                        .build(),
                )
                .child(
                    Btn::destructive("gal-btn-destroy-dis", "Remove")
                        .disabled(true)
                        .build(),
                )
                .child(
                    IconBtn::plain("gal-icon-dis", "Disabled", icon_refresh(20.0, FG))
                        .disabled(true)
                        .build(),
                )
                .child(
                    IconBtn::plain("gal-icon-checked", "Favorite", icon_heart_outline(20.0, FG))
                        .checked_icon(icon_heart(20.0, FG))
                        .checked(true)
                        .build(),
                )
                .child(Chip::new("gal-chip-on", "Clips", true).count("14").build())
                .child(
                    Chip::new("gal-chip-off", "Screenshots", false)
                        .count("42")
                        .build(),
                )
                .child(
                    Chip::new("gal-chip-dis", "Archived", false)
                        .disabled(true)
                        .build(),
                ),
        );
    v5_gallery_frame("exo-kit v5 — Buttons and chips", vw, body)
}

fn v5_tabs_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let vw = cx.window_size().0;
    let emoji_rail = row().gap(8.0).center_y().children(
        [
            "Frequently used",
            "Favorites",
            "Smileys and people",
            "Animals and nature",
            "Food and drink",
            "Travel and places",
            "Activities",
            "Objects",
            "Symbols",
            "Flags",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, cat)| {
            IconBtn::plain(
                format!("gal-emoji-cat-{i}"),
                cat,
                crate::icons::emoji_category_icon(cat, 20.0, FG),
            )
            .build()
        }),
    );
    let glass_banner = el()
        .w_full()
        .h(120.0)
        .radius(RADIUS_ART_CARD)
        .clip_rounded(RADIUS_ART_CARD)
        .linear_gradient(
            std::f32::consts::FRAC_PI_4,
            [
                (0.0, hex(0x2e5cff, 1.0)),
                (0.5, hex(0xd946ef, 1.0)),
                (1.0, hex(0xf59e0b, 1.0)),
            ],
        )
        .center()
        .child(
            crate::components::bar_capsule_sized("gal-glass-dock", 56.0, Ground::Art).child(
                crate::controls::PillTabs::new(
                    "gal-dock-tabs",
                    "Music sections",
                    "home",
                    |_: &mut V5GalleryState, _, _| {},
                )
                .tab("home", "Home")
                .tab("new", "New")
                .tab("radio", "Radio")
                .tab("library", "Library")
                .build(),
            ),
        );
    let body = col()
        .w_full()
        .gap(28.0)
        .child(crate::layout::shelf_head("PillTabs on black ground", None))
        .child(
            crate::controls::PillTabs::new(
                "gal-tabs-void",
                "Friends",
                "online",
                |_: &mut V5GalleryState, _, _| {},
            )
            .tab_count("online", "Online", "19")
            .tab("all", "All")
            .tab_attention("pending", "Pending", 3)
            .tab("add", "Add Friend")
            .build(),
        )
        .child(crate::layout::shelf_head(
            "PillTabs on glass dock over bright art (white pill everywhere)",
            None,
        ))
        .child(glass_banner)
        .child(crate::layout::shelf_head(
            "Segmented control (rest and disabled)",
            None,
        ))
        .child(
            row()
                .gap(32.0)
                .center_y()
                .child(
                    Segmented::new(
                        "gal-seg",
                        "Copy",
                        "steam",
                        |_: &mut V5GalleryState, _, _| {},
                    )
                    .option("steam", "Steam")
                    .option("epic", "Epic")
                    .option("gog", "GOG")
                    .build(),
                )
                .child(
                    Segmented::new(
                        "gal-seg-dis",
                        "Locked",
                        "auto",
                        |_: &mut V5GalleryState, _, _| {},
                    )
                    .option("auto", "Auto")
                    .option("manual", "Manual")
                    .disabled(true)
                    .build(),
                ),
        )
        .child(crate::layout::shelf_head(
            "Monochrome emoji category rail",
            None,
        ))
        .child(emoji_rail);
    v5_gallery_frame("exo-kit v5 — Tabs, segmented, and category rail", vw, body)
}

fn v5_rows_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let vw = cx.window_size().0;
    let left_col = col()
        .w(540.0)
        .gap(8.0)
        .child(crate::layout::shelf_head("SelectableRow densities", None))
        .child(crate::layout::section_head_count("Installed", Some("18")))
        .child(
            crate::layout::SelectableRow::standard("gal-row-std-sel", "Cyberpunk 2077")
                .subtitle("Played 17 hr ago · 219 hr")
                .selected(true)
                .trailing(text("Play").font(type_control()).color(PRIMARY_FG))
                .build(),
        )
        .child(
            crate::layout::SelectableRow::standard("gal-row-std-rest", "Hades II")
                .subtitle("Ready to play · 42 hr")
                .build(),
        )
        .child(crate::layout::section_head_count("Online", Some("19")))
        .child(
            crate::layout::SelectableRow::friend("gal-row-friend", "Ada Lovelace")
                .subtitle("Playing Elden Ring")
                .leading(
                    crate::badge::Avatar::new("Ada", 36.0)
                        .status(Some(crate::layout::Tone::Good))
                        .build(),
                )
                .build(),
        )
        .child(
            crate::layout::SelectableRow::compact("gal-row-compact", "Grace Hopper")
                .leading(
                    crate::badge::Avatar::new("Grace", 32.0)
                        .status(Some(crate::layout::Tone::Warn))
                        .build(),
                )
                .build(),
        )
        .child(
            crate::layout::SelectableRow::dense("gal-row-dense-sel", "# announcements")
                .selected(true)
                .build(),
        )
        .child(
            crate::layout::SelectableRow::dense("gal-row-dense-dis", "# locked-channel")
                .disabled(true)
                .build(),
        );
    let right_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(crate::layout::shelf_head_link(
            "gal-shelf-more",
            "Manage",
            |_: &mut V5GalleryState, _| {},
        ))
        .child(
            ListRow::setting("Launch automatically")
                .key("gal-set-1")
                .detail(Some("Open Exo when Windows starts"))
                .control(Switch::new("gal-set-sw", "Launch", true).build())
                .build(),
        )
        .child(
            ListRow::setting("Audio output")
                .key("gal-set-2")
                .detail(Some("Speakers and headset routing"))
                .control(select_trigger(
                    SelectTrigger::new("gal-set-sel", "Audio output", "Speakers (USB)"),
                    |_: &mut V5GalleryState, _| {},
                ))
                .build(),
        )
        .child(crate::layout::section_head_count("Album tracks", Some("3")))
        .child(
            crate::media::MediaRow::new("gal-media-1", "Silver Path")
                .height(crate::media::MEDIA_ROW_H)
                .selected(true)
                .playing_lead(true)
                .sub_text("Ember Foundry")
                .duration("3:58")
                .build_with(|r| r),
        )
        .child(
            crate::media::MediaRow::new("gal-media-2", "Moonlit Erebus")
                .height(crate::media::MEDIA_ROW_H)
                .sub_text("Ember Foundry")
                .duration("4:12")
                .build_with(|r| r),
        )
        .child(
            crate::media::MediaRow::new("gal-media-3", "Unavailable track")
                .height(crate::media::MEDIA_ROW_H)
                .disabled(true)
                .build_with(|r| r),
        );
    v5_gallery_frame(
        "exo-kit v5 — Rows and two-tier headers",
        vw,
        row()
            .w_full()
            .gap(48.0)
            .items_start()
            .child(left_col)
            .child(right_col),
    )
}

fn v5_controls_view(s: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let vw = cx.window_size().0;
    let left = col()
        .w(540.0)
        .gap(20.0)
        .child(crate::layout::section_head_count(
            "Switches and sliders",
            Some("canonical"),
        ))
        .child(
            row()
                .gap(24.0)
                .center_y()
                .child(Switch::new("gal-sw-on", "On", true).build())
                .child(Switch::new("gal-sw-off", "Off", false).build())
                .child(
                    Switch::new("gal-sw-dis", "Disabled", false)
                        .disabled(true)
                        .build(),
                ),
        )
        .child(crate::layout::slider_control(
            crate::slider::Slider::new("gal-slider", "Volume", 260.0, 0.72).build(),
            "72%",
        ))
        .child(crate::layout::slider_control(
            crate::slider::Slider::new("gal-slider-dis", "Locked", 260.0, 0.4)
                .disabled(true)
                .build(),
            "40%",
        ))
        .child(crate::layout::section_head_count("Linear progress", None))
        .child(
            row()
                .gap(20.0)
                .center_y()
                .child(crate::components::progress_bar(280.0, 0.64))
                .child(crate::components::progress_ring(
                    20.0,
                    0.64,
                    FG,
                    track_fill(),
                )),
        )
        .child(crate::layout::section_head_count(
            "Text and search fields",
            None,
        ))
        .child(
            crate::controls::TextField::new("gal-tf-under", &s.edit_under, "Username")
                .placeholder("Steam username")
                .width(340.0)
                .build(),
        )
        .child(
            crate::controls::TextField::new("gal-tf-pill", &s.edit_pill, "Message")
                .pill()
                .placeholder("Message #general")
                .width(340.0)
                .build(),
        )
        .child(
            search_field("gal-search", &s.search, "Search games")
                .width(340.0)
                .build(),
        );
    let middle = col()
        .w(280.0)
        .gap(20.0)
        .child(crate::layout::section_head_count(
            "Select trigger and menu",
            None,
        ))
        .child(select_trigger(
            SelectTrigger::new("gal-select-trig", "Quality", "Lossless").open(s.select_open),
            |_: &mut V5GalleryState, _| {},
        ));
    let right = col()
        .w(340.0)
        .gap(20.0)
        .child(crate::layout::section_head_count("Scrollbar", None))
        .child(
            col()
                .key("gal-scroll-box")
                .w(320.0)
                .h(200.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .children((0..14).map(|i| {
                    row().w_full().h(32.0).center_y().child(
                        text(format!("Scroll item {}", i + 1))
                            .font(type_body())
                            .color(FG),
                    )
                }))
                .exo_scroll_bar(),
        );
    let mut root = v5_gallery_frame(
        "exo-kit v5 — Controls, inputs, and scrollbar",
        vw,
        row()
            .w_full()
            .gap(64.0)
            .items_start()
            .child(left)
            .child(middle)
            .child(right),
    );
    if s.select_open {
        root = root.children(select_menu_layers(SelectMenuSpec {
            id: "gal-select".into(),
            trigger_key: "gal-select-trig".into(),
            selected: "lossless".into(),
            options: vec![
                SelectOption::new("lossless", "Lossless"),
                SelectOption::new("high", "High (256 kbps)"),
                SelectOption::new("standard", "Standard (128 kbps)"),
                SelectOption::new("off", "Unavailable").disabled(true),
            ],
            width: 240.0,
            align: Align::Start,
            gamepad_focus: false,
            on_select: Rc::new(|_: &mut V5GalleryState, _, _| {}),
            on_dismiss: Rc::new(|_: &mut V5GalleryState, _| {}),
        }));
    }
    root
}

fn v5_avatars_states_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    let vw = cx.window_size().0;
    let body = col()
        .w_full()
        .gap(32.0)
        .child(crate::layout::shelf_head(
            "Avatars and status dots (8 px / 2 px cutout)",
            None,
        ))
        .child(
            row()
                .gap(24.0)
                .center_y()
                .child(
                    crate::badge::Avatar::new("Ada", 32.0)
                        .status(Some(crate::layout::Tone::Good))
                        .build(),
                )
                .child(
                    crate::badge::Avatar::new("Grace", 40.0)
                        .status(Some(crate::layout::Tone::Warn))
                        .build(),
                )
                .child(
                    crate::badge::Avatar::new("Linus", 48.0)
                        .status(Some(crate::layout::Tone::Bad))
                        .build(),
                )
                .child(
                    crate::badge::Avatar::new("Ken", 40.0)
                        .status(Some(crate::layout::Tone::Neutral))
                        .build(),
                ),
        )
        .child(crate::layout::shelf_head("Neutral monochrome tags", None))
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(
                    crate::badge::Tag::new("APP")
                        .icon(icon_check(12.0, fg_secondary()))
                        .build(),
                )
                .child(crate::badge::Tag::new("E").build())
                .child(crate::badge::live_tag())
                .child(crate::badge::Tag::new("Photo").build())
                .child(
                    crate::badge::Tag::new("Offline")
                        .tone(crate::layout::Tone::Bad)
                        .build(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(64.0)
                .items_start()
                .child(
                    col()
                        .w(440.0)
                        .gap(24.0)
                        .child(crate::layout::section_head_count("Empty state", None))
                        .child(
                            crate::layout::EmptyState::new(
                                "No games in Library",
                                "Sign in to a store in Settings, or add a game Exo can start.",
                            )
                            .action(Btn::primary("gal-empty-add", "Add a game").build())
                            .action(Btn::plain("gal-empty-set", "Open settings").build())
                            .build(),
                        )
                        .child(
                            crate::layout::EmptyState::new(
                                "Could not load recommendations",
                                "Check your connection and try again.",
                            )
                            .error(true)
                            .action(Btn::plain("gal-empty-retry", "Try again").build())
                            .build(),
                        ),
                )
                .child(
                    col()
                        .w(440.0)
                        .gap(16.0)
                        .child(crate::layout::section_head_count(
                            "Loading and skeleton",
                            None,
                        ))
                        .child(
                            crate::layout::LoadingState::new(
                                "gal-loading",
                                "Opening Apple Music...",
                            )
                            .skeleton(
                                col()
                                    .w_full()
                                    .gap(10.0)
                                    .child(crate::layout::Skeleton::row(ROW_COMPACT_H))
                                    .child(crate::layout::Skeleton::row(ROW_COMPACT_H))
                                    .child(
                                        row()
                                            .gap(12.0)
                                            .child(crate::layout::Skeleton::rect(
                                                120.0,
                                                120.0,
                                                RADIUS_COVER,
                                            ))
                                            .child(crate::layout::Skeleton::rect(
                                                120.0,
                                                120.0,
                                                RADIUS_COVER,
                                            )),
                                    ),
                            )
                            .build(),
                        ),
                ),
        );
    v5_gallery_frame(
        "exo-kit v5 — Avatars, tags, empty and loading states",
        vw,
        body,
    )
}

fn v5_surfaces_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    let vw = cx.window_size().0;
    let dialog = crate::layout::ConfirmDialog::new(
        "gal-confirm",
        "Uninstall Cyberpunk 2077?",
        "Uninstall",
        |_: &mut V5GalleryState, _| {},
        |_: &mut V5GalleryState, _| {},
    )
    .body("Saved games stay on your PC. You can install it again anytime.")
    .destructive(true)
    .card();
    let toast = crate::layout::Toast::new("gal-toast", "Screenshot saved")
        .detail("2560x1440")
        .action(crate::layout::toast_action("gal-toast-open", "Open", false).build())
        .build();
    let body = row()
        .w_full()
        .gap(48.0)
        .items_start()
        .child(col().w(440.0).gap(24.0).child(dialog).child(toast));
    let entries = vec![
        MenuEntry::item(MenuItem::new("gal-m-play", "Play").icon(icon_play(16.0, FG))),
        MenuEntry::item(
            MenuItem::new("gal-m-fav", "Add to favorites").icon(icon_heart_outline(16.0, FG)),
        ),
        MenuEntry::Separator,
        MenuEntry::item(
            MenuItem::new("gal-m-dis", "Verify files")
                .icon(icon_refresh(16.0, FG))
                .disabled(true),
        ),
        MenuEntry::item(
            MenuItem::new("gal-m-del", "Uninstall")
                .icon(icon_trash(16.0, bad()))
                .danger(),
        ),
    ];
    v5_gallery_frame("exo-kit v5 — Menu, dialog, and toast surfaces", vw, body).children(
        context_menu_layers(ContextMenuSpec {
            id: "gal-ctx".into(),
            anchor: MenuAnchor::Point(640.0, 140.0),
            width: 240.0,
            open_submenu: None,
            return_focus: None,
            gamepad_focus: false,
            entries,
            on_dismiss: Rc::new(|_: &mut V5GalleryState, _| {}),
            on_submenu: Rc::new(|_: &mut V5GalleryState, _, _| {}),
        }),
    )
}

fn v5_drawer_overlay_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    let vw = cx.window_size().0;
    v5_gallery_frame(
        "exo-kit v5 — SideDrawer::overlay (560 px, 84% scrim)",
        vw,
        text("Room content beneath overlay scrim")
            .font(type_body())
            .color(fg_secondary()),
    )
    .child(
        crate::layout::SideDrawer::overlay(
            "gal-drawer-overlay",
            "Downloads",
            |_: &mut V5GalleryState, _| {},
        )
        .child(crate::layout::section_head_count("Now", Some("1")))
        .child(
            crate::layout::SelectableRow::standard("gal-dl-now", "Cyberpunk 2077")
                .subtitle("64% · 142 MB/s · 3 min left")
                .build(),
        )
        .child(crate::components::progress_bar_fill(0.64))
        .child(crate::layout::section_head_count("Up next", Some("2")))
        .child(
            crate::layout::SelectableRow::standard("gal-dl-1", "Hades II")
                .subtitle("Queued · 12.4 GB")
                .build(),
        )
        .build(),
    )
}

fn v5_drawer_panel_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    let vw = cx.window_size().0;
    row()
        .w_full()
        .h_full()
        .fill(BG)
        .child(
            el().grow(1.0).min_w(0.0).h_full().child(v5_gallery_frame(
                "exo-kit v5 — SideDrawer::panel (400 px scrimless push-aside)",
                vw,
                text("Main room stays interactive beside push-aside panel")
                    .font(type_body())
                    .color(fg_secondary()),
            )),
        )
        .child(
            crate::layout::SideDrawer::panel(
                "gal-drawer-panel",
                "Sound",
                |_: &mut V5GalleryState, _| {},
            )
            .child(
                ListRow::setting("Equalizer")
                    .key("gal-eq-on")
                    .control(Switch::new("gal-eq-sw", "Equalizer", true).build())
                    .build(),
            )
            .child(crate::layout::slider_control(
                crate::slider::Slider::new("gal-eq-bass", "Bass", 200.0, 0.65).build(),
                "+3 dB",
            ))
            .build(),
        )
}

fn v6_surfaces_side_by_side_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let vw = cx.window_size().0;
    let gutter = room_gutter(vw);
    let dialog = crate::layout::ConfirmDialog::new(
        "v6-gal-confirm",
        "Uninstall Cyberpunk 2077?",
        "Uninstall",
        |_: &mut V5GalleryState, _| {},
        |_: &mut V5GalleryState, _| {},
    )
    .body("Saved games stay on your PC. You can install it again anytime.")
    .destructive(true)
    .card();
    let toast = crate::layout::Toast::new("v6-gal-toast", "Screenshot saved")
        .detail("2560x1440")
        .action(crate::layout::toast_action("v6-gal-toast-open", "Open", false).build())
        .build();
    let menu_rows = vec![
        row()
            .key("v6-gal-m-play")
            .role("menuitem")
            .label("Play")
            .w_full()
            .min_h(MENU_ROW_H)
            .px(MENU_ROW_PAD_X)
            .gap(MENU_ROW_GAP)
            .center_y()
            .radius(RADIUS_PILL)
            .focusable(true)
            .child(icon_play(16.0, FG))
            .child(text("Play").font(type_menu()).color(FG)),
        row()
            .key("v6-gal-m-fav")
            .role("menuitem")
            .label("Add to favorites")
            .w_full()
            .min_h(MENU_ROW_H)
            .px(MENU_ROW_PAD_X)
            .gap(MENU_ROW_GAP)
            .center_y()
            .radius(RADIUS_PILL)
            .focusable(true)
            .child(icon_heart_outline(16.0, FG))
            .child(text("Add to favorites").font(type_menu()).color(FG)),
        crate::menu::menu_separator(),
        row()
            .key("v6-gal-m-del")
            .role("menuitem")
            .label("Uninstall")
            .w_full()
            .min_h(MENU_ROW_H)
            .px(MENU_ROW_PAD_X)
            .gap(MENU_ROW_GAP)
            .center_y()
            .radius(RADIUS_PILL)
            .focusable(true)
            .child(icon_trash(16.0, bad()))
            .child(text("Uninstall").font(type_menu()).color(bad())),
    ];
    let menu = crate::menu::menu_surface(
        "v6-gal-menu".into(),
        260.0,
        rune::Vec2::new(0.0, 0.0),
        menu_rows,
    );
    let palette_query = row()
        .w_full()
        .gap(16.0)
        .center_y()
        .child(icon_search(24.0, FG))
        .child(
            text("Search games, rooms, actions")
                .font(type_palette_query())
                .color(fg_tertiary())
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(text("Esc").font(type_caption()).color(fg_tertiary()));
    let palette_body = col()
        .w_full()
        .px(6.0)
        .py(6.0)
        .child(crate::menu::palette_section_label("Go to"))
        .child(crate::menu::palette_row_with_action(
            "v6-gal-pal-lib",
            crate::menu::palette_tile(icon_play(18.0, PRIMARY_FG)),
            "Library",
            None,
            Some("Open"),
            true,
        ))
        .child(crate::menu::palette_row_with_action(
            "v6-gal-pal-set",
            crate::menu::palette_tile(icon_refresh(18.0, FG)),
            "Settings",
            Some("App preferences".into()),
            Some("Open"),
            false,
        ));
    let palette = crate::menu::palette_sheet("v6-gal-palette", 560.0, palette_query, palette_body);
    let drawer = crate::layout::SideDrawer::panel(
        "v6-gal-drawer",
        "Downloads",
        |_: &mut V5GalleryState, _| {},
    )
    .width(440.0)
    .pad(DRAWER_PAD)
    .child(crate::layout::section_head_count("Now", Some("1")))
    .child(
        crate::layout::SelectableRow::standard("v6-gal-dl-now", "Cyberpunk 2077")
            .subtitle("64% · 142 MB/s · 3 min left")
            .build(),
    )
    .child(crate::components::progress_bar_fill(0.64))
    .child(crate::layout::section_head_count("Up next", Some("1")))
    .child(
        crate::layout::SelectableRow::standard("v6-gal-dl-next", "Hades II")
            .subtitle("Queued · 12.4 GB")
            .build(),
    )
    .build();

    let left_col = col()
        .w(400.0)
        .gap(24.0)
        .child(dialog)
        .child(toast)
        .child(menu);
    let stage = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .px(gutter)
        .pb(48.0)
        .gap(28.0)
        .child(
            crate::layout::PageTitle::new("Surfaces")
                .key("v6-gal-title-head")
                .title_key("v6-gal-title")
                .status(Some(
                    "One radius (20 px / 0 px drawer), one hairline, one padding, one row height per size class",
                ))
                .action(
                    Btn::quiet("v6-gal-action", "Reset view")
                        .trailing(icon_chevron_right(16.0, FG))
                        .build(),
                )
                .build(),
        )
        .child(
            row()
                .w_full()
                .gap(32.0)
                .items_start()
                .child(left_col)
                .child(palette),
        );
    row()
        .w_full()
        .h_full()
        .fill(BG)
        .child(crate::material::ground_light_el())
        .child(stage)
        .child(drawer)
}

#[test]
fn v6_page_title_starts_at_fixed_offset_and_skeleton_is_borderless() {
    fn view(_: &(), _: &mut Cx<()>) -> El {
        row()
            .w_full()
            .h_full()
            .fill(BG)
            .child(
                col().w(800.0).px(64.0).child(
                    crate::layout::PageTitle::new("Home")
                        .key("pt-full")
                        .title_key("pt-full-text")
                        .status(Some("Opening Apple Music…"))
                        .action(Btn::quiet("pt-act", "Apple Music").build())
                        .build(),
                ),
            )
            .child(
                col().w(800.0).pt(TOP_BAR_ROOM_INSET).px(64.0).child(
                    crate::layout::PageTitle::new("Captures")
                        .key("pt-inset")
                        .title_key("pt-inset-text")
                        .from_top_inset(TOP_BAR_ROOM_INSET)
                        .build(),
                ),
            )
            .child(
                col()
                    .w(240.0)
                    .padding(24.0)
                    .child(crate::layout::Skeleton::rect(160.0, 160.0, RADIUS_COVER).key("sk-box")),
            )
    }
    let rt = runtime((), view, (1920.0, 1080.0));
    let full_y = rect(&rt, "pt-full-text")[1];
    let inset_y = rect(&rt, "pt-inset-text")[1];
    assert!(
        (full_y - PAGE_TITLE_TOP).abs() <= 0.5,
        "PageTitle must start at PAGE_TITLE_TOP ({PAGE_TITLE_TOP}), got {full_y}"
    );
    assert!(
        (inset_y - PAGE_TITLE_TOP).abs() <= 0.5,
        "PageTitle with from_top_inset must start at PAGE_TITLE_TOP ({PAGE_TITLE_TOP}), got {inset_y}"
    );
    let sk = rect(&rt, "sk-box");
    assert_eq!(fill_of(&rt, "sk-box"), placeholder_fill());
    let sk_outline = rt.instances.iter().any(|i| {
        i.params[1] == KIND_RECT
            && i.params[0] > 0.0
            && i.border[3] > 0.01
            && (i.rect[0] - sk[0]).abs() <= 1.0
            && (i.rect[1] - sk[1]).abs() <= 1.0
            && (i.rect[2] - sk[2]).abs() <= 1.0
    });
    assert!(
        !sk_outline,
        "Skeleton must never draw an outline hairline box"
    );
}

#[test]
fn v6_all_overlay_surfaces_share_radius_hairline_padding_and_row_heights() {
    let rt = runtime(
        V5GalleryState::default(),
        v6_surfaces_side_by_side_view,
        (1920.0, 1080.0),
    );
    for key in [
        "v6-gal-confirm",
        "v6-gal-toast",
        "v6-gal-menu",
        "v6-gal-palette",
    ] {
        let el = element(&rt, key);
        assert_eq!(
            el.radius, RADIUS_RAISED,
            "{key} must use unified RADIUS_RAISED ({RADIUS_RAISED}), got {}",
            el.radius
        );
        let r = el.rect;
        let has_hairline = rt.instances.iter().any(|i| {
            (i.rect[0] - r[0]).abs() <= 1.0
                && (i.rect[1] - r[1]).abs() <= 1.0
                && (i.rect[2] - r[2]).abs() <= 1.0
                && (i.rect[3] - r[3]).abs() <= 1.0
                && (i.params[0] > 0.0 || i.params[1] == rune::render::KIND_SHADOW)
        });
        assert!(has_hairline, "{key} must draw its 1px hairline border");
    }
    let drawer = element(&rt, "v6-gal-drawer");
    assert_eq!(drawer.radius, 0.0, "edge drawer keeps 0 radius");
    assert!(
        (rect(&rt, "v6-gal-pal-lib")[3] - crate::palette_row_height()).abs() <= 0.5,
        "palette row height must fit the current text size"
    );
    assert!(
        (rect(&rt, "v6-gal-dl-now")[3] - ROW_H).abs() <= 0.5,
        "drawer standard row height must be ROW_H ({ROW_H})"
    );
    assert!(
        (rect(&rt, "v6-gal-m-play")[3] - MENU_ROW_H).abs() <= 0.5,
        "menu row height must be MENU_ROW_H ({MENU_ROW_H})"
    );
}

#[test]
fn v6_focus_ring_is_one_visible_form_inside_sheets_and_menus() {
    fn menu_focus_view(_: &(), cx: &mut Cx<()>) -> El {
        cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
        el().w_full()
            .h_full()
            .fill(BG)
            .children(context_menu_layers(ContextMenuSpec {
                id: "v6-fmenu".into(),
                anchor: MenuAnchor::Point(80.0, 80.0),
                width: 240.0,
                open_submenu: None,
                return_focus: None,
                gamepad_focus: false,
                entries: vec![
                    MenuEntry::item(MenuItem::new("v6-fm-1", "Open")),
                    MenuEntry::item(MenuItem::new("v6-fm-2", "Uninstall").danger()),
                ],
                on_dismiss: Rc::new(|_: &mut (), _| {}),
                on_submenu: Rc::new(|_: &mut (), _, _| {}),
            }))
    }
    let mut rt = runtime((), menu_focus_view, (640.0, 480.0));
    rt.update(|_, tx| tx.focus("v6-fm-1", true));
    let mut t = 1.0;
    settle_at(&mut rt, &mut t);
    let item = rect(&rt, "v6-fm-1");
    let menu = rect(&rt, "v6-fmenu-menu");
    let ring_outset = FOCUS_RING_OFFSET + FOCUS_RING_WIDTH;
    assert!(
        item[0] - ring_outset >= menu[0] - 0.5
            && item[0] + item[2] + ring_outset <= menu[0] + menu[2] + 0.5
            && item[1] - ring_outset >= menu[1] - 0.5
            && item[1] + item[3] + ring_outset <= menu[1] + menu[3] + 0.5,
        "menu item focus ring must fit inside menu clip bounds: item={item:?} menu={menu:?}"
    );
    let has_menu_ring = rt.instances.iter().any(|i| {
        keyboard_ring(i)
            && (i.rect[0] - (item[0] - ring_outset)).abs() <= 1.0
            && (i.rect[2] - (item[2] + 2.0 * ring_outset)).abs() <= 1.0
    });
    assert!(
        has_menu_ring,
        "focused menu row must emit canonical 2px pale blue focus ring at 3px offset"
    );

    fn sheet_focus_view(_: &(), cx: &mut Cx<()>) -> El {
        cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
        crate::layout::ConfirmDialog::new(
            "v6-fdlg",
            "Confirm action?",
            "Continue",
            |_: &mut (), _| {},
            |_: &mut (), _| {},
        )
        .body("Proceed with this change.")
        .build()
    }
    let mut srt = runtime((), sheet_focus_view, (800.0, 600.0));
    srt.update(|_, tx| tx.focus("v6-fdlg-confirm", true));
    let mut st = 1.0;
    settle_at(&mut srt, &mut st);
    let btn = rect(&srt, "v6-fdlg-confirm");
    let has_sheet_ring = srt.instances.iter().any(|i| {
        keyboard_ring(i)
            && (i.rect[0] - (btn[0] - ring_outset)).abs() <= 1.0
            && (i.rect[2] - (btn[2] + 2.0 * ring_outset)).abs() <= 1.0
    });
    assert!(
        has_sheet_ring,
        "focused dialog button must emit canonical 2px pale blue focus ring at 3px offset"
    );
}

#[test]
#[ignore = "writes v5 kit proof gallery PNGs to EXO_PROOF_DIR"]
fn render_v5_kit_gallery() {
    let dir = crate::proof::out_dir("exo-v5-proof-kit");
    let mut proof = Proof::new();
    let sizes = [(1920u32, 1080u32), (2560u32, 1440u32)];
    type GalleryView = fn(&V5GalleryState, &mut Cx<V5GalleryState>) -> El;
    for (w, h) in sizes {
        let fsize = (w as f32, h as f32);
        let scenes: [(&str, GalleryView); 8] = [
            ("buttons-rest", v5_buttons_view),
            ("tabs-segmented", v5_tabs_view),
            ("rows-headers", v5_rows_view),
            ("controls-inputs", v5_controls_view),
            ("avatars-tags-states", v5_avatars_states_view),
            ("surfaces-menu-dialog", v5_surfaces_view),
            ("surfaces-drawer-overlay", v5_drawer_overlay_view),
            ("v6-surfaces-side-by-side", v6_surfaces_side_by_side_view),
        ];
        for (name, view) in scenes {
            let mut rt = runtime(V5GalleryState::default(), view, fsize);
            proof.save(&mut rt, (w, h), &dir.join(format!("{name}-{w}x{h}.png")));
        }

        let mut rt_panel = runtime(V5GalleryState::default(), v5_drawer_panel_view, fsize);
        proof.save(
            &mut rt_panel,
            (w, h),
            &dir.join(format!("surfaces-drawer-panel-{w}x{h}.png")),
        );

        let mut rt_hover = runtime(V5GalleryState::default(), v5_buttons_view, fsize);
        let (hx, hy) = rt_hover.find("gal-btn-plain").expect("plain btn");
        rt_hover.pointer_move(hx, hy);
        let mut t = 1.0;
        settle_at(&mut rt_hover, &mut t);
        proof.save(
            &mut rt_hover,
            (w, h),
            &dir.join(format!("buttons-hover-{w}x{h}.png")),
        );

        rt_hover.pointer_down(hx, hy);
        settle_at(&mut rt_hover, &mut t);
        proof.save(
            &mut rt_hover,
            (w, h),
            &dir.join(format!("buttons-pressed-{w}x{h}.png")),
        );

        let mut rt_focus = runtime(V5GalleryState::default(), v5_buttons_view, fsize);
        rt_focus.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        let mut t = 1.0;
        settle_at(&mut rt_focus, &mut t);
        proof.save(
            &mut rt_focus,
            (w, h),
            &dir.join(format!("buttons-focused-{w}x{h}.png")),
        );

        let mut rt_row = runtime(V5GalleryState::default(), v5_rows_view, fsize);
        let (rx, ry) = rt_row.find("gal-row-std-rest").expect("rest row");
        rt_row.pointer_move(rx, ry);
        rt_row.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        let mut t = 1.0;
        settle_at(&mut rt_row, &mut t);
        proof.save(
            &mut rt_row,
            (w, h),
            &dir.join(format!("rows-hover-focus-{w}x{h}.png")),
        );
    }
}

fn v7_box(key: &str, label: &str, detail: &str, pad: f32) -> El {
    crate::layout::stack(Space::S4)
        .key(key)
        .padding(pad)
        .radius(RADIUS_FIELD)
        .fill(BG)
        .outline(1.0, 0.0, hairline_strong())
        .child(text(label).font(type_row_title()).color(FG))
        .child(text(detail).font(type_body()).color(fg_secondary()))
}

fn v7_spacing_scale_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let (vw, _) = cx.window_size();
    let gutter = room_gutter(vw);
    let avail = (vw - gutter * 2.0).min(WIDE_MAX_W);

    let step_rows: Vec<El> = [
        ("SPACE_2", Space::S2),
        ("SPACE_4", Space::S4),
        ("SPACE_8", Space::S8),
        ("SPACE_12", Space::S12),
        ("SPACE_16", Space::S16),
        ("SPACE_24", Space::S24),
        ("SPACE_32", Space::S32),
        ("SPACE_48", Space::S48),
        ("SPACE_64", Space::S64),
        ("SPACE_96", Space::S96),
    ]
    .into_iter()
    .map(|(name, step)| {
        let px = step.px();
        crate::layout::cluster(Space::S16)
            .w_full()
            .h(24.0)
            .child(text(name).font(type_mono()).color(FG).w(96.0))
            .child(
                text(format!("{px:.0} px"))
                    .font(type_tabular(type_label()))
                    .color(fg_secondary())
                    .w(56.0),
            )
            .child(el().size(px, 10.0).radius(2.0).fill(FG))
    })
    .collect();

    let scale_sec = crate::layout::Section::titled("Scale steps (4 px rhythm + 2 px micro)")
        .key("v7-scale-sec")
        .gap(Space::S4)
        .children(step_rows)
        .build();

    let rel_rows: Vec<El> = [
        ("TOP_BAR_ROOM_INSET", TOP_BAR_ROOM_INSET, "Bar to content"),
        ("PAGE_TITLE_TOP", PAGE_TITLE_TOP, "Title slot top"),
        (
            "TITLE_TO_CONTENT_GAP",
            TITLE_TO_CONTENT_GAP,
            "Title to first content",
        ),
        (
            "SECTION_GAP_COMPACT",
            SECTION_GAP_COMPACT,
            "Compact section gap",
        ),
        (
            "SECTION_HEAD_TO_ROWS",
            SECTION_HEAD_TO_ROWS,
            "Hairline head to rows",
        ),
        (
            "SHELF_HEAD_TO_CONTENT",
            SHELF_HEAD_TO_CONTENT,
            "Shelf head to cards",
        ),
        (
            "ROW_GAP / LIST_ROW_GAP",
            ROW_GAP,
            "24 px row col / 0 px list stack",
        ),
        (
            "INLINE_GAP / CONTROL_GAP",
            INLINE_GAP,
            "Icon-to-label / control cluster",
        ),
        ("ACTION_GAP", ACTION_GAP, "Primary pill to secondary action"),
        (
            "CARD_PAD / CARD_PAD_LG",
            CARD_PAD,
            "16 px card / 24 px feature card",
        ),
        ("SHEET_PAD / MENU_PAD", SHEET_PAD, "32 px sheet / 8 px menu"),
        (
            "FIELD_PAD_X / FIELD_PAD_Y",
            FIELD_PAD_X,
            "12 px x 8 px input inset",
        ),
        (
            "DOCK_CLEARANCE",
            DOCK_CLEARANCE,
            "Bottom dock scroll reserve",
        ),
        ("room_gutter(vw)", gutter, "Outer room margin"),
    ]
    .into_iter()
    .map(|(name, val, note)| {
        crate::layout::cluster(Space::S12)
            .w_full()
            .h(28.0)
            .justify_between()
            .child(text(name).font(type_mono()).color(FG))
            .child(
                crate::layout::cluster(Space::S16)
                    .child(text(note).font(type_detail()).color(fg_secondary()))
                    .child(
                        text(format!("{val:.0} px"))
                            .font(type_tabular(type_label()))
                            .color(FG)
                            .w(56.0),
                    ),
            )
    })
    .collect();

    let rel_sec = crate::layout::Section::titled("Named relationships")
        .key("v7-rel-sec")
        .gap(Space::S2)
        .children(rel_rows)
        .build();

    let specimens = crate::layout::Section::shelf("Clusters & surface padding")
        .key("v7-specimens")
        .gap(Space::S16)
        .child(
            crate::layout::cluster(Space::ACTION)
                .key("v7-action-cluster")
                .child(
                    Btn::primary("v7-btn-play", "Play")
                        .icon(icon_play(16.0, PRIMARY_FG))
                        .build(),
                )
                .child(Btn::plain("v7-btn-more", "Manage files").build())
                .child(
                    crate::layout::cluster(Space::INLINE)
                        .child(icon_check(16.0, good()))
                        .child(
                            text("INLINE_GAP 8 px")
                                .font(type_body())
                                .color(fg_secondary()),
                        ),
                ),
        )
        .child(
            crate::layout::cluster(Space::S16)
                .w_full()
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(v7_box(
                    "v7-card-std",
                    "CARD_PAD (16 px)",
                    "Standard card padding",
                    CARD_PAD,
                )))
                .child(el().grow(1.0).min_w(0.0).child(v7_box(
                    "v7-card-lg",
                    "CARD_PAD_LG (24 px)",
                    "Feature card padding",
                    CARD_PAD_LG,
                ))),
        )
        .build();

    let left_col = crate::layout::stack(Space::S24)
        .child(scale_sec)
        .child(specimens);

    el().w_full()
        .h_full()
        .fill(BG)
        .child(crate::material::ground_light_el())
        .child(
            crate::layout::PageScaffold::new(vw)
                .key("v7-scale-scaffold")
                .title(
                    crate::layout::PageTitle::new("Spacing scale")
                        .key("v7-scale-title")
                        .title_key("v7-scale-title-text")
                        .for_width(avail)
                        .status(Some(format!(
                            "{vw:.0} px viewport · gutter {gutter:.0} px · WIDE_MAX_W {WIDE_MAX_W:.0} px"
                        ))),
                )
                .content_column(WIDE_MAX_W, crate::layout::ContentAlign::Center)
                .bottom(crate::layout::PageBottom::Standard)
                .gap(Space::SECTION_COMPACT)
                .child(
                    crate::layout::TwoColSplit::new(avail, left_col, rel_sec)
                        .key("v7-scale-split")
                        .ratio(0.95, 1.05)
                        .build(),
                )
                .build(),
        )
}

fn v7_scaffold_split_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let (vw, _) = cx.window_size();
    let gutter = room_gutter(vw);
    let avail = (vw - gutter * 2.0).min(CONTENT_MAX_W);

    let shelf = crate::layout::Section::shelf("Shelf section (SHELF_HEAD_TO_CONTENT 16 px)")
        .key("v7-demo-shelf")
        .title_key("v7-demo-shelf-head")
        .action(Btn::plain("v7-shelf-all", "See all").build())
        .child(
            crate::layout::cluster(Space::S16)
                .w_full()
                .items_start()
                .child(el().grow(1.0).min_w(0.0).child(v7_box(
                    "v7-tile-1",
                    "Card one",
                    "CARD_PAD 16 px · gap SPACE_16",
                    CARD_PAD,
                )))
                .child(el().grow(1.0).min_w(0.0).child(v7_box(
                    "v7-tile-2",
                    "Card two",
                    "Aligned to ContentColumn",
                    CARD_PAD,
                )))
                .child(el().grow(1.0).min_w(0.0).child(v7_box(
                    "v7-tile-3",
                    "Card three",
                    "Equal grid rhythm",
                    CARD_PAD,
                ))),
        )
        .build();

    let manage = crate::layout::Section::titled("Manage (SECTION_HEAD_TO_ROWS 4 px)")
        .key("v7-demo-manage")
        .child(
            ListRow::setting("Launch options")
                .key("v7-row-launch")
                .detail(Some("Command-line arguments passed at startup"))
                .control(Btn::quiet("v7-row-edit", "Edit").build())
                .build(),
        )
        .child(
            ListRow::setting("Auto-update")
                .key("v7-row-auto")
                .detail(Some("Keep this game up to date in the background"))
                .control(Switch::new("v7-row-sw", "Auto-update", true).build())
                .build(),
        )
        .build();

    let progress = crate::layout::Section::counted("Progress", Some("2"))
        .key("v7-demo-progress")
        .gap(Space::LIST_ROW_COMPACT)
        .child(
            crate::layout::SelectableRow::compact("v7-prog-1", "Playtime")
                .subtitle("42.5 hours total")
                .selected(true)
                .build(),
        )
        .child(
            crate::layout::SelectableRow::compact("v7-prog-2", "Achievements")
                .subtitle("38 of 50 unlocked")
                .build(),
        )
        .build();

    let split = crate::layout::TwoColSplit::new(avail, manage, progress)
        .key("v7-demo-split")
        .fixed_secondary(380.0)
        .build();

    let dock_indicator = crate::layout::cluster(Space::S12)
        .key("v7-dock-bar")
        .w_full()
        .px(CARD_PAD)
        .py(SPACE_12)
        .radius(RADIUS_PILL)
        .fill(BG)
        .outline(1.0, 0.0, hairline_strong())
        .justify_between()
        .child(
            text("PageBottom::Dock reserves DOCK_CLEARANCE (96 px) below the last section")
                .font(type_label())
                .color(fg_secondary()),
        )
        .child(
            text(format!(
                "avail {avail:.0} px · stacked={}",
                crate::layout::split_should_stack(avail, SPLIT_STACK_BELOW)
            ))
            .font(type_tabular(type_label()))
            .color(FG),
        );

    el().w_full()
        .h_full()
        .fill(BG)
        .child(crate::material::ground_light_el())
        .child(
            crate::layout::PageScaffold::new(vw)
                .key("v7-split-scaffold")
                .title(
                    crate::layout::PageTitle::new("Page scaffold")
                        .key("v7-split-title")
                        .title_key("v7-split-title-text")
                        .for_width(avail)
                        .status(Some(format!(
                            "CONTENT_MAX_W {CONTENT_MAX_W:.0} px (centered) · SPLIT_STACK_BELOW {SPLIT_STACK_BELOW:.0} px"
                        )))
                        .action(
                            crate::layout::cluster(Space::ACTION)
                                .child(Btn::primary("v7-sc-play", "Play").build())
                                .child(Btn::plain("v7-sc-more", "Options").build()),
                        ),
                )
                .content_column(CONTENT_MAX_W, crate::layout::ContentAlign::Center)
                .bottom(crate::layout::PageBottom::Dock)
                .gap(Space::SECTION_COMPACT)
                .child(shelf)
                .child(split)
                .child(dock_indicator)
                .build(),
        )
}

fn v7_columns_stack_view(_: &V5GalleryState, cx: &mut Cx<V5GalleryState>) -> El {
    cx.focus_ring(FOCUS_RING_WIDTH, FOCUS_RING_OFFSET, focus_ring_color());
    let (vw, _) = cx.window_size();
    let gutter = room_gutter(vw);

    let band = |key: &str, title: &str, meta: &str| {
        crate::layout::cluster(Space::S16)
            .key(key)
            .w_full()
            .px(CARD_PAD_LG)
            .py(CARD_PAD)
            .radius(RADIUS_FIELD)
            .fill(BG)
            .outline(1.0, 0.0, hairline_strong())
            .justify_between()
            .child(text(title).font(type_row_title()).color(FG))
            .child(
                text(meta)
                    .font(type_tabular(type_label()))
                    .color(fg_secondary()),
            )
    };

    let stacked_split = crate::layout::TwoColSplit::new(
        READING_MAX_W,
        v7_box(
            "v7-narrow-a",
            "Primary pane (stacked inside 840 px)",
            "840 < SPLIT_STACK_BELOW (960) -> stacks vertically with Space::SECTION_COMPACT (32 px)",
            CARD_PAD,
        ),
        v7_box(
            "v7-narrow-b",
            "Secondary pane (stacked)",
            "Same TwoColSplit helper switches automatically below 960 px",
            CARD_PAD,
        ),
    )
    .key("v7-narrow-split")
    .build();

    let reading_col = crate::layout::ContentColumn::reading()
        .key("v7-col-reading")
        .gap(Space::S16)
        .child(band(
            "v7-band-reading",
            "ContentColumn::reading() — 840 px · ContentAlign::Start",
            "Settings, chat, forms",
        ))
        .child(stacked_split)
        .build();

    let standard_col = crate::layout::ContentColumn::standard()
        .key("v7-col-standard")
        .child(band(
            "v7-band-standard",
            "ContentColumn::standard() — 1280 px · ContentAlign::Center",
            "Game page, album, Captures hero",
        ))
        .build();

    let wide_col = crate::layout::ContentColumn::wide()
        .key("v7-col-wide")
        .child(band(
            "v7-band-wide",
            "ContentColumn::wide() — 1920 px · ContentAlign::Center",
            &format!("Viewport {vw:.0} px · gutter {gutter:.0} px"),
        ))
        .build();

    el().w_full()
        .h_full()
        .fill(BG)
        .child(crate::material::ground_light_el())
        .child(
            crate::layout::PageScaffold::new(vw)
                .key("v7-cols-scaffold")
                .gap(Space::S24)
                .child(wide_col)
                .child(standard_col)
                .child(reading_col)
                .build(),
        )
}

#[test]
fn v7_spacing_gallery_geometry_holds_at_all_four_viewports() {
    for (w, h) in [
        (1280.0_f32, 720.0_f32),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (3440.0, 1440.0),
    ] {
        let gutter = room_gutter(w);
        let inner = w - gutter * 2.0;

        let rt_scale = runtime(V5GalleryState::default(), v7_spacing_scale_view, (w, h));
        let title_r = rect(&rt_scale, "v7-scale-title-text");
        assert!(
            (title_r[1] - PAGE_TITLE_TOP).abs() <= 0.5,
            "{w}x{h}: scale title y={}",
            title_r[1]
        );

        let rt_split = runtime(V5GalleryState::default(), v7_scaffold_split_view, (w, h));
        let shelf = rect(&rt_split, "v7-demo-shelf");
        assert!(
            (shelf[2] - inner.min(CONTENT_MAX_W)).abs() <= 1.0,
            "{w}x{h}: content column width {}",
            shelf[2]
        );
        let manage = rect(&rt_split, "v7-demo-manage");
        let prog = rect(&rt_split, "v7-demo-progress");
        assert!(
            (manage[1] - prog[1]).abs() <= 0.5,
            "{w}x{h}: split should sit side-by-side at >=1280"
        );
        assert!(
            (prog[0] - (manage[0] + manage[2]) - SPLIT_GAP).abs() <= 1.0,
            "{w}x{h}: split gap mismatch"
        );

        let rt_cols = runtime(V5GalleryState::default(), v7_columns_stack_view, (w, h));
        let wide_r = rect(&rt_cols, "v7-col-wide");
        let std_r = rect(&rt_cols, "v7-col-standard");
        let read_r = rect(&rt_cols, "v7-col-reading");
        assert!((wide_r[1] - TOP_BAR_ROOM_INSET).abs() <= 0.5);
        assert!((wide_r[2] - inner.min(WIDE_MAX_W)).abs() <= 1.0);
        assert!((std_r[2] - inner.min(CONTENT_MAX_W)).abs() <= 1.0);
        assert!((read_r[2] - READING_MAX_W).abs() <= 1.0);
        assert!(
            (read_r[0] - gutter).abs() <= 1.0,
            "{w}x{h}: start-aligned reading column must anchor to room_gutter"
        );
        let na = rect(&rt_cols, "v7-narrow-a");
        let nb = rect(&rt_cols, "v7-narrow-b");
        assert!(
            nb[1] > na[1] + na[3],
            "{w}x{h}: 840px split must stack vertically"
        );
    }
}

#[test]
#[ignore = "writes v7 kit spacing gallery proof PNGs to EXO_PROOF_DIR"]
fn render_v7_kit_gallery() {
    let dir = crate::proof::out_dir("exo-v7-proof-kit");
    let mut proof = Proof::new();
    let sizes = [
        (1280u32, 720u32),
        (1920u32, 1080u32),
        (2560u32, 1440u32),
        (3440u32, 1440u32),
    ];
    type GalleryView = fn(&V5GalleryState, &mut Cx<V5GalleryState>) -> El;
    let scenes: [(&str, GalleryView); 3] = [
        ("spacing-scale", v7_spacing_scale_view),
        ("layout-scaffold-split", v7_scaffold_split_view),
        ("layout-columns-stack", v7_columns_stack_view),
    ];
    for (w, h) in sizes {
        let fsize = (w as f32, h as f32);
        for (name, view) in scenes {
            let mut rt = runtime(V5GalleryState::default(), view, fsize);
            proof.save(&mut rt, (w, h), &dir.join(format!("{name}-{w}x{h}.png")));
        }
    }
}
