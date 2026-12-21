//! The panels that take the page's place: settings, history, bookmarks, downloads, import.
//! Settings follows Exo Launcher's and Exo Cinema's two-column sidebar sheet; every scrollable
//! panel keeps generous trailing padding so the scrollbar never overlaps controls.

mod downloads;
mod pages;
pub(crate) use downloads::DownloadList;
pub(crate) use pages::PageList;

use exo_kit::{
    BG, Btn, EmptyState, ExoScrollBar, FG, Ground, IconBtn, ListRow, Material, SECTION_GAP_COMPACT,
    SECTION_HEAD_TO_ROWS, SETTINGS_SHEET_BOTTOM, SETTINGS_SHEET_TOP, SPACE_4, SPACE_8, SPACE_12,
    SPACE_16, SPACE_24, SearchField, Segmented, SelectableRow, SetRow, SettingsPage, SettingsSheet,
    SettingsSheetPad, Switch, TOP_BAR_H, apply_sheet_motion, fg_secondary, fg_tertiary,
    glass_host_transition, material, progress_bar_fill, rows_of, scrim_layer, section_head,
    section_head_keyed, settings_sheet, settings_sheet_size,
    settings_sidebar_head, type_body, type_caption, type_detail,
};
use rune::{Cursor, El, ScrollFade, ScrollSpec, Tx, col, el, row, text};
use std::rc::Rc;

use crate::model::{MenuKind, Panel, SettingsSection, State};
use crate::settings::{SearchEngine, Settings, StartBookmarks};

#[cfg(test)]
mod tests;

const PAGE_W: f32 = 760.0;

pub fn overlay(s: &State, kind: Panel, win: (f32, f32)) -> El {
    if kind == Panel::Settings {
        return settings_overlay(s, win);
    }
    let (sheet_w, sheet_h) = settings_sheet_size(win.0, win.1);
    let card_w = sheet_w.min(840.0);
    let card = apply_sheet_motion(
        col().key("panel-sheet").role("dialog").label(format!("{} panel", kind.title()))
            .w(card_w).h(sheet_h).px(SPACE_16).pt(SPACE_12).pb(SPACE_8)
            .hit().on_press(|_: &mut State| {}).cursor(Cursor::Default)
            .child(panel_card(s, kind)),
    );
    el().key("browser-panel-layer")
        .pin(Some(0.0), Some(TOP_BAR_H), Some(0.0), Some(0.0))
        .pt(SETTINGS_SHEET_TOP - TOP_BAR_H)
        .pb(SETTINGS_SHEET_BOTTOM)
        .center()
        .transition(glass_host_transition())
        .motion_intent(rune::MotionIntent::CUT)
        .modal(false, |s: &mut State| s.close_panel())
        .modal_live(["top-bar"])
        .child(scrim_layer("browser-panel-dim", -TOP_BAR_H))
        .child(
            el().key("browser-panel-scrim")
                .role("none").a11y_hidden()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(BG.alpha(0.01)).hit()
                .on_press(|s: &mut State| s.close_panel()),
        )
        .child(material(card, Material::Dialog, Ground::Art))
}

fn settings_overlay(s: &State, win: (f32, f32)) -> El {
    let _ground = exo_kit::GroundScope::enter(Ground::Raised);
    let _rows = exo_kit::TallRowScope::enter();
    let size = settings_sheet_size(win.0, win.1);
    let searching = !s.find.text.trim().is_empty();
    let search = SearchField::new("panel-find", &s.find, "Search")
        .ground(Ground::Glass)
        .height(exo_kit::SETTINGS_SEARCH_H)
        .placeholder("Search settings").hint_while_focused()
        .clear_label("Clear search")
        .on_edit(|s: &mut State| &mut s.find);

    let bar = exo_kit::SettingsNav::new("browser-settings", size.0);
    let nav = bar.list(SettingsSection::ALL.into_iter().map(|sec| {
        use exo_kit::SettingsIcon;
        let active = !searching && s.settings_section == sec;
        let icon = match sec {
            SettingsSection::General => SettingsIcon::General,
            SettingsSection::Appearance => SettingsIcon::Appearance,
            SettingsSection::Tabs => SettingsIcon::Tabs,
            SettingsSection::Privacy => SettingsIcon::Privacy,
            SettingsSection::Extensions => SettingsIcon::Extensions,
            SettingsSection::About => SettingsIcon::About,
        };
        bar.item(sec.key(), sec.title(), icon, active, move |s: &mut State| {
            s.settings_section = sec;
            s.find = rune::TextEdit::default();
        })
    }));

    let (page_key, page_title) = if searching {
        ("search", "Search")
    } else {
        (s.settings_section.key(), s.settings_section.title())
    };
    let foot = exo_kit::settings_footer(Some(exo_kit::settings_version(
        "browser-settings-version", format!("Exo Browser Beta {}", env!("CARGO_PKG_VERSION")),
    )));

    settings_sheet(SettingsSheet {
        prefix: "browser-settings",
        key: "browser-settings-sheet".into(),
        label: "Settings",
        size,
        head: settings_sidebar_head("browser-settings-title", "Settings"),
        search,
        nav,
        foot: Some(foot),
        page: SettingsPage {
            key: page_key.into(),
            title: page_title.into(),
            action: None,
            body: col().key("panel-body-Settings").w_full().child(settings(s)),
        },
        close: exo_kit::close_group("panel-close", "Close settings", |s: &mut State| s.close_panel()),
        pad: SettingsSheetPad::default(),
        reduce_motion: exo_kit::motion_reduced(),
        on_scrim: Rc::new(|s: &mut State| s.close_panel()),
        on_escape: Rc::new(|s: &mut State| s.close_panel()),
    })
}

