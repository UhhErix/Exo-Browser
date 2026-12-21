//! Watching an agent work. The Agent panel shows the page an agent is on, live: a picture of it is
//! taken from its off-screen window about twice a second while the panel is open, decoded off the
//! UI thread, and only ever held in memory. The pill on the top bar opens it; Stop and the agent's
//! settings sit in its head.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use exo_kit::{EmptyState, FG, RADIUS_SMALL, SPACE_8, SPACE_16, SelectableRow, fg_secondary, section_head, type_body, type_detail};
use exo_webview::TabId;
use rune::{El, col, el, row, text};

use crate::model::{Panel, State};

/// How often the watched page is pictured.
const EVERY: Duration = Duration::from_millis(500);
/// A picture that never came back stops holding up the next.
const GIVE_UP: Duration = Duration::from_secs(3);
/// The longest side a picture is kept at (the panel shows it smaller).
const PICTURE_MAX: u32 = 1280;
const PICTURE_W: f32 = 728.0;

type Picture = (TabId, u32, u32, rune::Pixels);

#[derive(Default)]
pub struct Watch {
    pub picture: Option<Picture>,
    /// A page the user picked in the list; otherwise the one a run is on.
    pub chosen: Option<TabId>,
    asked: Option<(TabId, Instant)>,
    last: Option<Instant>,
    decoded: Arc<Mutex<Option<Picture>>>,
}

impl State {
    pub fn watching_agents(&self) -> bool { self.panel == Some(Panel::Agent) }

    /// The page shown: the one picked, else the one the latest run is on, else the last used.
    pub fn watched_page(&self) -> Option<TabId> {
        let pages = &self.agents.pages;
        if let Some(t) = self.agents.watch.chosen && pages.contains_key(&t) { return Some(t) }
        if let Some(t) = self.agents.runs.iter().rev().find_map(|r| r.tab).filter(|t| pages.contains_key(t)) { return Some(t) }
        pages.iter().max_by_key(|(_, p)| p.used).map(|(t, _)| *t)
    }

    pub fn open_agent_watch(&mut self) {
        self.agents.watch.chosen = None;
        self.agents.watch.last = None;
        self.open_panel(Panel::Agent);
    }

    pub fn watch_agent_page(&mut self, tab: TabId) {
        self.agents.watch.chosen = Some(tab);
        self.agents.watch.last = None;
    }

    /// Takes a decoded picture and asks the watched page for the next. True when one arrived.
    pub fn tend_agent_watch(&mut self) -> bool {
        let arrived = self.agents.watch.decoded.lock().unwrap_or_else(|e| e.into_inner()).take();
        if !self.watching_agents() {
            self.agents.watch.picture = None;
            return false;
        }
        let changed = arrived.is_some();
        if let Some(picture) = arrived { self.agents.watch.picture = Some(picture); }
        let Some(tab) = self.watched_page() else { return changed };
        if self.agents.pages.get(&tab).is_some_and(|p| p.crashed) { return changed }
        let watch = &self.agents.watch;
        if watch.asked.is_some_and(|(_, at)| at.elapsed() < GIVE_UP) || watch.last.is_some_and(|at| at.elapsed() < EVERY) {
            return changed;
        }
        let Some(engine) = self.engine.clone() else { return changed };
        let now = Instant::now();
        self.agents.watch.asked = Some((tab, now));
        self.agents.watch.last = Some(now);
        engine.capture_png(tab);
        changed
    }

    /// When the next picture is due, while the panel is open.
    pub(crate) fn watch_due(&self) -> Option<Duration> {
        if !self.watching_agents() || self.watched_page().is_none() { return None }
        Some(self.agents.watch.last.map_or(Duration::ZERO, |at| EVERY.saturating_sub(at.elapsed())))
    }

    /// A picture an agent's page sent back, kept only when it is the one asked for.
    pub(crate) fn agent_picture(&mut self, tab: TabId, png: &[u8]) {
        let watch = &mut self.agents.watch;
        if watch.asked.map(|(t, _)| t) != Some(tab) { return }
        watch.asked = None;
        if png.is_empty() || self.panel != Some(Panel::Agent) { return }
        let png = png.to_vec();
        let done = watch.decoded.clone();
        let wake = crate::waker();
        crate::icons::run_decode_job(move || {
            let Some((w, h, px)) = decode(&png) else { return };
            *done.lock().unwrap_or_else(|e| e.into_inner()) = Some((tab, w, h, px));
            if let Some(wake) = wake { wake(); }
        });
    }

