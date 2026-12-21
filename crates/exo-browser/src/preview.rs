//! A link opens above a still of its source. Its WebView is owned here until
//! dismissal, or moved intact into the tab strip when the user keeps it.

use std::time::Instant;

use exo_kit::{Btn, FG, Ground, IconBtn, Material, PRIMARY_FG, SPACE_4, SPACE_8, SPACE_12, fg_secondary};
use exo_webview::{Engine, Event, TabId};
use rune::{El, col, el, row, text};

use crate::keys::Shortcut;
use crate::model::{State, Tab};

pub struct Preview {
    pub since: Instant,
    source: TabId,
    tab: Tab,
    visited: bool,
    download: bool,
}

impl Preview {
    // A file reached from inside a preview doesn't replace the existing
    // document. Keep that page interactive and explain why no file appeared.
    fn no_page(&self) -> bool { self.tab.failed.is_some() || (self.download && self.tab.document.is_none()) }
}

impl State {
    pub fn preview_page(&self) -> Option<TabId> { self.preview.as_ref()?.tab.page }

    pub fn preview_target(&self) -> Option<&Tab> {
        let p = self.preview.as_ref()?;
        (self.pages_covered && !p.no_page() && p.tab.page.is_some() && self.panel.is_none()
            && self.menu.is_none() && !self.address_focused && !self.editing_address).then_some(&p.tab)
    }

    /// A new tab belongs to the document the person clicked. The native
    /// request can outlive a menu, a space change or even its source page.
    pub(crate) fn open_page_link(&mut self, tab: TabId, document: u64, url: &str, background: bool) {
        if self.panel.is_some() || self.menu.is_some() || self.address_focused || self.editing_address
            || self.focus_address || !exo_url::previewable(url) { return }
        let owner = if let Some(preview) = &self.preview {
            if preview.no_page() || !self.active_tab().into_iter().chain(self.split_tab())
                .any(|t| t.page == Some(preview.source)) { return }
            &preview.tab
        } else {
            if self.pages_covered || self.peek.is_some() || self.fly.is_some()
                || (self.page_fullscreen && self.fullscreen_page != Some(tab)) { return }
            let Some(t) = self.active_tab().into_iter().chain(self.split_tab())
                .find(|t| t.page == Some(tab)) else { return };
            t
        };
        if owner.page != Some(tab) || owner.document != Some(document) || owner.failed.is_some() || owner.asleep { return }
        let private = owner.private;
        if self.engine_for(private).is_some_and(|engine| engine.link_document(tab) != Some(document)) { return }
        if background {
            let source = self.preview.as_ref().map_or(tab, |p| p.source);
            let Some(index) = self.space().tabs.iter().position(|t| t.page == Some(source) && t.private == private) else { return };
            self.open_at(url, private, Some(index));
        } else {
            self.close_preview();
            self.open_tab_with(url, false, private);
            self.focus_tab();
        }
    }

    pub fn preview_link(&mut self, source: TabId, document: u64, url: String) {
        if self.panel.is_some() || self.menu.is_some() || self.page_fullscreen || self.preview.is_some()
            || !exo_url::previewable(&url) { return }
        let Some(owner) = self.active_tab().into_iter().chain(self.split_tab())
            .find(|t| t.page == Some(source) && t.document == Some(document)) else { return };
        let private = owner.private;
        if self.engine_for(private).is_some_and(|e| e.link_document(source) != Some(document)) { return }
        self.cancel_picker();
        self.cancel_editing();
        self.leave_address();
        self.end_peek();
        self.find_when_shown = None;
        self.focus_when_made = None;
        self.tab_cycle = None;
        let mut tab = Tab::new(self.take_key(), &url, "");
        tab.private = private;
        tab.loading = true;
        self.preview = Some(Preview { source, since: Instant::now(), tab, visited: false, download: false });
        self.picture_pages();
    }

    /// A NativeView has its HWND only after Rune has drawn the overlay once.
    pub fn tend_preview(&mut self) -> bool {
        let Some(p) = &self.preview else { return false };
        if !self.active_tab().into_iter().chain(self.split_tab()).any(|t| t.page == Some(p.source))
            || self.panel.is_some() || self.page_fullscreen
        {
            self.close_preview();
            return true;
        }
        if !self.pages_covered || p.tab.page.is_some() || p.tab.failed.is_some() { return false }
        let Some(hwnd) = p.tab.mounted_hwnd() else { return false };
        let Some(engine) = self.engine_for(p.tab.private) else { self.close_preview(); return true };
        let Some(page) = engine.create_preview(hwnd, &p.tab.url) else { self.close_preview(); return true };
        if p.tab.private { self.private_pages.insert(page); }
        if let Some(p) = &mut self.preview { p.tab.page = Some(page); }
        engine.set_visible(page, true);
        true
    }

