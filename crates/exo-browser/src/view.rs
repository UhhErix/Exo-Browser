//! The window, in Exo's look as Exo Launcher draws it: a pure black ground,
//! a 48 pt top bar of Liquid Glass capsules (with the window's own buttons in one), and the
//! column of tabs beside the page.

use exo_kit::{
    ExoScrollBar,
    BAR_FOCUS_RING_OFFSET, Btn, CAPTION_BUTTON_GAP, CAPTION_BUTTON_HEIGHT, CAPTION_BUTTON_WIDTH, CAPTION_GLYPH,
    EmptyState, FG, Ground, HOVER_MARK_W_ICON, IconBtn, MOTION_FAST, Material, PRIMARY_FG, RADIUS_PILL, SPACE_4,
    SPACE_8, SPACE_12, SearchField, SelectableRow, TOP_BAR_CAPSULE_GAP, TOP_BAR_H, TOP_BAR_X, TRANSPARENT,
    bad, bar_capsule, fg_secondary, fg_tertiary, focus_rings_at, hover_mark_anim, hover_mark_in, material,
    pressed_ink, type_caption, type_detail,
    window_glyph_ink,
};
use rune::{Color, Cursor, Cx, El, Phase, ScrollSpec, Tx, col, el, oklch, row, text};

use crate::keys::Shortcut;
use crate::model::{MenuKind, Pick, State, Tab};

const SIDEBAR_W: f32 = 260.0;
const FOLDED_W: f32 = 52.0;
const TAB_GAP: f32 = 2.0;
const PIN_SIZE: (f32, f32) = (58.0, 40.0);
const PIN_COLUMNS: usize = 4;
const FOLDED_SIZE: (f32, f32) = (40.0, 36.0);
#[cfg(test)]
const ROW_STEP: f32 = exo_kit::ROW_DENSE_H + TAB_GAP;

/// Same as SelectableRow::dense, including the minimum at small scales.
fn tab_height() -> f32 { exo_kit::scaled(exo_kit::ROW_DENSE_H).max(exo_kit::ROW_DENSE_H) }

pub fn space_ink(hue: f32) -> Color { oklch(0.80, 0.12, hue) }

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    exo_kit::glass::begin_frame();
    exo_kit::glass::follow_system(cx.system_increased_contrast());
    let system = cx.system_reduced_motion();
    s.system_reduced_motion.set(system);
    cx.reduced_motion(system || s.settings.reduce_motion);
    exo_kit::set_motion_reduced(cx.is_reduced_motion());
    let _scale = exo_kit::TextScaleScope::enter(s.settings.clamped_ui_scale());
    // A disappearing parent can keep all of its descendants visible,
    // including an exit that had already started. Give each privacy
    // context its own window and never carry an outgoing scene across.
    let root = window(s, cx);
    if s.may_name(true) { root.key("private-window").transition(rune::Transition::none()) }
    else { root.transition(rune::Transition::none()) }
}

fn window(s: &State, cx: &mut Cx<State>) -> El {
    // A video in full screen fills the window alone, even from one half of a split.
    if s.page_fullscreen {
        let owner = s.fullscreen_page.and_then(|p| s.space().tabs.iter().find(|t| t.page == Some(p)));
        let page = match owner { Some(t) if s.panel.is_none() => page_frame(s, t, None), _ => page_area(s) };
        let root = el().w_full().h_full().fill(Color::BLACK).child(page);
        return if s.palette_open() { root.child(crate::palette::layer(s, cx.window_size())) } else { root }
    }
    let page = page_area(s);
    let maximized = cx.is_maximized();
    let caption_w = cx.chrome_insets().trailing;
    // Quiet keeps the same tree with the chrome's places left empty, so the page's window isn't
    // remounted (and keeps the keyboard) when Quiet comes and goes.
    let quiet = s.quiet_now();
    // A restored window keeps a sliver of its own at the edges in Quiet, where it is resized.
    let edge = if !quiet { SPACE_8 } else if maximized || s.full_screen { 0.0 } else { 4.0 };
    // A flown-out column lies over the page; its place in the row keeps the rail's width.
    let side = if quiet { el().key("side-away") } else if s.fly.is_some() { el().key("side-fly").w(FOLDED_W - SPACE_8).h_full() }
        else if s.folded { folded(s) } else { sidebar(s, cx.window_size().0) };
    let body = row().w_full().grow(1.0).min_h(0.0).px(edge).pb(edge).pt(if quiet { edge } else { 0.0 })
        .gap(if quiet { 0.0 } else { SPACE_8 }).child(side).child(page);
    let ambient = if s.settings.ambient_glow && !quiet && s.panel.is_none() {
        s.active_tab().and_then(|t| t.ambient.as_ref().map(|px| (t.key, px)))
    } else { None };
    let top_ground = if s.intro.covers() {
        Ground::Void
    } else {
        Ground::Art
    };
    // The confirmation sits next to the live page, even in Quiet. A
    // screenshot taken before the next compositor frame could show the
    // element the user just hid.
    let bar = if quiet && s.hide_prompt().is_none() { el().key("bar-away") } else { top_bar(s, maximized, caption_w, top_ground) };
    let mut root = el().w_full().h_full().fill(exo_kit::BG)
        .on_layout(|s: &mut State, r: [f32; 4]| if (s.win_h - r[3]).abs() > 0.5 { s.win_h = r[3] });
    // The page's colour carries into the window around it, as art does behind Exo Launcher's pages.
    if let Some((key, px)) = ambient {
        root = root.child(exo_kit::Ambient::new(format!("page-{key}"), Some(px))
            .layer(exo_kit::AmbientLayer::Haze).darken(0.72).left_shade(0.0).top_shade(0.16).bottom_shade(0.32)
            .build(s.win_h.max(1.0)));
    }
    if !s.intro.covers() {
        root = root.child(exo_kit::glass::frame_capture());
    }
    root = root.child(col().key("window").w_full().h_full().child(bar).child(body));
    if quiet && s.peek.is_some() { root = root.child(quiet_chrome(s, maximized, caption_w)); }
    else if s.fly.is_some() { root = root.child(fly_column(s)); }
    if let Some(panel) = s.panel { root = root.child(crate::panels::overlay(s, panel, cx.window_size())); }
    root = root.children(exo_kit::glass::switch_marker::<State>());
    if s.menu_ready() { root = root.children(crate::menus::layers(s, cx.window_size())); }
    if let Some(preview) = crate::preview::layer(s, cx.window_size()) { root = root.child(preview); }
    if let Some(intro) = crate::intro::overlay(s, cx.window_size()) { root = root.child(intro); }
    root
}

/// How far from the window's left edge Quiet's column reaches, pointer slack included.
pub fn column_reach(s: &State) -> f32 {
    SPACE_8 + if s.full_column() { SIDEBAR_W } else { FOLDED_W - SPACE_8 } + SPACE_8 * 2.0 + 24.0
}

/// Spring slide transition for floating chrome (Quiet bar/column, folded fly-out).
/// Private contexts and reduced motion cut cleanly so private titles never fade across scenes.
fn chrome_slide_transition(dx: f32, dy: f32, private: bool) -> rune::Transition {
    use rune::{SpringPair, Transition};
    if private { return Transition::none() }
    if exo_kit::motion_reduced() {
        return Transition::opacity().springs(SpringPair::new(exo_kit::MOTION_REDUCED, exo_kit::MOTION_REDUCED));
    }
    Transition::asymmetric(
        Transition::offset(dx, dy).combined(Transition::opacity()),
        Transition::offset(dx * 0.75, dy * 0.75).combined(Transition::opacity()),
    ).springs(SpringPair::new(exo_kit::MOTION_IN, exo_kit::MOTION_OUT))
}

/// Active tab / pin / folded tile white line transition.
fn active_line_transition() -> rune::Transition {
    use rune::{SpringPair, Transition};
    if exo_kit::motion_reduced() { return Transition::none() }
    Transition::opacity().springs(SpringPair::new(exo_kit::MOTION_FAST, exo_kit::MOTION_FAST))
}

/// Quiet's chrome, back over a picture of the page when the pointer touches the left or top
/// edge: Liquid Glass top bar capsules over a soft top shade, and an AMOLED black floating column
/// (never nesting glass inside glass).
fn quiet_chrome(s: &State, maximized: bool, caption_w: f32) -> El {
    let private = s.may_name(true);
    let bar = el().w_full().h(TOP_BAR_H)
        .linear_gradient(std::f32::consts::PI, [(0.0, exo_kit::BG.alpha(0.56)), (1.0, exo_kit::BG.alpha(0.0))])
        .child(top_bar(s, maximized, caption_w, Ground::Art));
    let mut body = row().w_full().grow(1.0).min_h(0.0).px(SPACE_8).pb(SPACE_8);
    if s.peek.as_ref().is_some_and(|p| p.column) || s.fly.is_some() {
        let side = if s.full_column() { sidebar_inner(s, true, SIDEBAR_W) } else { folded(s) };
        let column = material(
            col().key("quiet-column").h_full().padding(SPACE_8).continuous_corners().child(side),
            Material::Dialog,
            Ground::Art,
        );
        body = body.child(column.transition(chrome_slide_transition(-12.0, 0.0, private)));
    }
    col().key("quiet-chrome").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(bar.transition(chrome_slide_transition(0.0, -8.0, private)))
        .child(body.child(el().key("quiet-away").grow(1.0).h_full().hit()
            .on_press(|s: &mut State| { s.cancel_picker(); s.end_fly(); s.end_peek() })))
}