#[cfg(test)]
pub fn panel(s: &State, kind: Panel) -> El {
    overlay(s, kind, (1440.0, 960.0))
}

fn panel_card(s: &State, panel: Panel) -> El {
    // One head for every list/tool panel: its search fills the left, its actions and Close sit right.
    let placeholder = match panel {
        Panel::Shortcuts => Some("Search commands or keys"),
        Panel::History => Some("Search history"),
        Panel::Bookmarks => Some("Search bookmarks"),
        Panel::Downloads => Some("Search downloads"),
        Panel::Import | Panel::Agent | Panel::Settings => None,
    };
    let find = match placeholder {
        Some(placeholder) => el().grow(1.0).min_w(0.0).child(SearchField::new("panel-find", &s.find, "Search")
            .ground(Ground::Glass)
            .placeholder(placeholder).hint_while_focused()
            .clear_label("Clear search")
            .on_edit_with_key(|s: &mut State| &mut s.find, pages::find_key)),
        None => el().grow(1.0).min_w(0.0).pl(SPACE_4)
            .child(text(panel.title()).key("panel-title").role("heading").font(exo_kit::type_title()).color(FG).truncate()),
    };
    let mut actions = row().gap(SPACE_8).center_y();
    actions = match panel {
        Panel::Shortcuts => actions.child(crate::shortcuts::reset_button(s)),
        Panel::History => actions.child(Btn::quiet("clear-history", "Clear…").icon(exo_kit::icon_trash(16.0, FG)).compact()
            .on_press(|s: &mut State| s.open_menu(MenuKind::ClearHistory, None))),
        Panel::Downloads => actions.child(Btn::quiet("open-downloads", "Open folder").icon(exo_kit::icon_folder_open(16.0, FG)).compact()
            .on_press(|s: &mut State| crate::platform::open(&s.download_dir))),
        Panel::Agent => {
            let mut actions = actions;
            if !s.agents.runs.is_empty() {
                let label = if s.agents.runs.len() > 1 { "Stop all" } else { "Stop" };
                actions = actions.child(Btn::quiet("agent-watch-stop", label).icon(exo_kit::icon_stop(16.0, FG)).compact()
                    .on_press(|s: &mut State| s.stop_agent_runs()));
            }
            actions.child(Btn::quiet("agent-watch-settings", "Settings").icon(exo_kit::icon_settings(16.0, FG)).compact()
                .on_press(|s: &mut State| s.open_agent_settings()))
        }
        _ => actions,
    };
    actions = actions.child(IconBtn::quiet("panel-close", "Close (Esc)", exo_kit::icon_close(16.0, FG)).compact()
        .on_press(|s: &mut State| s.close_panel()));
    let mut head = row().key("panel-head").w_full().gap(SPACE_12).center_y().pr(SPACE_16);
    if panel == Panel::Shortcuts {
        head = head.child(IconBtn::quiet("keys-back", "Back to settings", exo_kit::icon_chevron_left(16.0, FG)).compact()
            .on_press(|s: &mut State| s.open_panel(Panel::Settings)));
    }
    let head = head.child(find).child(actions);
    let body = match panel {
        Panel::Shortcuts => crate::shortcuts::list(s),
        Panel::History | Panel::Bookmarks => pages::list(s, panel),
        Panel::Downloads => downloads::list(s),
        Panel::Import => import(s),
        Panel::Agent => crate::agent::watch::body(s),
        Panel::Settings => el(),
    };
    // Keep trailing gutter inside every scroll area so the scrollbar never overlaps row actions.
    let page_list = matches!(panel, Panel::History | Panel::Bookmarks);
    let pad_l = if panel == Panel::Shortcuts { SPACE_16 } else if page_list { SPACE_8 } else { SPACE_4 };
    let pad_r = SPACE_24;
    col().key("panel").w_full().grow(1.0).max_w(PAGE_W).h_full().gap(SPACE_8).pt(SPACE_8)
        .child(head)
        .child(col().key(format!("panel-body-{panel:?}")).w_full().grow(1.0).min_h(0.0).gap(SPACE_4).pb(SPACE_16)
            .pl(pad_l).pr(pad_r)
            .scroll_margin(if page_list { pages::heading_height() + SPACE_8 } else { 0.0 })
            .scroll(ScrollSpec::default())
            .scroll_fade(ScrollFade::strength(12.0).with_end(ScrollFade::strength(28.0)))
            .child(body).exo_scroll_bar())
}

