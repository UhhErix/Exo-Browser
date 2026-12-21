//! The built-in blocker, shared by the engine's request filter and the shell.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use exo_shield::Shield;
use exo_webview::{RequestFilter, ResourceKind};

/// Filter lists older than this are fetched again at launch, in the background.
const LIST_MAX_AGE: Duration = Duration::from_secs(4 * 24 * 3600);

pub fn dir() -> PathBuf { crate::session::data_dir().join("Shield") }

pub struct Filter(pub Rc<RefCell<Shield>>);

impl RequestFilter for Filter {
    fn is_enabled(&self) -> bool {
        self.0.try_borrow().is_ok_and(|s| s.is_enabled())
    }

    fn should_block(&self, url: &str, page_url: &str, kind: ResourceKind) -> bool {
        // Never wait on the shell: if it is mid-update, let the request through.
        self.0.try_borrow().is_ok_and(|s| s.should_block(url, page_url, kind_name(kind)))
    }
}

fn kind_name(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Document => "document",
        ResourceKind::Stylesheet => "stylesheet",
        ResourceKind::Image => "image",
        ResourceKind::Media => "media",
        ResourceKind::Font => "font",
        ResourceKind::Script => "script",
        ResourceKind::XmlHttpRequest => "xmlhttprequest",
        ResourceKind::Fetch => "fetch",
        ResourceKind::WebSocket => "websocket",
        ResourceKind::Ping | ResourceKind::CspViolationReport => "ping",
        ResourceKind::TextTrack | ResourceKind::EventSource | ResourceKind::Manifest
        | ResourceKind::SignedExchange | ResourceKind::Other => "other",
    }
}

/// Fetches fresh lists on a background thread; `done` is set when a rebuilt engine is on disk.
pub fn update_in_background(done: Arc<Mutex<bool>>, wake: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        match Shield::update_lists(&dir(), LIST_MAX_AGE) {
            Ok(report) if !report.skipped_fresh => {
                *done.lock().unwrap_or_else(|e| e.into_inner()) = true;
                wake();
            }
            Ok(_) => {}
            Err(e) => eprintln!("exo-browser: filter lists not updated: {e}"),
        }
    });
}

/// The element picker runs in a separate JavaScript world. Its result comes
/// from WebView2's own callback. A page message can never propose a rule.
pub struct Picker {
    page: exo_webview::TabId,
    document: u64,
    site: String,
    ticket: String,
    deadline: std::time::Instant,
    step: Step,
    reply: Rc<std::cell::Cell<Option<Result<String, String>>>>,
}

enum Step {
    Frame,
    World(String),
    Verify(String, i64),
    Choosing(i64),
    Confirm(i64, String),
}