fn fly_column(s: &State) -> El {
    let private = s.may_name(true);
    let column = material(
        col().key("fly-column").h_full().px(SPACE_8).py(SPACE_8).continuous_corners().child(sidebar_inner(s, true, SIDEBAR_W)),
        Material::Dialog,
        Ground::Art,
    )
    .transition(chrome_slide_transition(-12.0, 0.0, private));
    col().key("fly").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(el().w_full().h(TOP_BAR_H))
        .child(row().w_full().grow(1.0).min_h(0.0).px(SPACE_8).pb(SPACE_8).child(column)
            .child(el().key("fly-away").grow(1.0).h_full().hit().on_press(|s: &mut State| s.end_fly())))
}

/// A button in a top bar capsule, as Exo Launcher's: a glyph, a short mark under it on hover.
fn bar_button(key: &'static str, label: &str, icon: El) -> El {
    bar_button_state(key, label, icon, true)
}

fn bar_button_state(key: &'static str, label: &str, icon: El, enabled: bool) -> El {
    let (enter, exit) = hover_mark_anim();
    let mut btn = el().key(key).role("button").label(label.to_string()).size(CAPTION_BUTTON_WIDTH, CAPTION_BUTTON_HEIGHT)
        .center().radius(RADIUS_PILL).fill(TRANSPARENT).motion(MOTION_FAST)
        .child(icon)
        .help(label.to_string());
    if enabled {
        btn = btn.focusable(true).hit().cursor(Cursor::Pointer)
            .hover(TRANSPARENT).press(TRANSPARENT)
            .hover_motion(enter, exit).press_motion(enter, exit)
            .hover_group_pointer().press_color(pressed_ink())
            .child(hover_mark_in(HOVER_MARK_W_ICON, 2.0, FG));
    } else {
        btn = btn.disabled(true);
    }
    focus_rings_at(btn, RADIUS_PILL, BAR_FOCUS_RING_OFFSET)
}

/// The menu button; an update waiting a day or more puts a small dot on it.
fn menu_button() -> El {
    let nudge = crate::update::nudges(crate::model::now_unix());
    let more = exo_kit::icon_more_horiz(16.0, ink(true));
    let icon = if nudge {
        el().size(16.0, 16.0).center().child(more)
            .child(exo_kit::status_dot_color(FG, 5.0, None).pin(None, Some(-1.0), Some(-2.0), None).inert().a11y_hidden())
    } else { more };
    bar_button("main-menu", if nudge { "Menu: an update is ready" } else { "Menu" }, icon)
        .on_press(|s: &mut State| s.open_menu(MenuKind::Main, None))
}

fn ink(enabled: bool) -> Color { if enabled { window_glyph_ink() } else { fg_tertiary() } }

fn top_bar(s: &State, maximized: bool, caption_w: f32, ground: Ground) -> El {
    let tab = s.active_tab();
    let (can_back, can_fwd, loading, can_reload) = (
        tab.is_some_and(|t| t.can_back),
        tab.is_some_and(|t| t.can_forward),
        tab.is_some_and(|t| t.loading),
        tab.is_some_and(|t| !t.is_blank() && t.page.is_some()),
    );
    let bar_only = s.peek.as_ref().is_some_and(|p| !p.column);
    let keys = &s.settings.shortcuts;
    let fold = if bar_only { "Show tabs".into() } else {
        keys.help(if s.folded { "Expand the column" } else { "Fold the column" }, Shortcut::FoldSidebar)
    };
    let mut back_btn = bar_button_state("back", &keys.help("Back", Shortcut::Back), exo_kit::icon_chevron_left(16.0, ink(can_back)), can_back);
    if can_back { back_btn = back_btn.on_press(|s: &mut State| s.with_page(|e, t| e.back(t))); }
    let mut fwd_btn = bar_button_state("forward", &keys.help("Forward", Shortcut::Forward), exo_kit::icon_chevron_right(16.0, ink(can_fwd)), can_fwd);
    if can_fwd { fwd_btn = fwd_btn.on_press(|s: &mut State| s.with_page(|e, t| e.forward(t))); }
    let mut reload_btn = bar_button_state("reload",
        &if loading { "Stop".into() } else { keys.help("Reload", Shortcut::Reload) },
        if loading { exo_kit::icon_close(16.0, ink(true)) } else { exo_kit::icon_refresh(16.0, ink(can_reload)) },
        loading || can_reload);
    if loading || can_reload {
        reload_btn = reload_btn.on_press(|s: &mut State| {
            let loading = s.active_tab().is_some_and(|t| t.loading);
            s.with_page(|e, t| if loading { e.stop(t) } else { e.reload(t) })
        });
    }
    let nav = bar_capsule("nav-capsule", ground).gap(CAPTION_BUTTON_GAP)
        .child(bar_button("fold", &fold, exo_kit::icon_list(16.0, ink(true)))
            .on_press(|s: &mut State| {
                if s.peek.as_ref().is_some_and(|p| !p.column) { s.start_peek(); }
                else { s.folded = !s.folded; s.touch(); }
            }))
        .child(back_btn)
        .child(fwd_btn)
        .child(reload_btn);
    let title = match s.panel {
        Some(panel) => panel.title().to_string(),
        None => tab.filter(|t| !t.is_blank()).map(|t| t.label()).unwrap_or_default(),
    };
    let mut middle = row().min_w(0.0).h_full().gap(SPACE_8).center_y().justify_center().window_drag();
    if tab.is_some_and(|t| t.private) {
        middle = middle.child(row().h(22.0).px(SPACE_8).gap(SPACE_4).radius(RADIUS_PILL).center_y().fill(exo_kit::hover_fill())
            .child(exo_kit::icon_lock(12.0, FG))
            .child(text("Private").font(type_caption()).color(FG)));
    }
    // The island: what is happening now floats here on its own capsules, as on Exo Launcher's
    // top bar. A notice stands in for the title while it lasts.
    middle = match (hide_pill(s, ground), &s.notice) {
        (Some(pill), _) => middle.child(pill),
        (_, Some((line, _))) => middle.child(notice_pill(line.clone(), ground)),
        (_, None) if !title.is_empty() => middle.child(text(title).font(exo_kit::type_body()).color(fg_secondary()).truncate().max_w(560.0)),
        (_, None) => middle,
    };
    if let Some(pill) = pair_pill(s, ground) { middle = middle.child(pill); }
    if let Some(pill) = agent_pill(s, ground) { middle = middle.child(pill); }
    if let Some(pill) = download_pill(s, ground) { middle = middle.child(pill); }
    if let Some(pill) = sound_pill(s, ground) { middle = middle.child(pill); }

    let mut tools = bar_capsule("tools-capsule", ground).gap(CAPTION_BUTTON_GAP);
    if s.split_tab().is_some() {
        tools = tools
            .child(bar_button("swap-split", "Swap split panes", exo_kit::icon_shuffle(16.0, ink(true))).on_press(|s: &mut State| s.swap_split()))
            .child(bar_button("unsplit", "End split view", exo_kit::icon_app_window(16.0, ink(true))).on_press(|s: &mut State| s.unsplit()));
    }
    if tab.is_some_and(|t| !t.is_blank() && !t.private) {
        let marked = s.is_bookmarked();
        tools = tools.child(bar_button("bookmark", &keys.help(if marked { "Remove bookmark" } else { "Bookmark" }, Shortcut::Bookmark),
            if marked { exo_kit::icon_bookmark_filled(16.0, FG) } else { exo_kit::icon_bookmark(16.0, ink(true)) })
            .on_press(|s: &mut State| s.toggle_bookmark()));
    }
    tools = tools.child(menu_button());

    // Where Rune draws the window's own buttons, the capsule only sits under them.
    let window = if caption_w > 0.0 {
        bar_capsule("titlebar-window", ground).inert().a11y_hidden()
            .child(el().size((caption_w - exo_kit::CAPTION_TRAILING_INSET).max(0.0), CAPTION_BUTTON_HEIGHT))
    } else { bar_capsule("titlebar-window", ground).gap(CAPTION_BUTTON_GAP)
        .child(bar_button("win-min", "Minimize", exo_kit::icon_minimize(CAPTION_GLYPH, window_glyph_ink()))
            .on_press(|_: &mut State, tx: &mut Tx| tx.minimize()))
        // In full screen (F11) it leaves full screen.
        .child(bar_button("win-max", &if s.full_screen { keys.help("Exit full screen", Shortcut::FullScreen) } else if maximized { "Restore".into() } else { "Maximize".into() },
            if maximized || s.full_screen { exo_kit::icon_win_restore(CAPTION_GLYPH, window_glyph_ink()) } else { exo_kit::icon_win_maximize(CAPTION_GLYPH, window_glyph_ink()) })
            .on_press(|s: &mut State, tx: &mut Tx| if s.full_screen { s.full_screen = false; tx.set_full_screen(false) } else { tx.toggle_maximized() }))
        .child(close_button()) };

    // The two sides take equal shares of the room left, so the middle sits on the window's centre
    // (not between capsules of different widths) until a long title needs more.
    let left = row().key("top-left").grow(1.0).h_full().center_y().window_drag().child(nav);
    let right = row().key("top-right").grow(1.0).h_full().gap(TOP_BAR_CAPSULE_GAP).center_y().justify_end().window_drag()
        .child(tools).child(window);
    row().key("top-bar").w_full().h(TOP_BAR_H).px(TOP_BAR_X).gap(TOP_BAR_CAPSULE_GAP).center_y().window_drag()
        .child(left).child(middle).child(right)
}

