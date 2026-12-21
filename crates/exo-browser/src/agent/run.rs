//! Runs an agent's steps on its pipe thread. Each step is a few DevTools calls passed through the
//! UI thread; waiting, retrying and deadlines happen here, so the window never waits on an agent.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use exo_webview::TabId;
use serde_json::{Value, json};

use super::{Ask, InputDocument, PAGE_JS, Queue};
use super::CdpMode::{self, Action, Read, ReleaseObject};

static RUNS: AtomicU64 = AtomicU64::new(1);

/// Each page's isolated world, made on first use and again after the page moves to a new
/// document.
static WORLDS: Mutex<Option<HashMap<u64, World>>> = Mutex::new(None);

/// One run at a time per agent: two runs never interleave input on the same page.
static CLIENTS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);

#[derive(Clone)]
struct World {
    /// The execution context id DevTools gave it.
    id: i64,
    /// A secret set in the world when it was made; every call checks it first, so a context id
    /// reused by another world (after the page's process changed) runs nothing there.
    token: String,
}

impl World {
    /// The page library was installed together with the secret. Send only
    /// the call on subsequent round trips. An old or recycled context must
    /// fail the check before *any* part of the requested call runs.
    fn expression(&self, call: &str) -> String {
        format!("if (globalThis.__exoWorld !== {} || !globalThis.__exo) throw new Error('exo-agent: context lost');\n({call})", json!(self.token))
    }
}

/// Where each page's next document starts numbering refs: past every ref handed out on its
/// earlier documents, so one from an earlier page is never taken for a control on this one.
/// (A document that gave none out, like the blank one a page starts on, leaves it where it was.)
static BASES: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);
/// Ref numbers move on in round steps of this (e1000, e2000), so they stay short to read.
const REF_STEP: u64 = 1000;

const CALL: Duration = Duration::from_secs(20);
/// The most text one step returns (characters), and the most outline.
const MAX_TEXT: u64 = 200_000;
const MAX_OUTLINE: u64 = 40_000;
/// The most one answer carries in all (the CLI reads 8 MiB at most).
const MAX_ANSWER: usize = 6 << 20;
/// A full-page picture's most CSS pixels.
const MAX_SHOT_AREA: f64 = 24_000_000.0;

/// A page's document mark and address (see `Ctx::mark`).
type Mark = (Option<String>, Option<String>);

/// How a wait for a page's load ended.
#[derive(PartialEq)]
enum Load { Done, StillLoading, Failed }

/// Decide before dispatch: a malformed wait must never send a click or key.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ActionWait { Brief, Navigation, None }

impl ActionWait {
    fn parse(step: &Value) -> Result<Self, String> {
        match step.get("wait") {
            None | Some(Value::Null) => Ok(Self::Brief),
            Some(Value::String(s)) if s.is_empty() => Ok(Self::Brief),
            Some(Value::String(s)) if s == "nav" => Ok(Self::Navigation),
            Some(Value::String(s)) if s == "none" => Ok(Self::None),
            _ => Err("click and press accept wait: \"nav\" or \"none\", or omit it for a short pause".into()),
        }
    }
}

struct Ctx<'a> {
    queue: &'a Queue,
    client: &'a str,
    names: HashMap<String, TabId>,
    at: Option<TabId>,
    unfinished: Option<InputDocument>,
    cancel: Arc<AtomicBool>,
    id: u64,
}

pub fn run(queue: &Queue, client: &str, steps: &Value) -> Value {
    let started = Instant::now();
    let Some(steps) = steps.as_array() else { return json!({ "ok": false, "error": "steps must be a list" }) };
    if steps.len() > 200 { return json!({ "ok": false, "error": "200 steps at most in one run" }) }
    let id = RUNS.fetch_add(1, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    // Known (and stoppable) before it waits its turn.
    if let Err(e) = queue.ask(Ask::RunStarted { id, client: client.to_string(), cancel: cancel.clone() }, Duration::from_secs(5)) {
        // The UI may have registered the run just as the worker timed out.
        // Removal by ID is harmless if it never started. Don't wait again.
        drop(queue.submit(Ask::RunEnded { id, unfinished: None }, Instant::now(), None));
        return json!({ "ok": false, "error": e, "ms": started.elapsed().as_millis() as u64 });
    }
    let lock = CLIENTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new)
        .entry(client.to_string()).or_default().clone();
    let _one_at_a_time = lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut ctx = Ctx { queue, client, names: HashMap::new(), at: None, unfinished: None, cancel, id };
    let mut out = Vec::new();
    let mut failed = None;
    let mut size = 0usize;
    for (i, step) in steps.iter().enumerate() {
        if ctx.cancel.load(Ordering::SeqCst) { failed = Some((i, "stopped by the user".to_string())); break }
        match ctx.step(step) {
            // Counted as sent: escaped, as JSON carries it.
            Ok(Some(text)) if size + sent_len(&text) > MAX_ANSWER => {
                failed = Some((i, format!("the answer would pass {} MB; ask for less (max, budget) or split the run", MAX_ANSWER >> 20)));
                break;
            }
            Ok(Some(text)) => {
                size += sent_len(&text);
                let mut o = json!({ "step": i, "text": text });
                if s(step, "do") == Some("shot") { o["shot"] = Value::Bool(true); }
                out.push(o);
            }
            Ok(None) => {}
            Err(e) => { failed = Some((i, e)); break }
        }
    }
    let ended = queue.ask(Ask::RunEnded { id, unfinished: ctx.unfinished.take() }, Duration::from_secs(5));
    if matches!(ended, Ok(Value::Bool(true))) && let Some((_, error)) = &mut failed {
        *error = "input interrupted: Exo closed this agent page to reset the input. The action may have taken effect; check before repeating it".into();
    }
    let ms = started.elapsed().as_millis() as u64;
    match failed {
        None => json!({ "ok": true, "out": out, "ms": ms }),
        Some((i, e)) => json!({ "ok": false, "out": out, "step": i, "error": e, "ms": ms }),
    }
}

/// A text's length once written as a JSON string.
fn sent_len(text: &str) -> usize {
    text.chars().map(|c| match c { '"' | '\\' | '\n' | '\r' | '\t' => 2, c if (c as u32) < 0x20 => 6, c => c.len_utf8() }).sum::<usize>() + 2
}

/// A DevTools answer: the UI thread passes its text along, parsed here, off the UI thread.
fn parsed(v: Value) -> Result<Value, String> {
    match v { Value::String(text) => serde_json::from_str(&text).map_err(|e| e.to_string()), other => Ok(other) }
}

fn s<'v>(step: &'v Value, key: &str) -> Option<&'v str> { step.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()) }

/// Keep page-supplied metadata consistent with the tab list. In particular
/// remove login details before truncation can hide the trailing `@host`.
fn page_label(info: &Value, title_limit: usize, url_limit: usize) -> String {
    let title = exo_url::clean_title(info["title"].as_str().unwrap_or(""));
    let href = exo_url::without_userinfo(info["href"].as_str().unwrap_or(""));
    format!("\"{}\" {}", short(&title, title_limit), short(&href, url_limit))
}

/// A small outline can be requested after any action, including in a batch.
/// The cursor counts matching lines, so continuing a filtered outline does
/// not require reading the rest of the document into the agent's context.
fn outline_options(step: &Value) -> Result<Value, String> {
    let number = |field: &str| match step.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n.as_u64().map(Some).ok_or_else(|| format!("{field} must be a nonnegative integer")),
    };
    let budget = number("budget")?.map(|b| b.clamp(256, MAX_OUTLINE));
    let more = number("more")?;
    let filter = match step.get("match") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.chars().count() <= 512 => Some(t),
        Some(_) => return Err("match must be text (512 characters at most)".into()),
    };
    Ok(json!({ "in": step.get("in"), "more": more, "full": step.get("full"), "budget": budget, "match": filter }))
}

