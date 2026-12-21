//! The local pipe agents reach Exo on. Only this Windows user can open it (its own SID in the
//! pipe's access list), never from another computer; one JSON request and one JSON answer per
//! connection. `confirm` proves receipt of an offer; agent work requires a confirmed token.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::{GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{Ask, Paired, Queue, hash_token};

/// Calls handled at once; more wait their turn (the client retries a busy pipe).
const MAX_CALLS: u32 = 16;
/// A caller gets this long to send its request, and to take its answer: one that stalls gives
/// its place back.
const IO_LIMIT: Duration = Duration::from_secs(15);

/// One listener owns its startup result and the calls it accepted. Settings
/// must not mistake a pending bind (or an older listener's failure) for access.
type ListenerChange = Result<(), &'static str>;

#[derive(Default)]
struct Control {
    off: Arc<AtomicBool>,
    started: AtomicBool,
    failure: OnceLock<&'static str>,
}

pub(super) struct Listener {
    control: Arc<Control>,
    watcher: Option<Thread>,
    reported: bool,
}

impl Listener {
    pub(super) fn ready(&self) -> bool {
        self.control.started.load(Ordering::Acquire) && self.control.failure.get().is_none()
    }

    pub(super) fn change(&mut self) -> Option<ListenerChange> {
        if let Some(why) = self.control.failure.get() { return Some(Err(why)) }
        if self.reported || !self.ready() { return None }
        self.reported = true;
        Some(Ok(()))
    }

    #[cfg(test)]
    pub(super) fn test(result: ListenerChange) -> Self {
        let control = Arc::new(Control::default());
        match result {
            Ok(()) => control.started.store(true, Ordering::Release),
            Err(why) => control.failure.set(why).unwrap(),
        }
        Self { control, watcher: None, reported: false }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.control.off.store(true, Ordering::Release);
        if let Some(watcher) = &self.watcher { watcher.unpark(); }
    }
}

/// One watchdog for the whole listener. An idle slot blocks in Windows
/// without a timer. Only pipe I/O has a timeout; page work has its own.
enum Phase { Waiting, Io(Instant), Working }

struct Timing {
    phase: Mutex<Phase>,
    watcher: Thread,
}

impl Timing {
    fn set(&self, phase: Phase) {
        let timed = matches!(phase, Phase::Io(_));
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = phase;
        if timed { self.watcher.unpark(); }
    }
}

struct Slot {
    worker: JoinHandle<()>,
    timing: Arc<Timing>,
}

impl Control {
    fn fail(&self, queue: &Queue, why: &'static str) {
        if self.off.load(Ordering::Acquire) || self.failure.set(why).is_err() { return }
        eprintln!("exo-browser: agents: {why}; not listening");
        self.off.store(true, Ordering::Release);
        (queue.wake)();
    }

    fn watch(&self, mut slots: Vec<Slot>) {
        loop {
            let off = self.off.load(Ordering::Acquire);
            let mut timed = false;
            slots.retain(|slot| {
                if slot.worker.is_finished() { return false }
                let phase = slot.timing.phase.lock().unwrap_or_else(|e| e.into_inner());
                let cancel = match *phase {
                    Phase::Waiting => off,
                    Phase::Io(since) => {
                        timed = true;
                        // Give normal error replies time to reach the client on shutdown.
                        since.elapsed() >= if off { Duration::from_millis(250) } else { IO_LIMIT }
                    }
                    Phase::Working => false,
                };
                if cancel {
                    // SAFETY: the JoinHandle owns this live thread handle.
                    // The phase lock prevents cancellation during page work.
                    unsafe { CancelSynchronousIo(slot.worker.as_raw_handle() as HANDLE) };
                }
                true
            });
            if slots.is_empty() { return }
            if off { std::thread::park_timeout(Duration::from_millis(50)); }
            else if timed { std::thread::park_timeout(Duration::from_millis(250)); }
            else { std::thread::park(); }
        }
    }
}

/// This user's SID, as text.
fn user_sid() -> Option<String> {
    // SAFETY: token query of this process into local buffers sized by the first call; the SID
    // string is freed with LocalFree.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return None }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) != 0;
        CloseHandle(token);
        if !ok { return None }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 { return None }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text as _);
        Some(sid)
    }
}