/// Sleek 2px monochrome loading sweep pinned to the top edge of a loading page pane:
/// visible in normal, split, folded, and peek modes with zero WebView2 resize or layout shift.
fn page_loading_bar(key: u64, private: bool) -> El {
    const LOAD_SWEEP: rune::LoopSpec = rune::LoopSpec::slide(1.15, [-1.0, 0.0], [3.6, 0.0]).fps(120.0);
    let track = el().key(format!("page-loading-bar-{key}")).h(2.0).radius(1.0).clip_rounded(1.0)
        .fill(exo_kit::track_fill())
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .inert().a11y_hidden();
    let track = if private || exo_kit::motion_reduced() {
        track.transition(rune::Transition::none())
    } else {
        track.transition(active_line_transition())
    };
    let segment = el().w_frac(0.28).h_full().radius(1.0).fill(FG.alpha(0.85));
    if exo_kit::motion_reduced() {
        track.center().child(segment)
    } else {
        track.child(segment.key(format!("page-loading-sweep-{key}")).looping(LOAD_SWEEP))
    }
}

fn island_transition() -> rune::Transition {
    use rune::{SpringPair, Transition};
    if exo_kit::motion_reduced() {
        return Transition::opacity().springs(SpringPair::new(exo_kit::MOTION_REDUCED, exo_kit::MOTION_REDUCED));
    }
    Transition::asymmetric(
        Transition::offset(0.0, -8.0).combined(Transition::scale(0.96)),
        Transition::offset(0.0, -6.0).combined(Transition::scale(0.98)),
    ).springs(SpringPair::new(exo_kit::MOTION_IN, exo_kit::MOTION_OUT))
}

fn island_pill(key: impl rune::IntoMemoKey, label: String, ground: Ground) -> El {
    let pill = bar_capsule(key, ground).pl(SPACE_12).pr(SPACE_12).gap(SPACE_8).min_w(0.0)
        .role("button").label(label).focusable(true).hit().cursor(Cursor::Pointer)
        .motion(MOTION_FAST)
        .hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill())
        .transition(island_transition());
    if exo_kit::motion_reduced() { pill } else { pill.press_scale(exo_kit::PRESS_SCALE) }
}

/// What just happened, in place of the title; pressing it puts it away.
fn notice_pill(line: String, ground: Ground) -> El {
    island_pill("island-notice", line.clone(), ground)
        .child(el().size(6.0, 6.0).radius(RADIUS_PILL).fill(FG))
        .child(text(line).font(type_detail()).color(FG).truncate().max_w(480.0))
        .help("Dismiss")
        .on_press(|s: &mut State| { s.notice = None; s.touch() })
}

/// Downloads coming in: the file (or how many) and a ring filling as it arrives; opens Downloads.
/// A verified completion stays a moment as Done and reveals its file in Explorer.
fn download_pill(s: &State, ground: Ground) -> Option<El> {
    use exo_webview::DownloadState;
    let mut live_count = 0usize;
    let mut single_live = None;
    let (mut got, mut of, mut all_known, mut any_private) = (0i64, 0i64, true, false);
    for d in s.downloads.iter().filter(|d| d.done.is_none()) {
        live_count += 1;
        if live_count == 1 { single_live = Some(d); }
        got += d.received;
        of += d.total.max(0);
        if d.total <= 0 { all_known = false; }
        if d.private { any_private = true; }
    }
    if live_count == 0 {
        // The one that ended last.
        let d = s.recent_download()?;
        let done = matches!(d.done, Some(DownloadState::Completed));
        let id = d.id;
        let named = s.may_name(d.private);
        let name = if named { d.name() } else { "Private download".to_string() };
        // A press on a masked name or a running transfer must never reveal a file.
        let open = done && named && d.file_id.is_some();
        let key = format!("island-download-{}-{open}", d.id.0);
        let pill = island_pill(key, format!("{name} {}", download_status(d)), ground)
            .child(if done { exo_kit::icon_check(14.0, FG) } else { exo_kit::icon_close(14.0, fg_secondary()) })
            .child(text(name).font(type_detail()).color(FG).truncate().max_w(200.0))
            .child(text(download_status(d)).font(type_detail()).color(fg_secondary()).truncate().max_w(200.0));
        // Never animate a private name out over a regular page.
        let pill = if d.private { pill.transition(rune::Transition::none()) } else { pill };
        return Some(if open {
            pill.help("Show in folder").on_press(move |s: &mut State| s.reveal_recent_download(id))
        } else {
            pill.help(s.settings.shortcuts.help("Downloads", Shortcut::Downloads)).on_press(|s: &mut State| s.open_panel(crate::model::Panel::Downloads))
        });
    }
    let known = all_known && of > 0;
    let fraction = if known { got as f32 / of as f32 } else { 0.0 };
    let (name, status) = if live_count == 1 && let Some(first) = single_live {
        (if s.may_name(first.private) { first.name() } else { "Private download".to_string() }, download_status(first))
    } else {
        (format!("{live_count} downloads"), if known { format!("{}%", (got * 100 / of).clamp(0, 100)) } else { String::new() })
    };
    let mut pill = island_pill("island-download", format!("{name} {status}"), ground)
        .child(exo_kit::progress_ring(14.0, fraction, FG, exo_kit::track_fill()))
        .child(text(name).font(type_detail()).color(FG).truncate().max_w(200.0));
    if !status.is_empty() { pill = pill.child(text(status).font(type_detail()).color(fg_secondary()).truncate()); }
    if any_private { pill = pill.transition(rune::Transition::none()); }
    Some(pill.help(s.settings.shortcuts.help("Downloads", Shortcut::Downloads)).on_press(|s: &mut State| s.open_panel(crate::model::Panel::Downloads)))
}

fn hide_pill(s: &State, ground: Ground) -> Option<El> {
    let (site, ticket) = s.hide_prompt()?;
    let label = format!("Keep hidden on {site}?");
    let button = |key: &str, label: &str, save: bool| {
        let ticket = ticket.to_owned();
        let ink = if save { PRIMARY_FG } else { FG };
        focus_rings_at(
            el().key(key.to_owned()).h(24.0).px(10.0).radius(RADIUS_PILL).center()
                .role("button").label(label.to_owned()).focusable(true).hit().cursor(Cursor::Pointer)
                .motion(MOTION_FAST)
                .fill(if save { FG } else { exo_kit::TRANSPARENT })
                .hover(if save { FG.alpha(0.88) } else { exo_kit::hover_fill() })
                .press(if save { FG.alpha(0.76) } else { exo_kit::pressed_fill() })
                .child(text(label.to_owned()).font(type_detail()).color(ink))
                .on_press(move |s: &mut State| s.answer_hide(&ticket, save)),
            RADIUS_PILL, BAR_FOCUS_RING_OFFSET)
    };
    Some(bar_capsule("island-hide", ground).pl(SPACE_12).pr(SPACE_4).gap(SPACE_8).min_w(0.0)
        .role("group").label(label.clone()).transition(island_transition())
        .child(exo_kit::icon_eye_off(14.0, FG))
        .child(text(label.clone()).font(type_detail()).color(FG).truncate().max_w(320.0).help(label))
        .child(button("hide-undo", "Undo", false))
        .child(button("hide-save", "Save", true)))
}

/// An agent asking to be let in: its name, Allow and Block. Nothing else waits on it.
fn pair_pill(s: &State, ground: Ground) -> Option<El> {
    let ask = s.agents.asks.first()?;
    let ticket = ask.ticket;
    let name = &ask.name;
    let replacing = s.paired_agents().iter().any(|p| p.name == *name);
    let question = if replacing { "Replace signed-in access?" } else { "Use signed-in sites?" };
    let button = |label: &str, allow| focus_rings_at(
        el().key(format!("pair-{ticket}-{allow}")).h(24.0).px(SPACE_8)
            .radius(RADIUS_PILL).center().hit().cursor(Cursor::Pointer).focusable(true)
            .motion(MOTION_FAST)
            .hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill()).role("button").label(format!("{label} {name}"))
            .child(text(label.to_string()).font(type_detail()).color(FG))
            .on_press(move |s: &mut State| s.answer_pair(ticket, allow)),
        RADIUS_PILL, BAR_FOCUS_RING_OFFSET);
    let detail = if replacing {
        format!("Replace {name}’s access? Its current runs will stop and its pages will close.")
    } else {
        format!("{name} can open its own pages signed in as you. Revoke access in Settings › Agents.")
    };
    Some(bar_capsule(format!("island-pair-{ticket}"), ground).pl(SPACE_12).pr(SPACE_4).gap(SPACE_8).min_w(0.0)
        .role("group").label(detail.clone()).transition(island_transition())
        .child(exo_kit::icon_sparkles(14.0, FG))
        .child(text(name.clone()).font(type_detail()).color(FG).truncate().max_w(200.0).help(detail))
        .child(text(question).font(type_detail()).color(fg_secondary()))
        .child(button(if replacing { "Replace" } else { "Allow" }, true).fill(exo_kit::hover_fill()))
        .child(button("Block", false)))
}

