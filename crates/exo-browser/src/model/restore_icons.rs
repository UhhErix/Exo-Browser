//! Restore each site's artwork once for all its saved tabs. The window can
//! draw and accept input while the icon worker checks the disk and PNGs.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Weak, mpsc};

use super::{SiteIcon, Space, Tab};
use crate::icons;

#[derive(Default)]
pub(super) struct RestoreIcons {
    through: u64,
    pending: HashSet<String>,
    reading: Option<Reading>,
}

struct Reading {
    rx: mpsc::Receiver<Vec<SiteIcon>>,
    live: Arc<()>,
}

impl RestoreIcons {
    pub(super) fn remember(&mut self, tab: &Tab) {
        if tab.private { return }
        self.through = self.through.max(tab.key);
        let mut add = |url: &str| {
            if let Some(site) = icons::origin(url) && !self.pending.contains(site.as_ref()) {
                self.pending.insert(site.into_owned());
            }
        };
        add(&tab.url);
        if tab.pinned && tab.home_url != tab.url { add(&tab.home_url); }
    }

    /// A large session can span hundreds of sites. Deliver the first rows
    /// and the area around the active tab without waiting for other spaces.
    fn first_sites(&mut self, space: &Space) -> HashSet<String> {
        if self.pending.len() <= 48 { return HashSet::new() }
        let near = space.active.saturating_sub(24);
        space.tabs.iter().take(24).chain(space.tabs.iter().skip(near).take(48))
            .filter(|t| !t.private && t.key <= self.through)
            .filter_map(|t| self.pending.take(icons::origin(&t.url)?.as_ref()))
            .collect()
    }

    /// Start on the first poll, when Rune's waker is installed. A clear
    /// drops the receiver, even if the answer was already in the queue.
    pub(super) fn poll(&mut self, spaces: &mut [Space], current: usize) -> bool {
        if !self.pending.is_empty() {
            let first = self.first_sites(&spaces[current]);
            let rest = std::mem::take(&mut self.pending);
            let wake = crate::waker();
            let (tx, rx) = mpsc::channel();
            let reading = Reading { rx, live: Arc::new(()) };
            let live = Arc::downgrade(&reading.live);
            self.reading = Some(reading);
            let mut groups = [first, rest].into_iter().filter(|g| !g.is_empty()).map(HashSet::into_iter).peekable();
            let mut ready = Vec::new();
            icons::restore_in_steps(move || {
                let Some(sites) = groups.peek_mut() else { return false };
                // Yield the disk worker frequently while coalescing UI
                // updates into at most two deliveries per session.
                let Some(batch) = read(sites.by_ref().take(8), &live, icons::recall) else { return false };
                ready.extend(batch);
                if sites.len() == 0 {
                    groups.next();
                    if tx.send(std::mem::take(&mut ready)).is_err() { return false }
                    if let Some(w) = &wake { w(); }
                }
                groups.peek().is_some()
            });
            return false
        }
        let Some(reading) = &self.reading else { return false };
        let mut icons = Vec::new();
        loop {
            match reading.rx.try_recv() {
                Ok(batch) => icons.extend(batch),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => { self.reading = None; break }
            }
        }
        self.apply(spaces, icons)
    }

    fn apply(&self, spaces: &mut [Space], batch: Vec<SiteIcon>) -> bool {
        if batch.is_empty() { return false }
        let icons: HashMap<_, _> = batch.into_iter().map(|icon| (icon.site.clone(), Rc::new(icon))).collect();
        let find = |url: &str| icons.get(icons::origin(url)?.as_ref()).cloned();
        let mut changed = false;
        for tab in spaces.iter_mut().flat_map(|s| &mut s.tabs) {
            // A new tab, a pin reset or a real WebView2 icon can precede
            // the worker's reply. Only fill empty slots at matching origins.
            if tab.private || tab.key > self.through { continue }
            if tab.icon.is_none() && tab.current_icon().is_none() && let Some(icon) = find(&tab.url) {
                tab.icon = Some(icon);
                changed = true;
            }
            if tab.pinned && tab.home_icon.is_none() && let Some(icon) = find(&tab.home_url) {
                tab.home_icon = Some(icon);
                changed = true;
            }
        }
        changed
    }
}