impl Ctx<'_> {
    fn ask(&self, ask: Ask) -> Result<Value, String> { self.queue.ask_for(ask, CALL, Some(self.cancel.clone())) }

    fn cdp(&self, tab: TabId, mode: CdpMode, method: &'static str, params: Value) -> Result<Value, String> {
        let release = mode.cleanup();
        let ask = Ask::Cdp { client: self.client.to_string(), tab, method, params: params.to_string(), mode };
        let reply = if release { self.queue.ask(ask, CALL) } else { self.ask(ask) };
        reply.and_then(parsed)
    }

    fn tab(&self, step: &Value) -> Result<TabId, String> {
        match step.get("tab") {
            Some(Value::Number(n)) => n.as_u64().map(TabId).ok_or_else(|| "tab must be a number".into()),
            Some(Value::String(name)) => match name.parse::<u64>() {
                Ok(n) => Ok(TabId(n)),
                Err(_) => self.names.get(name).copied().ok_or_else(|| format!("no tab named \"{name}\" in this run")),
            },
            _ => Err("which tab? (\"tab\": a number, or a name given with \"as\")".into()),
        }
    }

    // Announce a change of page, not every step on the same page. Each
    // engine call still verifies ownership and pairing on the UI thread.
    fn visit(&mut self, tab: TabId) -> Result<(), String> {
        if self.at != Some(tab) {
            self.ask(Ask::RunAt { id: self.id, tab })?;
            self.at = Some(tab);
        }
        Ok(())
    }

    fn step(&mut self, step: &Value) -> Result<Option<String>, String> {
        let what = s(step, "do").ok_or("a step needs \"do\"")?;
        let out = step.get("out").and_then(Value::as_bool).unwrap_or(false);
        if what != "open" { self.visit(self.tab(step)?)?; }
        let said = match what {
            "open" => {
                let url = s(step, "url").ok_or("open needs a url")?;
                let url = normalise(url)?;
                let tab = TabId(self.ask(Ask::Open { client: self.client.to_string(), url: url.clone() })?["tab"].as_u64().ok_or("no tab came back")?);
                if let Some(name) = s(step, "as") { self.names.insert(name.to_string(), tab); }
                self.visit(tab)?;
                self.wait_live(tab)?;
                let load = if s(step, "wait") != Some("none") { self.wait_loaded(tab, Duration::from_secs(20))? } else { Load::StillLoading };
                if load == Load::Failed { return Err(format!("tab {}: {url} didn't open (an error page came); goto another address or close it", tab.0)) }
                let info = self.eval(tab, Read, "__exo.info()")?;
                let hidden = if info["visible"] == "visible" { "" } else { " (drawn hidden)" };
                let loading = if load == Load::StillLoading && info["ready"] != "complete" { " (still loading)" } else { "" };
                Some(format!("tab {} {}{hidden}{loading}", tab.0, page_label(&info, 300, 2048)))
            }
            "goto" => {
                let tab = self.tab(step)?;
                let url = normalise(s(step, "url").ok_or("goto needs a url")?)?;
                let before = self.mark_now(tab)?;
                let went = self.cdp(tab, Action, "Page.navigate", json!({ "url": url }))?;
                if let Some(e) = went["errorText"].as_str().filter(|e| !e.is_empty()) { return Err(format!("{url} didn't open: {e}")) }
                // The same address again is a reload: a new document, which the mark sees.
                if !self.wait_new_document(tab, before, Duration::from_secs(20))? { return Err(format!("{url} didn't open")) }
                None
            }
            "snapshot" | "snap" => {
                let tab = self.tab(step)?;
                let opts = outline_options(step)?;
                let v = self.eval(tab, Read, &format!("__exo.snap({opts})"))?;
                let dialog = if v["dialog"] == true { " (a dialog is open)" } else { "" };
                return Ok(Some(format!("[tab {}] page {}{dialog}\n{}", tab.0, page_label(&v, 80, 120), v["text"].as_str().unwrap_or(""))));
            }
            "text" => {
                let tab = self.tab(step)?;
                let target = if s(step, "ref").is_some() || s(step, "role").is_some() { Some(self.find(tab, step)?) } else { None };
                let max = step.get("max").and_then(Value::as_u64).map(|m| m.min(MAX_TEXT));
                let v = self.eval(tab, Read, &format!("__exo.text({}, {})", json!(target), json!(max)))?;
                return Ok(Some(v["text"].as_str().unwrap_or("").to_string()));
            }
            "click" => {
                let wait = ActionWait::parse(step)?;
                let tab = self.tab(step)?;
                let target = self.find(tab, step)?;
                let navigation = wait == ActionWait::Navigation;
                let input = InputDocument::default();
                // Something passing over it (a toast, an animation) gets a moment to go.
                let start = Instant::now();
                let p = loop {
                    match self.eval(tab, input.action(), &format!("__exo.point({})", json!(target))) {
                        Err(e) if (e.starts_with("covered") || e.starts_with("not_visible")) && start.elapsed() < Duration::from_secs(1) => self.sleep(Duration::from_millis(100))?,
                        other => break other?,
                    }
                };
                let (x, y) = coordinates(&p)?;
                let initial = checked_mark(&p, false)?;
                self.cdp(tab, input.action(), "Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y }))?;
                // Check the original dispatch point after hover. Its handler
                // can move the target or change the address without a click.
                let hover = json!({ "x": x, "y": y });
                let again = self.eval(tab, input.read(), &format!("__exo.point({}, {navigation}, {hover})", json!(target)))?;
                let before = checked_mark(&again, navigation)?;
                if initial.0 != before.0 || coordinates(&again)? != (x, y) {
                    return Err(format!("moved: {target} moved when the pointer reached it; snapshot and try again"));
                }
                self.press(tab, &input, None,
                    json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1 }),
                    json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1 }))?;
                self.settle(tab, wait, before)?;
                Some(format!("clicked {target}"))
            }
            "fill" => {
                let tab = self.tab(step)?;
                let target = self.find(tab, step)?;
                let text = step.get("text").and_then(Value::as_str).ok_or("fill needs text")?;
                let input = InputDocument::default();
                let field = self.eval(tab, input.action(), &format!("__exo.focus({})", json!(target)))?;
                let field = s(&field, "field").ok_or("the field couldn't take focus")?;
                // Focus is on exactly that field (and it isn't a password) right before typing.
                self.checked_input(tab, &input, Some(field), false, KeyboardInput::Fill(text))?;
                Some(format!("filled {target}"))
            }
            "select" => {
                let tab = self.tab(step)?;
                let target = self.find(tab, step)?;
                let value = s(step, "value").ok_or("select needs a value")?;
                let v = self.eval(tab, InputDocument::default().action(), &format!("__exo.choose({}, {})", json!(target), json!(value)))?;
                Some(format!("chose \"{}\"", v["chose"].as_str().unwrap_or(value)))
            }
            "press" => {
                let wait = ActionWait::parse(step)?;
                let tab = self.tab(step)?;
                let spec = s(step, "key").ok_or("press needs a key")?;
                let key = key_press(spec)?;
                let input = InputDocument::default();
                let target = if press_target(step)? {
                    let target = self.find(tab, step)?;
                    self.eval(tab, input.action(), &format!("__exo.focusAny({})", json!(target)))?;
                    Some(target)
                } else { None };
                // Focus still where it was aimed (in the target), and the key types nowhere it shouldn't.
                let navigation = wait == ActionWait::Navigation;
                let before = self.checked_input(tab, &input, target.as_deref(), navigation, KeyboardInput::Press(key))?;
                self.settle(tab, wait, before)?;
                Some(format!("pressed {spec}"))
            }
            "scroll" => {
                let tab = self.tab(step)?;
                let v = self.eval(tab, Action, &format!("__exo.scroll({})", json!({ "by": step.get("by"), "to": step.get("to") })))?;
                Some(format!("scrolled to {} of {}", v["y"], v["of"]))
            }
            "back" => {
                let tab = self.tab(step)?;
                let history = self.cdp(tab, Read, "Page.getNavigationHistory", json!({}))?;
                // (A page's own history entries only; going back never leaves the agent's page.)
                let at = history["currentIndex"].as_i64().unwrap_or(0);
                let entry = history["entries"].get((at - 1).max(0) as usize).and_then(|e| e["id"].as_i64()).filter(|_| at > 0).ok_or("nothing to go back to")?;
                let before = self.mark_now(tab)?;
                self.cdp(tab, Action, "Page.navigateToHistoryEntry", json!({ "entryId": entry }))?;
                if !self.wait_new_document(tab, before, Duration::from_secs(15))? { return Err("going back didn't change the page".into()) }
                None
            }
            "wait" => {
                let tab = self.tab(step)?;
                let limit = Duration::from_millis(step.get("timeout").and_then(Value::as_u64).unwrap_or(10_000).min(60_000));
                if let Some(ms) = step.get("ms").and_then(Value::as_u64) { self.sleep(Duration::from_millis(ms.min(30_000)))?; return Ok(None) }
                if step.get("load").and_then(Value::as_bool) == Some(true) {
                    return match self.wait_loaded(tab, limit)? {
                        Load::Done => Ok(None),
                        Load::StillLoading => Err(format!("waited {} ms and the page is still loading", limit.as_millis())),
                        Load::Failed => Err("the page didn't open (an error page came)".into()),
                    };
                }
                let opts = json!({ "text": step.get("text"), "gone": step.get("gone") });
                let start = Instant::now();
                loop {
                    if self.eval(tab, Read, &format!("__exo.check({opts})")).is_ok_and(|v| v["met"] == true) { break }
                    if start.elapsed() > limit { return Err(format!("waited {} ms and the page still doesn't {}", limit.as_millis(), describe_wait(step))) }
                    self.sleep(Duration::from_millis(120))?;
                }
                None
            }
            "shot" => {
                let tab = self.tab(step)?;
                let full = step.get("full").and_then(Value::as_bool).unwrap_or(false);
                let mut params = json!({ "format": "png" });
                if full {
                    let m = self.cdp(tab, Read, "Page.getLayoutMetrics", json!({}))?;
                    let size = &m["cssContentSize"];
                    params["captureBeyondViewport"] = true.into();
                    // The limit is in the picture's own pixels: CSS pixels times the screen's scale, squared.
                    let dpr = self.eval(tab, Read, "({ dpr: devicePixelRatio })")?["dpr"].as_f64().unwrap_or(1.0).clamp(1.0, 4.0);
                    let width = size["width"].as_f64().unwrap_or(1280.0).clamp(1.0, 4096.0);
                    let height = size["height"].as_f64().unwrap_or(900.0).clamp(1.0, 16000.0).min(MAX_SHOT_AREA / (width * dpr * dpr)).max(1.0);
                    params["clip"] = json!({ "x": 0, "y": 0, "width": width, "height": height, "scale": 1 });
                }
                let shot = self.cdp(tab, Read, "Page.captureScreenshot", params)?;
                let data = shot["data"].as_str().ok_or("no picture came back")?;
                let bytes = base64(data).ok_or("the picture couldn't be read")?;
                // Always a new file in Exo's own folder; exo-agent copies it where the agent asked.
                let dir = std::env::temp_dir().join("exo-agent");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(format!("tab{}-{}.png", tab.0, super::new_token().unwrap_or_default().get(..16).unwrap_or("x")));
                use std::io::Write;
                std::fs::OpenOptions::new().write(true).create_new(true).open(&path).and_then(|mut f| f.write_all(&bytes))
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                return Ok(Some(path.display().to_string()));
            }
            "close" => {
                let tab = self.tab(step)?;
                self.ask(Ask::Close { client: self.client.to_string(), tab })?;
                forget_world(tab);
                Some(format!("closed tab {}", tab.0))
            }
            other => return Err(format!("unknown step \"{other}\"")),
        };
        Ok(if out { said } else { None })
    }

    /// Waits, in short slices so Stop is heard at once.
    fn sleep(&self, d: Duration) -> Result<(), String> {
        let until = Instant::now() + d;
        loop {
            if self.cancel.load(Ordering::SeqCst) { return Err("stopped by the user".into()) }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return Ok(()) }
            std::thread::sleep(left.min(Duration::from_millis(40)));
        }
    }

    /// Check the exact focus immediately before input. A custom host may
    /// conceal a password field. Inspect the guarded element, release the
    /// DevTools object and recheck its identity and policy in that document.
    fn guard(&self, tab: TabId, input: &InputDocument, target: Option<&str>, navigation: bool, kind: &str) -> Result<(Mark, bool), String> {
        let exact = matches!(kind, "fill" | "clear");
        if kind != "fill" {
            let key = super::new_token().ok_or("couldn't protect this key")?;
            input.0.abort_key.set(key).map_err(|_| "this input was already used")?;
        }
        let abort = json!(input.0.abort_key.get());
        let check = |recheck| {
            let expr = format!("__exo.guard({}, {exact}, {navigation}, {recheck}, {}, {abort})", json!(target), json!(kind));
            let result = self.eval(tab, input.read(), &expr)?;
            if result["ok"] != true { return Err("couldn't verify page focus".to_string()) }
            let opaque = result["opaque"].as_bool().ok_or("couldn't verify page focus")?;
            let empty = result["empty"].as_bool().ok_or("couldn't verify page focus")?;
            Ok((checked_mark(&result, navigation)?, opaque, empty))
        };
        let (before, opaque, empty) = check(false)?;
        if !opaque { return Ok((before, empty)) }
        let closed = || "closed: focus is inside a part of the page closed to scripts, where a password could be; click a field the outline shows".to_string();
        let world = self.world(tab)?;
        let expression = world.expression("__exo.inspected()");
        let v = self.cdp(tab, input.action(), "Runtime.evaluate", json!({ "expression": expression, "contextId": world.id, "returnByValue": false }))?;
        let Some(object) = v["result"]["objectId"].as_str() else { return Err(closed()) };
        let node = self.cdp(tab, Read, "DOM.describeNode", json!({ "objectId": object, "depth": 1, "pierce": true }));
        let _ = self.cdp(tab, ReleaseObject, "Runtime.releaseObject", json!({ "objectId": object }));
        let node = node.map_err(|_| closed())?;
        let shut = node["node"]["shadowRoots"].as_array().is_some_and(|roots| roots.iter().any(|r| r["shadowRootType"] == "closed"));
        if shut || node["node"]["nodeType"] != 1 { return Err(closed()) }
        let (after, pending, empty) = check(true)?;
        if pending || after.0 != before.0 { return Err("the document changed; snapshot it again".into()) }
        Ok((after, empty))
    }

    /// Arm and consume one document-local input check. Even if Stop
    /// interrupts the arm or a call fails before dispatch, enqueue disarm
    /// before another turn can use this agent's page.
    fn checked_input(&mut self, tab: TabId, input: &InputDocument, target: Option<&str>, navigation: bool, action: KeyboardInput<'_>) -> Result<Mark, String> {
        let kind = match &action {
            KeyboardInput::Press(key) => key.kind,
            KeyboardInput::Fill("") => "clear",
            KeyboardInput::Fill(_) => "fill",
        };
        let pressed = matches!(action, KeyboardInput::Press(_));
        let send = self.guard(tab, input, target, navigation, kind).and_then(|(before, empty)| {
            if !empty {
                match action {
                    KeyboardInput::Press(key) => self.key(tab, input, &before, key)?,
                    KeyboardInput::Fill("") => self.key(tab, input, &before, key_press("Backspace")?)?,
                    KeyboardInput::Fill(text) => {
                        self.unfinished = Some(input.clone());
                        self.cdp(tab, CdpMode::Insert(input.clone()), "Input.insertText", json!({ "text": text }))?;
                    }
                }
            }
            Ok((before, empty))
        });
        let before = match send {
            Ok((before, true)) => return Ok(before),
            Ok((before, false)) => before,
            Err(error) => {
                let _ = self.finish_input(tab, input, false);
                return Err(error);
            }
        };
        // A native acknowledgement alone doesn't show where the key
        // went. Keep the ticket until we get a usable delivery receipt
        // (including a safe refusal) or verify a document replacement.
        if self.unfinished.is_some() {
            match self.finish_input(tab, input, true) {
                Ok(proof) => {
                    let delivery = check_delivery(&proof);
                    if delivery.is_ok() || (proof["retire"] == false && s(&proof, "error").is_some()) {
                        self.unfinished = None;
                    }
                    delivery?;
                    return Ok(before);
                }
                // An acknowledged action can replace the document before
                // we collect its receipt. A hash change is insufficient.
                Err(_) if !input.retired() && !self.cancel.load(Ordering::SeqCst) && self.mark_now(tab)?.0 != before.0 => {
                    self.unfinished = None;
                }
                Err(error) => return Err(error),
            }
        }
        // The original document went away, either before keyUp or
        // before its receipt. Navigation can complete an explicit press.
        // A fill (including Backspace for a clear) needs proof of an edit.
        if !pressed {
            return Err("not_delivered: the page changed before the edit was confirmed; check the new page".into());
        }
        Ok(before)
    }

    /// Use the existing world only. Cleanup is always queued, but a stopped
    /// run needn't wait for a stalled renderer to acknowledge it.
    fn finish_input(&self, tab: TabId, input: &InputDocument, wait: bool) -> Result<Value, String> {
        let world = cached_world(tab).ok_or("the page changed before input could be confirmed")?;
        let params = json!({ "expression": world.expression("__exo.finishInput()"), "contextId": world.id, "returnByValue": true });
        let request = Ask::Cdp { client: self.client.to_string(), tab, method: "Runtime.evaluate",
            params: params.to_string(), mode: CdpMode::Finish(input.clone()) };
        let until = Instant::now() + CALL;
        let rx = self.queue.submit(request, until, None);
        if !wait { return Ok(Value::Null) }
        let reply = super::wait_for_reply(rx, until, Some(&self.cancel), &self.queue.shutdown, Some(input)).and_then(parsed)?;
        if reply.get("exceptionDetails").is_some() { return Err("the input check lost its document".into()) }
        Ok(reply["result"]["value"].clone())
    }

    /// A step's target as a ref: given, or found by role/name/text.
    fn find(&self, tab: TabId, step: &Value) -> Result<String, String> {
        // Every operation resolves its ref in the current document at the
        // point of use. A redundant lookup here would reject a click before
        // point() got its chance to retry a briefly hidden target.
        if let Some(reference) = s(step, "ref") { return Ok(reference.to_string()) }
        let q = json!({ "ref": step.get("ref"), "role": step.get("role"), "name": step.get("name"), "text": step.get("target").or(step.get("label")).or(if s(step, "do") == Some("fill") { None } else { step.get("text") }), "nth": step.get("nth") });
        if q["ref"].is_null() && q["role"].is_null() && q["name"].is_null() && q["text"].is_null() { return Err("which element? (\"ref\", or \"role\"/\"name\", or \"text\")".into()) }
        // Pages build themselves after they load: a target not there yet is waited for a little
        // (3 s, or the step's "timeout"); a ref that went stale isn't.
        let limit = Duration::from_millis(step.get("timeout").and_then(Value::as_u64).unwrap_or(3000).min(30_000));
        let start = Instant::now();
        loop {
            match self.eval(tab, Read, &format!("__exo.find({q})")) {
                Ok(v) => return v["ref"].as_str().map(str::to_string).ok_or_else(|| "not found".into()),
                Err(e) if e.starts_with("not_found") && start.elapsed() < limit => self.sleep(Duration::from_millis(100))?,
                Err(e) => return Err(e),
            }
        }
    }

    /// The turn stays locked through release. A lost acknowledgement
    /// leaves `unfinished` set so RunEnded retires the affected page.
    fn press(&mut self, tab: TabId, input: &InputDocument, before_key: Option<&Mark>, down: Value, up: Value) -> Result<(), String> {
        let method = if before_key.is_some() { "Input.dispatchKeyEvent" } else { "Input.dispatchMouseEvent" };
        self.unfinished = Some(input.clone());
        self.cdp(tab, CdpMode::Down(input.clone()), method, down)?;
        let check = if before_key.is_some() { self.verify_release(tab, input) } else { Ok(()) };
        let release = check.and_then(|_| self.cdp(tab, CdpMode::Up(input.clone()), method, up));
        if let Err(error) = release {
            // An acknowledged Enter can navigate before the release check.
            // Never send keyUp to that new document. Only a different world
            // can excuse a skipped release, never a lost release reply.
            // Recheck the claim after the read in case an Up job was
            // already being handled when the worker stopped waiting.
            let replaced = before_key.is_some_and(|before| {
                !input.retired() && !input.release_started() && !self.cancel.load(Ordering::SeqCst)
                    && self.mark_now(tab).is_ok_and(|now| now.0 != before.0)
                    && !input.release_started()
            });
            if !replaced { return Err(error) }
            self.unfinished = None;
        } else if before_key.is_none() {
            // A click has no additional keyboard delivery receipt.
            self.unfinished = None;
        }
        Ok(())
    }

    /// A child can seize focus or rewrite the page from a keydown handler.
    /// Only release through a still-protected main document. This read is
    /// part of cleanup: Stop must not drop a safe release.
    fn verify_release(&self, tab: TabId, input: &InputDocument) -> Result<(), String> {
        let world = cached_world(tab).ok_or("the key lost its document")?;
        let params = json!({ "expression": world.expression("__exo.canRelease()"), "contextId": world.id, "returnByValue": true });
        let reply = self.cdp(tab, CdpMode::Finish(input.clone()), "Runtime.evaluate", params)?;
        if reply.get("exceptionDetails").is_some() || reply["result"]["value"] != true {
            return Err("keyboard routing changed before the release".into());
        }
        Ok(())
    }

    fn key(&mut self, tab: TabId, input: &InputDocument, before: &Mark, key: KeyPress) -> Result<(), String> {
        self.press(tab, input, Some(before), key.down, key.up)
    }

    /// A batch with its own next condition needs no fixed delay. This is
    /// decided only after the checked press and its release both completed.
    fn settle(&self, tab: TabId, wait: ActionWait, before: Mark) -> Result<(), String> {
        match wait {
            ActionWait::Brief => self.sleep(Duration::from_millis(150)),
            ActionWait::None => Ok(()),
            ActionWait::Navigation => {
                if self.wait_new_document(tab, before, Duration::from_secs(20))? { return Ok(()) }
                Err("no new page came (the page may have changed in place; snapshot to see)".into())
            }
        }
    }

    fn wait_live(&self, tab: TabId) -> Result<(), String> {
        let start = Instant::now();
        while !self.ask(Ask::Live { client: self.client.to_string(), tab })?.as_bool().unwrap_or(false) {
            if start.elapsed() > Duration::from_secs(15) { return Err("the page didn't start".into()) }
            self.sleep(Duration::from_millis(25))?;
        }
        Ok(())
    }

    /// Until the page has its document (not the blank one a new page starts with) and it has
    /// loaded. A page usable but still loading after a few seconds (ads, streams) counts as
    /// done; one still loading at `limit` says so, as does an error page.
    fn wait_loaded(&self, tab: TabId, limit: Duration) -> Result<Load, String> {
        let start = Instant::now();
        loop {
            match self.eval(tab, Read, "__exo.info()") {
                Ok(v) => {
                    let href = v["href"].as_str().unwrap_or("about:blank");
                    if href.starts_with("chrome-error:") { return Ok(Load::Failed) }
                    let blank = href == "about:blank";
                    if !blank && v["ready"] == "complete" { return Ok(Load::Done) }
                    if !blank && v["ready"] == "interactive" && start.elapsed() > Duration::from_secs(4) { return Ok(Load::Done) }
                }
                Err(e) if fatal(&e) => return Err(e),
                Err(_) => {}
            }
            if start.elapsed() > limit { return Ok(Load::StillLoading) }
            self.sleep(Duration::from_millis(60))?;
        }
    }

    /// The page's mark before an action, known for sure: a mark that couldn't be read would
    /// make any page look new afterwards.
    fn mark_now(&self, tab: TabId) -> Result<Mark, String> {
        let start = Instant::now();
        loop {
            let m = self.mark(tab);
            if m.0.is_some() { return Ok(m) }
            if self.cancel.load(Ordering::SeqCst) { return Err("stopped by the user".into()) }
            if start.elapsed() > Duration::from_secs(5) { return Err("the page didn't answer; snapshot it again".into()) }
            self.sleep(Duration::from_millis(80))?;
        }
    }

    /// Where the page is: its document's mark (each document gets a new world, and a new mark)
    /// and its address (which a single-page app changes without a new document).
    fn mark(&self, tab: TabId) -> Mark {
        if self.cancel.load(Ordering::SeqCst) { return (None, None) }
        match self.eval(tab, Read, "({ epoch: __exo.epoch, href: location.href })") {
            Ok(v) => (v["epoch"].as_str().map(str::to_string), v["href"].as_str().map(str::to_string)),
            Err(_) => (None, None),
        }
    }

    /// True when the page went somewhere (a new document that loaded, or a new address);
    /// false when nothing came within a few seconds.
    fn wait_new_document(&self, tab: TabId, before: Mark, limit: Duration) -> Result<bool, String> {
        let start = Instant::now();
        loop {
            let now = self.mark(tab);
            if now.0.is_some() && now.0 != before.0 {
                return match self.wait_loaded(tab, limit.saturating_sub(start.elapsed()))? {
                    Load::Failed => Err("the page it went to didn't open (an error page came)".into()),
                    _ => Ok(true),
                };
            }
            if now.1.is_some() && now.1 != before.1 { return Ok(true) }
            if self.cancel.load(Ordering::SeqCst) { return Err("stopped by the user".into()) }
            if start.elapsed() > Duration::from_secs(4) && now.0 == before.0 { return Ok(false) }
            if start.elapsed() > limit { return Err("the new page didn't come".into()) }
            self.sleep(Duration::from_millis(80))?;
        }
    }

    /// Evaluates `expr` (using `__exo`) in the agent's world of the page; an `{error}` it returns
    /// is the step's error.
    fn eval(&self, tab: TabId, mode: CdpMode, expr: &str) -> Result<Value, String> {
        let mut last = String::new();
        for _ in 0..4 {
            let world = self.world(tab)?;
            // Nothing runs unless this is the world made for the agent (see `World::token`).
            let expression = world.expression(expr);
            let r = self.cdp(tab, mode.clone(), "Runtime.evaluate", json!({ "expression": expression, "contextId": world.id, "returnByValue": true, "awaitPromise": true }));
            match r {
                Err(e) if e.contains("context") => { forget_world(tab); last = e; self.sleep(Duration::from_millis(40))?; }
                Err(e) => return Err(e),
                Ok(v) => {
                    if let Some(ex) = v.get("exceptionDetails") {
                        let msg = ex["exception"]["description"].as_str().or(ex["text"].as_str()).unwrap_or("the page's script failed");
                        // A world whose document went away mid-call.
                        if msg.contains("context") { forget_world(tab); last = msg.to_string(); continue }
                        return Err(msg.lines().next().unwrap_or(msg).to_string());
                    }
                    let value = v["result"]["value"].clone();
                    // Refs handed out here: the next document numbers past them.
                    if let Some(next) = value.get("issued").and_then(Value::as_u64) {
                        let after = next.div_ceil(REF_STEP) * REF_STEP;
                        let mut bases = BASES.lock().unwrap_or_else(|e| e.into_inner());
                        let at = bases.get_or_insert_with(HashMap::new).entry(tab.0).or_insert(0);
                        *at = (*at).max(after);
                    }
                    if let Some(e) = value.get("error").and_then(Value::as_str) { return Err(e.to_string()) }
                    return Ok(value);
                }
            }
        }
        Err(if last.is_empty() { "the page kept changing".into() } else { last })
    }

    fn world(&self, tab: TabId) -> Result<World, String> {
        if let Some(world) = cached_world(tab) { return Ok(world) }
        let tree = self.cdp(tab, Read, "Page.getFrameTree", json!({}))?;
        let frame = tree["frameTree"]["frame"]["id"].as_str().ok_or("the page has no frame yet")?.to_string();
        let loader = tree["frameTree"]["frame"]["loaderId"].as_str().map(str::to_string);
        let made = self.cdp(tab, Action, "Page.createIsolatedWorld", json!({ "frameId": frame, "worldName": "exo-agent", "grantUniveralAccess": false }))?;
        let id = made["executionContextId"].as_i64().ok_or("no world was made")?;
        let token = super::new_token().ok_or("no token could be made")?;
        let base = BASES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(&tab.0).copied().unwrap_or(0);
        let init = format!("globalThis.__exoWorld = {};\n{PAGE_JS}\n;__exo.setBase({base})", json!(token));
        let r = self.cdp(tab, Action, "Runtime.evaluate", json!({ "expression": init, "contextId": id, "returnByValue": true }))?;
        if r.get("exceptionDetails").is_some() { return Err("the page's world couldn't be set up".into()) }
        // Still the document the world was made for: else the id may belong to another world now.
        let after = self.cdp(tab, Read, "Page.getFrameTree", json!({}))?;
        if after["frameTree"]["frame"]["loaderId"].as_str().map(str::to_string) != loader { return Err("exo-agent: context lost (the page moved on)".into()) }
        let world = World { id, token };
        WORLDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(tab.0, world.clone());
        Ok(world)
    }
}