/// An agent working now: who, on which site, and Stop.
fn agent_pill(s: &State, ground: Ground) -> Option<El> {
    let (who, host, runs) = s.agent_run_label()?;
    let line = if host.is_empty() { who.clone() } else { format!("{who} · {host}") };
    let line = if runs > 1 { format!("{line} +{}", runs - 1) } else { line };
    let stop_label = if runs > 1 { "Stop all" } else { "Stop" };
    let stop = focus_rings_at(
        el().key("island-agent-stop").size(22.0, 22.0).radius(RADIUS_PILL).center().hit().cursor(Cursor::Pointer)
            .motion(MOTION_FAST).hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill())
            .role("button").label(stop_label).focusable(true)
            .child(el().size(8.0, 8.0).radius(2.0).fill(FG))
            .help(format!("{stop_label} (Ctrl+Shift+X)"))
            .on_press(|s: &mut State| s.stop_agent_runs()),
        RADIUS_PILL, BAR_FOCUS_RING_OFFSET);
    Some(island_pill("island-agent", format!("{line} is working"), ground).pr(SPACE_4)
        .child(exo_kit::spinner("island-agent-spin", 14.0, FG))
        .child(text(line).font(type_detail()).color(FG).truncate().max_w(240.0))
        .child(stop)
        .help("Watch it work")
        .on_press(State::open_agent_watch))
}
/// Sound from a tab you aren't looking at: its icon and name take you there; the speaker mutes it.
fn sound_pill(s: &State, ground: Ground) -> Option<El> {
    let tab = s.heard_elsewhere()?;
    let key = tab.key;
    // A private tab's site isn't shown outside private browsing.
    let named = s.may_name(tab.private);
    let label = s.column_label(tab);
    let mute = el().key("island-mute").size(22.0, 22.0).radius(RADIUS_PILL).center().hit().cursor(Cursor::Pointer)
        .motion(MOTION_FAST).hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill())
        .role("button").label(if tab.muted { "Unmute" } else { "Mute" })
        .child(if tab.muted { exo_kit::icon_volume_off(14.0, FG) } else { exo_kit::icon_volume(14.0, FG) })
        .help(if tab.muted { "Unmute" } else { "Mute" })
        .on_press(move |s: &mut State| s.toggle_mute_tab(key));
    Some(island_pill("island-sound", format!("Playing: {label}"), ground).pr(SPACE_4)
        .child(if named { favicon(tab, 16.0, false) } else { el().size(16.0, 16.0).center().child(exo_kit::icon_lock(13.0, FG)) })
        .child(text(label).font(type_detail()).color(FG).truncate().max_w(200.0))
        .child(mute)
        .help("Go to this tab")
        .on_press(move |s: &mut State, tx: &mut Tx| s.tab_action(tx, |s| s.show_tab(key))))
}

/// The close button turns red under the pointer, as Exo Launcher's does.
fn close_button() -> El {
    let (enter, exit) = hover_mark_anim();
    focus_rings_at(
        el().key("win-close").role("button").label("Close").focusable(true).hit().cursor(Cursor::Pointer)
            .size(CAPTION_BUTTON_WIDTH, CAPTION_BUTTON_HEIGHT).center().radius(RADIUS_PILL)
            .fill(TRANSPARENT).hover(TRANSPARENT).press(TRANSPARENT)
            .hover_motion(enter, exit).press_motion(enter, exit).motion(MOTION_FAST)
            .hover_group_pointer().press_color(bad().alpha(exo_kit::PRESSED_ALPHA))
            .on_press(|_: &mut State, tx: &mut Tx| tx.close_window())
            .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().group_opacity(1.0, 0.0)
                .child(exo_kit::icon_close(CAPTION_GLYPH, window_glyph_ink())))
            .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().group_opacity(0.0, 1.0)
                .child(exo_kit::icon_close(CAPTION_GLYPH, bad())))
            .child(hover_mark_in(HOVER_MARK_W_ICON, 2.0, bad())),
        RADIUS_PILL, BAR_FOCUS_RING_OFFSET)
}

fn page_area(s: &State) -> El {
    let Some(active) = s.active_tab() else { return el().grow(1.0).h_full() };
    let Some(other) = s.split_tab() else { return page_frame(s, active, None) };
    // The pair keeps its order in the column (unless swapped); the focused pane is underlined.
    let sp = s.space();
    let (first, second) = if sp.index_of(active.key) < sp.index_of(other.key) { (active, other) } else { (other, active) };
    let (a, b) = if sp.split_swapped { (second, first) } else { (first, second) };
    let ratio = sp.split_ratio.clamp(0.2, 0.8);
    row().key("split-area").grow(1.0).h_full()
        .on_layout(|s: &mut State, r: [f32; 4]| if (s.page_area_w - r[2]).abs() > 0.5 { s.page_area_w = r[2] })
        .child(page_frame(s, a, Some(ratio)))
        .child(split_divider(s))
        .child(page_frame(s, b, Some(1.0 - ratio)))
}

fn split_divider(s: &State) -> El {
    let dragging = s.split_drag_start.is_some();
    let grip = el().key("split-grip").w(if dragging { 3.0 } else { 2.0 }).h(36.0).radius(1.5)
        .motion(MOTION_FAST)
        .fill(if dragging { FG } else { FG.alpha(0.22) });
    el().key("split-divider").w(SPACE_8).h_full().center().hit().cursor(Cursor::ResizeColumn)
        .motion(MOTION_FAST)
        .hover(FG.alpha(0.06))
        .press(FG.alpha(0.10))
        .child(grip)
        .help("Drag to resize · Double-click to reset")
        .on_drag(|s: &mut State, d: &mut rune::Drag, _: &mut Tx| match d.phase {
            Phase::Down => { s.split_drag_start = Some(s.space().split_ratio); }
            Phase::Move => {
                if let Some(start) = s.split_drag_start {
                    let width = (s.page_area_w - SPACE_8).max(200.0);
                    s.set_split_ratio(start + d.dx / width);
                }
            }
            Phase::Up => {
                if d.cancelled && let Some(start) = s.split_drag_start {
                    s.set_split_ratio(start);
                }
                s.split_drag_start = None;
            }
        })
        .on_double_press(|s: &mut State| s.set_split_ratio(0.5))
}

fn page_frame(s: &State, tab: &Tab, split_grow: Option<f32>) -> El {
    // Square: a page is a window of its own and can't be clipped to a rounded corner.
    let frame = el().grow(1.0).h_full();
    let key = tab.key;
    let body = match &tab.failed {
        Some(e) => frame.fill(exo_kit::raised()).center().child(
            EmptyState::new("This page couldn't open.", e.clone()).error(true)
                .action(Btn::quiet("retry", "Try again").icon(exo_kit::icon_refresh(16.0, FG)).on_press(move |s: &mut State| s.retry(key)))
                .build()),
        None if tab.is_blank() => {
            let start = crate::start::page(s, tab);
            // A direct file navigation has no document to show. WebView2 still needs a
            // visible host for its native Keep/Delete popup while the download is pending.
            if !s.pages_covered && s.panel.is_none()
                && let Some(page) = tab.page
                && s.engine_for(tab.private).is_some_and(|e| e.has_native_download(page))
            {
                start.child(el().w(1.0).h(1.0).pin(None, Some(0.0), Some(0.0), None)
                    .native_view(tab.native_view()))
            } else { start }
        }
        // One element either way, so nothing mounts or fades when a menu covers the page: the
        // latest picture lies under the page's window, which steps aside while covered.
        None => {
            let mut page = frame.key(format!("page-{key}")).fill(exo_kit::BG);
            if let Some((_, shot)) = s.shots.get(&key) { page = page.pixels(shot); }
            page = if s.pages_covered || s.panel.is_some() { page } else { page.native_view(tab.native_view()) };
            if tab.loading && !s.page_fullscreen {
                page = page.child(page_loading_bar(key, s.may_name(true)));
            }
            page
        }
    };
    let Some(grow) = split_grow else { return body };
    let focused = s.active_tab().is_some_and(|a| a.key == key);
    // From no width of its own, so the two halves follow `split_ratio` cleanly (the bar across the
    // top would otherwise make each want all of it).
    col().w(0.0).grow(grow).h_full().gap(SPACE_4)
        .child(el().key(format!("split-bar-{key}")).w_full().h(3.0).radius(1.5).hit().cursor(Cursor::Pointer)
            .motion(MOTION_FAST)
            .fill(if focused { FG } else { exo_kit::hairline() })
            .hover(if focused { FG } else { FG.alpha(0.55) })
            .help(if focused { "Active pane" } else { "Switch to this pane" })
            .on_press(tab_press(key, State::select)))
        // The page takes the height left under the bar (its own full height would run past the
        // window's bottom edge by the bar's).
        .child(col().w_full().grow(1.0).min_h(0.0).child(body))
}

/// The first letter of a site on a small tile, until its icon arrives.
fn letter_tile(site: &str, size: f32, selected: bool) -> El {
    let letter = site.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
    el().size(size, size).radius(size * 0.28).center()
        .fill(if selected { PRIMARY_FG.alpha(0.10) } else { exo_kit::placeholder_fill() })
        .child(text(letter).font(type_caption()).color(if selected { PRIMARY_FG } else { FG }))
}

