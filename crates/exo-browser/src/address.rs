//! The address field's lines: open tabs, pages from history and bookmarks, a search, and the
//! inline completion of a site being typed.

use rune::{Key, KeyEvent, Tx};

use crate::model::{Pick, State};
use crate::urls;

const MAX_PICKS: usize = 7;

pub(crate) fn address_field(url: String) -> rune::TextEdit {
    rune::TextEdit::new(if url == "about:blank" { String::new() } else { url })
}

impl State {
    /// Keep the start of a long URL visible while the whole value is selected.
    pub fn select_address(&mut self) {
        self.address.set_selection(self.address.text.len(), 0);
    }

    /// A page can redirect or replace its URL after a click or Ctrl+L.
    /// Follow it until typing starts, keeping the first keystroke a replacement.
    pub fn sync_address(&mut self, url: String) {
        if self.editing_address { return }
        let e = &self.address;
        let selected = self.address_focused && e.anchor.min(e.focus) == 0 && e.anchor.max(e.focus) == e.text.len();
        self.address = address_field(url);
        if selected { self.select_address(); }
    }

    pub fn address_focus_changed(&mut self, focused: bool) {
        self.address_focused = focused;
        if focused {
            if self.active_tab().is_some_and(|t| !t.is_blank() && t.url == self.address.text) {
                self.select_address();
            }
        } else if self.active_tab().is_some_and(|t| !t.is_blank()) {
            // A draft cannot stand in for the page someone is looking at.
            // The page might have navigated while the field had focus.
            self.cancel_editing();
        } else {
            self.end_editing();
        }
    }

