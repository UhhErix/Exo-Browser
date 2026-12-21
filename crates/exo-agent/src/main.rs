//! exo-agent: lets a coding agent use Exo Browser, the user's own signed-in browser, from a
//! terminal. It talks to the running browser over a local pipe and never brings its window up.
//!
//!   exo-agent open https://example.com --snap     a page of the agent's own, and its outline
//!   exo-agent click 7 e12 --snap                   press a control from the outline
//!   exo-agent fill 7 e3 "words" ; exo-agent press 7 Enter
//!   exo-agent run -f steps.json                    many steps in one go (see `exo-agent help`)

use std::io::{BufRead, BufReader, Read, Write};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const HELP: &str = r#"exo-agent: use Exo Browser (the user's signed-in browser) from a coding agent.

  exo-agent [--as NAME] [--json] <command>

Pages
  open <url> [--snap]           a new page of this agent's (in the background); prints its tab
  goto <tab> <url> [--snap]     load another address in the tab
  snap <tab> [--full] [--more N] [--in REF] [--match TEXT] [--budget N]
                                the page's outline: headings, landmarks and every control with a
                                ref (e12). --full adds text; --more N continues a long one
                                --match keeps lines containing TEXT (ignores case)
                                --budget limits the outline to about N characters (256-40000,
                                default 6000). These options also work after --snap.
  text <tab> [REF] [--max N]    the page's (or an element's) text
  shot <tab> [PATH] [--full]    a picture of the page (PNG); prints where it was saved
  tabs                          this agent's tabs
  close <tab>                   close one of this agent's tabs
Acting (TARGET is a ref like e12, or role=button name="Sign in", or text="Sign in")
  click <tab> <TARGET> [--snap] [--nav | --no-wait]
  fill <tab> <TARGET> <text> [--snap]     replaces what the field holds
  select <tab> <TARGET> <value>
    For fill/select with a locator, use -- before a value that looks like a locator field:
    fill 7 role=textbox name=Email -- name=x --snap
  press <tab> [TARGET] <KEY> [--snap] [--nav | --no-wait]
    Omit TARGET to use current focus. Use e12 or role=button name=Next to focus first.
    Examples: press 7 Tab, press 7 e12 Enter --nav, press 7 role=textbox name=Email End
    Click and press pause briefly by default. --nav waits for a new page or address;
    --no-wait skips the pause. In a batch set "wait": "nav" or "wait": "none".
  scroll <tab> <PIXELS|top|bottom>
  back <tab>
  wait <tab> <text> [--gone] [--timeout MS]
Batches
  run <json | -f FILE | ->      steps in one call, e.g.
      [{"do":"open","url":"https://example.com","as":"a"},
       {"do":"fill","tab":"a","role":"searchbox","text":"rust"},
       {"do":"press","tab":"a","key":"Enter","wait":"nav"},
       {"do":"snapshot","tab":"a","out":true}]
      Steps: open goto snapshot text shot click fill select press scroll back wait close.
      Only steps with "out": true (and snapshot/text/shot) print. A failed step stops the run.
Setup
  pair                          request or replace access (Exo shows Allow/Block)
                                First use prompts automatically. After revocation, run pair.
  status                        whether Exo is running and lets agents in

NAME (default "Coding agent", or EXO_AGENT_NAME) is how Exo names this agent to the user.
Logins, 2FA and payments are the user's: hand those back to them."#;

fn main() {
    let args = parse_args(std::env::args().skip(1)).unwrap_or_else(|e| fail(&e));
    let name = args.name.clone().or_else(|| std::env::var("EXO_AGENT_NAME").ok()).unwrap_or_else(|| "Coding agent".into());
    let name = exo_agent::canonical_name(&name);
    let rest = &args.rest;
    let started = Instant::now();
    let mut sent = Value::Null;
    let reply = match args.command.as_str() {
        "" | "help" | "--help" | "-h" => { println!("{HELP}"); return }
        "status" => call(&json!({"op": "status"})),
        "pair" => { pair(&name, true); return }
        "tabs" => with_token(&name, json!({"op": "tabs"})),
        "run" => {
            let text = match rest.first().map(String::as_str) {
                Some("-") | None => { let mut s = String::new(); std::io::stdin().read_to_string(&mut s).ok(); s }
                Some("-f") => std::fs::read_to_string(rest.get(1).unwrap_or_else(|| fail("run -f needs a file"))).unwrap_or_else(|e| fail(&format!("{e}"))),
                Some(s) => s.to_string(),
            };
            let steps: Value = serde_json::from_str(&text).unwrap_or_else(|e| fail(&format!("the steps aren't JSON: {e}")));
            let steps = if steps.is_array() { steps } else { steps.get("steps").cloned().unwrap_or(Value::Null) };
            sent = steps.clone();
            with_token(&name, json!({"op": "run", "steps": steps}))
        }
        _ => {
            let steps = one_step(&args);
            sent = steps.clone();
            with_token(&name, json!({"op": "run", "steps": steps}))
        }
    };
    let reply = place_shots(reply, &sent);
    if args.raw { println!("{reply}"); }
    else { print_reply(&reply, started.elapsed()); }
    if reply.get("ok") != Some(&Value::Bool(true)) { std::process::exit(1) }
}

#[derive(Default)]
struct Args {
    command: String,
    rest: Vec<String>,
    name: Option<String>,
    raw: bool,
    snap: bool,
    full: bool,
    wait: Option<&'static str>,
    gone: bool,
    more: Option<u64>,
    scope: Option<String>,
    budget: Option<u64>,
    filter: Option<String>,
    max: Option<u64>,
    timeout: Option<u64>,
}