    fn with_preview(&self, f: impl FnOnce(&Engine, TabId)) {
        if let Some(p) = &self.preview && let Some(page) = p.tab.page && let Some(e) = self.engine_for(p.tab.private) {
            f(&e, page);
        }
    }

    pub fn close_preview(&mut self) {
        if let Some(p) = self.preview.take() {
            if let Some(page) = p.tab.page && let Some(e) = self.engine_for(p.tab.private) { e.close_tab(page); }
            self.uncover();
            self.wait_off_edge = true;
        }
    }

    fn dismiss_preview(&mut self) {
        if self.preview.is_none() { return }
        self.close_preview();
        self.focus_tab();
    }

    fn keep_preview(&mut self) {
        let Some(mut p) = self.preview.take() else { return };
        if p.no_page() {
            self.preview = Some(p);
            return;
        }
        if let Some(page) = p.tab.page && let Some(e) = self.engine_for(p.tab.private)
            && !e.promote_preview(page)
        {
            self.preview = Some(p);
            self.dismiss_preview();
            self.say("The preview closed before it could open.");
            return;
        }
        self.uncover();
        if p.visited && !p.tab.private && let Some(store) = &mut self.store {
            store.record_visit(&p.tab.url, &p.tab.title, crate::model::now_unix());
            self.start_key = 0;
        }
        p.tab.home_url = p.tab.url.clone();
        self.insert_tab(p.tab, None);
        self.focus_tab();
    }

    /// Preview events must never fill in the source tab, its history or a
    /// regular profile's icons. The normal event path takes over on promotion.
    pub fn preview_event(&mut self, event: Event) -> Option<Shortcut> {
        let p = self.preview.as_mut()?;
        let t = &mut p.tab;
        match event {
            Event::Created { .. } => self.with_preview(|e, page| e.focus(page)),
            Event::Document { id, .. } => { t.document = Some(id); p.download = false; p.visited = false; }
            Event::Url { url, .. } => if exo_url::previewable(&url) {
                t.page_url = url.clone();
                t.url = url;
            },
            Event::Title { title, .. } => t.title = exo_url::visible_title(title),
            Event::Favicon { url, request, png, .. } => { t.accept_icon(&url, request, &png); }
            Event::History { can_back, can_forward, .. } => { t.can_back = can_back; t.can_forward = can_forward; }
            Event::Loading { loading, .. } => { t.loading = loading; }
            Event::Navigated { url, ok, .. } => {
                t.loading = false;
                if exo_url::previewable(&url) {
                    t.page_url = url.clone();
                    t.url = url;
                    if ok { p.visited = true; }
                }
            }
            Event::Audio { playing, muted, .. } => { t.playing = playing; t.muted = muted; }
            Event::Zoomed { factor, .. } => t.zoom = factor,
            Event::Permission { request, .. } => self.with_preview(|e, _| e.answer_permission(request, false, false)),
            Event::PreviewDownload { .. } => { p.download = true; t.loading = false; }
            Event::CreateFailed { error, .. } => { t.failed = Some(error); t.page = None; t.loading = false; }
            Event::Crashed { .. } => { t.failed = Some("The preview stopped.".into()); t.loading = false; }
            Event::PreviewLink { document, url, .. } if t.document == Some(document) && exo_url::previewable(&url) => {
                self.with_preview(|e, page| {
                    if e.link_document(page) == Some(document) { e.navigate(page, &url); }
                });
            }
            Event::Key { vk, ctrl, shift, alt, .. } => {
                if !alt && !shift && !ctrl && vk == 0x1b { self.dismiss_preview(); }
                else if !alt && !shift && ctrl && vk == 0x0d { self.keep_preview(); }
                else { return self.settings.shortcuts.page_key(vk, ctrl, shift, alt) }
            }
            Event::Blocked { .. } => self.blocked += 1,
            _ => {}
        }
        None
    }

    pub fn preview_key(&mut self, ev: &rune::KeyEvent) -> bool {
        if self.preview.is_none() { return false }
        if ev.key == rune::Key::Escape { self.dismiss_preview(); return true }
        if ev.key == rune::Key::Enter && ev.mods.ctrl && !ev.mods.shift && !ev.mods.alt { self.keep_preview(); return true }
        false
    }