    /// Only abbreviate a URL reported by the active WebView. A typed
    /// address can run ahead of the page (or turn into a download).
    pub fn address_origin(&self) -> Option<std::borrow::Cow<'_, str>> {
        if self.address_focused || self.editing_address || self.focus_address { return None }
        let tab = self.active_tab()?;
        if tab.page.is_none() || tab.failed.is_some() || tab.page_url != tab.url || tab.url != self.address.text { return None }
        crate::icons::origin(&tab.page_url)
    }

    /// What was typed, without the selected inline completion after it.
    pub fn typed(&self) -> String {
        let e = &self.address;
        let (lo, hi) = (e.anchor.min(e.focus), e.anchor.max(e.focus));
        let text = if lo < hi && hi == e.text.len() { &e.text[..lo] } else { e.text.as_str() };
        text.trim_start().to_string()
    }

    /// Recomputes the lines when what is typed changed, and completes a site inline when the
    /// typing grew the text. True when the view should redraw.
    pub fn refresh_picks(&mut self) -> bool {
        if !self.editing_address {
            return if self.picks.is_empty() { false } else { self.picks.clear(); self.pick = None; true };
        }
        // While arrows walk the lines the field shows the highlighted one; the lines stay.
        if let Some(p) = self.pick.and_then(|i| self.picks.get(i)) && self.address.text == pick_text(p) { return false }
        let typed = self.typed();
        if typed == self.picked_for { return false }
        let grew = typed.len() > self.picked_for.len() && typed.starts_with(self.picked_for.as_str());
        let (picks, completion) = self.matches_for(&typed);
        self.picks = picks;
        self.pick = None;
        // Complete inline only while typing forward at the end, never after a deletion.
        let caret_at_end = self.address.anchor.max(self.address.focus) == self.address.text.len();
        if grew && caret_at_end && let Some(rest) = completion {
            let full = format!("{typed}{rest}");
            self.address.text = full.clone();
            self.address.set_selection(typed.len(), full.len());
        }
        self.picked_for = typed;
        true
    }

    pub(crate) fn matches_for(&self, typed: &str) -> (Vec<Pick>, Option<String>) {
        self.matches_for_tab(typed, self.active_tab())
    }

    pub(crate) fn matches_for_tab(&self, typed: &str, source: Option<&crate::model::Tab>) -> (Vec<Pick>, Option<String>) {
        let safe = urls::safe_input(typed);
        let typed = safe.as_ref();
        let q = typed.to_lowercase();
        let mut out = Vec::new();
        if q.is_empty() { return (out, None) }
        let private = source.is_some_and(|t| t.private);
        let active_key = source.map(|t| t.key);
        'spaces: for (si, sp) in self.spaces.iter().enumerate() {
            for t in &sp.tabs {
                if t.is_blank() || t.private != private || active_key == Some(t.key) { continue }
                let label = t.label();
                if label.to_lowercase().contains(&q) || urls::public_url(&t.url).to_lowercase().contains(&q) {
                    out.push(Pick::Tab { space: si, key: t.key, title: label, url: t.url.clone() });
                    if out.len() == 3 { break 'spaces }
                }
            }
        }
        if let Some(b) = urls::bang(typed) {
            out.push(if b.query.is_empty() { Pick::Go { url: b.url } } else { Pick::Search { query: b.query, url: b.url } });
            return (out, None);
        }
        let resolved = urls::resolve_with(typed, self.settings.search);
        let looks_like_address = !resolved.starts_with(&self.settings.search.query_url(""));
        let search = Pick::Search { query: typed.trim().to_string(), url: self.settings.search.query_url(&urls::encode(typed.trim())) };
        let mut pages = Vec::new();
        let mut completion = None;
        if !private && let Some(store) = &self.store {
            // One bounded query supplies both the rows and the inline suffix.
            let suggestions = store.suggest(typed, MAX_PICKS);
            if matches!(safe, std::borrow::Cow::Borrowed(_)) && !typed.contains(char::is_whitespace) {
                completion = suggestions.first().and_then(|s| s.inline_completion.clone()).filter(|r| !r.is_empty());
            }
            for sug in suggestions {
                if out.iter().any(|p| p.url() == sug.url) { continue }
                pages.push(Pick::Page { bookmark: sug.kind == exo_store::SuggestionKind::Bookmark, url: sug.url, title: sug.title });
            }
        }
        if looks_like_address {
            if !pages.iter().any(|p| p.url().trim_end_matches('/') == resolved.trim_end_matches('/')) {
                out.push(Pick::Go { url: resolved });
            }
            out.extend(pages);
            out.push(search);
        } else {
            out.push(search);
            out.extend(pages);
        }
        out.truncate(MAX_PICKS);
        (out, completion)
    }

    /// Keys in the address field before it sees them: arrows walk the lines, Esc gives the page
    /// its address back.
    pub fn address_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let n = self.picks.len();
        match ev.key {
            Key::Down | Key::Up if n > 0 => {
                let i = if ev.key == Key::Down { self.pick.map_or(0, |i| (i + 1) % n) }
                    else { self.pick.map_or(n - 1, |i| (i + n - 1) % n) };
                self.pick = Some(i);
                tx.scroll_into_view(format!("pick-{i}"));
                self.preview_pick();
                true
            }
            Key::Escape => {
                self.cancel_editing();
                tx.blur();
                // The page takes the keys again, unless a panel hides it: then the next Esc is
                // Exo's and closes the panel (a hidden page would swallow it).
                if self.panel.is_none() { self.with_page(|e, t| e.focus(t)); }
                true
            }
            Key::Enter if ev.mods.alt || ev.mods.ctrl => {
                // Alt+Enter opens in a new tab; Ctrl+Enter wraps a word in www. and .com.
                let typed = self.address.text.trim().to_string();
                let target = if ev.mods.ctrl && !typed.contains('.') && !typed.contains(char::is_whitespace) && !typed.is_empty() {
                    format!("https://www.{typed}.com")
                } else { typed };
                // A highlighted line opens as it is (a bang's search, say), not as the words shown.
                let picked = self.pick.and_then(|i| self.picks.get(i)).filter(|_| ev.mods.alt).map(|p| p.url().to_string());
                // The new tab is private when this one is.
                let private = self.active_tab().is_some_and(|t| t.private);
                if ev.mods.alt {
                    self.open_tab_with(&picked.unwrap_or_else(|| urls::resolve_with(&target, self.settings.search)), false, private);
                    self.focus_tab();
                } else { self.go(&target); }
                // The field lets the keys go, so the page can take them.
                tx.blur();
                true
            }
            _ => false,
        }
    }

    /// The highlighted line's address shows in the field while arrows walk the list.
    fn preview_pick(&mut self) {
        let Some(p) = self.pick.and_then(|i| self.picks.get(i)) else { return };
        let text = pick_text(p);
        let len = text.len();
        self.address.text = text;
        self.address.set_selection(len, len);
        self.editing_address = true;
    }

    /// Enter in the address field.
    pub fn submit_address(&mut self) {
        if let Some(p) = self.pick.and_then(|i| self.picks.get(i)).cloned() { self.take_pick(p); return }
        let input = self.address.text.clone();
        self.go(&input);
    }
}

fn pick_text(p: &Pick) -> String {
    match p { Pick::Search { query, .. } => query.clone(), other => other.url().to_string() }
}

#[cfg(test)]
mod tests {
    use crate::model::{Pick, State};
    use crate::settings::Settings;