/// Parse once in order. A target, fill text or option value can itself be
/// spelled "--match", "--json", etc. Snapshot options following an action
/// start only after --snap; never pluck them out of the action's arguments.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = args.into_iter().peekable();
    let mut a = Args::default();
    let mut required = 0;
    while let Some(word) = args.next() {
        if a.rest.len() < required {
            if a.command == "press" && a.rest.len() == 1 && explicit_target(&word) {
                required = 3;
            }
            // After the first locator field, every further field moves the
            // required value one position to the right. A flag in that slot
            // is data. Use `--` to end a locator before a value like name=x.
            if required >= 3 && matches!(a.command.as_str(), "fill" | "select" | "press")
                && a.rest.len() + 1 == required && looks_like_locator(&a.rest[1])
            {
                if word == "--" {
                    a.rest.push(args.next().ok_or_else(|| "-- needs a literal value".to_string())?);
                    continue;
                }
                if looks_like_locator(&word) && args.peek().is_some() { required += 1; }
            }
            a.rest.push(word);
            continue;
        }
        let mut value = || args.next().ok_or_else(|| format!("{word} needs a value"));
        let number = |s: String| s.parse::<u64>().map_err(|_| format!("{word} needs a number"));
        let cmd = a.command.as_str();
        let outline = a.snap || matches!(cmd, "snap" | "snapshot");
        match word.as_str() {
            "--as" => a.name = Some(value()?),
            "--json" => a.raw = true,
            _ if cmd.is_empty() => {
                required = match word.as_str() {
                    "fill" | "select" => 3,
                    "goto" | "click" | "press" | "scroll" | "wait" => 2,
                    "open" | "close" | "snap" | "snapshot" | "back" | "text" | "shot" => 1,
                    _ => 0,
                };
                a.command = word;
            }
            "--snap" if !outline => a.snap = true,
            "--full" if outline || cmd == "shot" => a.full = true,
            "--more" if outline => a.more = Some(number(value()?)?),
            "--match" if outline => a.filter = Some(value()?),
            "--in" if outline => a.scope = Some(value()?),
            "--budget" if outline => {
                let n = number(value()?)?;
                if !(256..=40_000).contains(&n) { return Err("--budget needs a number from 256 to 40000".into()) }
                a.budget = Some(n);
            }
            "--gone" if cmd == "wait" => a.gone = true,
            "--nav" | "--no-wait" if matches!(cmd, "click" | "press") => {
                let wait = if word == "--nav" { "nav" } else { "none" };
                if a.wait.is_some_and(|w| w != wait) { return Err("choose either --nav or --no-wait".into()) }
                a.wait = Some(wait);
            }
            "--max" if cmd == "text" => a.max = Some(number(value()?)?),
            "--timeout" if cmd == "wait" => a.timeout = Some(number(value()?)?),
            _ if a.snap || outline => return Err(format!("unexpected snapshot option: {word}")),
            _ => a.rest.push(word),
        }
    }
    if a.command == "press" && a.rest.len() < required { return Err("press needs a tab and a key".into()) }
    Ok(a)
}

fn explicit_target(s: &str) -> bool { is_ref(s.trim()) || looks_like_locator(s) }

fn is_ref(s: &str) -> bool { s.len() > 1 && s.starts_with('e') && s[1..].chars().all(|c| c.is_ascii_digit()) }

const LOCATOR_KEYS: [&str; 4] = ["role", "name", "text", "nth"];

fn looks_like_locator(arg: &str) -> bool { LOCATOR_KEYS.iter().any(|k| arg.trim_start().strip_prefix(k).is_some_and(|r| r.starts_with('='))) }

/// `role=button name="Sign in"` as locator fields: one argument may hold several pairs, and a
/// value runs to the next known key (so the shell's `name=Sign in` keeps its space). A text
/// locator travels as "target" (fill's own "text" is what it types).
fn locator_fields(arg: &str, out: &mut serde_json::Map<String, Value>) -> Result<(), String> {
    // Where each "key=" starts (at the start or after a space).
    let mut starts: Vec<(usize, &str)> = Vec::new();
    for (i, _) in arg.char_indices() {
        if i > 0 && !arg[..i].ends_with(' ') { continue }
        if let Some(k) = LOCATOR_KEYS.iter().find(|k| arg[i..].starts_with(&format!("{k}="))) { starts.push((i, k)); }
    }
    if starts.first().map(|s| s.0) != Some(arg.len() - arg.trim_start().len()) {
        return Err(format!("\"{arg}\" isn't key=value (keys: role, name, text, nth)"));
    }
    for (n, (at, key)) in starts.iter().enumerate() {
        let end = starts.get(n + 1).map_or(arg.len(), |s| s.0);
        let raw = arg[at + key.len() + 1..end].trim();
        let value = raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(raw).to_string();
        if !exo_agent::locator_has_text(&value) { return Err(format!("{key} needs a nonempty value")) }
        let field = if *key == "text" { "target" } else { key };
        if out.contains_key(field) { return Err(format!("use {key} only once per locator")) }
        if (field == "target" && out.contains_key("name")) || (field == "name" && out.contains_key("target")) {
            return Err("choose either name or text for the target".into());
        }
        let value = if *key == "nth" { Value::from(value.parse::<u64>().map_err(|_| "nth needs a number")?) } else { Value::String(value) };
        out.insert(field.into(), value);
    }
    Ok(())
}