fn section(title: &str) -> El { el().w_full().pt(SPACE_16).child(section_head(title.to_string(), None)) }

fn empty(title: &str, line: &str) -> El {
    el().w_full().py(40.0).center().child(EmptyState::new(title.to_string(), line.to_string()).build())
}

/// A setting that is on or off.
fn toggle(key: &str, label: &str, detail: &str, on: bool, flip: impl Fn(&mut State) + 'static) -> El {
    SetRow::new(label.to_string())
        .key(key.to_string())
        .detail((!detail.is_empty()).then_some(detail))
        .control(Switch::new(format!("{key}-switch"), label.to_string(), on).on_press(move |s: &mut State| flip(s)))
        .build()
}

fn change(s: &mut State, f: impl FnOnce(&mut Settings)) {
    let mut next = s.settings.clone();
    f(&mut next);
    s.set_settings(next);
}

fn setting_row(label: &str, detail: Option<&str>, control: El) -> El {
    SetRow::new(label).key(format!("setting-{label}")).detail(detail).control(control).build()
}

fn stacked_row(key: &str, label: &str, detail: Option<&str>, below: El) -> El {
    SetRow::new(label.to_string()).key(key.to_string()).detail(detail).build_stacked(below)
}

/// Settings rows grouped cleanly into sections (matching Exo Launcher & Exo Cinema).
/// When searching, matches across all sections; otherwise shows the selected section.
pub(crate) struct Sheet {
    q: String,
    active_section: Option<SettingsSection>,
    current_section: SettingsSection,
    head: Option<String>,
    title: String,
    groups: Vec<(Option<String>, Vec<El>)>,
    current_rows: Vec<El>,
    current_title: Option<String>,
}

impl Sheet {
    pub(crate) fn new(q: &str) -> Self {
        Self {
            q: q.trim().to_lowercase(),
            active_section: None,
            current_section: SettingsSection::General,
            head: None,
            title: String::new(),
            groups: Vec::new(),
            current_rows: Vec::new(),
            current_title: None,
        }
    }
    pub(crate) fn for_section(q: &str, active_section: SettingsSection) -> Self {
        Self { active_section: Some(active_section), ..Self::new(q) }
    }
    fn flush(&mut self) {
        if !self.current_rows.is_empty() {
            let rows = std::mem::take(&mut self.current_rows);
            let title = self.current_title.take();
            self.groups.push((title, rows));
        }
    }
    pub(crate) fn in_section(&mut self, sec: SettingsSection) {
        self.flush();
        self.current_section = sec;
        self.head = None;
        self.title = sec.title().to_lowercase();
    }
    pub(crate) fn section(&mut self, title: &str) {
        self.flush();
        self.head = Some(title.to_string());
        self.title = format!("{} {}", self.current_section.title(), title).to_lowercase();
    }
    fn visible_here(&self) -> bool {
        !self.q.is_empty() || self.active_section.is_none_or(|a| a == self.current_section)
    }
    /// `words`: what the row says (its label, description and choices) and is about.
    pub(crate) fn add(&mut self, words: &str, row: El) {
        if !self.visible_here() { return }
        if !self.q.is_empty() {
            let words = words.to_lowercase();
            if !self.q.split_whitespace().all(|w| words.contains(w) || self.title.contains(w)) { return }
        }
        self.push_row(row);
    }
    fn add_words(&mut self, words: &str, row: El) { self.add(words, row) }
    /// A row shown whatever is searched (such as Restart to apply or Settings unavailable).
    fn always(&mut self, _words: &str, row: El) {
        self.push_row(row);
    }
    fn push_row(&mut self, row: El) {
        if let Some(h) = self.head.take() {
            self.current_title = Some(h);
        }
        self.current_rows.push(row);
    }
    pub(crate) fn done(mut self) -> El {
        self.flush();
        if self.groups.is_empty() {
            return empty("No matches", "Try other words.");
        }
        let mut stack = col().w_full().gap(SECTION_GAP_COMPACT);
        for (idx, (title, rows)) in self.groups.into_iter().enumerate() {
            let list = rows_of(rows);
            let group = match title {
                Some(h) if !h.is_empty() && !(idx == 0 && self.q.is_empty() && self.active_section.is_some_and(|a| h.eq_ignore_ascii_case(a.title()))) => {
                    col().w_full().gap(SECTION_HEAD_TO_ROWS)
                        .child(section_head_keyed(format!("section-{h}"), h, None))
                        .child(list)
                }
                _ => col().w_full().child(list),
            };
            stack = stack.child(group);
        }
        stack
    }
}