pub(crate) fn favicon(tab: &Tab, size: f32, selected: bool) -> El {
    match tab.favicon(selected) {
        Some(px) => el().size(size, size).radius(size * 0.22).pixels(px),
        None if tab.private => el().size(size, size).center().child(exo_kit::icon_lock(size * 0.85, if selected { PRIMARY_FG } else { fg_secondary() })),
        None if tab.is_blank() => el().size(size, size).center().child(exo_kit::icon_search(size * 0.85, if selected { PRIMARY_FG } else { fg_secondary() })),
        None => letter_tile(&crate::urls::display(&tab.url), size, selected),
    }
}

/// Keep the active row reachable after selecting a tab from the keyboard, moving
/// a pin, opening the column, or bringing a space with many tabs to the front.
/// A wheel gesture can then scroll freely until the next change.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SidebarSelection {
    tab: u64,
    space: u64,
    pin: bool,
    folded: bool,
}

pub fn reveal_selected(s: &mut State, tx: &mut Tx) {
    if s.page_fullscreen || (s.quiet_now() && !s.peek.as_ref().is_some_and(|p| p.column) && s.fly.is_none()) {
        s.sidebar_selection = None;
        return;
    }
    let Some(t) = s.active_tab() else { return };
    let folded = !s.full_column();
    let target = SidebarSelection {
        tab: t.key, space: s.space().id, pin: t.pinned && !folded, folded,
    };
    if s.sidebar_selection != Some(target) && s.dragging.is_none() {
        let prefix = if target.pin { "pin" } else { "tab" };
        tx.scroll_into_view_in("tab-scroll", format!("{prefix}-{}", target.tab));
        tx.scroll_into_view(format!("space-{}", target.space));
        s.sidebar_selection = Some(target);
    }
}

fn tab_scroll() -> El {
    col().key("tab-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec::default())
        .on_layout_tx(|s: &mut State, _, tx| {
            // Layout knows the space left after a resize or suggestions opening.
            s.sidebar_selection = None;
            reveal_selected(s, tx);
        })
}

fn tab_type(active: bool) -> rune::TextStyle {
    rune::TextStyle {
        size: exo_kit::scaled(16.0), weight: if active { 550.0 } else { 420.0 },
        ..exo_kit::type_row_title()
    }
}

fn sidebar(s: &State, window_width: f32) -> El {
    let width = (window_width * 0.32).round().clamp(192.0, SIDEBAR_W);
    sidebar_inner(s, false, width)
}

fn sidebar_inner(s: &State, floating: bool, width: f32) -> El {
    let style = rune::TextStyle { weight: 420.0, ..exo_kit::type_row_title() };
    let origin = s.address_origin();
    let summary = origin.as_deref().and_then(|origin| {
        let (scheme, authority) = origin.split_once("://")?;
        // Never truncate away the domain suffix, port or HTTP warning.
        let mut value = row().center_y();
        if scheme == "http" { value = value.child(text("http://").font(style).color(FG)); }
        Some(value.child(text(authority.to_owned()).font(style).color(FG).grow(1.0).min_w(0.0).truncate_head()))
    });
    let prompt = ["Search or enter an address", "Search or browse"].into_iter()
        .find(|hint| rune::text::advance(hint, style) + 54.0 <= width)
        .unwrap_or("Address");
    let field = SearchField::new("address", &s.address, "Address")
        .placeholder(prompt).hint_while_focused().clear_label("Clear address")
        .input_style(style);
    let field = if floating { field.ground(Ground::Glass) } else { field.glass() };
    let mut address = field
        .on_edit_with_summary(summary,
            |s: &mut State| { s.editing_address = true; &mut s.address },
            |s: &mut State, ev, tx| if ev.key == rune::Key::Enter && !ev.mods.alt && !ev.mods.ctrl { s.submit_address(); tx.blur(); true } else { s.address_key(ev, tx) })
        .on_focus_within_change(|s: &mut State, focused, _| s.address_focus_changed(focused));
    if let Some(origin) = origin {
        address = address.help(s.settings.shortcuts.help(&origin, Shortcut::FocusAddress));
    }

    let new_tab = SelectableRow::dense("new-tab", "New tab").inset_focus().title_style(tab_type(false))
        .leading(el().size(16.0, 16.0).center().child(exo_kit::icon_plus(16.0, fg_secondary())))
        .on_press(|s: &mut State| s.new_tab())
        .help(s.settings.shortcuts.help("New tab", Shortcut::NewTab));

    let mut column = col().key("sidebar").w(width).h_full().gap(SPACE_12).child(address);
    // Even with seven suggestions or several site questions, leave room for
    // tabs and the space bar in the smallest window.
    if !s.picks.is_empty() || s.visible_prompts().next().is_some() {
        let mut above = col().key("sidebar-suggestions").gap(SPACE_8)
            .max_h((s.win_h - 244.0).max(112.0)).scroll(ScrollSpec::default());
        if !s.picks.is_empty() { above = above.child(picks(s)); }
        for prompt in s.visible_prompts() { above = above.child(prompt_card(prompt)); }
        column = column.child(above.exo_scroll_bar());
    }
    // A large imported pin grid shares the scroll area with tabs; it can never
    // push the rest of the tabs or the space controls past the window.
    column = column.child(tab_scroll().child(tab_sections(s, false, width).child(new_tab)).exo_scroll_bar());
    column.child(spaces_bar(s, width))
}

/// Pins and ordinary tabs are contiguous in a space. A long section only
/// builds the viewport and nearby rows, including when the column folds.
/// Resolve actions by tab key: indices can change between press and release.
#[derive(Clone, Copy)]
struct TabSection {
    space: u64,
    order: u64,
    first: usize,
    pinned: bool,
    folded: bool,
}

impl TabSection {
    fn new(sp: &crate::model::Space, first: usize, pinned: bool, folded: bool) -> Self {
        Self { space: sp.id, order: sp.order, first, pinned, folded }
    }

    fn tab(self, s: &State, i: usize) -> Option<&Tab> {
        let sp = s.space();
        // A label lookup or a scroll can still refer to the previous tree.
        if sp.id != self.space || sp.order != self.order { return None }
        sp.tabs.get(self.first + i).filter(|t| t.pinned == self.pinned)
    }

    fn build(self, s: &State, i: usize, tile_width: f32) -> El {
        let Some(tab) = self.tab(s, i) else { return el() };
        let active = self.first + i == s.space().active;
        let shown = active || s.space().split == Some(tab.key);
        if self.folded { folded_tile(s, tab, active) }
        else if self.pinned { pin_tile(tab, active, shown, tile_width) }
        else { tab_row(s, tab, active, shown, tile_width) }
    }

    fn list(self, count: usize, s: &State, width: f32) -> El {
        let grid = self.pinned && !self.folded;
        let tile_width = if grid { PIN_SIZE.0 - ((SIDEBAR_W - width) / PIN_COLUMNS as f32).ceil() } else { width };
        let window = count > 32;
        let (name, label) = if self.pinned { ("pins", "Pinned tabs") } else { ("tabs", "Tabs") };
        let list = if grid && !window { row().flex_wrap() } else { col() };
        let mut list = list.key(name).role("listbox").label(label).focus_group().focus_group_wrap(false)
            .gap(if grid { 6.0 } else if self.folded { SPACE_4 } else { TAB_GAP });
        if grid { list = list.focus_group_axis(rune::FocusGroupAxis::Both); }
        if self.folded { list = list.w(FOLDED_SIZE.0).items_center(); }
        if !window { return list.children((0..count).map(|i| self.build(s, i, tile_width))) }

        // Reordering the first visible row must move its pill under the
        // pointer, without Rune scrolling to keep its old position.
        if s.dragging.is_some() { list = list.no_scroll_anchor(); }
        let prefix = if grid { "pin" } else { "tab" };
        let key = move |s: &State, i| {
            self.tab(s, i).map_or_else(|| format!("{prefix}-gone-{i}"), |t| format!("{prefix}-{}", t.key))
        };
        let build = move |s: &State, i| self.build(s, i, tile_width);
        let list = if grid {
            list.virtual_grid(count, (tile_width, PIN_SIZE.1), move |s, i| key(s, i).into(), build).virtual_grid_cols(PIN_COLUMNS)
        } else {
            let height = if self.folded { FOLDED_SIZE.1 } else { tab_height() };
            list.growth(rune::GrowthSpec::default()).virtual_rows(count, height, move |s, i| key(s, i).into(), build)
                .virtual_row_heights(move |_: &State, _| height)
                .virtual_row_heights_version(height.to_bits())
        };
        // Each grid row mounts four interactive tiles. Keep a shorter
        // buffer on either side than for single-column tabs.
        let (buffer, edge) = if grid { (0.30, 0.14) } else { (0.65, 0.3) };
        list.virtual_rows_version((self.space, self.order, prefix, tile_width.to_bits()))
            .virtual_row_labels(move |s: &State, i| {
                self.tab(s, i).map_or_else(|| "".into(), |t| s.column_label(t).into())
            })
            .virtual_overscan(buffer, edge)
            .virtual_fill(rune::VirtualFill::Lazy)
    }
}

fn tab_sections(s: &State, folded: bool, width: f32) -> El {
    let sp = s.space();
    let pins = sp.pins();
    let rest = sp.tabs.len() - pins;
    // Keep a single ordinary content column inside the viewport. A
    // virtual stack can then grow without overlapping the next section.
    let mut scroll = col().key("tab-content").w_full().gap(if folded { SPACE_4 } else { TAB_GAP });
    if folded { scroll = scroll.items_center(); }
    if pins > 0 {
        let grid = TabSection::new(sp, 0, true, folded).list(pins, s, width);
        scroll = scroll.child(if folded { grid } else { grid.pb(SPACE_4) });
        if rest > 0 {
            scroll = scroll.child(if folded {
                el().w(20.0).h(1.0).fill(exo_kit::hairline())
            } else {
                el().w_full().px(SPACE_8).py(SPACE_4).child(el().w_full().h(1.0).fill(exo_kit::hairline()))
            });
        }
    }
    if rest > 0 {
        scroll = scroll.child(TabSection::new(sp, pins, false, folded).list(rest, s, width));
    }
    scroll
}

fn tab_press(key: u64, action: fn(&mut State, usize)) -> impl Fn(&mut State, &mut Tx) {
    move |s, tx| if let Some(i) = s.space().index_of(key) {
        s.tab_action(tx, |s| action(s, i));
    }
}

fn space_press(id: u64) -> impl Fn(&mut State, &mut Tx) {
    move |s, tx| if let Some(i) = s.spaces.iter().position(|sp| sp.id == id) {
        s.tab_action(tx, |s| s.switch_space(i));
    }
}

/// Left and Right use Rune's reading order. Up and Down keep the same
/// column, even if the next row has to be scrolled into the window.
fn pin_vertical(s: &mut State, key: u64, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods != Default::default() || !matches!(ev.key, rune::Key::Up | rune::Key::Down) { return false }
    let sp = s.space();
    let Some(i) = sp.index_of(key) else { return true };
    let next = if ev.key == rune::Key::Up { i.checked_sub(PIN_COLUMNS) } else { Some(i + PIN_COLUMNS) };
    if let Some(tab) = next.and_then(|i| sp.tabs.get(i)).filter(|t| t.pinned) {
        let target = format!("pin-{}", tab.key);
        tx.scroll_into_view_in("tab-scroll", target.clone());
        tx.focus_when_shown_in("pins", target, true);
    }
    true
}

fn pin_tile(tab: &Tab, active: bool, shown: bool, width: f32) -> El {
    let key = tab.key;
    let label = tab.label();
    let mut tile = el().key(format!("pin-{key}")).size(width, PIN_SIZE.1).center().hit().cursor(Cursor::Pointer)
        .role("option").label(label.clone()).focusable(true).focus_selected(active).checked(active)
        .child(favicon(tab, 18.0, false))
        .help(label)
        .on_key_preview(move |s, ev, tx| pin_vertical(s, key, ev, tx))
        .on_press(tab_press(key, State::select))
        .on_middle_press(tab_press(key, State::close))
        .on_secondary_press(move |s: &mut State, at, _| s.open_menu(MenuKind::Tab(key), Some((at.x, at.y))));
    if active || shown {
        let inset = (width - 22.0) * 0.5;
        let line = el().key("pin-active-line").h(2.0).radius(1.0)
            .fill(if active { FG } else { FG.alpha(0.38) })
            .transition(active_line_transition())
            .pin(Some(inset), None, Some(inset), Some(3.0)).inert().a11y_hidden();
        tile = tile.child(line);
    }
    let tile = exo_kit::inset_focus_rings(tile, RADIUS_PILL);
    material(tile, Material::Control, Ground::Void)
        .motion(MOTION_FAST).hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill())
}