/// The target starting at `rest[at]`: a ref (e12), key=value locator arguments, or plain text
/// to find. `keep` arguments at the end are the command's own (fill's text), never a locator.
/// Returns it and where the arguments after it start.
fn take_target(rest: &[String], at: usize, keep: usize, command: &str) -> (Value, usize) {
    let first = rest.get(at).unwrap_or_else(|| fail(&format!("{command} needs a target (e12, role=.. name=.., or text)")));
    if is_ref(first.trim()) { return (json!({"ref": first.trim()}), at + 1) }
    if !looks_like_locator(first) { return (json!({"target": first}), at + 1) }
    let mut out = serde_json::Map::new();
    let mut i = at;
    let last = rest.len().saturating_sub(keep);
    while i < last && looks_like_locator(&rest[i]) {
        locator_fields(&rest[i], &mut out).unwrap_or_else(|e| fail(&e));
        i += 1;
    }
    if out.keys().all(|k| k == "nth") { fail("a locator needs role, name or text") }
    (Value::Object(out), i)
}

fn tab_arg(v: Option<&String>) -> Value {
    let v = v.unwrap_or_else(|| fail("which tab? (a number from `open` or `tabs`)"));
    v.parse::<u64>().map(Value::from).unwrap_or_else(|_| Value::String(v.clone()))
}

fn merge(mut a: Value, b: Value) -> Value {
    if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) { a.extend(b); }
    a
}

/// One command as a one-step run (plus a snapshot after it with --snap).
fn one_step(args: &Args) -> Value {
    let Args { command, rest, full, more, scope, budget, filter, max, timeout, .. } = args;
    let command = command.as_str();
    let (wait, gone) = (args.wait, args.gone);
    let snapshot = |tab: Value| json!({
        "do": "snapshot", "tab": tab, "full": full, "more": more,
        "in": scope, "budget": budget, "match": filter, "out": true
    });
    let count = match command {
        "open" | "close" | "back" => 1,
        "goto" | "scroll" | "wait" | "shot" | "text" => 2,
        _ => rest.len(),
    };
    no_more(rest, count);
    let arg = |i: usize, what: &str| rest.get(i).cloned().unwrap_or_else(|| fail(&format!("{command} needs {what}")));
    let mut step = match command {
        "open" => json!({"do": "open", "url": arg(0, "an address"), "as": "t"}),
        "goto" => json!({"do": "goto", "tab": tab_arg(rest.first()), "url": arg(1, "an address")}),
        "snap" | "snapshot" => { no_more(rest, 1); snapshot(tab_arg(rest.first())) }
        "text" => json!({"do": "text", "tab": tab_arg(rest.first()), "ref": rest.get(1), "max": max}),
        "shot" => json!({"do": "shot", "tab": tab_arg(rest.first()), "path": rest.get(1).map(|p| absolute(p)), "full": full}),
        "close" => json!({"do": "close", "tab": tab_arg(rest.first())}),
        "click" => {
            let (t, next) = take_target(rest, 1, 0, command);
            no_more(rest, next);
            merge(json!({"do": "click", "tab": tab_arg(rest.first()), "wait": wait}), t)
        }
        "fill" => {
            let (t, next) = take_target(rest, 1, 1, command);
            no_more(rest, next + 1);
            merge(json!({"do": "fill", "tab": tab_arg(rest.first()), "text": arg(next, "the text (\"\" clears the field)")}), t)
        }
        "select" => {
            let (t, next) = take_target(rest, 1, 1, command);
            no_more(rest, next + 1);
            merge(json!({"do": "select", "tab": tab_arg(rest.first()), "value": arg(next, "a value")}), t)
        }
        "press" => {
            let (target, next) = match rest.get(1) {
                Some(t) if explicit_target(t) => take_target(rest, 1, 1, command),
                _ => (Value::Null, 1),
            };
            no_more(rest, next + 1);
            merge(json!({"do":"press", "tab":tab_arg(rest.first()), "key":arg(next, "a key"), "wait":wait}), target)
        }
        "scroll" => {
            let by = arg(1, "pixels, top or bottom");
            match by.parse::<i64>() { Ok(px) => json!({"do": "scroll", "tab": tab_arg(rest.first()), "by": px}), Err(_) => json!({"do": "scroll", "tab": tab_arg(rest.first()), "to": by}) }
        }
        "back" => json!({"do": "back", "tab": tab_arg(rest.first())}),
        "wait" => json!({"do": "wait", "tab": tab_arg(rest.first()), (if gone { "gone" } else { "text" }): arg(1, "the text"), "timeout": timeout}),
        other => fail(&format!("unknown command `{other}` (exo-agent help)")),
    };
    // Empty values are dropped, but fill's text stays: "" clears the field.
    if let Some(o) = step.as_object_mut() { o.retain(|k, v| !v.is_null() && (v != "" || (k == "text" && command == "fill"))); o.insert("out".into(), Value::Bool(true)); }
    let tab = if command == "open" { Value::String("t".into()) } else { step.get("tab").cloned().unwrap_or(Value::Null) };
    let mut steps = vec![step];
    if args.snap { steps.push(snapshot(tab)); }
    Value::Array(steps)
}

fn no_more(rest: &[String], from: usize) {
    if let Some(extra) = rest.get(from) { fail(&format!("unexpected \"{extra}\" (quote text with spaces)")) }
}