fn settings(s: &State) -> El {
    let st = &s.settings;
    let mut c = Sheet::for_section(&s.find.text, s.settings_section);
    if st.unavailable {
        c.always("Settings unavailable", setting_row("Settings unavailable",
            Some("Exo couldn’t read your settings. Changes and agent access are paused."),
            Btn::quiet("retry-settings", "Retry").compact().on_press(State::retry_settings)));
    }

    for section in SettingsSection::ALL {
        if c.q.is_empty() && section != s.settings_section {
            if section == SettingsSection::Extensions && s.restart_needed {
                c.in_section(section);
                c.section("Extensions");
                extension_actions(s, &mut c);
            }
            continue;
        }
        c.in_section(section);
        match section {
            SettingsSection::General => settings_general(s, &mut c),
            SettingsSection::Appearance => settings_appearance(s, &mut c),
            SettingsSection::Tabs => settings_tabs(s, &mut c),
            SettingsSection::Privacy => settings_privacy(s, &mut c),
            SettingsSection::Extensions => settings_extensions(s, &mut c),
            SettingsSection::About => settings_about(s, &mut c),
        }
    }
    c.done()
}

fn settings_general(s: &State, c: &mut Sheet) {
    let st = &s.settings;
    if !c.q.is_empty() { c.section("Startup"); }
    c.add("Reopen tabs from last session Reopen last time's tabs Turn off to start fresh on a new tab instead of reopening your previous tabs. Pinned tabs stay. restore session startup close closing",
        toggle("restore", "Reopen tabs from last session",
            "Turn off to open a new tab instead. Pinned tabs stay.",
            st.restore_session, |s| change(s, |n| n.restore_session = !n.restore_session)));

    if !c.q.is_empty() { c.section("Search"); }
    let current = SearchEngine::ALL.iter().position(|e| *e == st.search).unwrap_or(0).to_string();
    let mut engines = Segmented::new("engine", "Search engine", current, |s: &mut State, v: &str, _: &mut Tx| {
        if let Some(e) = v.parse::<usize>().ok().and_then(|i| SearchEngine::ALL.get(i)) { let e = *e; change(s, |n| n.search = e) }
    });
    for (i, e) in SearchEngine::ALL.iter().enumerate() { engines = engines.option(i.to_string(), e.name()); }
    c.add("Search with What the address field searches when you type words. engine Google DuckDuckGo Bing Brave Search Startpage Ecosia",
        stacked_row("setting-search", "Search with", Some("Search engine for the address bar."), engines.build_wrapped()));

    c.section("Default browser and data");
    let default_line = if s.default_browser { "Exo Browser opens your links." } else { "Links from other apps open in another browser." };
    let control = if s.default_browser {
        el().child(exo_kit::icon_check(16.0, fg_secondary()))
    } else {
        Btn::primary("make-default", "Make default…").compact().on_press(|s: &mut State| match crate::platform::make_default() {
            Ok(()) => s.say("Pick Exo Browser for links in the window Windows opened."),
            Err(e) => s.say(format!("Couldn't register: {e}")),
        })
    };
    c.add("Open links from other apps Exo Browser opens your links. Links from other apps open in another browser. Make default browser",
        setting_row("Open links from other apps", Some(default_line), control));

    let custom = st.download_folder.is_some();
    let folder = s.download_dir.to_string_lossy().into_owned();
    let mut buttons = vec![Btn::quiet("download-folder", "Change…").compact().on_press(State::choose_download_folder)];
    if custom {
        buttons.push(Btn::quiet("download-folder-reset", "Reset").compact().on_press(|s: &mut State| change(s, |n| n.download_folder = None)));
    }
    c.add(&format!("Save downloads to {folder} folder location path change downloads"),
        setting_row("Save downloads to", Some(&folder), exo_kit::controls(buttons)));

    c.add("Import browser data Bookmarks and history from Chrome, Edge, Brave, Firefox and others; spaces and pins from Arc. Import passwords sign-ins Helium Zen Vivaldi Opera migrate transfer cookies",
        setting_row("Import browser data", Some("Bookmarks, history, sign-ins and extensions from Chrome, Edge, Brave, Firefox and Arc."),
            Btn::quiet("open-import", "Import…").compact().on_press(|s: &mut State| s.open_panel(Panel::Import))));

    c.add("Keyboard shortcuts Edit commands keys hotkeys bindings reset remap",
        setting_row("Keyboard shortcuts", Some("Change the keys for tabs, navigation and browser tools."),
            Btn::quiet("edit-shortcuts", "Edit…").compact().on_press(|s: &mut State| {
                s.open_panel(Panel::Shortcuts);
                s.focus_key = Some("panel-find");
            })));
}