fn cached_world(tab: TabId) -> Option<World> {
    WORLDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(&tab.0).cloned()
}

pub fn forget_world(tab: TabId) {
    if let Some(map) = WORLDS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { map.remove(&tab.0); }
}

/// Forgets everything kept for a page that closed.
pub fn forget_tab(tab: TabId) {
    forget_world(tab);
    if let Some(map) = BASES.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { map.remove(&tab.0); }
}

/// Errors no waiting fixes: the page isn't the agent's (any more), or the run was stopped.
fn fatal(e: &str) -> bool {
    e.contains("isn't this agent's") || e.contains("not paired") || e.contains("stopped by the user") || e.contains("didn't answer")
}

fn describe_wait(step: &Value) -> String {
    if let Some(t) = s(step, "text") { return format!("show \"{t}\"") }
    if let Some(t) = s(step, "gone") { return format!("lose \"{t}\"") }
    "change".into()
}

/// http(s) only, with https:// added to a bare host.
fn normalise(url: &str) -> Result<String, String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") { return web_url(url) }
    if lower.contains("://") || lower.starts_with("javascript:") || lower.starts_with("file:") || lower.starts_with("data:") {
        return Err("agents open http and https addresses only".into());
    }
    web_url(&format!("https://{url}"))
}

fn web_url(url: &str) -> Result<String, String> {
    if !exo_url::previewable(url) { return Err("use an http or https URL without login details".into()) }
    Ok(url.to_string())
}