    /// Page actions go to the preview. Shell commands close it first. An
    /// action that needs a regular tab, like pinning, keeps the live page.
    pub fn preview_shortcut(&mut self, shortcut: Shortcut) -> bool {
        use Shortcut::*;
        let Some(p) = &self.preview else { return false };
        match shortcut {
            CloseTab => self.dismiss_preview(),
            Back => self.with_preview(|e, t| e.back(t)),
            Forward => self.with_preview(|e, t| e.forward(t)),
            Reload => self.with_preview(|e, t| e.reload(t)),
            Find => self.with_preview(|e, t| e.find_bar(t)),
            Reader => self.with_preview(|e, t| e.exec_script(t, exo_scripts::READER_JS)),
            Print => self.with_preview(|e, t| e.exec_script(t, "window.print()")),
            DevTools => self.with_preview(|e, t| e.open_devtools(t)),
            ZoomIn | ZoomOut | ZoomReset => {
                let zoom = if shortcut == ZoomReset { 1.0 } else { crate::model::zoom_step(p.tab.zoom, shortcut == ZoomIn) };
                self.with_preview(|e, t| e.set_zoom(t, zoom));
            }
            Bookmark | TogglePin | Duplicate | FocusAddress | FloatVideo | HideElement => {
                if p.no_page() { return true }
                let key = p.tab.key;
                self.keep_preview();
                // A failed promotion must not act on the source.
                return self.active_tab().is_none_or(|t| t.key != key);
            }
            StopAgents => self.stop_agent_runs(),
            _ => { self.close_preview(); return false }
        }
        true
    }
}