fn settings_appearance(s: &State, c: &mut Sheet) {
    let st = &s.settings;
    c.section("Start page");
    let mut bookmarks_style = Segmented::new("start-bookmarks", "Start page bookmarks", st.start_bookmarks.key().to_string(),
        |s: &mut State, v: &str, _: &mut Tx| {
            if let Some(mode) = StartBookmarks::from_key(v) { change(s, |n| n.start_bookmarks = mode) }
        });
    for mode in StartBookmarks::ALL {
        bookmarks_style = bookmarks_style.option(mode.key(), mode.name());
    }
    c.add("Start page bookmarks Cards Tiles Hidden layout new tab home showcase favorites appearance",
        stacked_row("setting-start-bookmarks", "Start page bookmarks",
            Some("Choose how bookmarks appear on new tabs."), bookmarks_style.build_wrapped()));
    if st.start_bookmarks != StartBookmarks::Hidden {
        c.add("Show bookmark folders Filter pills on the Start page folders groups categories bookmarks start",
            toggle("start-folders", "Show folder filters",
                "Filter bookmarks by folder on new tabs.", st.start_folders,
                |s| change(s, |n| n.start_folders = !n.start_folders)));
    }

    c.section("Interface");
    c.add("Darken light pages Shows bright pages dark; pictures and video keep their colours. dark mode theme night bright white invert colors appearance quiet",
        toggle("darken", "Darken light pages", "Keep pictures and videos in their original colours.", st.darken_pages,
            |s| change(s, |n| n.darken_pages = !n.darken_pages)));
    c.add("Ambient page glow Tints the window edges softly with the active page's dominant colour. glow haze backdrop appearance",
        toggle("ambient-glow", "Ambient page glow", "Softly tints the window edges with the active page's colour.", st.ambient_glow,
            |s| change(s, |n| n.ambient_glow = !n.ambient_glow)));
    c.add("Reduce motion transitions animation accessibility opening startup",
        toggle("reduce-motion", "Reduce motion", if s.system_reduced_motion.get() {
            "Windows is already reducing motion."
        } else { "Limit movement and skip the opening animation." }, st.reduce_motion,
            |s| change(s, |n| n.reduce_motion = !n.reduce_motion)));
    if !st.reduce_motion && !s.system_reduced_motion.get() {
        c.add("Opening animation Play the launch animation when Exo Browser opens. intro startup boot motion animation",
            toggle("play-intro", "Opening animation", "Show the Browser logo at startup.", st.play_intro,
                |s| change(s, |n| n.play_intro = !n.play_intro)));
    }
    let scale_pct = (st.clamped_ui_scale() * 100.0).round() as u32;
    let current_scale = [90u32, 100, 110, 125].into_iter()
        .min_by_key(|p| p.abs_diff(scale_pct)).unwrap_or(100).to_string();
    let mut scale_seg = Segmented::new("ui-scale", "Interface size", current_scale, |s: &mut State, v: &str, _: &mut Tx| {
        if let Ok(pct) = v.parse::<u32>() { change(s, |n| n.ui_scale = (pct as f32 / 100.0).clamp(0.85, 1.25)) }
    });
    for (pct, label) in [(90u32, "90%"), (100, "100%"), (110, "110%"), (125, "125%")] {
        scale_seg = scale_seg.option(pct.to_string(), label);
    }
    c.add("Interface size text scale zoom font size 90% 100% 110% 125% compact large appearance",
        stacked_row("setting-ui-scale", "Interface size",
            Some("Scale sidebar text, menus and controls."), scale_seg.build_wrapped()));
}

fn settings_tabs(s: &State, c: &mut Sheet) {
    let st = &s.settings;
    c.section("Tabs and media");
    c.add("Float a playing video when you leave its tab It keeps playing in a small window above everything. picture in picture pip media",
        toggle("float", "Float a playing video when you leave its tab", "It keeps playing in a small window above everything.",
            st.float_video_on_leave, |s| change(s, |n| n.float_video_on_leave = !n.float_video_on_leave)));
    let mut sleep = Segmented::new("sleep", "Sleep after", st.sleep_minutes.to_string(), |s: &mut State, v: &str, _: &mut Tx| {
        if let Ok(m) = v.parse::<u32>() { change(s, |n| n.sleep_minutes = m) }
    });
    for (m, label) in [(15u32, "15 min"), (30, "30 min"), (60, "1 hour"), (240, "4 hours"), (0, "Never")] { sleep = sleep.option(m.to_string(), label); }
    c.add("Put unused tabs to sleep A sleeping tab frees its memory and wakes when you open it. 15 min 30 min 1 hour 4 hours Never fast speed ram performance slow battery",
        stacked_row("setting-sleep", "Put unused tabs to sleep", Some("A sleeping tab frees its memory and wakes when you open it."), sleep.build_wrapped()));
}