fn fail(msg: &str) -> ! {
    eprintln!("exo-agent: {msg}");
    std::process::exit(2)
}

fn print_reply(reply: &Value, took: Duration) {
    for out in reply.get("out").and_then(Value::as_array).into_iter().flatten() {
        if let Some(text) = out.get("text").and_then(Value::as_str) { println!("{text}"); }
    }
    if let Some(err) = reply.get("error").and_then(Value::as_str) {
        let at = reply.get("step").and_then(Value::as_u64).map(|s| format!(" (step {})", s + 1)).unwrap_or_default();
        eprintln!("exo-agent: {err}{at}");
    }
    if std::env::var_os("EXO_AGENT_TIMING").is_some() { eprintln!("[{} ms]", took.as_millis()); }
}

/// Exo writes pictures in its own folder; one the agent asked to have elsewhere is copied there.
fn place_shots(mut reply: Value, steps: &Value) -> Value {
    let mut failed = false;
    let Some(outs) = reply.get_mut("out").and_then(Value::as_array_mut) else { return reply };
    for out in outs {
        if out.get("shot") != Some(&Value::Bool(true)) { continue }
        let Some(step) = out.get("step").and_then(Value::as_u64).and_then(|i| steps.get(i as usize)) else { continue };
        // Only a step that asked for a picture, and only a picture Exo made in its own folder.
        if step.get("do").and_then(Value::as_str) != Some("shot") { continue }
        let Some(want) = step.get("path").and_then(Value::as_str) else { continue };
        let Some(made) = out.get("text").and_then(Value::as_str).map(std::path::PathBuf::from) else { continue };
        let ours = std::env::temp_dir().join("exo-agent");
        let in_ours = made.parent().and_then(|d| std::fs::canonicalize(d).ok()).zip(std::fs::canonicalize(&ours).ok()).is_some_and(|(a, b)| a == b);
        let looks_right = made.extension().is_some_and(|e| e == "png") && made.file_name().is_some_and(|n| n.to_string_lossy().starts_with("tab"));
        if !in_ours || !looks_right { eprintln!("exo-agent: not copying {}: not a picture Exo made", made.display()); failed = true; continue }
        let want = absolute(want);
        match std::fs::copy(&made, &want) {
            Ok(_) => { let _ = std::fs::remove_file(&made); out["text"] = Value::String(want); }
            Err(e) => { eprintln!("exo-agent: the picture stays at {} ({want}: {e})", made.display()); failed = true; }
        }
    }
    if failed && reply.get("ok") == Some(&Value::Bool(true)) { reply["ok"] = Value::Bool(false); reply["error"] = Value::String("a picture couldn't be put where asked".into()); }
    reply
}

fn absolute(path: &str) -> String {
    let p = std::path::Path::new(path);
    if p.is_absolute() { return path.to_string() }
    std::env::current_dir().map(|d| d.join(p).display().to_string()).unwrap_or_else(|_| path.to_string())
}

fn with_token(name: &str, request: Value) -> Value {
    let file = exo_agent::token_file(&exo_agent::data_dir(), name);
    authorized(name, request, saved_token(name, &file, call), || pair(name, false), call)
}