/// A security descriptor that lets only this user in (no inherited entries).
fn owner_only() -> Option<PSECURITY_DESCRIPTOR> {
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;{})\0", user_sid()?).encode_utf16().collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: sddl is NUL-terminated; sd receives a descriptor kept for the server's life.
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) };
    (ok != 0).then_some(sd)
}

pub(super) fn serve(name: String, queue: Queue, paired: Arc<Mutex<Vec<Paired>>>) -> Listener {
    let control = Arc::new(Control { off: queue.shutdown.clone(), ..Control::default() });
    let state = control.clone();
    let watcher = std::thread::spawn(move || {
        let pipes = match reserve(name, &state) {
            Ok(pipes) => pipes,
            Err(why) => { state.fail(&queue, why); return }
        };
        // Windows can connect a caller as soon as a handle exists. No
        // worker processes a request before the full pool is ready.
        let starting = Arc::new(Mutex::new(()));
        let barrier = starting.lock().unwrap_or_else(|e| e.into_inner());
        let mut slots = Vec::with_capacity(pipes.len());
        for file in pipes {
            if state.off.load(Ordering::Acquire) { break }
            let timing = Arc::new(Timing { phase: Mutex::new(Phase::Waiting), watcher: std::thread::current() });
            let (worker_time, shared, client, paired) = (timing.clone(), state.clone(), queue.clone(), paired.clone());
            let gate = starting.clone();
            let worker = std::thread::Builder::new().spawn(move || {
                drop(gate.lock().unwrap_or_else(|e| e.into_inner()));
                if let Err(why) = serve_slot(&file.0, &client, &paired, &worker_time) {
                    shared.fail(&client, why);
                    worker_time.watcher.unpark();
                }
            });
            match worker {
                Ok(worker) => slots.push(Slot { worker, timing }),
                Err(_) => { state.fail(&queue, "couldn't start a local connection"); break }
            }
        }
        if !state.off.load(Ordering::Acquire) {
            state.started.store(true, Ordering::Release);
            (queue.wake)();
        }
        drop(barrier);
        state.watch(slots);
    });
    Listener { control, watcher: Some(watcher.thread().clone()), reported: false }
}

/// A client can connect as soon as CreateNamedPipeW succeeds, even before
/// serving starts. Disconnect on every exit so its retained client handle
/// cannot keep a failed reservation or an old listener's name alive.
struct Pipe(std::fs::File);

impl Drop for Pipe {
    fn drop(&mut self) {
        // SAFETY: this is the last use of the exclusively owned server
        // handle. It may already have been disconnected after its last call.
        unsafe { DisconnectNamedPipe(self.0.as_raw_handle() as HANDLE) };
    }
}

/// Reserve every instance before accepting work or publishing readiness.
/// An incomplete reservation is dropped as a whole. Each slot keeps its
/// handle through every disconnect, so the name never becomes available.
fn reserve(name: String, control: &Control) -> Result<Vec<Pipe>, &'static str> {
    let sd = owner_only().ok_or("no access list could be made for its pipe")?;
    struct Freed(PSECURITY_DESCRIPTOR);
    impl Drop for Freed {
        // SAFETY: the descriptor came from ConvertStringSecurityDescriptorToSecurityDescriptorW.
        fn drop(&mut self) { unsafe { LocalFree(self.0 as _) }; }
    }
    let _freed = Freed(sd);
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
    let mut pipes = Vec::with_capacity(MAX_CALLS as usize);
    let started = Instant::now();
    while pipes.len() < MAX_CALLS as usize {
        if control.off.load(Ordering::Acquire) { return Err("listener stopped") }
        let first = pipes.is_empty();
        let flags = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        // SAFETY: wide is NUL-terminated; sa points at a live descriptor.
        let pipe = unsafe {
            CreateNamedPipeW(wide.as_ptr(), flags, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_CALLS, 16 * 1024, 16 * 1024, 0, &sa)
        };
        if pipe == INVALID_HANDLE_VALUE {
            if !first { return Err("couldn't reserve all local connections") }
            // The previous generation can still be finishing its shutdown.
            if started.elapsed() >= Duration::from_secs(5) { return Err("another program holds Exo's agent pipe") }
            std::thread::park_timeout(Duration::from_millis(100));
            continue;
        }
        // SAFETY: each File takes ownership of one new server handle.
        pipes.push(Pipe(unsafe { std::fs::File::from_raw_handle(pipe as _) }));
    }
    Ok(pipes)
}