    pub(crate) fn forget_watched(&mut self, tab: TabId) {
        let watch = &mut self.agents.watch;
        if watch.chosen == Some(tab) { watch.chosen = None; }
        if watch.asked.is_some_and(|(t, _)| t == tab) { watch.asked = None; }
        if watch.picture.as_ref().is_some_and(|p| p.0 == tab) { watch.picture = None; }
    }
}

fn decode(png: &[u8]) -> Option<(u32, u32, rune::Pixels)> {
    let (w, h, full) = crate::icons::decode_with_size(png, 8192)?;
    let scale = (PICTURE_MAX as f32 / w.max(h).max(1) as f32).min(1.0);
    if scale >= 1.0 { return Some((w, h, full)) }
    let (dw, dh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
    Some((dw, dh, crate::icons::shrink(&full, PICTURE_MAX)?))
}

fn status_line(who: &str, crashed: bool, working: bool) -> String {
    if crashed { format!("{who}’s page stopped responding") } else if working { format!("{who} is working") } else { format!("{who} is waiting") }
}

/// The Agent panel's body.
pub fn body(s: &State) -> El {
    let Some(tab) = s.watched_page() else {
        return el().key("agent-watch-empty").w_full().py(40.0).center().child(EmptyState::new(
            "Nothing to watch".to_string(),
            "When a coding agent works in Exo, the page it is on shows here, live.".to_string()).build());
    };
    let Some(page) = s.agents.pages.get(&tab) else { return el() };
    let working = s.agents.runs.iter().any(|r| r.tab == Some(tab));
    let frame = el().key("agent-watch-picture").w(PICTURE_W).radius(RADIUS_SMALL).fill(exo_kit::raised());
    let picture = match &s.agents.watch.picture {
        Some((t, w, h, px)) if *t == tab => frame.h(PICTURE_W * *h as f32 / (*w).max(1) as f32).pixels(px),
        _ => frame.h(PICTURE_W * 10.0 / 16.0).center().child(exo_kit::spinner("agent-watch-wait", 20.0, FG)),
    };
    let status = status_line(&page.client, page.crashed, working);
    let mut caption = row().key("agent-watch-caption").w_full().gap(SPACE_8).center_y();
    if working { caption = caption.child(exo_kit::spinner("agent-watch-spin", 14.0, FG)); }
    caption = caption.child(text(status).font(type_body()).color(FG))
        .child(text(crate::urls::host_label(&page.url)).font(type_detail()).color(fg_secondary()).truncate());
    let mut body = col().key("agent-watch").w_full().gap(SPACE_8).child(picture).child(caption);
    if !page.title.is_empty() {
        body = body.child(text(page.title.clone()).font(type_detail()).color(fg_secondary()).truncate());
    }
    if s.agents.pages.len() > 1 {
        let mut pages: Vec<_> = s.agents.pages.iter().collect();
        pages.sort_by_key(|(t, _)| t.0);
        body = body.child(el().w_full().pt(SPACE_16).child(section_head("Its pages".to_string(), None)));
        for (t, p) in pages {
            let t = *t;
            let title = if p.title.is_empty() { crate::urls::host_label(&p.url) } else { p.title.clone() };
            body = body.child(SelectableRow::compact(format!("agent-watch-page-{}", t.0), title)
                .subtitle(crate::urls::host_label(&p.url)).selected(t == tab)
                .on_press(move |s: &mut State| s.watch_agent_page(t)));
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{AgentPage, Run};
    use std::sync::atomic::AtomicBool;

    fn state() -> State { State::from_session(None, Default::default()) }

    fn page(client: &str, url: &str, used: Instant) -> AgentPage {
        AgentPage { client: client.into(), url: url.into(), title: String::new(), used, window: 0, crashed: false, key_input: Default::default() }
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&vec![200; (w * h * 4) as usize]).unwrap();
        out
    }

    fn wait_for_picture(s: &mut State) {
        for _ in 0..200 {
            if s.tend_agent_watch() { return }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no picture arrived");
    }

    #[test]
    fn the_page_shown_is_the_picked_one_then_the_running_one_then_the_last_used() {
        let mut s = state();
        assert_eq!(s.watched_page(), None);
        let now = Instant::now();
        s.agents.pages.insert(TabId(1), page("Claude Code", "https://a.test/", now - Duration::from_secs(9)));
        s.agents.pages.insert(TabId(2), page("Claude Code", "https://b.test/", now));
        assert_eq!(s.watched_page(), Some(TabId(2)));
        s.agents.runs.push(Run { id: 1, client: "Claude Code".into(), tab: Some(TabId(1)), cancel: Arc::new(AtomicBool::new(false)) });
        assert_eq!(s.watched_page(), Some(TabId(1)));
        s.watch_agent_page(TabId(2));
        assert_eq!(s.watched_page(), Some(TabId(2)));
        s.forget_watched(TabId(2));
        assert_eq!(s.watched_page(), Some(TabId(1)));
    }

    #[test]
    fn a_picture_is_kept_only_for_the_page_asked_and_only_while_watching() {
        let mut s = state();
        s.agents.pages.insert(TabId(5), page("Claude Code", "https://a.test/", Instant::now()));
        s.open_agent_watch();
        assert_eq!(s.panel, Some(Panel::Agent));
        assert_eq!(s.watch_due(), Some(Duration::ZERO));
        s.agent_picture(TabId(5), &png(4, 2));
        assert!(!s.tend_agent_watch() && s.agents.watch.picture.is_none(), "not asked for");

        s.agents.watch.asked = Some((TabId(5), Instant::now()));
        s.agent_picture(TabId(6), &png(4, 2));
        assert!(s.agents.watch.asked.is_some(), "another page's answer leaves the ask open");
        s.agent_picture(TabId(5), &png(4, 2));
        wait_for_picture(&mut s);
        let (tab, w, h, _) = s.agents.watch.picture.as_ref().unwrap();
        assert_eq!((*tab, *w, *h), (TabId(5), 4, 2));

        s.close_panel();
        assert!(!s.tend_agent_watch());
        assert!(s.agents.watch.picture.is_none(), "nothing is held once the panel closes");
        assert_eq!(s.watch_due(), None);
    }

    #[test]
    fn the_status_says_what_the_agent_is_doing() {
        assert_eq!(status_line("Claude Code", false, true), "Claude Code is working");
        assert_eq!(status_line("Claude Code", false, false), "Claude Code is waiting");
        assert_eq!(status_line("Claude Code", true, true), "Claude Code’s page stopped responding");
    }

    #[test]
    fn a_large_picture_is_kept_at_most_picture_max_wide() {
        let (w, h, _) = decode(&png(2560, 1440)).unwrap();
        assert_eq!((w, h), (PICTURE_MAX, 720));
    }

    #[test]
    fn the_panel_shows_the_page_its_state_and_every_page_to_pick() {
        let mut s = state();
        let runtime = |s: State| {
            let mut rt = exo_kit::proof::Proof::runtime(s, |s, _| row().w_full().h_full().children(s.panel.map(|kind| crate::panels::panel(s, kind))), (1440.0, 960.0), 1.0);
            exo_kit::proof::settle(&mut rt);
            rt
        };
        s.open_agent_watch();
        let rt = runtime(s);
        assert!(rt.presented("agent-watch-picture").is_none() && rt.presented("agent-watch-empty").is_some());

        let mut s = state();
        s.agents.pages.insert(TabId(1), page("Claude Code", "https://github.com/x", Instant::now()));
        s.agents.pages.insert(TabId(2), page("Claude Code", "https://docs.rs/y", Instant::now() - Duration::from_secs(5)));
        s.agents.runs.push(Run { id: 1, client: "Claude Code".into(), tab: Some(TabId(1)), cancel: Arc::new(AtomicBool::new(false)) });
        s.open_agent_watch();
        let mut rt = runtime(s);
        assert!(rt.presented("agent-watch-picture").is_some() && rt.presented("agent-watch-caption").is_some());
        assert!(rt.presented("agent-watch-stop").is_some() && rt.presented("agent-watch-settings").is_some());
        let (x, y) = rt.find("agent-watch-page-2").expect("second page row");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        exo_kit::proof::settle(&mut rt);
        assert_eq!(rt.state.watched_page(), Some(TabId(2)));
    }
}