/// "Control+Shift+A" as DevTools modifier bits (Alt 1, Control 2, Meta 4, Shift 8) and the key.
fn parse_key(spec: &str) -> Result<(u32, String), String> {
    // "Control++" and "+" press the plus key itself.
    if spec == "++" { return Err("empty key modifier".into()) }
    let (spec, plus) = match spec.strip_suffix("++") { Some(s) => (s, true), None if spec == "+" => ("", true), None => (spec, false) };
    let mut parts: Vec<&str> = if spec.is_empty() { Vec::new() } else { spec.split('+').collect() };
    if plus { parts.push("+"); }
    let (key, mods) = parts.split_last().ok_or("press needs a key")?;
    let mut bits = 0;
    for m in mods {
        bits |= match m.to_ascii_lowercase().as_str() {
            "alt" => 1, "control" | "ctrl" | "controlormeta" => 2, "meta" | "win" => 4, "shift" => 8,
            other => return Err(format!("unknown modifier \"{other}\"")),
        };
    }
    if key.is_empty() { return Err("press needs a key after the modifier".into()) }
    Ok((bits, key.to_string()))
}

/// A key's DOM key, DOM code, Windows key code and the text it types.
fn key_codes(key: &str) -> (String, String, u32, String) {
    let named: &[(&str, &str, u32, &str)] = &[
        ("Enter", "Enter", 13, "\r"), ("Tab", "Tab", 9, ""), ("Escape", "Escape", 27, ""), ("Backspace", "Backspace", 8, ""),
        ("Insert", "Insert", 45, ""), ("Delete", "Delete", 46, ""), ("ArrowDown", "ArrowDown", 40, ""), ("ArrowUp", "ArrowUp", 38, ""),
        ("ArrowLeft", "ArrowLeft", 37, ""), ("ArrowRight", "ArrowRight", 39, ""), ("Home", "Home", 36, ""), ("End", "End", 35, ""),
        ("PageDown", "PageDown", 34, ""), ("PageUp", "PageUp", 33, ""), (" ", "Space", 32, " "),
    ];
    let key = if key.eq_ignore_ascii_case("space") { " " } else { key };
    if let Some((name, code, vk, text)) = named.iter().find(|(k, ..)| k.eq_ignore_ascii_case(key)) { return (name.to_string(), code.to_string(), *vk, text.to_string()) }
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() { return (c.to_string(), format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as u32, c.to_string()) }
        if c.is_ascii_digit() { return (c.to_string(), format!("Digit{c}"), c as u32, c.to_string()) }
        return (c.to_string(), String::new(), 0, c.to_string());
    }
    if let Some(n) = key.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) { return (format!("F{n}"), format!("F{n}"), 111 + n, String::new()) }
    (key.to_string(), key.to_string(), 0, String::new())
}