fn read(
    sites: impl IntoIterator<Item = String>, live: &Weak<()>, mut load: impl FnMut(&str) -> Option<rune::Pixels>,
) -> Option<Vec<SiteIcon>> {
    let mut out = Vec::new();
    for site in sites {
        if live.strong_count() == 0 { return None }
        let Some(image) = load(&site) else { continue };
        let dark = icons::dark_copy(&image);
        out.push(SiteIcon { site: site.into(), request: 0, image, dark });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::State;
    use crate::session::{SavedSpace, SavedTab, Session};

    fn restored() -> State {
        let tabs = [
            ("https://SAME.test/path", "https://home.test/top", true),
            ("https://same.test/page?x=1", "https://same.test/page", true),
            ("https://same.test/other", "", false),
            ("http://same.test/other", "", false),
            ("https://same.test:444/other", "", false),
            ("file:///C:/report.html", "", false),
        ].into_iter().map(|(url, home, pinned)| SavedTab {
            url: url.into(), home_url: home.into(), pinned, ..Default::default()
        }).collect();
        let space = SavedSpace { tabs, active: 1, ..Default::default() };
        State::from_session(Some(Session { spaces: vec![space], ..Default::default() }), Default::default())
    }

    fn image(value: u8) -> rune::Pixels { rune::Pixels::from_rgba(1, 1, vec![value, 101, 122, 255]) }
    fn red(icon: &SiteIcon) -> u8 { icon.image.to_rgba().unwrap().2[0] }

    fn batch(s: &mut State) -> Vec<SiteIcon> {
        let sites = std::mem::take(&mut s.restore_icons.pending);
        let mut seen = HashSet::new();
        let live = Arc::new(());
        let got = read(sites, &Arc::downgrade(&live), |site| {
            assert!(seen.insert(site.to_string()), "read twice: {site}");
            match site {
                "https://same.test" => Some(image(7)),
                "https://home.test" => Some(image(19)),
                "http://same.test" => Some(image(68)),
                "https://same.test:444" => None,
                other => panic!("unexpected origin {other}"),
            }
        }).unwrap();
        assert_eq!(seen.len(), 4);
        got
    }

    #[test]
    fn shared_origins_are_read_once_and_pin_homes_remain_independent() {
        let mut s = restored();
        assert!(s.space().tabs.iter().all(|t| t.icon.is_none() && t.home_icon.is_none()));
        let got = batch(&mut s);
        assert!(s.restore_icons.apply(&mut s.spaces, got));
        let tabs = &s.space().tabs;
        let shared = tabs[0].current_icon().unwrap();
        assert_eq!(red(shared), 7);
        assert!(Rc::ptr_eq(shared, tabs[1].current_icon().unwrap()));
        assert!(Rc::ptr_eq(shared, tabs[1].home_icon.as_ref().unwrap()));
        assert!(Rc::ptr_eq(shared, tabs[2].current_icon().unwrap()));
        assert_eq!(red(tabs[3].current_icon().unwrap()), 68);
        assert!(tabs[4].current_icon().is_none() && tabs[5].current_icon().is_none());
        s.close(0);
        assert_eq!(red(s.space().tabs[0].current_icon().unwrap()), 19);
        assert_eq!(s.space().tabs[0].url, "https://home.test/top");
    }

    #[test]
    fn a_delayed_batch_cannot_replace_a_page_reply_or_cross_the_private_boundary() {
        let mut s = restored();
        let got = batch(&mut s);
        let tab = &mut s.space_mut().tabs[0];
        tab.icon = Some(SiteIcon::new(&tab.url, 9, image(99)));
        tab.home_icon = Some(SiteIcon::new(&tab.home_url, 12, image(88)));
        s.space_mut().tabs[1].url = "https://unrelated.test/".into();
        s.space_mut().tabs[2].private = true;
        s.open_tab_with("https://same.test/private", false, true);
        s.open_tab("https://same.test/created", false);
        s.restore_icons.apply(&mut s.spaces, got);
        let tabs = &s.space().tabs;
        assert_eq!(red(tabs[0].current_icon().unwrap()), 99);
        assert_eq!(red(tabs[0].home_icon.as_ref().unwrap()), 88);
        assert!(tabs[1].current_icon().is_none());
        assert!(tabs.iter().filter(|t| t.private).all(|t| t.current_icon().is_none()));
        assert!(s.active_tab().unwrap().current_icon().is_none());
    }

    #[test]
    fn a_large_restore_delivers_the_front_space_first_without_rereading_sites() {
        let space = |id: usize| SavedSpace {
            active: 90,
            tabs: (0..160).map(|i| SavedTab {
                url: format!("https://site-{id}-{i}.test/"), ..Default::default()
            }).collect(),
            ..Default::default()
        };
        let mut s = State::from_session(Some(Session {
            current: 1, spaces: vec![space(0), space(1)], ..Default::default()
        }), Default::default());
        let first = s.restore_icons.first_sites(&s.spaces[s.current]);
        let rest = &s.restore_icons.pending;
        for i in [0, 8, 89, 90, 91] { assert!(first.contains(&format!("https://site-1-{i}.test"))); }
        assert!(rest.contains("https://site-0-90.test"));
        assert!(rest.contains("https://site-1-159.test"));
        assert!(first.is_disjoint(rest));
        assert_eq!(first.len() + rest.len(), 320);
    }

    #[test]
    fn a_pin_returning_home_before_delivery_keeps_its_newer_home_icon() {
        let mut s = restored();
        let got = batch(&mut s);
        let tab = &mut s.space_mut().tabs[0];
        tab.home_icon = Some(SiteIcon::new(&tab.home_url, 12, image(88)));
        tab.url = tab.home_url.clone();
        assert_eq!(red(tab.current_icon().unwrap()), 88);
        s.restore_icons.apply(&mut s.spaces, got);
        assert_eq!(red(s.space().tabs[0].current_icon().unwrap()), 88);
    }

    #[test]
    fn dropping_the_restore_cancels_running_reads_and_discards_delivered_results() {
        let mut s = restored();
        let sites = s.restore_icons.pending.clone();
        let mut live = Some(Arc::new(()));
        let mut count = 0;
        let got = read(sites, &Arc::downgrade(live.as_ref().unwrap()), |_| {
            count += 1;
            live.take();
            Some(image(44))
        });
        assert!(got.is_none());
        assert_eq!(count, 1);
        let got = batch(&mut s);
        let (tx, rx) = mpsc::channel();
        s.restore_icons.reading = Some(Reading { rx, live: Arc::new(()) });
        tx.send(got).unwrap();
        s.cancel_icon_restore();
        assert!(!s.restore_icons.poll(&mut s.spaces, s.current));
        assert!(s.space().tabs.iter().all(|t| t.current_icon().is_none() && t.home_icon.is_none()));
    }
}