fn settings_privacy(s: &State, c: &mut Sheet) {
    let st = &s.settings;
    c.section("Blocking");
    let site = crate::menus::site(s);
    let (enabled, site_allowed) = match &s.shield {
        Some(b) => {
            let b = b.borrow();
            (b.prefs().enabled, site.as_ref().is_some_and(|h| b.prefs().allowed_sites.contains(h)))
        }
        None => (false, false),
    };
    c.add("Block ads, trackers and cookie banners EasyList, EasyPrivacy, Peter Lowe's list and EasyList Cookie, updated every few days. requests blocked since launch shield adblock fast speed quiet clean popups banners",
        toggle("block", "Block ads, trackers and cookie banners",
            &format!("EasyList, EasyPrivacy, Peter Lowe's list and EasyList Cookie. {} requests blocked since launch.", s.blocked),
            enabled, |s| s.toggle_shield()));
    if let Some(host) = site {
        let h = host.clone();
        c.add(&format!("Allow ads on {host} For sites you want to support, or that break."),
            toggle("allow-site", &format!("Allow ads on {host}"), "For sites you want to support, or that break.", site_allowed, move |s| s.toggle_allow(&h)));
    }

    c.section("Browsing data");
    let privacy = format!("Private tabs ({}) keep no history and drop their cookies when you quit.",
        st.shortcuts.hint(crate::keys::Shortcut::NewPrivateTab));
    let (clear_detail, clear_buttons) = if s.confirm_clear {
        ("This signs you out of every site and clears all history and cache. Saved passwords stay.",
            row().gap(SPACE_8).flex_wrap()
                .child(Btn::destructive("clear-all-yes", "Clear everything").compact().on_press(|s: &mut State| { s.confirm_clear = false; s.clear_data(None) }))
                .child(Btn::quiet("clear-all-no", "Keep").compact().on_press(|s: &mut State| s.confirm_clear = false)))
    } else {
        (privacy.as_str(),
            row().gap(SPACE_8).flex_wrap()
                .child(Btn::quiet("clear-hour", "Last hour").compact().on_press(|s: &mut State| s.clear_data(Some(crate::model::now_unix() - 3600))))
                .child(Btn::quiet("clear-day", "Last day").compact().on_press(|s: &mut State| s.clear_data(Some(crate::model::now_unix() - 86_400))))
                .child(Btn::destructive("clear-all", "Everything").compact().on_press(|s: &mut State| s.confirm_clear = true)))
    };
    c.add(&format!("Clear history, cookies and cache {privacy} This signs you out of every site and clears all history and cache. Saved passwords stay. browsing data delete Last hour Last day Everything Clear everything Keep wipe forget reset logout sign out"),
        stacked_row("clear-data", "Clear history, cookies and cache", Some(clear_detail), clear_buttons));
}