pub fn layer(s: &State, (w, h): (f32, f32)) -> Option<El> {
    let p = s.preview.as_ref().filter(|_| s.pages_covered)?;
    let t = &p.tab;
    let width = (w * 0.76).clamp(820.0, 1460.0).min((w - 32.0).max(1.0));
    let height = (h * 0.84).clamp(520.0, 1230.0).min((h - 48.0).max(1.0));
    let controls = row().gap(SPACE_4).center_y()
        .child(IconBtn::quiet("preview-back", "Back", exo_kit::icon_chevron_left(16.0, FG))
            .compact().disabled(!t.can_back).on_press(|s: &mut State| s.with_preview(|e, t| e.back(t))))
        .child(IconBtn::quiet("preview-forward", "Forward", exo_kit::icon_chevron_right(16.0, FG))
            .compact().disabled(!t.can_forward).on_press(|s: &mut State| s.with_preview(|e, t| e.forward(t))));
    let mut location = row().min_w(0.0).grow(1.0).gap(SPACE_8).center_y().help(t.url.clone());
    if t.private {
        location = location.child(exo_kit::icon_lock(14.0, FG))
            .child(text("Private").font(exo_kit::type_caption()).color(fg_secondary()));
    }
    let mut host = crate::urls::host_label(&t.url);
    if t.url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("http:")) { host.insert_str(0, "http://"); }
    let label = if p.download { "Download blocked in preview" } else if t.loading { "Loading…" } else { &t.title };
    let icon = if t.loading { exo_kit::spinner("preview-spin", 14.0, FG) } else { crate::view::favicon(t, 16.0, false) };
    location = location.child(icon)
        .child(text(host.clone()).font(exo_kit::type_detail()).color(FG).truncate().max_w((width * 0.42).max(90.0)));
    if width > 640.0 && !label.is_empty() && label != host {
        location = location.child(text(label.to_owned()).font(exo_kit::type_detail()).color(fg_secondary()).truncate().min_w(0.0));
    }
    let mut top = row().w_full().h(44.0).px(SPACE_4).center_y().gap(SPACE_12);
    if width > 540.0 { top = top.child(controls); }
    let top = top.child(location)
        .child(Btn::primary("preview-keep", "Open in tab").compact().icon(exo_kit::icon_external(14.0, PRIMARY_FG))
            .disabled(p.no_page()).on_press(State::keep_preview).help("Open in tab (Ctrl+Enter)"))
        .child(IconBtn::quiet("preview-close", "Close preview (Esc)", exo_kit::icon_close(16.0, FG))
            .compact().on_press(State::dismiss_preview));
    let body = el().key(format!("page-{}", t.key)).w_full().grow(1.0).min_h(0.0).fill(exo_kit::BG);
    let body = if p.download && t.document.is_none() {
        body.center().child(text("This link starts a download. Open it from the original page to save the file.")
            .font(exo_kit::type_detail()).color(FG))
    } else if let Some(error) = &t.failed {
        body.center().child(exo_kit::EmptyState::new("Preview unavailable", error.clone()).error(true).build())
    } else { body.native_view(t.native_view()) };
    let card = col().key("link-preview").w(width).h(height).px(SPACE_8).pb(SPACE_8)
        .hit().role("dialog").label("Link preview")
        .modal_tx(true, |s: &mut State, _| s.dismiss_preview())
        .child(top).child(body);
    let glass = exo_kit::material(exo_kit::apply_sheet_motion(card), Material::Dialog, Ground::Art);
    Some(col().key("preview-host").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center().transition(exo_kit::glass_host_transition()).motion_intent(rune::MotionIntent::CUT)
        .child(exo_kit::scrim_layer("preview-dim", 0.0)).child(glass))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: TabId = TabId(8);
    const FLOAT: TabId = TabId(13);
    const URL: &str = "https://preview.test/docs";

    fn source(private: bool) -> State {
        let mut s = State::from_session(None, Default::default());
        s.store = Some(exo_store::Store::open_in_memory());
        s.open_tab_with("https://source.test/", false, private);
        let active = s.space().active;
        let t = &mut s.space_mut().tabs[active];
        t.page = Some(PAGE);
        t.document = Some(123);
        s
    }

    fn open(s: &mut State) {
        s.apply(Event::PreviewLink { tab: PAGE, document: 123, url: URL.into() });
        s.preview.as_mut().unwrap().tab.page = Some(FLOAT);
        s.apply(Event::Document { tab: FLOAT, id: 45 });
        s.apply(Event::Title { tab: FLOAT, title: "Documentation".into() });
        s.apply(Event::History { tab: FLOAT, can_back: true, can_forward: false });
        s.apply(Event::Navigated { tab: FLOAT, ok: true, url: URL.into() });
    }

    fn new_window(tab: TabId, url: &str, user_initiated: bool) -> Event {
        Event::NewWindow { tab, document: 123, url: url.into(), user_initiated, background: false }
    }

    #[test]
    fn a_page_cannot_open_an_unrequested_or_non_web_window() {
        for private in [false, true] {
            for (url, gesture) in [
                (URL, false), ("file:///C:/docs", true), ("javascript:alert(1)", true),
                ("https://u:private@preview.test/", true), ("data:text/html,document", true),
                ("ms-settings:privacy", true), ("about:blank", true),
            ] {
                let mut s = source(private);
                s.focus_address = false;
                let count = s.space().tabs.len();
                s.apply(new_window(PAGE, url, gesture));
                assert_eq!(s.active_page(), Some(PAGE), "{url}");
                assert_eq!(s.space().tabs.len(), count);
            }
        }
    }

    #[test]
    fn hidden_or_covered_link_sources_leave_the_current_space_and_focus_alone() {
        use crate::model::Panel;
        for hidden in ["space", "tab", "panel", "menu", "address", "covered", "closed"] {
            let mut s = source(true);
            s.focus_address = false;
            match hidden {
                "space" => s.new_space(),
                "tab" => s.open_tab("https://other.test/", false),
                "panel" => s.open_panel(Panel::History),
                "menu" => s.open_menu(crate::model::MenuKind::Tab(s.active_tab().unwrap().key), None),
                "address" => {
                    s.address_focused = true;
                    s.editing_address = true;
                    s.address = rune::TextEdit::new("Unfinished");
                }
                "covered" => s.pages_covered = true,
                _ => s.close(s.space().active),
            }
            let before = (s.current, s.space().tabs.len(), s.active_tab().unwrap().key, s.address.text.clone(), s.panel);
            for event in [new_window(PAGE, URL, true), Event::NewWindow { tab: PAGE, document: 123, url: URL.into(), user_initiated: true, background: true }] {
                s.apply(event);
                assert_eq!((s.current, s.space().tabs.len(), s.active_tab().unwrap().key, s.address.text.clone(), s.panel), before, "{hidden}");
                assert!(!s.spaces.iter().flat_map(|sp| &sp.tabs).any(|t| t.url == URL), "{hidden}");
            }
        }
    }

    #[test]
    fn a_requested_new_window_inherits_its_visible_source_and_receives_the_keys() {
        for private in [false, true] {
            for split in [false, true] {
                let mut s = source(private);
                s.focus_address = false;
                if split {
                    let index = s.space().active;
                    s.open_tab_with("https://other.test/", false, !private);
                    s.split_with(index);
                }
                s.renaming = Some((s.space().id, rune::TextEdit::new("Unfinished")));
                s.focus_key = Some("rename-space");
                let count = s.space().tabs.len();
                s.apply(new_window(PAGE, URL, true));
                assert_eq!(s.space().tabs.len(), count + 1);
                let tab = s.active_tab().unwrap();
                assert_eq!(tab.url, URL);
                assert_eq!(tab.private, private);
                assert_eq!(s.focus_when_made, Some(tab.key));
                assert!(s.renaming.is_none() && s.focus_key.is_none() && !s.focus_address);
                assert_eq!(serde_json::to_string(&s.to_session()).unwrap().contains(URL), !private);
            }
        }
    }

    #[test]
    fn delayed_menu_actions_cannot_follow_a_replacement_document_or_consume_a_preview() {
        let mut s = source(true);
        s.focus_address = false;
        let count = s.space().tabs.len();
        for background in [false, true] {
            s.apply(Event::NewWindow { tab: PAGE, document: 122, url: URL.into(), user_initiated: true, background });
            assert_eq!(s.space().tabs.len(), count);
        }
        open(&mut s);
        for (tab, document, user_initiated) in [(FLOAT, 44, true), (PAGE, 123, true), (FLOAT, 45, false)] {
            for background in [false, true] {
                s.apply(Event::NewWindow { tab, document, url: URL.into(), user_initiated, background });
                assert_eq!(s.preview_page(), Some(FLOAT));
                assert_eq!(s.space().tabs.len(), count);
            }
        }
        s.apply(Event::NewWindow { tab: FLOAT, document: 45, url: URL.into(), user_initiated: true, background: false });
        assert!(s.preview.is_none());
        let opened = s.active_tab().unwrap();
        assert!(opened.private);
        assert_eq!(opened.url, URL);
        assert_eq!(s.focus_when_made, Some(opened.key));
        assert!(!serde_json::to_string(&s.to_session()).unwrap().contains(URL));
    }

    #[test]
    fn a_background_link_from_the_split_partner_keeps_the_foreground_intact() {
        let mut s = source(true);
        s.focus_address = false;
        let source = s.space().active;
        s.open_tab("https://foreground.test/", false);
        s.split_with(source);
        let active = s.active_tab().unwrap().key;
        let split = s.space().split;
        s.apply(Event::NewWindow { tab: PAGE, document: 123, url: URL.into(), user_initiated: true, background: true });
        assert_eq!(s.active_tab().unwrap().key, active);
        assert_eq!(s.space().split, split);
        assert!(s.space().tabs.iter().any(|t| t.private && t.url == URL && !t.wanted));
        assert!(!serde_json::to_string(&s.to_session()).unwrap().contains(URL));
    }

    #[test]
    fn a_preview_and_its_private_split_source_share_the_correct_insertion_point() {
        let mut s = source(true);
        s.focus_address = false;
        let index = s.space().active;
        s.open_tab("https://other.test/", false);
        s.split_with(index);
        let (front, partner) = (s.active_tab().unwrap().key, s.space().split);
        for (page, document, path) in [(PAGE, 123, "first"), (FLOAT, 45, "second"), (FLOAT, 45, "third")] {
            if page == FLOAT && s.preview.is_none() { open(&mut s); }
            s.apply(Event::NewWindow {
                tab: page, document, url: format!("https://private.test/{path}"), user_initiated: true, background: true,
            });
            assert_eq!(s.active_tab().unwrap().key, front);
            assert_eq!(s.space().split, partner);
        }
        assert_eq!(s.preview_page(), Some(FLOAT));
        let pending = &s.space().tabs[index + 1..index + 4];
        assert_eq!(pending.iter().map(|t| t.url.as_str()).collect::<Vec<_>>(), [
            "https://private.test/first", "https://private.test/second", "https://private.test/third",
        ]);
        assert!(pending.iter().all(|t| !t.wanted && t.private && s.column_label(t) == "Private tab"));
        assert!(!serde_json::to_string(&s.to_session()).unwrap().contains("private.test"));
    }

    #[test]
    fn dismissing_a_preview_preserves_the_source_split_and_history() {
        let mut s = source(false);
        s.open_tab("https://other.test/", true);
        s.split_with(s.space().active + 1);
        let before = serde_json::to_string(&s.to_session()).unwrap();
        let other = s.space().split;
        open(&mut s);
        assert_eq!(s.active_page(), Some(PAGE));
        assert!(s.preview_shortcut(Shortcut::CloseTab));
        assert!(s.preview.is_none());
        assert!(!s.pages_covered);
        assert_eq!(s.space().split, other);
        assert_eq!(serde_json::to_string(&s.to_session()).unwrap(), before);
        assert!(s.store.as_ref().unwrap().history("", 10, None).is_empty());
        assert!(!s.accepts_page_event(&Event::NewWindow { tab: FLOAT, document: 45, url: URL.into(), user_initiated: true, background: false }));
    }

    #[test]
    fn promotion_moves_the_same_page_and_only_records_a_regular_visit() {
        for private in [true, false] {
            let mut s = source(private);
            let from = s.space().active;
            open(&mut s);
            assert!(!serde_json::to_string(&s.to_session()).unwrap().contains(URL));
            s.pages_covered = true;
            assert!(layer(&s, (1280.0, 800.0)).is_some());
            let host = s.preview.as_ref().unwrap().tab.native_view().id();
            s.keep_preview();
            assert!(s.preview.is_none());
            let t = s.active_tab().unwrap();
            assert_eq!(t.page, Some(FLOAT));
            assert_eq!(t.native_view().id(), host);
            assert_eq!(t.document, Some(45));
            assert_eq!(t.private, private);
            assert_eq!(t.title, "Documentation");
            assert!(t.can_back);
            assert_eq!(s.address.text, URL);
            assert_eq!(s.space().tabs[from].page, Some(PAGE));
            assert_eq!(s.store.as_ref().unwrap().history("", 10, None).len(), usize::from(!private));
            assert_eq!(serde_json::to_string(&s.to_session()).unwrap().contains(URL), !private);
        }
    }

    #[test]
    fn covered_pages_cannot_replace_a_preview_with_a_popup() {
        let mut s = source(false);
        open(&mut s);
        let count = s.space().tabs.len();
        for user_initiated in [false, true] {
            s.apply(new_window(PAGE, URL, user_initiated));
            assert_eq!(s.preview_page(), Some(FLOAT));
            assert_eq!(s.active_page(), Some(PAGE));
            assert_eq!(s.space().tabs.len(), count);
        }
    }

    #[test]
    fn find_shortcut_lands_only_in_the_same_live_preview_document() {
        let mut s = source(false);
        open(&mut s);
        s.pages_covered = true;
        assert!(s.preview_shortcut(Shortcut::ZoomIn));
        let landing = crate::KeyLanding::new(&s, 5).unwrap();
        assert_eq!(landing.page, Some(FLOAT));
        assert!(landing.same_selection(&s));
        s.apply(Event::Document { tab: FLOAT, id: 46 });
        assert!(!landing.same_selection(&s));
        let next = crate::KeyLanding::new(&s, 6).unwrap();
        s.dismiss_preview();
        assert!(!next.same_selection(&s));
        open(&mut s);
        assert!(!landing.same_selection(&s));
    }

    #[test]
    fn reject_stale_unsafe_and_hidden_sources() {
        let mut s = source(false);
        for (page, doc, url) in [(PAGE, 122, URL), (FLOAT, 123, URL), (PAGE, 123, "file:///C:/docs"),
            (PAGE, 123, "javascript:alert(1)"), (PAGE, 123, "https://u:p@example.org/")] {
            s.preview_link(page, doc, url.into());
            assert!(s.preview.is_none());
        }
        s.new_tab();
        s.preview_link(PAGE, 123, URL.into());
        assert!(s.preview.is_none());
    }

    #[test]
    fn background_links_inherit_the_preview_profile_and_downloads_stay_closed() {
        let mut s = source(true);
        open(&mut s);
        s.apply(Event::NewWindow { tab: FLOAT, document: 45, url: "https://private.test/".into(), user_initiated: true, background: true });
        assert!(s.space().tabs.last().unwrap().private);
        assert_eq!(s.active_page(), Some(PAGE));
        s.apply(Event::PreviewDownload { tab: FLOAT });
        assert!(!s.preview.as_ref().unwrap().no_page());
        s.dismiss_preview();
        s.preview_link(PAGE, 123, URL.into());
        s.preview.as_mut().unwrap().tab.page = Some(FLOAT);
        s.apply(Event::PreviewDownload { tab: FLOAT });
        s.keep_preview();
        assert_eq!(s.preview_page(), Some(FLOAT));
        assert_eq!(s.active_page(), Some(PAGE));
        s.dismiss_preview();
        assert!(!serde_json::to_string(&s.to_session()).unwrap().contains("private.test"));
    }
}