    fn with_store() -> State {
        let mut s = State::from_session(None, Settings::default());
        let mut store = exo_store::Store::open_in_memory();
        for _ in 0..5 { store.record_visit("https://github.com/anomalyco", "Anomaly", 1_700_000_000); }
        store.record_visit("https://gitlab.com/", "GitLab", 1_700_000_000);
        s.store = Some(store);
        s
    }

    fn on_page(url: &str) -> State {
        let mut s = State::from_session(None, Settings::default());
        let tab = exo_webview::TabId(18);
        s.space_mut().tabs[0].page = Some(tab);
        s.focus_address = false;
        s.apply(exo_webview::Event::Url { tab, url: url.into() });
        s
    }

    #[test]
    fn blank_sync_empties_the_address_without_overwriting_a_draft() {
        let mut s = on_page("https://docs.test/");
        s.address_focus_changed(true);
        s.sync_address("about:blank".into());
        assert_eq!((&*s.address.text, s.address.anchor, s.address.focus), ("", 0, 0));
        s.sync_address("https://next.test/".into());
        assert_eq!(s.address.text, "https://next.test/");
        assert_eq!((s.address.anchor, s.address.focus), (s.address.text.len(), 0));
        s.editing_address = true;
        s.address = rune::TextEdit::new("unfinished search");
        s.sync_address("about:blank".into());
        assert_eq!(s.address.text, "unfinished search");
    }