fn settings_extensions(s: &State, c: &mut Sheet) {
    let st = &s.settings;
    c.section("Agents");
    let agent_help = "Allowed agents open their own pages signed in as you. They can’t see your tabs. Stop a run from the top bar or press Ctrl+Shift+X.";
    c.add(&format!("Let coding agents use Exo {agent_help} pair ai claude codex mcp automation cli tool"),
        toggle("agents", "Let coding agents use Exo", agent_help, st.agents, |s| change(s, |n| n.agents = !n.agents)));
    let paired = s.paired_agents();
    if s.agents.pairing_error {
        let retry = Btn::quiet("retry-agents", "Retry").compact().on_press(|s: &mut State| {
            if s.read_pairings() { s.agents.listen_failed = false; }
        });
        let pending = &st.pending_agent_revocations;
        let why = if pending.is_empty() {
            "Exo couldn’t read saved access.".to_string()
        } else {
            format!("Waiting to revoke {}. Retry before turning agents back on.", pending.values().cloned().collect::<Vec<_>>().join(", "))
        };
        c.add(&format!("Agents paused access retry {why}"), setting_row("Agents paused", Some(&why), retry));
    } else if st.agents && !s.regular_engine_ready() {
        let detail = if s.engine_error.is_some() {
            "The browser engine couldn’t start. Saved access can still be revoked."
        } else {
            "Waiting for the browser engine."
        };
        c.add("Agents unavailable paused engine", setting_row("Agents paused", Some(detail), el()));
    } else if st.agents && s.agents.listen_failed {
        c.add("Agents unavailable paused retry", setting_row("Agents paused", Some("The local connection is unavailable."),
            Btn::quiet("agent-retry-listen", "Retry").compact().on_press(|s: &mut State| s.agents.listen_failed = false)));
    } else if st.agents && !s.agent_listening() {
        c.add("Agents starting local connection", setting_row("Starting agents", Some("Waiting for the local connection."), el()));
    }
    for p in paired {
        let name = p.name.clone();
        let pages = s.agents.pages.values().filter(|x| x.client == name).count();
        let running = s.agents.runs.iter().any(|r| r.client == name);
        let listening = st.agents && !s.agents.pairing_error && s.agent_listening();
        let detail = match (listening, running, pages) {
            _ if s.needs_repair(&name) => "Access paused · pair again".to_string(),
            (false, _, _) => "Access paused".to_string(),
            (_, true, 0) => "Working".to_string(),
            (_, false, 0) => "Allowed".to_string(),
            (_, _, n) => format!("{}{n} {} open", if running { "Working · " } else { "" }, if n == 1 { "page" } else { "pages" }),
        };
        let mut controls = row().center_y().gap(SPACE_4);
        if st.agents && (running || pages > 0) {
            let pairing = p.clone();
            let action = if running && pages > 0 { "Stop and close" } else if running { "Stop" } else { "Close pages" };
            controls = controls.child(Btn::quiet(format!("agent-close-{name}"), action).compact().pad_x(SPACE_8)
                .aria_label(format!("{action} for {name}"))
                .tip(format!("{action} for {name} and keep access"))
                .on_press(move |s: &mut State| s.close_agent_pages(&pairing)))
                .child(el().w(1.0).h(SPACE_16).fill(FG.alpha(0.20)));
        }
        let words = format!("agent {name} {detail} Stop Close pages Take back revoke access");
        controls = controls.child(Btn::quiet(format!("agent-remove-{name}"), "Revoke").compact().pad_x(SPACE_8)
            .aria_label(format!("Revoke access for {name}"))
            .tip(format!("Stop {name}, close its pages and revoke signed-in access"))
            .on_press(move |s: &mut State| s.unpair(&p)));
        c.add(&words, SetRow::new(name.clone()).key(format!("agent-{name}")).detail(Some(&detail))
            .control(controls).build());
    }

    if st.agents && s.agent_listening() {
        let detail = "Give your coding tool the path to exo-agent.exe. Exo asks before granting access.";
        c.add(&format!("Connect a tool {detail} copy path pair command line CLI"), setting_row("Connect a tool", Some(detail),
            Btn::quiet("copy-agent-path", "Copy path").compact()
                .aria_label("Copy the path to exo-agent.exe").tip("Copy the full path to exo-agent.exe")
                .on_press_tx(|s: &mut State, tx: &mut Tx| {
                    let path = std::env::current_exe().ok().map(|p| p.with_file_name("exo-agent.exe"))
                        .filter(|p| p.is_file()).and_then(|p| p.into_os_string().into_string().ok());
                    if let Some(path) = path {
                        tx.copy(path);
                        s.say("Copied the path to exo-agent.exe.");
                    } else {
                        s.say("Couldn’t find exo-agent.exe beside Exo Browser.");
                    }
                })));
    }

    c.section("Extensions");
    let data = crate::session::data_dir();
    for (i, path) in st.extensions.iter().enumerate() {
        let name = s.extension_names.get(path).cloned()
            .unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let from = if path.starts_with(&data) { "Brought over from your browser".to_string() } else { path.to_string_lossy().into_owned() };
        let words = format!("extension {name} {from} Remove");
        c.add(&words, SetRow::new(name).key(format!("ext-{i}")).detail(Some(&from))
            .control(IconBtn::quiet(format!("ext-remove-{i}"), "Remove", exo_kit::icon_trash(16.0, FG)).compact()
                .on_press(move |s: &mut State| change(s, |n| { if i < n.extensions.len() { n.extensions.remove(i); } })))
            .build());
    }
    extension_actions(s, c);
}

fn settings_about(s: &State, c: &mut Sheet) {
    c.section("About");
    let brand_row = row().key("setting-about-brand").w_full().py(SPACE_12).gap(SPACE_16).center_y()
        .child(crate::intro::browser_app_icon(48.0))
        .child(col().grow(1.0).min_w(0.0).gap(2.0)
            .child(text(format!("Exo Browser {}", env!("CARGO_PKG_VERSION"))).font(exo_kit::type_title()).color(FG))
            .child(text(format!("WebView2 {}", s.engine_version)).font(type_detail()).color(fg_secondary())))
        .child(Btn::quiet("data-folder", "Data folder").icon(exo_kit::icon_folder(16.0, FG)).compact()
            .on_press(|_: &mut State| crate::platform::open(&crate::session::data_dir())));
    c.add(&format!("Exo Browser {} WebView2 {} version Data folder about", env!("CARGO_PKG_VERSION"), s.engine_version), brand_row);
    if let Some(update) = crate::update::waiting() {
        let title = format!("Exo Browser {} is ready", update.label());
        c.add(&format!("{title} update restart about version"),
            setting_row(&title, Some("It installs when you close Exo Browser."),
                Btn::primary("restart-update", "Restart now").compact().on_press(|s: &mut State| crate::install_update_now(s))));
    }
}