fn serve_slot(mut file: &std::fs::File, queue: &Queue, paired: &Mutex<Vec<Paired>>, timing: &Timing) -> Result<(), &'static str> {
    let pipe = file.as_raw_handle() as HANDLE;
    while !queue.shutdown.load(Ordering::Acquire) {
        timing.set(Phase::Waiting);
        // SAFETY: this thread owns the pipe and has no outstanding I/O.
        let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) } != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if queue.shutdown.load(Ordering::Acquire) { break }
        if connected {
            timing.set(Phase::Io(Instant::now()));
            let answer = answer(file, queue, paired, timing);
            let mut line = answer.to_string();
            line.push('\n');
            timing.set(Phase::Io(Instant::now()));
            if file.write_all(line.as_bytes()).is_ok() {
                // SAFETY: file still owns pipe; the client reads before it goes.
                unsafe { FlushFileBuffers(pipe) };
            }
        }
        // A client can leave before ConnectNamedPipe runs. Never hand an
        // instance to another caller until the previous one is disconnected.
        // SAFETY: the thread has finished its reads and writes on this handle.
        if unsafe { DisconnectNamedPipe(pipe) } == 0 { return Err("couldn't reset a local connection") }
    }
    Ok(())
}

/// This name is supplied by the client and appears beside the Allow button.
/// Keep international names, but never accept hidden line breaks, bidi
/// overrides or invisible separators in a request for signed-in access.
pub(super) fn valid_pair_name(name: &str) -> bool {
    // Unicode Default_Ignorable_Code_Point ranges, plus blank braille,
    // object replacement and line separators. "Tool" with an invisible
    // suffix must not become a separate, indistinguishable grant.
    fn hidden(c: char) -> bool {
        c.is_control() || matches!(c,
            '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffc}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
    }
    name.chars().count() <= 60 && name.chars().any(char::is_alphanumeric) && !name.chars().any(hidden)
}

/// Pairing is the only call that can sit at an approval prompt for minutes.
/// Check for a departed client on its own pipe thread, never on the UI thread.
fn request_pairing(file: &std::fs::File, queue: &Queue, name: String) -> Result<Value, String> {
    let closed = Arc::new(AtomicBool::new(false));
    let until = Instant::now() + super::PAIR_WAIT;
    let response = queue.submit(Ask::Pair { name, closed: closed.clone() }, until, None);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let mut pending = 0;
        // SAFETY: this thread owns the connected file. Peek checks the
        // connection without consuming data. We accept one line per call.
        let connected = unsafe {
            PeekNamedPipe(file.as_raw_handle() as HANDLE, std::ptr::null_mut(), 0,
                std::ptr::null_mut(), &mut pending, std::ptr::null_mut())
        } != 0;
        if !connected || pending != 0 || left.is_zero() || queue.shutdown.load(Ordering::Acquire) {
            closed.store(true, Ordering::Release);
            (queue.wake)();
            return Err("the pairing request expired".into());
        }
        match response.recv_timeout(left.min(Duration::from_millis(150))) {
            Ok(result) => return result,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("the pairing request expired".into()),
        }
    }
}