/// Standard base64, strictly: padding only at the end and only as much as fits, no stray bits.
fn base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    let pad = text.len() - body.len();
    if pad > 2 || body.len() % 4 == 1 || (pad > 0 && !text.len().is_multiple_of(4)) { return None }
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0);
    for c in body.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None };
        buf = ((buf << 6) | v as u32) & 0xFFFF;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((buf >> bits) as u8); }
    }
    (buf & ((1 << bits) - 1) == 0).then_some(out)
}

/// At most `n` characters of a page-given text, with an ellipsis when cut.
pub(super) fn short(s: &str, n: usize) -> std::borrow::Cow<'_, str> {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}\u{2026}", &s[..i]).into(),
        None => s.into(),
    }
}

/// Keys an agent may not press: the clipboard is the user's, and print, save and open bring up
/// windows nobody is there to answer.
fn refused_key(mods: u32, key: &str) -> Option<&'static str> {
    let command = mods & 0b0110 != 0;
    let k = key.to_ascii_lowercase();
    // Shift+Delete is Windows' other Cut.
    if (command && matches!(k.as_str(), "c" | "v" | "x")) || (mods & 0b1110 != 0 && k == "insert") || (mods & 8 != 0 && k == "delete") {
        return Some("clipboard keys aren't allowed: type the text instead");
    }
    if command && matches!(k.as_str(), "p" | "s" | "o") { return Some("print, save and open keys aren't allowed on an agent's page") }
    None
}