fn extension_actions(s: &State, c: &mut Sheet) {
    let mut ext = row().gap(SPACE_8).center_y().flex_wrap()
        .child(Btn::quiet("add-ext", "Add folder…").icon(exo_kit::icon_folder_open(16.0, FG)).compact().on_press_tx(|_: &mut State, tx: &mut Tx| {
            let options = rune::FileDialogOptions { title: "Choose an unpacked extension".into(), ..Default::default() };
            tx.open_folder(options, |s: &mut State, picked, _| {
                if let Ok(Some(dir)) = picked {
                    if dir.join("manifest.json").is_file() { change(s, |n| if !n.extensions.contains(&dir) { n.extensions.push(dir) }); }
                    else { s.say("That folder has no manifest.json."); }
                }
            });
        }));
    if s.restart_needed {
        ext = ext.child(Btn::primary("restart", "Restart to apply").compact().disabled(s.import_working()).on_press_tx(|s: &mut State, tx: &mut Tx| {
            if s.import_working() { return }
            crate::save_now(s);
            tx.request_relaunch();
        }));
    }
    let add = if s.restart_needed { Sheet::always } else { Sheet::add_words };
    add(c, "Unpacked Chrome extensions A folder with a manifest.json. Add folder restart",
        setting_row("Unpacked Chrome extensions", Some("A folder with a manifest.json."), ext));
}

fn import(s: &State) -> El {
    let mut c = col().w_full().gap(SPACE_8)
        .child(el().w_full().pb(SPACE_8).child(text("Choose a browser or profile to copy its data into Exo. The original stays unchanged.")
            .font(type_body()).color(fg_secondary()).w_full().wrap()));
    if s.import.sources.is_empty() {
        if s.import.scanning {
            return c.child(rune::row().w_full().py(SPACE_24).gap(SPACE_12).center_y().justify_center()
                .child(exo_kit::spinner("import-scan", 16.0, FG))
                .child(text("Looking for browsers on this PC…").font(type_body()).color(fg_secondary())));
        }
        return c.child(empty("No other browser found", "Nothing to bring over on this PC."))
    }
    for (i, src) in s.import.sources.iter().enumerate() {
        let busy = s.import.busy == Some(i);
        let report = s.import.reports.iter().find(|(r, _)| *r == src.profile_dir).map(|(_, line)| line.clone());
        let detail = report.unwrap_or_else(|| crate::importer::brings(&src.browser).to_string());
        let key = format!("import-{i}");
        let action = if busy || (i == 0 && s.import.busy.is_none() && !s.restart_needed && s.import.held.is_empty()) {
            Btn::primary(key, if busy { "Reading…" } else { "Import" })
        } else {
            Btn::plain(key, "Import")
        }.compact()
            .busy(busy).disabled(s.import.busy.is_some() && !busy)
            .on_press(move |s: &mut State| s.import.start(i, crate::waker()));
        let row = ListRow::setting(crate::importer::shown_label(src, &s.import.sources)).key(format!("src-{i}")).detail(Some(detail));
        c = c.child(row.control(action).build());
        if s.import.held.contains(&src.profile_dir) && !busy {
            let name = crate::importer::browser_name(&src.browser);
            c = c.child(col().w_full().padding(SPACE_12).gap(SPACE_8).radius(exo_kit::RADIUS_FIELD)
                .fill(exo_kit::placeholder_fill())
                .child(rune::row().gap(SPACE_8).center_y()
                    .child(exo_kit::icon_lock(14.0, FG))
                    .child(text(format!("Sign-ins are locked while {name} is open")).font(exo_kit::type_label()).color(FG).grow(1.0).min_w(0.0).wrap()))
                .child(text(format!("Exo will close all {name} windows, copy your sign-ins and reopen this profile. Private windows won’t reopen. Other profiles may stay closed."))
                    .font(type_detail()).color(fg_secondary()).w_full().wrap())
                .child(Btn::plain(format!("import-held-{i}"), format!("Close {name} and import"))
                    .compact().disabled(s.import.busy.is_some())
                    .on_press(move |s: &mut State| s.import.start_sign_ins(i, crate::waker()))));
        }
    }
    if s.restart_needed {
        let working = s.import_working();
        c = c.child(el().w_full().pt(SPACE_8).child(Btn::primary("import-restart", if working { "Finishing the import…" } else { "Restart to finish" }).compact()
            .busy(working).disabled(working).on_press_tx(|s: &mut State, tx: &mut Tx| {
            if s.import_working() { return }
            crate::save_now(s);
            tx.request_relaunch();
        })));
    }
    c
}