/// Offer setup on first use. A declined or replaced token is different:
/// polling a revoked integration must never raise another approval prompt,
/// retry a step or remove a newer token saved by another process.
fn authorized(
    name: &str, mut request: Value, saved: std::io::Result<String>,
    setup: impl FnOnce() -> String, send: impl FnOnce(&Value) -> Value,
) -> Value {
    let token = match saved {
        Ok(t) => t.trim().to_string(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => setup(),
        Err(e) => return json!({ "ok": false, "error": format!("couldn’t read the pairing: {e}") }),
    };
    if let Some(o) = request.as_object_mut() {
        o.insert("token".into(), Value::String(token));
        o.insert("name".into(), Value::String(name.into()));
    }
    let mut reply = send(&request);
    if reply.get("error").and_then(Value::as_str) == Some("not paired") {
        reply["error"] = Value::String("not paired: access was revoked or replaced. Use the pair command to request access again.".into());
    }
    reply
}

fn pair(name: &str, explicit: bool) -> String {
    let file = exo_agent::token_file(&exo_agent::data_dir(), name);
    pair_at(name, &file, explicit, call).unwrap_or_else(|e| fail(&e))
}

/// A token file usually contains one token. During a handover it contains
/// both candidates. If the final reply is lost, a read-only check resolves
/// the ambiguity before attempting any user action. Never resend that action.
fn saved_token(name: &str, file: &std::path::Path, send: impl FnMut(&Value) -> Value) -> std::io::Result<String> {
    resolve_token(name, std::fs::read_to_string(file)?, send)
}

fn resolve_token(name: &str, text: String, mut send: impl FnMut(&Value) -> Value) -> std::io::Result<String> {
    if !text.starts_with('{') { return Ok(text) }
    let damaged = || std::io::Error::new(std::io::ErrorKind::InvalidData, "damaged pairing record");
    let record = serde_json::from_str::<Value>(&text).map_err(|_| damaged())?;
    let offer = record["offer"].as_str().filter(|t| valid_token(t)).ok_or_else(damaged)?;
    let check = send(&json!({ "op": "check", "name": name, "token": offer }));
    if check["ok"] == true { return Ok(offer.to_string()) }
    if check["error"] != "not paired" { return Err(std::io::Error::other("Exo couldn't check the pending pairing")) }
    // With no previous grant this is a stale token, not first use: a user
    // may have revoked a confirmed grant before the CLI recovered.
    Ok(record["previous"].as_str().unwrap_or(offer).to_string())
}

fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn save_token(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    let temp = file.with_added_extension("new");
    let mut writer = std::fs::File::create(&temp)?;
    writer.write_all(text.as_bytes())?;
    writer.sync_all()?;
    drop(writer);
    std::fs::rename(temp, file)
}

fn pair_at(name: &str, file: &std::path::Path, explicit: bool, mut send: impl FnMut(&Value) -> Value) -> Result<String, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
    if let Some(dir) = file.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
    // Serialize just this name's handovers, including separate CLI processes.
    // Windows releases the lock even if a waiting client is terminated.
    let _guard = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE).open(file.with_added_extension("lock"))
        .map_err(|e| format!("couldn't start pairing (another request may be pending): {e}"))?;
    let existing = match std::fs::read_to_string(file) {
        Ok(text) if !explicit => return resolve_token(name, text, send).map_err(|e| e.to_string()),
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) if explicit && e.kind() == std::io::ErrorKind::InvalidData => None,
        Err(e) => return Err(format!("couldn't read the pairing: {e}")),
    };
    eprintln!("exo-agent: asking the user to let \"{name}\" use Exo Browser (Allow / Block at the top of its window)...");
    // An older browser would grant access immediately for "pair", even
    // if the CLI never received its reply. It cannot act on this new op.
    let reply = send(&json!({ "op": "pair_offer", "name": name }));
    if reply["error"] == "not paired" || reply.get("token").is_some() {
        return Err("update Exo Browser before pairing".into());
    }
    if reply["ok"] != true { return Err(reply["error"].as_str().unwrap_or("not paired").to_string()) }
    let token = reply["offer"].as_str().filter(|t| valid_token(t)).ok_or("invalid pairing reply")?;

    // A prior CLI might have exited just after sending confirm. Only now,
    // after the UI allowed another request, is that handover settled.
    let previous = match existing.map(|t| resolve_token(name, t, &mut send)).transpose() {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => None,
        Err(e) => return Err(format!("couldn't recover the previous pairing: {e}")),
    };
    let record = json!({ "offer": token, "previous": previous });
    save_token(file, &record.to_string()).map_err(|e| format!("couldn't save the proposed token; access unchanged: {e}"))?;
    let confirmed = send(&json!({ "op": "confirm", "name": name, "token": token }));
    if confirmed["ok"] != true {
        return Err(confirmed["error"].as_str().unwrap_or("pairing could not be confirmed").to_string());
    }
    save_token(file, token).map_err(|e| format!("paired, but the final token file couldn't be written: {e}"))?;
    eprintln!("exo-agent: paired.");
    Ok(token.to_string())
}

/// A listener at capacity can lose its last instance briefly when all
/// callers disconnect together. Keep the same deadline across that gap.
fn connect<T>(mut open: impl FnMut() -> std::io::Result<T>) -> Result<T, String> {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};
    let started = Instant::now();
    let mut busy = false;
    loop {
        match open() {
            Ok(pipe) => return Ok(pipe),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => busy = true,
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => {
                // On startup the browser can still be creating its first instance.
                if !busy && started.elapsed() >= Duration::from_millis(200) {
                    return Err("Exo Browser isn't running, or agents are off (Settings › Agents).".into());
                }
            }
            Err(e) => return Err(format!("couldn't reach Exo Browser: {e}")),
        }
        if started.elapsed() >= Duration::from_secs(10) { return Err("Exo Browser is busy with other calls; try again.".into()) }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Capacity is signalled by Windows before a connection is opened. Once a
/// request has been sent, a lost reply cannot tell us whether it took effect.
fn call(request: &Value) -> Value {
    use std::os::windows::fs::OpenOptionsExt;
    let name = exo_agent::pipe_name(&exo_agent::data_dir());
    // Identification only: the browser can tell who calls but can't act as this user.
    let pipe = connect(|| std::fs::OpenOptions::new().read(true).write(true)
        .security_qos_flags(windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION).open(&name))
        .unwrap_or_else(|e| fail(&e));
    if !server_is_exo(&pipe) { fail("the program on Exo's pipe isn't Exo Browser; not sending anything.") }
    exchange(&pipe, &pipe, request).unwrap_or_else(|e| fail(&e))
}

fn exchange(reader: impl Read, mut writer: impl Write, request: &Value) -> Result<Value, String> {
    let mut line = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    if line.len() >= exo_agent::MAX_MESSAGE { return Err("the request is too large for Exo (8 MB at most)".into()) }
    line.push(b'\n');
    writer.write_all(&line).map_err(|e| format!("couldn't talk to Exo Browser: {e}"))?;
    let mut reader = BufReader::new(reader.take(exo_agent::MAX_MESSAGE as u64));
    let mut answer = String::new();
    let lost = "Exo Browser's reply was lost. The request may have run. Check the page before trying again.";
    reader.read_line(&mut answer).map_err(|e| format!("{lost} ({e})"))?;
    if !answer.ends_with('\n') { return Err(lost.into()) }
    let reply: Value = serde_json::from_str(&answer).map_err(|_| lost.to_string())?;
    if !reply["ok"].is_boolean() { return Err(lost.into()) }
    Ok(reply)
}

/// The pipe's other end is Exo Browser itself (not a program that took its name first).
fn server_is_exo(pipe: &std::fs::File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    let mut pid = 0u32;
    // SAFETY: the handle is the open pipe; pid is a local out value.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle() as _, &mut pid) } == 0 { return false }
    // SAFETY: plain query of another process; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() { return false }
    // It runs as this Windows user (not a program of another account that took the name).
    if !same_user(process) {
        // SAFETY: closes the handle opened above.
        unsafe { CloseHandle(process) };
        return false;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buf and len describe a local buffer; process is the handle opened above.
    let ok = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } != 0;
    // SAFETY: closes the handle opened above.
    unsafe { CloseHandle(process) };
    if !ok { return false }
    let path = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
    // Installed side by side, the browser must be the one next to this program; else any
    // exo-browser.exe (a build being worked on).
    let beside = std::env::current_exe().ok().and_then(|me| me.parent().map(|d| d.join("exo-browser.exe"))).filter(|p| p.is_file());
    match beside {
        Some(expected) => same_file(&expected, &path),
        None => path.file_name().is_some_and(|f| f.eq_ignore_ascii_case("exo-browser.exe")),
    }
}

fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
        _ => false,
    }
}