fn answer(file: &std::fs::File, queue: &Queue, paired: &Mutex<Vec<Paired>>, timing: &Timing) -> Value {
    let mut line = String::new();
    let mut reader = BufReader::new(file.take(exo_agent::MAX_MESSAGE as u64));
    let read = reader.read_line(&mut line);
    timing.set(Phase::Working);
    if read.is_err() || !line.ends_with('\n') { return json!({ "ok": false, "error": "the request was cut short or too long" }) }
    let Ok(request) = serde_json::from_str::<Value>(&line) else { return json!({ "ok": false, "error": "the request isn't JSON" }) };
    let op = request.get("op").and_then(Value::as_str).unwrap_or("");
    let raw_name = request.get("name").and_then(Value::as_str).unwrap_or("");
    if raw_name.len() > 1024 { return json!({ "ok": false, "error": "agent name too long" }) }
    let name = exo_agent::canonical_name(raw_name);
    match op {
        "status" => return json!({ "ok": true, "out": [{ "text": "Exo Browser is running and lets paired agents in." }] }),
        "pair" => return json!({ "ok": false, "error": "update exo-agent before pairing" }),
        "pair_offer" => {
            if !valid_pair_name(&name) { return json!({ "ok": false, "error": "use a visible agent name on one line (60 characters at most)" }) }
            // The user has a few minutes to answer.
            return match request_pairing(file, queue, name) {
                Ok(v) => json!({ "ok": true, "offer": v.get("offer") }),
                Err(e) => json!({ "ok": false, "error": e }),
            };
        }
        _ => {}
    }
    let token = request.get("token").and_then(Value::as_str).unwrap_or("");
    let hash = hash_token(token);
    if op == "confirm" && super::valid_hash(token) && valid_pair_name(&name) {
        return match queue.ask(Ask::ConfirmPair { name, hash }, Duration::from_secs(5)) {
            Ok(_) => json!({ "ok": true }),
            Err(e) => json!({ "ok": false, "error": e }),
        };
    }
    let known = !token.is_empty() && super::unique_pairing(&paired.lock().unwrap_or_else(|e| e.into_inner()), &name)
        .is_some_and(|p| same(p.hash.as_bytes(), hash.as_bytes()));
    if !known { return json!({ "ok": false, "error": "not paired" }) }
    if op == "check" { return json!({ "ok": true }) }
    // Everything this call asks is bound to the pairing it came in on.
    let queue = queue.for_pairing(hash);
    match op {
        "tabs" => match queue.ask(Ask::Tabs { client: name }, Duration::from_secs(5)) {
            Ok(Value::Array(list)) => {
                let text = if list.is_empty() { "no tabs".to_string() } else {
                    list.iter().map(|t| format!("tab {} \"{}\" {}", t["tab"], t["title"].as_str().unwrap_or(""), t["url"].as_str().unwrap_or(""))).collect::<Vec<_>>().join("\n")
                };
                json!({ "ok": true, "tabs": list, "out": [{ "text": text }] })
            }
            Ok(_) => json!({ "ok": true, "tabs": [] }),
            Err(e) => json!({ "ok": false, "error": e }),
        },
        "run" => super::run::run(&queue, &name, request.get("steps").unwrap_or(&Value::Null)),
        other => json!({ "ok": false, "error": format!("unknown op \"{other}\"") }),
    }
}