/// Site names, icons, tooltips and accessibility labels all use the same
/// privacy boundary, including while the column is folded.
fn column_icon(s: &State, tab: &Tab, size: f32, active: bool) -> El {
    if s.may_name(tab.private) { favicon(tab, size, active) }
    else { el().size(size, size).center().child(exo_kit::icon_lock(size * 0.85, fg_secondary())) }
}

fn tab_row(s: &State, tab: &Tab, active: bool, shown: bool, width: f32) -> El {
    let key = tab.key;
    let hovered = s.hovered_tab == Some(key);
    let (title, host) = s.column_parts(tab);
    let description = if let Some(host) = &host {
        format!("{title} · {host}")
    } else if s.may_name(tab.private) && !tab.is_blank() && !tab.title.trim().is_empty() {
        format!("{title}, {}", crate::urls::display(&tab.url))
    } else { title.clone() };
    let title_ink = if active { FG } else if shown { FG.alpha(0.86) } else { fg_secondary() };
    let ink = if active { FG.alpha(0.76) } else { fg_secondary() };
    let mut trailing = row().gap(2.0).center_y();
    // A path and its site truncate independently. Keep the domain suffix
    // and port visible, including while the close button is under the mouse.
    let mut name = text(title).font(tab_type(active)).color(title_ink).grow(1.0).min_w(0.0).truncate();
    if let Some(host) = host {
        let media = if tab.playing || tab.muted { 24.0 } else { 0.0 };
        let loading = if tab.loading { 14.0 } else { 0.0 };
        let site = text(host).key(format!("tab-site-{key}")).color(ink).truncate_head();
        if width - media - loading < exo_kit::scaled(228.0) {
            name = col().grow(1.0).min_w(0.0)
                .child(name.font(exo_kit::type_label()).w_full())
                .child(site.font(type_caption()).w_full());
        } else {
            let site_width = ((width - 48.0) * 0.5 - media - loading).max(44.0);
            trailing = trailing.child(site.font(type_detail()).max_w(site_width));
        }
    }
    if tab.loading { trailing = trailing.child(exo_kit::spinner(format!("spin-{key}"), 12.0, if active { FG } else { ink })); }
    if tab.playing || tab.muted {
        trailing = trailing.child(el().key("mute").size(22.0, 22.0).radius(RADIUS_PILL).center().hit().cursor(Cursor::Pointer)
            .motion(MOTION_FAST).hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill())
            .child(if tab.muted { exo_kit::icon_volume_off(14.0, ink) } else { exo_kit::icon_volume(14.0, ink) })
            .help(if tab.muted { "Unmute" } else { "Mute" })
            .on_press(move |s: &mut State| if let Some(i) = s.space().index_of(key) { s.toggle_mute(i) }));
    }
    // The close button shows on the open tab and the one under the pointer; elsewhere its place
    // is kept (so titles don't shift) but empty, and presses there pick the tab.
    let close = el().key("close").size(22.0, 22.0).radius(RADIUS_PILL).center();
    trailing = trailing.child(if active || hovered {
        close.role("button").label(format!("Close {}", s.column_label(tab))).hit().cursor(Cursor::Pointer)
            .motion(MOTION_FAST).hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill())
            .child(exo_kit::icon_close(12.0, ink))
            .help(s.settings.shortcuts.help("Close", Shortcut::CloseTab))
            .on_press(tab_press(key, State::close))
    } else { close.a11y_hidden() });
    let dragging = s.dragging.is_some_and(|d| d.key == key);
    let (enter, exit) = hover_mark_anim();
    let mut item = row()
        .key(format!("tab-{key}"))
        .role("option")
        .label(description)
        .checked(active)
        .focus_selected(active)
        .w_full()
        .h(tab_height())
        .px(SPACE_12)
        .gap(SPACE_8)
        .center_y()
        .radius(exo_kit::RADIUS_SMALL)
        .fill(if dragging || active { exo_kit::selected_fill() } else { TRANSPARENT })
        .hover(if active { exo_kit::selected_fill() } else { exo_kit::hover_fill() })
        .press(exo_kit::pressed_fill())
        .hover_motion(enter, exit)
        .press_motion(enter, exit)
        .motion(MOTION_FAST)
        .hit()
        .focusable(true)
        .cursor(if dragging { Cursor::Grabbing } else { Cursor::Pointer })
        .child(column_icon(s, tab, 16.0, false))
        .child(name)
        .child(trailing)
        .on_hover_change(move |s: &mut State, on: bool, _: &mut Tx| {
            if on { s.hovered_tab = Some(key) } else if s.hovered_tab == Some(key) { s.hovered_tab = None }
        })
        // Keyboard focus on a tab shows its close button as the pointer does.
        .on_focus_within_change(move |s: &mut State, on: bool, _: &mut Tx| {
            if on { s.hovered_tab = Some(key) } else if s.hovered_tab == Some(key) { s.hovered_tab = None }
        })
        .on_press(tab_press(key, State::select))
        .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut Tx| drag_tab(s, key, d, tab_height() + TAB_GAP))
        .on_middle_press(tab_press(key, State::close))
        .on_secondary_press(move |s: &mut State, at, _| s.open_menu(MenuKind::Tab(key), Some((at.x, at.y))));
    if dragging {
        item = item.border(1.0, FG.alpha(0.22));
    }
    if active || shown {
        let top = ((tab_height() - 16.0) * 0.5).max(0.0);
        item = item.child(el().key(if active { "tab-active-line" } else { "tab-split-line" })
            .w(2.5).h(16.0).radius(1.25)
            .fill(if active { FG } else { FG.alpha(0.38) })
            .transition(active_line_transition())
            .pin(Some(2.0), Some(top), None, None)
            .inert().a11y_hidden());
    }
    let mut row = exo_kit::inset_focus_rings(item, exo_kit::RADIUS_SMALL);
    // No tooltip: the row names the tab, and one would lie over the rows below.
    if tab.asleep && !shown { row = row.opacity(0.62); }
    row
}

/// Let Rune distinguish activation from a drag, including when a drag
/// returns to its origin. Releases after a drag never activate the row.
fn drag_tab(s: &mut State, key: u64, d: &mut rune::Drag, step: f32) {
    match d.phase {
        Phase::Down => s.begin_tab_drag(key),
        Phase::Move => s.drag_tab_by(key, (d.dy / step).round() as isize),
        Phase::Up => s.finish_tab_drag(key, d.cancelled),
    }
}