type Call = (&'static str, serde_json::Value);

fn frame() -> Call { ("Page.getFrameTree", serde_json::json!({})) }

fn evaluate(world: i64, expression: &str) -> Call {
    ("Runtime.evaluate", serde_json::json!({
        "contextId": world, "expression": expression, "awaitPromise": true, "returnByValue": true,
    }))
}

impl Picker {
    fn send(&self, engine: &exo_webview::Engine, (method, params): Call) {
        let reply = self.reply.clone();
        let wake = crate::waker();
        engine.cdp(self.page, method, &params.to_string(), Box::new(move |answer| {
            reply.set(Some(answer));
            if let Some(wake) = wake { wake(); }
        }));
    }

    /// One outstanding request. A late callback belongs only to this picker.
    fn advance(&mut self, response: &str) -> Result<Option<Call>, ()> {
        use serde_json::json;
        let v: serde_json::Value = serde_json::from_str(response).map_err(|_| ())?;
        let top = &v["frameTree"]["frame"];
        let call = match &self.step {
            Step::Frame => {
                let id = top["id"].as_str().ok_or(())?;
                self.step = Step::World(top["loaderId"].as_str().ok_or(())?.to_owned());
                ("Page.createIsolatedWorld", json!({ "frameId": id, "worldName": "exo-picker" }))
            }
            Step::World(loader) => {
                let world = v["executionContextId"].as_i64().filter(|id| *id > 0).ok_or(())?;
                self.step = Step::Verify(loader.clone(), world);
                frame()
            }
            Step::Verify(loader, world) => {
                if top["loaderId"].as_str() != Some(loader) { return Err(()) }
                let call = evaluate(*world, exo_shield::PICKER_JS);
                self.step = Step::Choosing(*world);
                call
            }
            Step::Choosing(world) => {
                let selector = v["result"]["value"].as_str().ok_or(())?.trim();
                if selector.is_empty() { return Ok(None) }
                if !exo_shield::valid_selector(selector) { return Err(()) }
                let call = evaluate(*world, "window.__exoShieldPickerClosed");
                self.step = Step::Confirm(*world, selector.to_owned());
                self.deadline = std::time::Instant::now() + Duration::from_secs(45);
                call
            }
            Step::Confirm(..) => return Ok(None), // Esc, timeout, or leaving the document
        };
        Ok(Some(call))
    }

    fn finish(self, engine: &exo_webview::Engine, keep: bool) {
        let world = match self.step {
            Step::Choosing(id) | Step::Confirm(id, _) => id,
            _ => return,
        };
        if engine.document_id(self.page) != Some(self.document) { return }
        let (method, params) = evaluate(world, &format!("window.__exoShieldPickerCleanup?.({keep})"));
        engine.cdp(self.page, method, &params.to_string(), Box::new(|_| {}));
    }
}

impl crate::model::State {
    pub fn can_pick_element(&self) -> bool {
        self.panel.is_none() && !self.page_fullscreen && crate::menus::site(self).is_some_and(|site| {
            self.shield.as_ref().is_some_and(|b| {
                let b = b.borrow();
                b.prefs().enabled && !b.prefs().allowed_sites.contains(&site)
            })
        })
    }

    pub fn pick_element(&mut self) {
        self.cancel_picker();
        if !self.can_pick_element() { return }
        let Some(site) = crate::menus::site(self) else { return };
        let Some(page) = self.active_page() else { return };
        let Some(engine) = self.engine.clone() else { return };
        let Some(document) = engine.interactive_document(page) else { return };
        let Some(ticket) = crate::agent::new_token() else { return };
        let picker = Picker {
            page, document, site, ticket, step: Step::Frame, reply: Default::default(),
            deadline: std::time::Instant::now() + Duration::from_secs(120),
        };
        self.end_peek();
        picker.send(&engine, frame());
        self.picker = Some(picker);
    }

    fn current_picker(&self) -> Option<&Picker> {
        let p = self.picker.as_ref()?;
        (p.deadline > std::time::Instant::now() && self.panel.is_none() && self.menu.is_none()
            && !self.page_fullscreen && self.active_page() == Some(p.page)
            && self.active_tab()?.document == Some(p.document) && crate::menus::site(self)? == p.site)
            .then_some(p)
    }

    pub fn tend_picker(&mut self) -> bool {
        if self.picker.is_none() { return false }
        let Some(current) = self.current_picker() else { self.cancel_picker(); return true };
        let Some(result) = current.reply.take() else { return false };
        let Some(p) = self.picker.as_mut() else { return false };
        match result.map_err(|_| ()).and_then(|response| p.advance(&response)) {
            Ok(Some(call)) => if let Some(engine) = &self.engine { p.send(engine, call); },
            Ok(None) => self.cancel_picker(),
            Err(()) => {
                self.cancel_picker();
                self.say("Couldn't hide this element.");
            }
        }
        true
    }

    pub fn picker_wait(&self) -> Option<Duration> {
        self.picker.as_ref().map(|p| p.deadline.saturating_duration_since(std::time::Instant::now()))
    }

    pub fn hide_prompt(&self) -> Option<(&str, &str)> {
        let p = self.current_picker()?;
        matches!(p.step, Step::Confirm(..)).then_some((&p.site, &p.ticket))
    }

    pub fn cancel_picker(&mut self) {
        if let Some(p) = self.picker.take() && let Some(e) = &self.engine { p.finish(e, false); }
    }

    pub fn answer_hide(&mut self, ticket: &str, save: bool) {
        if !self.hide_prompt().is_some_and(|(_, id)| id == ticket) { return }
        let (Some(p), Some(e)) = (self.picker.take(), &self.engine) else { return };
        let Step::Confirm(_, selector) = &p.step else { return };
        let kept = save && self.can_pick_element() && self.shield.as_ref().is_some_and(|b| {
            b.borrow_mut().save_hidden(&p.site, selector, &dir()).is_ok()
        });
        p.finish(e, kept);
        if save { self.say(if kept { "Hidden on this site." } else { "Couldn't save this change." }); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exo_webview::TabId;

    fn picker() -> Picker {
        Picker {
            page: TabId(5), document: 9, site: "news.example".into(), ticket: "native".into(),
            step: Step::Frame, reply: Default::default(),
            deadline: std::time::Instant::now() + Duration::from_secs(120),
        }
    }

    #[test]
    fn isolate_and_recheck_the_document_before_starting_the_picker() {
        let tree = r#"{"frameTree":{"frame":{"id":"top","loaderId":"doc"}}}"#;
        for moved in [true, false] {
            let mut p = picker();
            let (_, args) = p.advance(tree).unwrap().unwrap();
            assert_eq!(args["frameId"], "top");
            assert_eq!(p.advance(r#"{"executionContextId":23}"#).unwrap().unwrap().0, "Page.getFrameTree");
            if moved {
                assert!(p.advance(&tree.replace("doc", "new")).is_err());
                continue;
            }
            let (_, args) = p.advance(tree).unwrap().unwrap();
            assert_eq!(args["contextId"], 23);
            assert_eq!(args["awaitPromise"], true);
            assert!(!exo_shield::PICKER_JS.contains("postMessage"));
            assert!(p.advance(r#"{"result":{"value":"div { color: red; }"}}"#).is_err());
            p.advance(r#"{"result":{"value":"div.ad"}}"#).unwrap();
            assert!(matches!(p.step, Step::Confirm(23, ref s) if s == "div.ad"));
        }
    }

    #[test]
    fn picker_is_revoked_on_a_new_document_or_private_tab() {
        let mut s = crate::model::State::from_session(None, Default::default());
        let url = "https://news.example/article";
        s.open_tab(url, false);
        let i = s.space().active;
        let tab = &mut s.space_mut().tabs[i];
        tab.page = Some(TabId(5));
        tab.page_url = url.into();
        tab.document = Some(9);
        s.picker = Some(Picker { step: Step::Confirm(1, "div.ad".into()), ..picker() });
        s.apply(exo_webview::Event::Navigated { tab: TabId(5), url: url.into(), ok: true });
        assert_eq!(s.hide_prompt(), Some(("news.example", "native")));
        s.answer_hide("stale", true);
        assert!(s.hide_prompt().is_some());
        s.apply(exo_webview::Event::Document { tab: TabId(5), id: 10 });
        assert!(s.tend_picker());
        assert!(s.picker.is_none());
        s.picker = Some(Picker { document: 10, ..picker() });
        s.space_mut().tabs[i].private = true;
        assert!(s.tend_picker());
        assert!(s.picker.is_none());
        assert!(!s.can_pick_element());
    }
}