/// The process runs as the same Windows user as this one.
fn same_user(process: windows_sys::Win32::Foundation::HANDLE) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    fn user(process: HANDLE) -> Option<Vec<u8>> {
        // SAFETY: token query into a buffer sized by the first call; the token is closed.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 { return None }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
            let mut buf = vec![0u8; len as usize];
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) != 0;
            CloseHandle(token);
            ok.then_some(buf)
        }
    }
    // SAFETY: the current-process pseudo handle needs no closing.
    let (Some(theirs), Some(mine)) = (user(process), user(unsafe { GetCurrentProcess() })) else { return false };
    // SAFETY: both buffers hold a TOKEN_USER whose SID points inside the buffer, alive here.
    unsafe { EqualSid((*(theirs.as_ptr() as *const TOKEN_USER)).User.Sid, (*(mine.as_ptr() as *const TOKEN_USER)).User.Sid) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> { list.iter().map(|s| s.to_string()).collect() }

    fn action(command: &str, rest: Vec<String>) -> Value {
        let args = parse_args(std::iter::once(command.to_string()).chain(rest)).unwrap();
        one_step(&args)
    }

    #[test]
    fn a_pairing_handover_keeps_a_usable_token_if_confirmation_is_interrupted() {
        let dir = std::env::temp_dir().join(format!("exo-cli-pair-{}-{:?}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let file = exo_agent::token_file(&dir, "Editor");
        let (old, next) = ("a".repeat(64), "b".repeat(64));
        let offer = |_: &Value| json!({ "ok": true, "offer": next });
        let denied = |_: &Value| json!({ "ok": false, "error": "not paired" });
        let accepted = |_: &Value| json!({ "ok": true });
        for legacy in [denied(&Value::Null), json!({ "ok": true, "token": old })] {
            let error = pair_at("Editor", &file, true, |r| {
                assert_eq!(r["op"], "pair_offer");
                legacy.clone()
            }).unwrap_err();
            assert!(error.contains("update Exo Browser"));
            assert!(!file.exists());
        }
        pair_at("Editor", &file, true, |r| match r["op"].as_str().unwrap() {
            "pair_offer" => json!({ "ok": true, "offer": old }), "confirm" => accepted(r), _ => panic!("unexpected operation")
        }).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
        assert_eq!(pair_at("Editor", &file, false, |_| panic!("unexpected replacement")).unwrap(), old);

        let mut sent = Vec::new();
        let reply = pair_at("Editor", &file, true, |request| {
            sent.push(request["op"].as_str().unwrap().to_string());
            if request["op"] == "pair_offer" {
                assert!(pair_at("Editor", &file, true, |_| panic!("concurrent replacement")).is_err());
                return offer(request);
            }
            // At acknowledgement time either answer can still be recovered.
            assert_eq!(saved_token("Editor", &file, denied).unwrap(), old);
            assert_eq!(saved_token("Editor", &file, accepted).unwrap(), next);
            json!({ "ok": false, "error": "lost reply" })
        });
        assert_eq!(reply.unwrap_err(), "lost reply");
        assert_eq!(sent, ["pair_offer", "confirm"]);
        assert_eq!(saved_token("Editor", &file, denied).unwrap(), old);
        assert_eq!(saved_token("Editor", &file, accepted).unwrap(), next);
        // A previous confirm can be waiting in the UI queue when its CLI
        // exits. By the time another offer arrives it has been processed.
        let mut offered = false;
        let third = "c".repeat(64);
        let interrupted = pair_at("Editor", &file, true, |r| match r["op"].as_str().unwrap() {
            "pair_offer" => { offered = true; json!({ "ok": true, "offer": third }) }
            "check" if offered => accepted(r),
            "check" | "confirm" => denied(r),
            _ => panic!("unexpected operation"),
        });
        assert!(interrupted.is_err());
        assert_eq!(saved_token("Editor", &file, denied).unwrap(), next);
        let answered = pair_at("Editor", &file, true, |r| match r["op"].as_str().unwrap() {
            "check" => denied(r), "pair_offer" => offer(r), "confirm" => accepted(r), _ => panic!("unexpected operation")
        });
        assert_eq!(answered.unwrap(), next);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), next);
        assert!(!file.with_added_extension("lock").exists());

        // A write failure must happen before confirm, never after exchanging the old grant.
        std::fs::create_dir(file.with_added_extension("new")).unwrap();
        assert!(pair_at("Editor", &file, true, |r| {
            assert_eq!(r["op"], "pair_offer");
            json!({ "ok": true, "offer": old })
        }).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), next);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_busy_listener_can_briefly_have_no_instances() {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};
        let error = |code| std::io::Error::from_raw_os_error(code as i32);
        let mut attempts = [Err(error(ERROR_PIPE_BUSY)), Err(error(ERROR_FILE_NOT_FOUND)), Ok(7)].into_iter();
        assert_eq!(connect(|| attempts.next().unwrap()).unwrap(), 7);
        let mut startup = [Err(error(ERROR_FILE_NOT_FOUND)), Ok(9)].into_iter();
        assert_eq!(connect(|| startup.next().unwrap()).unwrap(), 9);
        assert!(connect(|| Err::<(), _>(error(ERROR_FILE_NOT_FOUND))).unwrap_err().contains("isn't running"));
    }

    #[test]
    fn a_lost_reply_never_resends_a_run() {
        let request = json!({"op":"run","steps":[{"do":"click","tab":2,"ref":"e1"}]});
        let mut expected = serde_json::to_vec(&request).unwrap();
        expected.push(b'\n');
        for reply in ["", "{\"ok\":true}", "{\"ok\":\n", "bad\n", "null\n", "{}\n"] {
            let mut sent = Vec::new();
            let error = exchange(reply.as_bytes(), &mut sent, &request).unwrap_err();
            assert!(error.contains("may have run"));
            assert_eq!(sent, expected);
        }
        let mut sent = Vec::new();
        assert_eq!(exchange(&b"{\"ok\":true}\n"[..], &mut sent, &request).unwrap()["ok"], true);
        assert_eq!(sent, expected);
    }

    #[test]
    fn only_first_use_asks_for_access_automatically() {
        let read_error = |kind| Err(std::io::Error::from(kind));
        let setup = || panic!("unexpected pairing prompt");
        let send = |_: &Value| panic!("unreadable tokens must not be sent");
        let first = authorized("Demo", json!({"op": "tabs"}), read_error(std::io::ErrorKind::NotFound),
            || "first".into(), |r| { assert_eq!(r["name"], "Demo"); assert_eq!(r["token"], "first"); json!({"ok": true}) });
        assert_eq!(first["ok"], true);
        let paused = authorized("Demo", json!({}), read_error(std::io::ErrorKind::PermissionDenied), setup, send);
        assert_eq!(paused["ok"], false);
        let denied = authorized("Demo", json!({}), Ok("old".into()), setup, |r| {
            assert_eq!(r["token"], "old");
            json!({"ok": false, "error": "not paired", "step": 2})
        });
        assert_eq!(denied["ok"], false);
        assert_eq!(denied["step"], 2);
        assert!(denied["error"].as_str().unwrap().contains("pair command"));
    }

    #[test]
    fn snapshot_flags_and_literals_never_change_the_requested_action() {
        for literal in ["--match", "--budget", "--full", "--snap", "--json", "--as", "--in", "--nav"] {
            let steps = action("fill", args(&["7", "e3", literal, "--snap", "--match", "Other"]));
            assert_eq!(steps[0]["text"], literal);
            assert_eq!(steps[1]["match"], "Other");
            let steps = action("click", args(&["7", literal, "--snap", "--match", "Delete"]));
            assert_eq!(steps[0]["target"], literal);
            assert_eq!(steps[1]["match"], "Delete");
        }
        let a = parse_args(args(&["--as", "Tool", "click", "7", "role=link", "name=About", "--snap", "--match", "--as", "--nav", "--json"])).unwrap();
        assert_eq!(a.name.as_deref(), Some("Tool"));
        assert!(a.raw && a.wait == Some("nav"));
        assert_eq!(one_step(&a)[1]["match"], "--as");
        assert!(parse_args(args(&["snap", "7", "--match"])).is_err());
        assert!(parse_args(args(&["snap", "7", "--budget", "1"])).is_err());
    }

    #[test]
    fn a_repeated_or_empty_locator_cannot_select_a_different_control() {
        for duplicate in ["name=Cancel name=Delete", "role=button role=link", "text=One text=Two",
                          "nth=0 nth=1", "name=   ", "name=\u{feff}", "text=\u{2000}\u{feff}"] {
            assert!(locator_fields(duplicate, &mut Default::default()).is_err(), "{duplicate}");
        }
        let mut fields = serde_json::Map::new();
        locator_fields("role=button name=Cancel", &mut fields).unwrap();
        assert!(locator_fields("name=Delete", &mut fields).is_err());
        assert_eq!(fields["name"], "Cancel");
        assert!(locator_fields("text=Delete", &mut fields).is_err());
        assert!(locator_fields("nth=1", &mut fields).is_ok());
    }

    #[test]
    fn key_commands_can_name_a_destination_without_a_separate_click() {
        for missing in [vec!["press"], vec!["press", "7"], vec!["press", "7", "e14"], vec!["press", "7", "name=Next"]] {
            assert!(parse_args(args(&missing)).is_err());
        }
        let plain = action("press", args(&["7", "Tab", "--no-wait"]));
        assert_eq!(plain[0], json!({"do":"press", "key":"Tab", "tab":7, "wait":"none", "out":true}));
        let by_ref = action("press", args(&["7", "e12", "Enter", "--nav", "--snap", "--match", "Done"]));
        assert_eq!(by_ref[0], json!({"do":"press", "key":"Enter", "ref":"e12", "tab":7, "wait":"nav", "out":true}));
        assert_eq!(by_ref[1]["match"], "Done");
        for locator in [vec!["role=button", "name=Open article", "nth=2"], vec!["role=button name=Open article nth=2"]] {
            let mut words = vec!["7"];
            words.extend(locator);
            words.extend(["Space", "--no-wait"]);
            assert_eq!(action("press", args(&words))[0], json!({"do":"press", "key":"Space", "tab":7,
                "role":"button", "name":"Open article", "nth":2, "wait":"none", "out":true}));
        }
        assert_eq!(action("press", args(&["7", "text=Search", "ArrowDown"]))[0]["target"], "Search");
        let parsed = parse_args(args(&["--as", "One", "press", "7", "role=textbox", "name=Email", "--as"])).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("One"));
        assert_eq!(one_step(&parsed)[0]["key"], "--as");
    }

    #[test]
    fn explicit_wait_flags_are_exclusive_and_do_not_consume_a_literal() {
        for cmd in ["click", "press"] {
            assert_eq!(action(cmd, args(&["1", "Enter", "--no-wait"]))[0]["wait"], "none");
            assert_eq!(action(cmd, args(&["1", "Enter", "--snap", "--nav"]))[0]["wait"], "nav");
            assert!(action(cmd, args(&["1", "Enter"]))[0].get("wait").is_none());
            assert!(parse_args(args(&[cmd, "1", "Enter", "--nav", "--no-wait"])).is_err());
            assert!(parse_args(args(&[cmd, "1", "Enter", "--no-wait", "--nav"])).is_err());
        }
        assert_eq!(action("click", args(&["1", "--no-wait", "--nav"]))[0]["target"], "--no-wait");
    }

    #[test]
    fn split_locators_keep_the_value_and_agent_even_when_the_value_is_a_flag() {
        for (command, field) in [("fill", "text"), ("select", "value")] {
            for value in ["--json", "--as", "--snap", "--match", "--full", "--in", "--budget", "--nav"] {
                for tail in [vec![], vec!["--snap", "--match", "Other"]] {
                    let mut words = args(&["--as", "Work", command, "7", "role=textbox", "name=Email", "nth=1", value]);
                    words.extend(args(&tail));
                    let parsed = parse_args(words).unwrap();
                    assert_eq!(parsed.name.as_deref(), Some("Work"));
                    assert!(!parsed.raw);
                    let steps = one_step(&parsed);
                    assert_eq!(steps[0]["role"], "textbox");
                    assert_eq!(steps[0]["name"], "Email");
                    assert_eq!(steps[0]["nth"], 1);
                    assert_eq!(steps[0][field], value);
                    assert_eq!(steps.as_array().unwrap().len(), if tail.is_empty() { 1 } else { 2 });
                }
            }
            let steps = action(command, args(&["7", "name=Email", "--", "name=x", "--snap"]));
            assert_eq!(steps[0]["name"], "Email");
            assert_eq!(steps[0][field], "name=x");
            assert_eq!(steps[1]["do"], "snapshot");
            let steps = action(command, args(&["7", "name=Email", "name=x"]));
            assert_eq!(steps[0][field], "name=x");
        }
    }

    #[test]
    fn filters_and_budgets_follow_the_snapshot_after_an_action() {
        let opts = ["--full", "--more", "12", "--budget", "900", "--match", "Sign in", "--in", "e3"];
        let mut direct = args(&["7"]);
        direct.extend(args(&opts));
        let expected = json!({"do":"snapshot","tab":7,"out":true,"full":true,"more":12,"budget":900,"match":"Sign in","in":"e3"});
        assert_eq!(action("snap", direct)[0], expected);
        let mut click = args(&["7", "e4", "--snap"]);
        click.extend(args(&opts));
        let steps = action("click", click);
        assert_eq!(steps[0]["ref"], "e4");
        assert_eq!(steps[1], expected);
        let opened = action("open", args(&["https://example.org/", "--snap", "--match", "Contact"]));
        assert_eq!(opened[1]["tab"], "t");
        assert_eq!(opened[1]["match"], "Contact");
        assert_eq!(action("fill", args(&["7", "e1", "--match"]))[0]["text"], "--match");
    }

    #[test]
    fn locators_as_the_shell_passes_them() {
        let (t, next) = take_target(&args(&["1", "role=button", "name=Sign in"]), 1, 0, "click");
        assert_eq!(t, json!({"role": "button", "name": "Sign in"}));
        assert_eq!(next, 3);
        let (t, _) = take_target(&args(&["1", "role=button name=\"Sign in\" nth=2"]), 1, 0, "click");
        assert_eq!(t, json!({"role": "button", "name": "Sign in", "nth": 2}));
        // fill's text is never read as a locator, even when it looks like one.
        let (t, next) = take_target(&args(&["1", "name=Email", "name=x"]), 1, 1, "fill");
        assert_eq!((t, next), (json!({"name": "Email"}), 2));
        assert_eq!(take_target(&args(&["1", "e12"]), 1, 0, "click").0, json!({"ref": "e12"}));
        assert_eq!(take_target(&args(&["1", "Next page"]), 1, 0, "click").0, json!({"target": "Next page"}));
        assert_eq!(take_target(&args(&["1", "text=Next"]), 1, 0, "click").0, json!({"target": "Next"}));
    }
}