fn spaces_bar(s: &State, width: f32) -> El {
    let mut bar = row().key("spaces").gap(SPACE_4).center_y().h(36.0).scroll_x();
    for (i, sp) in s.spaces.iter().enumerate() {
        let id = sp.id;
        if let Some((rid, edit)) = &s.renaming && *rid == id {
            bar = bar.child(el().w(140.0).child(exo_kit::TextField::new("rename-space", edit, "Space name").height(30.0).pill()
                .on_edit_with_key(
                    |s: &mut State| &mut s.renaming.as_mut().expect("renaming").1,
                    move |s: &mut State, ev, _| match ev.key {
                        rune::Key::Escape => { s.renaming = None; true }
                        rune::Key::Enter => { if let Some((_, e)) = &s.renaming { let name = e.text.clone(); s.rename_space(id, &name) } true }
                        _ => false,
                    })));
            continue;
        }
        let on = i == s.current;
        let dot = el().size(8.0, 8.0).radius(4.0).fill(space_ink(sp.hue));
        let chip = if on {
            let compact = width < 224.0;
            row().key(format!("space-{id}")).h(28.0)
                .px(if compact { SPACE_8 } else { SPACE_12 })
                .gap(if compact { SPACE_4 } else { SPACE_8 }).radius(RADIUS_PILL).center_y()
                .motion(MOTION_FAST).fill(exo_kit::selected_fill()).hover(exo_kit::selected_fill()).press(exo_kit::pressed_fill())
                .child(dot).child(text(sp.name.clone()).font(exo_kit::type_label()).color(FG).truncate())
        } else {
            el().key(format!("space-{id}")).size(28.0, 28.0).radius(RADIUS_PILL).center()
                .motion(MOTION_FAST).hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill()).child(dot)
        };
        bar = bar.child(exo_kit::inset_focus_rings(
            chip.role("button").label(sp.name.clone()).focusable(true).hit().cursor(Cursor::Pointer).help(sp.name.clone())
                .on_press(space_press(id))
                .on_secondary_press(move |s: &mut State, at, _| s.open_menu(MenuKind::Space(id), Some((at.x, at.y)))),
            RADIUS_PILL));
    }
    let (status, reserved) = if let Some(e) = &s.engine_error {
        let bound = (width * 0.46).floor();
        (text(format!("Engine: {e}")).font(type_caption()).color(exo_kit::warn()).max_w(bound).truncate().help(e.clone()), bound)
    } else if s.blocked > 0 {
        let count = s.blocked;
        let style = exo_kit::type_tabular(type_caption());
        let label = match count {
            0..=9999 => count.to_string(),
            10000..=999999 => format!("{}k", count / 1000),
            1000000..=999999999 => format!("{}M", count / 1000000),
            _ => "1B+".into(),
        };
        let reserved = rune::text::advance(&label, style).ceil() + 36.0;
        let status = row().key("blocked-count").h(28.0).w(reserved).gap(SPACE_4).radius(RADIUS_PILL).center()
            .motion(MOTION_FAST).hover(exo_kit::hover_fill()).press(exo_kit::pressed_fill())
            .role("button").label(format!("{count} blocked")).hit().focusable(true).cursor(Cursor::Pointer)
            .help(format!("{count} ads and trackers blocked since launch · Open privacy settings"))
            .child(exo_kit::icon_shield(16.0, fg_secondary()))
            .child(text(label).font(style).color(fg_secondary()))
            .on_press(|s: &mut State| {
                s.settings_section = crate::model::SettingsSection::Privacy;
                s.open_panel(crate::model::Panel::Settings);
            });
        (exo_kit::inset_focus_rings(status, RADIUS_PILL), reserved)
    } else { (el(), 0.0) };
    row().gap(SPACE_4).center_y().h(36.0)
        .child(bar.min_w(0.0).max_w(width - 44.0 - reserved).exo_scroll_bar_horizontal())
        .child(IconBtn::quiet("new-space", s.settings.shortcuts.help("New space", Shortcut::NewSpace), exo_kit::icon_plus(16.0, FG)).compact().on_press(|s: &mut State| s.new_space()))
        .child(el().grow(1.0))
        .child(status)
}

fn folded_tile(s: &State, tab: &Tab, active: bool) -> El {
    let key = tab.key;
    let label = s.column_label(tab);
    let dragging = s.dragging.is_some_and(|d| d.key == key);
    let mut tile = el().key(format!("tab-{key}")).size(FOLDED_SIZE.0, FOLDED_SIZE.1).radius(exo_kit::RADIUS_SMALL).center().hit()
        .cursor(if dragging { Cursor::Grabbing } else { Cursor::Pointer })
        .role("option").label(label.clone()).focusable(true).focus_selected(active).checked(active)
        .motion(MOTION_FAST)
        .fill(if dragging { exo_kit::selected_fill() } else { TRANSPARENT })
        .hover(exo_kit::glass_hover_fill())
        .press(exo_kit::pressed_fill())
        .child(column_icon(s, tab, 16.0, false))
        .help(label)
        .on_press(tab_press(key, State::select))
        .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut Tx| drag_tab(s, key, d, FOLDED_SIZE.1 + SPACE_4))
        .on_middle_press(tab_press(key, State::close))
        .on_secondary_press(move |s: &mut State, at, _| s.open_menu(MenuKind::Tab(key), Some((at.x, at.y))));
    if dragging {
        tile = tile.border(1.0, FG.alpha(0.22));
    }
    if tab.loading {
        tile = tile.child(exo_kit::spinner(format!("fspin-{key}"), 10.0, FG)
            .pin(None, Some(3.0), Some(3.0), None).inert().a11y_hidden());
    } else if tab.playing || tab.muted {
        let audio = if tab.muted { exo_kit::icon_volume_off(10.0, fg_secondary()) } else { exo_kit::icon_volume(10.0, FG) };
        tile = tile.child(audio.pin(None, Some(3.0), Some(3.0), None).inert().a11y_hidden());
    }
    if active {
        tile = tile.child(el().key("folded-active-line").h(2.0).radius(1.0).fill(FG)
            .transition(active_line_transition())
            .pin(Some(10.0), None, Some(10.0), Some(2.0)).inert().a11y_hidden());
    }
    let mut tile = exo_kit::inset_focus_rings(tile, exo_kit::RADIUS_SMALL);
    if tab.asleep && !active { tile = tile.opacity(0.62); }
    tile
}

fn folded(s: &State) -> El {
    let tiles = tab_scroll().child(tab_sections(s, true, SIDEBAR_W));
    let column = col().key("sidebar").w(FOLDED_W - SPACE_8).h_full().gap(SPACE_4).items_center()
        .child(tiles.exo_scroll_bar())
        .child(IconBtn::quiet("new-tab", s.settings.shortcuts.help("New tab", Shortcut::NewTab), exo_kit::icon_plus(16.0, FG)).compact().on_press(|s: &mut State| s.new_tab()));
    let mut spaces = col().key("spaces").gap(SPACE_4).items_center().w_full()
        .max_h(s.win_h * 0.30).scroll(ScrollSpec::default());
    for (i, sp) in s.spaces.iter().enumerate() {
        let id = sp.id;
        let on = i == s.current;
        spaces = spaces.child(exo_kit::inset_focus_rings(
            el().key(format!("space-{id}")).size(24.0, 22.0).radius(RADIUS_PILL).center()
                .role("button").label(sp.name.clone()).focusable(true).hit().cursor(Cursor::Pointer)
                .motion(MOTION_FAST).hover(exo_kit::glass_hover_fill()).press(exo_kit::pressed_fill())
                .child(el().motion(MOTION_FAST)
                    .size(if on { 10.0 } else { 6.0 }, if on { 10.0 } else { 6.0 })
                    .radius(5.0).fill(space_ink(sp.hue).alpha(if on { 1.0 } else { 0.6 })))
                .help(sp.name.clone())
                .on_press(space_press(id))
                .on_secondary_press(move |s: &mut State, at, _| s.open_menu(MenuKind::Space(id), Some((at.x, at.y)))),
            RADIUS_PILL));
    }
    column.child(spaces.exo_scroll_bar())
        .child(IconBtn::quiet("new-space", s.settings.shortcuts.help("New space", Shortcut::NewSpace), exo_kit::icon_grid(14.0, fg_secondary())).compact().on_press(|s: &mut State| s.new_space()))
}

fn picks(s: &State) -> El {
    let mut list = col().key("picks").gap(2.0).padding(6.0);
    for (i, pick) in s.picks.iter().enumerate() {
        let chosen = s.pick == Some(i);
        let ink = if chosen { PRIMARY_FG } else { fg_secondary() };
        let (title, detail, icon) = match pick {
            Pick::Tab { title, space, .. } => {
                let where_ = s.spaces.get(*space).filter(|_| *space != s.current)
                    .map_or_else(String::new, |sp| format!(" · {}", sp.name));
                (title.clone(), format!("Switch to tab{where_}"), exo_kit::icon_app_window(16.0, ink))
            }
            Pick::Page { title, url, bookmark } => (
                if title.trim().is_empty() { crate::urls::display(url) } else { title.clone() },
                crate::urls::display(url),
                if *bookmark { exo_kit::icon_bookmark(16.0, ink) } else { exo_kit::icon_clock(16.0, ink) }),
            Pick::Search { query, url } => (query.clone(), format!("Search {}", crate::urls::bang_site(url).unwrap_or(s.settings.search.name())), exo_kit::icon_search(16.0, ink)),
            Pick::Go { url } => (crate::urls::display(url), crate::urls::public_url(url), exo_kit::icon_globe(16.0, ink)),
        };
        let taken = pick.clone();
        list = list.child(SelectableRow::compact(format!("pick-{i}"), title).subtitle(detail).leading(icon).selected(chosen)
            .build_with(move |e| e.press_on_down().on_press(move |s: &mut State| s.take_pick(taken.clone()))));
    }
    material(list, Material::Smoke, Ground::Void)
}