/// Both the hit test and the focus check already run in the isolated
/// world. Use that document for the wait. Never dispatch on a partial
/// answer, or infer navigation from a missing initial address.
fn checked_mark(answer: &Value, navigation: bool) -> Result<Mark, String> {
    let epoch = s(answer, "epoch").ok_or("the document changed; snapshot it again")?;
    let href = if navigation {
        Some(s(answer, "href").ok_or("the page didn't report its address")?.to_owned())
    } else { None };
    Ok((Some(epoch.to_owned()), href))
}

fn coordinates(answer: &Value) -> Result<(f64, f64), String> {
    let axis = |key: &str| answer[key].as_f64().filter(|v| v.is_finite() && *v >= 0.0);
    axis("x").zip(axis("y")).ok_or_else(|| "the target has no position; snapshot again".into())
}

/// Omitting the destination deliberately uses current focus. An explicitly
/// supplied but broken target must never turn into an untargeted key.
fn press_target(step: &Value) -> Result<bool, String> {
    let mut fields = 0;
    let mut names = 0;
    for field in ["ref", "role", "name", "target", "label", "text"] {
        let Some(value) = step.get(field) else { continue };
        if !value.as_str().is_some_and(exo_agent::locator_has_text) { return Err(format!("press needs nonempty text for {field}")) }
        fields += 1;
        if !matches!(field, "ref" | "role") { names += 1; }
    }
    let nth = step.get("nth");
    if (step.get("ref").is_some() && (fields != 1 || nth.is_some())) || names > 1 {
        return Err("press needs a single ref or locator".into());
    }
    if nth.is_some_and(|n| fields == 0 || !n.is_u64()) {
        return Err("press needs a locator and a nonnegative number for nth".into());
    }
    Ok(fields > 0)
}

fn check_delivery(result: &Value) -> Result<(), String> {
    if let Some(error) = s(result, "error") { return Err(error.into()) }
    if result["ok"] == true && result["retire"] != true { Ok(()) } else { Err("the page didn't confirm the input; check before repeating it".into()) }
}

enum KeyboardInput<'a> {
    Press(KeyPress),
    Fill(&'a str),
}

/// Resolve both events before a targeted key can scroll or move focus.
struct KeyPress {
    down: Value,
    up: Value,
    kind: &'static str,
}