/// Compares two byte strings in time that doesn't depend on where they differ.
pub(super) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;

    fn connect(name: &str) -> std::io::Result<std::fs::File> {
        std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(name)
    }

    fn wait(name: &str) -> std::fs::File {
        let start = Instant::now();
        loop {
            match connect(name) {
                Ok(file) => return file,
                // After the listener reports ready its name must never disappear.
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
                    && start.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => panic!("test pipe unavailable: {e}"),
            }
        }
    }

    fn status(name: &str) {
        let mut client = wait(name);
        client.write_all(b"{\"op\":\"status\"}\n").unwrap();
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["ok"], true);
    }

    #[test]
    fn an_early_connection_cannot_hold_the_name_after_a_failed_reservation() {
        let name = format!(r"\\.\pipe\exo-test-{}-{}", std::process::id(), super::super::new_token().unwrap());
        let control = Control::default();
        let reserved = reserve(name.clone(), &control).unwrap();
        assert_eq!(reserved.len(), MAX_CALLS as usize);
        let early = connect(&name).unwrap();
        drop(reserved);
        let server = serve(name, Queue { jobs: Default::default(), wake: Arc::new(|| {}), pairing: None,
            generation: 0, shutdown: Default::default() }, Default::default());
        let start = Instant::now();
        while !server.ready() && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(server.ready());
        drop(early);
    }

    #[test]
    fn a_full_pipe_waits_before_any_request_is_sent() {
        let name = format!(r"\\.\pipe\exo-test-{}-{}", std::process::id(), super::super::new_token().unwrap());
        let listen = || {
            let queue = Queue { jobs: Default::default(), wake: Arc::new(|| {}), pairing: None, generation: 0, shutdown: Default::default() };
            serve(name.clone(), queue, Default::default())
        };
        let server = listen();
        let start = Instant::now();
        while !server.ready() && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(server.ready());
        let wide = name.encode_utf16().chain([0]).collect::<Vec<_>>();
        // SAFETY: a NUL-terminated name unique to this test. There must
        // be no capacity for another server, even before the first client.
        let extra = unsafe { CreateNamedPipeW(wide.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            MAX_CALLS, 16 * 1024, 16 * 1024, 0, std::ptr::null()) };
        if extra != INVALID_HANDLE_VALUE {
            // SAFETY: an unexpected instance that this test created.
            unsafe { CloseHandle(extra) };
            panic!("the listener published readiness with a free instance");
        }
        let mut held = (0..MAX_CALLS).map(|_| wait(&name)).collect::<Vec<_>>();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(120) {
            assert_eq!(connect(&name).unwrap_err().raw_os_error(), Some(ERROR_PIPE_BUSY as i32));
            std::thread::sleep(Duration::from_millis(5));
        }
        held.clear();
        status(&name);
        // Some clients leave before sending. Their instances must be
        // reusable without an offline gap or a stale reply.
        for _ in 0..MAX_CALLS * 2 { drop(wait(&name)); }
        status(&name);
        // Refill every slot. One caller never collects its answer; the
        // remaining callers never finish writing a request.
        held.extend((0..MAX_CALLS).map(|_| wait(&name)));
        held[0].write_all(b"{\"op\":\"status\"}\n").unwrap();
        held.pop();
        status(&name);
        // Stalled callers must not hold the previous listener's name across
        // a quick disable and re-enable, even with their handles still open.
        let previous = Arc::downgrade(&server.control);
        drop(server);
        let mut next = listen();
        let start = Instant::now();
        while !next.ready() && start.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(next.change(), Some(Ok(())));
        assert_eq!(next.change(), None);
        status(&name);
        while previous.strong_count() != 0 && start.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(previous.strong_count(), 0, "old watchdog and listener exited");
        drop(held);
        drop(next);
    }

    #[test]
    fn abandoned_pairing_releases_its_slot_and_prompt() {
        let name = format!(r"\\.\pipe\exo-test-{}-{}", std::process::id(), super::super::new_token().unwrap());
        let (wake, receive) = std::sync::mpsc::channel();
        let mut s = crate::model::State::from_session(None, Default::default());
        s.settings.agents = true;
        let queue = Queue { jobs: s.agents.jobs.clone(), wake: Arc::new(move || { let _ = wake.send(()); }), pairing: None, generation: 0, shutdown: Default::default() };
        s.agents.serving = Some(serve(name.clone(), queue, s.agents.paired.clone()));
        receive.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(s.agent_listening());
        let mut callers = Vec::new();
        for i in 0..MAX_CALLS {
            let mut client = wait(&name);
            writeln!(client, "{}", json!({ "op": "pair_offer", "name": format!("Client {i}") })).unwrap();
            callers.push(client);
            receive.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(s.tend_agents());
        }
        assert_eq!(s.agents.asks.len(), MAX_CALLS as usize);
        drop(callers);
        let start = Instant::now();
        while !s.agents.asks.is_empty() && start.elapsed() < Duration::from_secs(2) {
            if receive.recv_timeout(Duration::from_millis(200)).is_ok() { s.tend_agents(); }
        }
        assert!(s.agents.asks.is_empty(), "a closed client cannot leave an approval on screen");
        assert!(s.agent_due().is_none());
        assert!(s.paired_agents().is_empty());
        status(&name);
        assert!(s.agent_listening());
    }

    #[test]
    fn pairing_names_are_visible_single_line_labels() {
        for name in ["Coding agent", "Resumé + CLI 3.2", "我的助手", "أداة ١"] {
            assert!(valid_pair_name(name));
        }
        for name in ["", "  ", "A\r\nB", "A\u{2028}B", "A\u{202e}wolIA", "A\u{200b}", "A\0B", "Tool\u{034f}", "\u{3164}",
            "\u{115f}", "T\u{e0100}", "Blank\u{2800}", "A\u{00ad}B", &"A".repeat(61)] {
            assert!(!valid_pair_name(name));
        }
    }
}