fn prompt_card(prompt: &crate::model::Prompt) -> El {
    let id = prompt.id;
    let card = col().key(format!("prompt-{}", prompt.id.0)).padding(SPACE_12).gap(SPACE_12)
        .child(text(format!("{} wants to {}.", crate::urls::display(&prompt.origin), prompt.what())).font(exo_kit::type_body()).color(FG).wrap())
        .child(row().gap(SPACE_8).flex_wrap()
            .child(Btn::primary("allow", "Allow").compact().on_press(move |s: &mut State| s.answer_prompt(id, true)))
            .child(Btn::quiet("block", "Block").compact().on_press(move |s: &mut State| s.answer_prompt(id, false))));
    material(card, Material::Smoke, Ground::Void)
}

pub fn download_status(d: &crate::model::Download) -> String {
    match &d.done {
        Some(exo_webview::DownloadState::Completed) => "Done".to_string(),
        Some(exo_webview::DownloadState::Cancelled) => "Cancelled".to_string(),
        Some(exo_webview::DownloadState::Interrupted(why)) => why.clone(),
        None if d.paused => "Paused".to_string(),
        None if d.total > 0 => format!("{}%", (d.received * 100 / d.total).clamp(0, 100)),
        None => format!("{:.1} MB", d.received as f64 / 1_048_576.0),
    }
}

#[cfg(test)]
mod tab_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_a_private_quiet_page_or_column_discards_private_chrome_on_the_first_frame() {
        use crate::model::Download;
        use exo_webview::{DownloadId, DownloadState};
        for (quiet, fly, completed) in [(false, false, true), (false, true, true), (true, false, false), (true, false, true)] {
            let mut s = State::from_session(None, Default::default());
            s.open_tab_with("https://quiet-private.test/hidden", false, true);
            let private = s.space().active;
            s.space_mut().tabs[private].title = "Confidential title".into();
            s.quiet = quiet;
            s.folded = fly;
            if fly { s.start_fly(); }
            if quiet { s.start_peek(); }
            s.downloads.push(Download {
                id: DownloadId(231), private: true, file_id: completed.then(|| vec![1]),
                path: "confidential-report.txt".into(), url: "https://quiet-private.test/file".into(),
                received: 230, total: 230, done: completed.then_some(DownloadState::Completed), paused: false,
                ended: completed.then(std::time::Instant::now),
            });
            let mut rt = exo_kit::proof::Proof::runtime(s, view, (1440.0, 900.0), 1.0);
            exo_kit::proof::settle(&mut rt);
            let private = |s: &str| s.to_lowercase().contains("confidential") || s.contains("quiet-private");
            assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("confidential-report.txt")));
            assert_eq!(rt.presented("quiet-chrome").is_some(), quiet);
            assert_eq!(rt.presented("fly").is_some(), fly);
            let ([x, y, w, h], _) = rt.presented("new-tab").unwrap();
            let (x, y) = (x + w * 0.5, y + h * 0.5);
            rt.pointer_move(x, y);
            rt.frame(0.07);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for t in [0.087, 0.105, 0.15, 0.21, 0.5] {
                rt.update(|s, _| { s.tend_fly(); });
                rt.frame(t);
                assert!(rt.state.active_tab().is_some_and(|t| t.is_blank() && !t.private));
                let leaked: Vec<_> = rt.elements().into_iter().filter(|e| {
                    e.opacity > 0.0 && (e.text.as_deref().is_some_and(private) || e.label.as_deref().is_some_and(private))
                }).map(|e| (e.path, e.opacity, e.exiting)).collect();
                assert!(leaked.is_empty(), "quiet:{quiet}, fly:{fly}, private chrome left at {t}: {leaked:?}");
                assert!(!rt.accessibility_tree().nodes.iter().any(|(_, n)| n.label().is_some_and(private)));
            }
        }
    }

    #[test]
    fn a_private_quiet_overlay_already_fading_cannot_cross_into_a_regular_tab() {
        let mut s = State::from_session(None, Default::default());
        s.open_tab_with("https://personal.test/private", false, true);
        s.quiet = true;
        s.start_peek();
        let mut rt = exo_kit::proof::Proof::runtime(s, view, (1440.0, 900.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        let named = |rt: &rune::Runtime<State>| rt.elements().into_iter()
            .filter(|e| e.opacity > 0.0 && [e.text.as_deref(), e.label.as_deref()].into_iter().flatten().any(|s| s.contains("personal.test")))
            .map(|e| e.path).collect::<Vec<_>>();
        assert!(!named(&rt).is_empty());
        let ([x, y, w, h], _) = rt.presented("quiet-away").unwrap();
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.065);
        assert!(rt.state.peek.is_none());
        rt.update(|s, tx| { s.new_tab(); tx.animated(); });
        rt.frame(0.081);
        assert_eq!(named(&rt), Vec::<String>::new());
    }

    #[test]
    fn private_window_change_preserves_the_covered_search_and_keyboard_input() {
        use crate::model::Panel;
        let mut s = State::from_session(None, Default::default());
        s.open_tab("https://ordinary.test/", false);
        s.open_tab_with("https://private.test/", false, true);
        s.open_panel(Panel::History);
        let mut rt = exo_kit::proof::Proof::runtime(s, view, (1440.0, 900.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        rt.update(|_, tx| tx.focus("panel-find", true));
        exo_kit::proof::settle(&mut rt);
        rt.update(|s, tx| crate::run(s, Shortcut::CloseTab, tx));
        rt.frame(0.1);
        rt.settle_all();
        assert!(!rt.state.active_tab().unwrap().private);
        assert_eq!(rt.state.panel, Some(Panel::History));
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("panel-find") && e.focused));
        rt.key(rune::KeyEvent { key: rune::Key::Text("details".into()), mods: Default::default() });
        rt.frame(0.2);
        assert_eq!(rt.state.find.text, "details");
    }

    #[test]
    fn a_press_on_the_private_placeholder_never_turns_into_open_file() {
        use crate::model::Download;
        use exo_webview::{DownloadId, DownloadState};
        let mut s = State::from_session(None, Default::default());
        s.open_tab_with("https://example.test/", false, true);
        let private = s.space().active;
        s.select(0);
        // Deliberately absent: a wrong open would give a notice, never start a program.
        s.downloads.push(Download {
            id: DownloadId(131), private: true, file_id: Some(vec![1]), path: "missing-secret.txt".into(), url: "https://example.test/file".into(),
            received: 230, total: 230, done: Some(DownloadState::Completed), paused: false, ended: Some(std::time::Instant::now()),
        });
        let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| {
            row().w_full().h_full().center().children(download_pill(s, Ground::Void))
        }, (900.0, 120.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        let elements = rt.elements();
        let [x, y, w, h] = elements.iter().find(|e| e.label.as_deref() == Some("Private download Done")).unwrap().rect;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.update(|s, _| s.select(private));
        rt.frame(0.2);
        rt.settle_all();
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("missing-secret.txt")));
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert!(rt.state.notice.is_none(), "the new folder action ran");
        assert!(rt.state.panel.is_none());
        rt.update(|s, _| s.select(0));
        rt.frame(0.4);
        assert!(!rt.elements().iter().any(|e| {
            e.text.as_deref().is_some_and(|s| s.contains("missing-secret"))
                || e.label.as_deref().is_some_and(|s| s.contains("missing-secret"))
        }));
    }

    #[test]
    fn clicking_the_site_selects_the_entire_address_and_next_click_places_the_caret() {
        let mut s = State::from_session(None, Default::default());
        let tab = exo_webview::TabId(77);
        let url = "https://developer.mozilla.org/en-US/docs/Web/API";
        s.focus_address = false;
        s.space_mut().tabs[0].page = Some(tab);
        s.apply(exo_webview::Event::Url { tab, url: url.into() });
        let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| sidebar(s, 1280.0), (SIDEBAR_W, 700.0), 1.0);
        exo_kit::proof::settle(&mut rt);
        let ([x, y, w, h], _) = rt.presented("address").unwrap();
        let (px, py) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_down(px, py);
        rt.pointer_up(px, py);
        rt.frame(0.2);
        rt.frame(0.3);
        assert!(rt.state.address_focused);
        let edit = &rt.state.address;
        assert_eq!(edit.text, url);
        assert_eq!((edit.anchor, edit.focus), (url.len(), 0));
        rt.frame(1.5);
        rt.pointer_down(px + 12.0, py);
        rt.pointer_up(px + 12.0, py);
        rt.frame(1.6);
        let edit = &rt.state.address;
        assert_eq!(edit.anchor, edit.focus);
        assert!(edit.focus > 0 && edit.focus < url.len());
    }
}