fn key_press(spec: &str) -> Result<KeyPress, String> {
    let (mods, key) = parse_key(spec)?;
    if let Some(why) = refused_key(mods, &key) { return Err(why.into()) }
    let (key, code, vk, text) = key_codes(&key);
    // A printable character can lack a physical Windows key. An
    // unknown name or a raw control character isn't a printable key.
    if vk == 0 && (text.is_empty() || text.chars().any(char::is_control)) { return Err("unknown key; use a character or a named key such as Enter".into()) }
    let shift = mods & 8 != 0;
    // Shift makes a letter capital; Alt, Control and Meta make a shortcut that types nothing.
    let text = if shift && text.chars().all(|c| c.is_ascii_lowercase()) { text.to_ascii_uppercase() } else { text };
    let key = if text.chars().count() == 1 && key.chars().count() == 1 && key != " " { text.clone() } else { key };
    let typed = if mods & 0b0111 == 0 { text.clone() } else { String::new() };
    let down = json!({ "type": if typed.is_empty() { "rawKeyDown" } else { "keyDown" }, "modifiers": mods, "key": key, "code": code,
        "windowsVirtualKeyCode": vk, "text": typed, "unmodifiedText": text });
    let up = json!({ "type": "keyUp", "modifiers": mods, "key": key, "code": code, "windowsVirtualKeyCode": vk });
    // A shortcut or Enter can act without a cancellable beforeinput.
    // Only text edits have browser-provided ranges in a rich editor.
    let kind = if mods & 0b0111 != 0 { "shortcut" } else {
        match key.as_str() {
            "Tab" | "Escape" | "Home" | "End" | "PageUp" | "PageDown" |
            "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" => "navigation",
            "Enter" | "Insert" => "shortcut",
            "Backspace" | "Delete" => "text",
            _ if !typed.is_empty() => "text",
            _ => "shortcut",
        }
    };
    Ok(KeyPress { down, up, kind })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires node on PATH"]
    fn agent_outline_with_node() {
        let out = std::process::Command::new("node")
            .args(["--test", "tests/agent-outline.test.cjs"]).output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn only_the_trusted_world_gets_the_call_without_reinstalling_the_library() {
        let world = World { id: 3, token: "unique-test-token".to_owned() };
        let expr = world.expression("__exo.snap({})");
        assert!(expr.len() < 256);
        assert!(expr.contains(r#"globalThis.__exoWorld !== "unique-test-token""#));
        assert!(expr.find("throw new Error").unwrap() < expr.find("__exo.snap").unwrap());
        assert!(!expr.contains(PAGE_JS));
    }

    #[test]
    fn strip_login_details_before_limiting_the_displayed_page_label() {
        let info = json!({"title":"Go https://name:example-secret@site.test/","href":"https://name:example-secret@site.test/path@home"});
        let label = page_label(&info, 80, 120);
        assert_eq!(label, "\"Go https://site.test/\" https://site.test/path@home");
        assert!(!page_label(&info, 19, 20).contains("name"));
    }

    #[test]
    fn only_an_explicit_none_skips_the_action_delay() {
        assert_eq!(ActionWait::parse(&json!({})), Ok(ActionWait::Brief));
        assert_eq!(ActionWait::parse(&json!({"wait": null})), Ok(ActionWait::Brief));
        assert_eq!(ActionWait::parse(&json!({"wait": "nav"})), Ok(ActionWait::Navigation));
        assert_eq!(ActionWait::parse(&json!({"wait": "none"})), Ok(ActionWait::None));
        for bad in [json!(0), json!(false), json!("no"), json!("NAV")] {
            assert!(ActionWait::parse(&json!({"wait": bad})).is_err());
        }
    }

    #[test]
    fn outline_limits_and_filters_apply_to_batch_steps() {
        let opts = outline_options(&json!({"budget":1024,"match":"Go","more":9,"in":"e14","full":true})).unwrap();
        assert_eq!(opts, json!({"in":"e14","full":true,"match":"Go","more":9,"budget":1024}));
        assert_eq!(outline_options(&json!({"budget":0})).unwrap()["budget"], 256);
        assert_eq!(outline_options(&json!({"budget":99000})).unwrap()["budget"], MAX_OUTLINE);
        assert!(outline_options(&json!({"match":14})).is_err());
        assert!(outline_options(&json!({"more":-1})).is_err());
        assert!(outline_options(&json!({"budget":"4"})).is_err());
    }

    #[test]
    fn input_needs_a_checked_document_and_real_coordinates() {
        let partial = json!({"epoch": "doc", "x": 5.0});
        assert_eq!(checked_mark(&partial, false).unwrap(), (Some("doc".into()), None));
        assert!(checked_mark(&partial, true).is_err());
        assert!(checked_mark(&json!({"href":"https://example.org/"}), true).is_err());
        assert!(checked_mark(&json!({"epoch":""}), false).is_err());
        assert!(coordinates(&partial).is_err());
        assert!(coordinates(&json!({"x":-1.0,"y":52.0})).is_err());
        let checked = json!({"epoch":"doc","href":"https://example.org/#part","x":8.25,"y":10.5});
        assert_eq!(coordinates(&checked).unwrap(), (8.25, 10.5));
        assert_eq!(checked_mark(&checked, true).unwrap(), (Some("doc".into()), Some("https://example.org/#part".into())));
    }

    #[test]
    fn checked_keys_keep_their_matching_release() {
        for (spec, typed) in [("a", "a"), ("Shift+a", "A"), ("Enter", "\r"), ("Control+a", ""), ("Tab", "")] {
            let key = key_press(spec).unwrap();
            assert_eq!(key.down["text"], typed);
            for field in ["key", "code", "windowsVirtualKeyCode", "modifiers"] {
                assert_eq!(key.down[field], key.up[field]);
            }
            assert_eq!(key.up["type"], "keyUp");
        }
        assert!(key_press("Control+c").is_err());
        assert!(key_press("Bogus+x").is_err());
    }

    #[test]
    fn a_lost_or_unsafe_key_release_keeps_the_ticket_for_cleanup_and_never_replays() {
        use std::collections::VecDeque;
        let tab = TabId(u64::MAX - 17);
        let world = World { id: 8, token: "key-release".to_string() };
        WORLDS.lock().unwrap().get_or_insert_with(HashMap::new).insert(tab.0, world);
        for (lose, safe) in [(None, true), (Some(0), true), (Some(1), true), (Some(2), true), (None, false)] {
            let jobs = Arc::new(Mutex::new(VecDeque::<super::super::Job>::new()));
            let events = Arc::new(Mutex::new(Vec::new()));
            let cancel = Arc::new(AtomicBool::new(false));
            let (requests, record, stop) = (jobs.clone(), events.clone(), cancel.clone());
            let queue = Queue { jobs, pairing: None, generation: 0, shutdown: Default::default(), wake: Arc::new(move || {
                let job = requests.lock().unwrap().pop_front().unwrap();
                let Ask::Cdp { mode, tab, method, params, .. } = job.ask else { panic!("expected input") };
                assert!(mode.permits(tab, method, || Some(7)));
                mode.dispatched(method);
                let mut events = record.lock().unwrap();
                let index = events.len();
                let params: Value = serde_json::from_str(&params).unwrap();
                let reply = if method == "Runtime.evaluate" {
                    assert_eq!(params["contextId"], 8);
                    assert!(params["expression"].as_str().unwrap().contains("__exo.canRelease()"));
                    events.push("check".to_string());
                    json!({"result":{"value": safe}})
                } else {
                    assert_eq!(method, "Input.dispatchKeyEvent");
                    events.push(params["type"].as_str().unwrap().to_owned());
                    json!({})
                };
                assert_eq!(mode.cleanup(), job.cancel.is_none());
                stop.store(true, Ordering::SeqCst); // Stop while the down event is in flight.
                if Some(index) != lose { job.reply.send(Ok(reply)).unwrap(); }
            }) };
            let input = InputDocument::default();
            assert!(input.read().permits(tab, "Runtime.evaluate", || Some(7)));
            let mut ctx = Ctx { queue: &queue, client: "Test", at: Some(tab), unfinished: None, id: 4, names: HashMap::new(), cancel };
            let result = ctx.key(tab, &input, &(Some("original".into()), None), key_press("a").unwrap());
            assert_eq!(result.is_err(), lose.is_some() || !safe);
            // Even an acknowledged keyUp is pending until finishInput.
            assert_eq!(ctx.unfinished.and_then(|d| d.dispatched_tab()), Some(tab));
            let expected = match (lose, safe) {
                (Some(0), _) => vec!["keyDown"],
                (Some(1), _) | (_, false) => vec!["keyDown", "check"],
                _ => vec!["keyDown", "check", "keyUp"],
            };
            assert_eq!(*events.lock().unwrap(), expected);
        }
        forget_world(tab);
    }

    #[test]
    fn a_key_stays_pending_through_its_delivery_receipt_even_if_stop_arrives() {
        use std::collections::VecDeque;
        let tab = TabId(u64::MAX - 19);
        let world = World { id: 12, token: "key-receipt".to_string() };
        WORLDS.lock().unwrap().get_or_insert_with(HashMap::new).insert(tab.0, world);
        for (receipt, stopped, safe, success) in [
            (json!({"ok":true}), false, true, true),
            (json!({"error":"not_focused: moved","retire":false}), false, true, false),
            (json!({"error":"not_focused: moved","retire":true}), false, false, false),
            (json!({"error":"not_focused: moved","retire":true}), true, false, false),
            (Value::Null, false, false, false),
        ] {
            let jobs = Arc::new(Mutex::new(VecDeque::<super::super::Job>::new()));
            let cancel = Arc::new(AtomicBool::new(false));
            let (requests, stop) = (jobs.clone(), cancel.clone());
            let queue = Queue { jobs, pairing: None, generation: 0, shutdown: Default::default(), wake: Arc::new(move || {
                let job = requests.lock().unwrap().pop_front().unwrap();
                let Ask::Cdp { mode, method, params, .. } = job.ask else { panic!("expected DevTools") };
                assert!(mode.permits(tab, method, || Some(7)));
                mode.dispatched(method);
                let reply = match mode {
                    CdpMode::Inspect(_) => json!({"result":{"value":{"ok":true,"epoch":"original","opaque":false,"empty":false}}}),
                    CdpMode::Down(_) | CdpMode::Up(_) => json!({}),
                    CdpMode::Finish(_) if params.contains("__exo.canRelease()") => json!({"result":{"value":true}}),
                    CdpMode::Finish(input) => {
                        assert!(input.release_started() && params.contains("__exo.finishInput()"));
                        stop.store(stopped, Ordering::SeqCst);
                        json!({"result":{"value":receipt}})
                    }
                    _ => panic!("unexpected call"),
                };
                job.reply.send(Ok(reply)).unwrap();
            }) };
            let mut ctx = Ctx { queue: &queue, client: "Test", at: Some(tab), unfinished: None, id: 6, names: HashMap::new(), cancel };
            let result = ctx.checked_input(tab, &InputDocument::default(), None, false, KeyboardInput::Press(key_press("a").unwrap()));
            assert_eq!(result.is_ok(), success);
            assert_eq!(ctx.unfinished.and_then(|d| d.dispatched_tab()), (!safe).then_some(tab), "stopped={stopped}, result={result:?}");
        }
        forget_world(tab);
    }

    #[test]
    fn only_an_unsent_release_can_be_skipped_after_full_navigation() {
        use std::collections::VecDeque;
        let tab = TabId(u64::MAX - 18);
        let world = World { id: 11, token: "navigation".to_string() };
        WORLDS.lock().unwrap().get_or_insert_with(HashMap::new).insert(tab.0, world);
        // An acknowledged explicit press can navigate. Neither a hash
        // change nor an unconfirmed clear can stand in for delivery.
        for (started, epoch, clear, ok) in [
            (false, "original", false, false),
            (false, "new", false, true),
            (false, "new", true, false),
            (true, "new", false, false),
        ] {
            let jobs = Arc::new(Mutex::new(VecDeque::<super::super::Job>::new()));
            let requests = jobs.clone();
            let queue = Queue { jobs, pairing: None, generation: 0, shutdown: Default::default(), wake: Arc::new(move || {
                let job = requests.lock().unwrap().pop_front().unwrap();
                let Ask::Cdp { mode, method, params, .. } = job.ask else { panic!("expected DevTools") };
                assert!(mode.permits(tab, method, || Some(7)));
                mode.dispatched(method);
                let reply = match mode {
                    CdpMode::Inspect(_) => json!({"result":{"value":{"ok":true,"epoch":"original","opaque":false,"empty":false}}}),
                    CdpMode::Down(_) => json!({}),
                    CdpMode::Finish(_) if params.contains("__exo.canRelease()") => json!({"result":{"value":started}}),
                    CdpMode::Finish(_) => return,
                    CdpMode::Up(_) => return, // WebView2 accepted the release but lost its answer.
                    CdpMode::Read => {
                        assert!(!started);
                        assert!(params.contains("__exo.epoch"));
                        json!({"result":{"value":{"epoch":epoch,"href":"https://example.org/#changed"}}})
                    }
                    _ => panic!("unexpected call"),
                };
                job.reply.send(Ok(reply)).unwrap();
            }) };
            let input = InputDocument::default();
            assert!(input.read().permits(tab, "Runtime.evaluate", || Some(7)));
            let mut ctx = Ctx { queue: &queue, client: "Test", at: Some(tab), unfinished: None, id: 5,
                names: HashMap::new(), cancel: Default::default() };
            let action = if clear { KeyboardInput::Fill("") } else { KeyboardInput::Press(key_press("Enter").unwrap()) };
            let sent = ctx.checked_input(tab, &input, None, false, action);
            assert_eq!(sent.is_ok(), ok, "clear={clear}, epoch={epoch}, started={started}");
            if clear { assert!(sent.unwrap_err().starts_with("not_delivered:")); }
            assert_eq!(input.release_started(), started);
            assert_eq!(ctx.unfinished.is_none(), !started && epoch == "new");
        }
        forget_world(tab);
    }

    #[test]
    fn an_incomplete_target_cannot_fall_back_to_ambient_focus() {
        assert_eq!(press_target(&json!({ "key": "Tab" })), Ok(false));
        for target in [json!({"ref":"e1"}), json!({"name":"Search"}), json!({"target":"Next"}), json!({"text":"Next"}),
                       json!({"label":"Next"}), json!({"role":"button","name":"Go","nth":1})] {
            assert_eq!(press_target(&target), Ok(true));
        }
        for bad in [
            json!({"ref":""}), json!({"ref":null}), json!({"ref":42}), json!({"role":" "}), json!({"name":"\u{feff}"}),
            json!({"role":"button","name":false}), json!({"target":[]}), json!({"nth":1}),
            json!({"ref":"e1","role":"button"}), json!({"role":"button","nth":-1}),
            json!({"role":"button","nth":"0"}), json!({"target":"One","label":"Two"}),
        ] {
            assert!(press_target(&bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn a_missing_or_rejected_delivery_is_not_success() {
        assert!(check_delivery(&json!({ "ok":true })).is_ok());
        let error = "not_delivered: this field didn't accept text";
        for result in [Value::Null, json!({}), json!({ "ok": false }), json!({ "error":error }),
                       json!({ "ok":true, "error":error }), json!({ "ok":true, "retire":true })] {
            assert!(check_delivery(&result).is_err());
        }
    }

    #[test]
    fn distinguish_navigation_from_edits_and_shortcuts_without_a_target_range() {
        for key in ["Tab", "Shift+Tab", "Escape", "ArrowUp", "Home", "End", "PageDown"] {
            assert_eq!(key_press(key).unwrap().kind, "navigation", "{key}");
        }
        for key in ["A", "Space", "Backspace", "Delete", "á", "Shift+x"] {
            assert_eq!(key_press(key).unwrap().kind, "text", "{key}");
        }
        for key in ["Enter", "Control+a", "Insert", "Control+z", "F5", "Alt+ArrowLeft", "Meta+Tab"] {
            assert_eq!(key_press(key).unwrap().kind, "shortcut", "{key}");
        }
    }

    #[test]
    fn a_bad_key_cannot_get_as_far_as_moving_focus() {
        for spec in ["Enetr", "Ctrl+", "++", "Alt++c", "F13", "Control+Unknown", "\t", "a\n", "\0"] {
            assert!(key_press(spec).is_err(), "{spec:?}");
        }
        for spec in ["+", "Control++", "Shift+=", " ", "Insert", "F12", "á", "🦀"] {
            assert!(key_press(spec).is_ok(), "{spec:?}");
        }
    }

    #[test]
    fn refused_keys() {
        for spec in ["Control+V", "Meta+v", "Control+c", "Control+X", "Shift+Insert", "Control+Insert", "Control+P", "Control+Shift+S", "Meta+o", "Shift+Delete"] {
            let (m, k) = parse_key(spec).unwrap();
            assert!(refused_key(m, &k).is_some(), "{spec}");
        }
        for spec in ["v", "Shift+V", "Control+a", "Enter", "Insert", "Alt+p", "Delete", "Control+Delete"] {
            let (m, k) = parse_key(spec).unwrap();
            assert!(refused_key(m, &k).is_none(), "{spec}");
        }
    }

    #[test]
    fn keys_and_addresses() {
        assert_eq!(parse_key("Control+Shift+A").unwrap(), (10, "A".into()));
        assert_eq!(parse_key("Enter").unwrap(), (0, "Enter".into()));
        assert!(parse_key("Hyper+A").is_err());
        assert_eq!(parse_key("Control++").unwrap(), (2, "+".into()));
        assert_eq!(parse_key("+").unwrap(), (0, "+".into()));
        assert_eq!(key_codes("Space"), (" ".into(), "Space".into(), 32, " ".into()));
        assert_eq!(key_codes("a"), ("a".into(), "KeyA".into(), 65, "a".into()));
        assert_eq!(key_codes("enter"), ("Enter".into(), "Enter".into(), 13, "\r".into()));
        assert_eq!(key_codes("f5"), ("F5".into(), "F5".into(), 116, String::new()));
        assert_eq!(normalise("example.com").unwrap(), "https://example.com");
        assert!(normalise("file:///C:/x").is_err());
        assert!(normalise("javascript:alert(1)").is_err());
        assert!(normalise("https://user:pass@example.org/").is_err());
        assert!(normalise("user:pass@example.org/").is_err());
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGVsbG8h").unwrap(), b"hello!");
        assert!(base64("aGVs=bG8=").is_none());
        assert!(base64("aGVsbG9=").is_none());
        assert!(base64("aGVsbG8===").is_none());
        assert_eq!(sent_len("a\"b"), 6);
    }
}