    #[test]
    fn alt_enter_leaves_an_unfinished_space_rename_and_focuses_the_new_tab() {
        for private in [false, true] {
            let mut s = on_page("https://docs.test/");
            s.space_mut().tabs[0].private = private;
            s.renaming = Some((s.space().id, rune::TextEdit::new("Draft")));
            s.focus_key = Some("rename-space");
            s.address_focus_changed(true);
            s.editing_address = true;
            s.address = rune::TextEdit::new("https://other.test/page");
            let event = rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods { alt: true, ..Default::default() } };
            assert!(s.address_key(&event, &mut rune::Tx::default()));
            let opened = s.active_tab().unwrap();
            assert_eq!(opened.url, "https://other.test/page");
            assert_eq!(opened.private, private);
            assert!(!s.address_focused && !s.editing_address && s.renaming.is_none() && s.focus_key.is_none());
            assert_eq!(s.focus_when_made, Some(opened.key));
            assert_eq!(s.space().name, "Home");
        }
    }

    #[test]
    fn leaving_an_unsubmitted_draft_restores_the_actual_page_even_after_a_redirect() {
        let mut s = on_page("https://docs.test/old");
        s.address_focus_changed(true);
        s.editing_address = true;
        s.address = rune::TextEdit::new("https://different.test/");
        let real = "https://docs.test/new";
        let tab = s.active_page().unwrap();
        s.apply(exo_webview::Event::Url { tab, url: real.into() });
        assert_eq!(s.address.text, "https://different.test/");
        s.address_focus_changed(false);
        assert_eq!(s.address.text, real);
        assert!(!s.editing_address && !s.address_focused && s.picks.is_empty());

        s.new_tab();
        s.address_focus_changed(true);
        s.editing_address = true;
        s.address = rune::TextEdit::new("unfinished search");
        s.address_focus_changed(false);
        assert_eq!(s.address.text, "unfinished search");
    }

    #[test]
    fn a_late_page_url_preserves_the_full_selection_before_the_first_keystroke() {
        let mut s = on_page("https://docs.test/");
        s.address_focus_changed(true);
        let tab = s.active_page().unwrap();
        let next = "https://docs.test/guide?section=2";
        s.apply(exo_webview::Event::Url { tab, url: next.into() });
        assert_eq!(s.address.text, next);
        assert_eq!((s.address.anchor, s.address.focus), (next.len(), 0));

        let redirected = "https://docs.test/actual";
        s.apply(exo_webview::Event::Navigated { tab, ok: true, url: redirected.into() });
        assert_eq!(s.address.text, redirected);
        assert_eq!((s.address.anchor, s.address.focus), (redirected.len(), 0));
        s.address_focus_changed(false);
        assert_eq!(s.address_origin().as_deref(), Some("https://docs.test"));
    }

    #[test]
    fn the_address_selection_starts_at_the_origin_and_still_covers_every_byte() {
        let url = "https://www.example.test:8443/guide/日本語?q=three#section";
        let mut s = on_page(url);
        s.select_address();
        assert_eq!(s.address.text, url);
        assert_eq!((s.address.anchor, s.address.focus), (url.len(), 0));
        assert_eq!(s.typed(), "");
    }

    #[test]
    fn only_a_reported_idle_address_can_show_its_origin() {
        let url = "http://www.example.test:8080/docs?q=private#part";
        let mut s = on_page(url);
        assert_eq!(s.address_origin().as_deref(), Some("http://www.example.test:8080"));
        s.address_focus_changed(true);
        assert!(s.address_origin().is_none());
        assert_eq!((s.address.anchor, s.address.focus), (url.len(), 0));
        s.address_focus_changed(false);
        s.go("https://elsewhere.test/download");
        assert!(s.address_origin().is_none());
        let mut s = on_page("https://user:pw@safe.test/page");
        assert_eq!(s.address_origin().as_deref(), Some("https://safe.test"));
        s.editing_address = true;
        assert!(s.address_origin().is_none());
        for other in ["about:blank", "file:///C:/guide.pdf", "data:text/html,hello"] {
            assert!(on_page(other).address_origin().is_none());
        }
    }

    #[test]
    fn words_search_first_and_addresses_go_first() {
        let s = with_store();
        let picks = s.matches_for("rust borrow").0;
        assert!(matches!(picks.first(), Some(Pick::Search { query, .. }) if query == "rust borrow"));
        let picks = s.matches_for("example.com").0;
        assert!(matches!(picks.first(), Some(Pick::Go { url }) if url == "https://example.com"), "{picks:?}");
        assert!(picks.iter().any(|p| matches!(p, Pick::Search { .. })));
    }

    #[test]
    fn pasted_logins_have_no_search_or_autocomplete_copy() {
        let s = with_store();
        for input in ["https://user:needle@example.test/docs", "user:needle@example.test/docs",
            "user:needle@intranet/docs", "https://user:needle@", "read https://user:needle@host/docs !g",
            "!g user:needle@example.test/docs", "read user:needle@example.test/docs", "user:needle@host !g",
            "!g view-source:https://user:needle@example.test/", "!g //user:needle@example.test/",
            r#"!g "//user:needle@example.test/""#, r"!g '/\user:needle@example.test/'",
            r"!g https:\/user:needle@example.test/", r"!g alice:needle@example.test/?next=/\contact@example.org"] {
            let (picks, completion) = s.matches_for(input);
            assert!(!picks.is_empty());
            assert!(!format!("{picks:?} {completion:?}").contains("needle"));
            assert!(!crate::urls::resolve(input).contains("needle"));
        }
        assert_eq!(crate::urls::resolve("https://example.test/me@home"), "https://example.test/me@home");
        assert_eq!(crate::urls::resolve(r"C:\Users\alice@example.com\report.pdf"), "file:///C:/Users/alice@example.com/report.pdf");
        assert_eq!(crate::urls::resolve(r"\\server\alice@example.com\report.pdf"), "file://server/alice@example.com/report.pdf");
        assert_eq!(crate::urls::resolve("alice@example.com"), "https://www.google.com/search?q=alice%40example.com");
    }

    #[test]
    fn history_shows_and_completes_inline() {
        let mut s = with_store();
        let picks = s.matches_for("git").0;
        assert!(picks.iter().any(|p| p.url().starts_with("https://github.com")), "{picks:?}");
        s.editing_address = true;
        s.address = rune::TextEdit::new("gi".to_string());
        s.address.set_selection(2, 2);
        s.refresh_picks();
        s.address.text = "git".into();
        s.address.set_selection(3, 3);
        s.refresh_picks();
        assert!(s.address.text.starts_with("github.com"), "{}", s.address.text);
        assert_eq!(s.typed(), "git");
        // Deleting the completion doesn't bring it back.
        s.address.text = "git".into();
        s.address.set_selection(3, 3);
        s.refresh_picks();
        assert_eq!(s.address.text, "git");
    }

    #[test]
    fn open_tabs_are_offered() {
        let mut s = with_store();
        s.open_tab("https://docs.rs/rune", true);
        s.space_mut().tabs.iter_mut().for_each(|t| if t.url.contains("docs.rs") { t.title = "Rune docs".into() });
        let picks = s.matches_for("rune").0;
        assert!(matches!(picks.first(), Some(Pick::Tab { title, .. }) if title == "Rune docs"), "{picks:?}");
        s.new_private_tab();
        assert!(!s.matches_for("rune").0.iter().any(|p| matches!(p, Pick::Tab { .. })));
        assert!(s.matches_for("git").1.is_none());
    }
}