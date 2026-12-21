//! Site icons: the PNG a page sends, as pixels Rune can draw.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Decodes a favicon PNG to RGBA pixels; None for anything unreadable or absurdly large.
pub fn decode_png(bytes: &[u8]) -> Option<rune::Pixels> { decode(bytes, 512) }

/// Decodes a PNG up to `max` pixels on a side (a page's picture while a menu covers it).
pub fn decode(bytes: &[u8], max: u32) -> Option<rune::Pixels> {
    decode_with_size(bytes, max).map(|(_, _, px)| px)
}

/// Decodes a PNG up to `max` pixels on a side, returning `(width, height, pixels)` in a single pass.
pub fn decode_with_size(bytes: &[u8], max: u32) -> Option<(u32, u32, rune::Pixels)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > max || h > max { return None }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buf).ok()?;
    buf.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(buf.len() * 2);
            for &[g, a] in buf.as_chunks::<2>().0 { out.extend_from_slice(&[g, g, g, a]); }
            out
        }
        _ => return None,
    };
    Some((frame.width, frame.height, rune::Pixels::from_rgba(frame.width, frame.height, rgba)))
}

/// Runs a CPU-heavy image decode/shrink job on a single persistent background thread, avoiding
/// OS thread-spawn overhead on every page thumbnail or agent-watch frame.
pub fn run_decode_job(job: impl FnOnce() + Send + 'static) {
    static DECODE_TX: std::sync::OnceLock<mpsc::Sender<Box<dyn FnOnce() + Send>>> = std::sync::OnceLock::new();
    let tx = DECODE_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let _ = std::thread::Builder::new().name("exo-img-decode".into()).spawn(move || {
            for task in rx { task(); }
        });
        tx
    });
    let _ = tx.send(Box::new(job));
}

/// A dark copy of a light, colourless icon (a white logo for dark pages), for drawing it on a
/// white ground; None for any other icon.
pub fn dark_copy(px: &rune::Pixels) -> Option<rune::Pixels> {
    let (w, h, rgba) = px.to_rgba()?;
    let neutral = |r: u8, g: u8, b: u8| r.max(g).max(b) - r.min(g).min(b) <= 24;
    let (mut seen, mut light, mut clear) = (0u32, 0u32, 0u32);
    for &[r, g, b, a] in rgba.as_chunks::<4>().0 {
        if a < 96 { clear += 1; continue }
        seen += 1;
        if r.min(g).min(b) >= 200 && neutral(r, g, b) { light += 1; }
    }
    // Nearly all of what shows is near-white, and some of it is see-through, a cut-out even
    // (a solid white square has none and reads as a square anyway).
    if seen == 0 || light * 10 < seen * 9 || clear < 4 { return None }
    // Reverse neutral tones together so a dark glyph on white stays legible.
    // Coloured details such as a notification badge keep their colour.
    let out: Vec<u8> = rgba.as_chunks::<4>().0.iter()
        .flat_map(|&[r, g, b, a]| if neutral(r, g, b) { [255 - r, 255 - g, 255 - b, a] } else { [r, g, b, a] })
        .collect();
    Some(rune::Pixels::from_rgba(w, h, out))
}

#[cfg(test)]
mod tests_dark {
    #[test]
    fn only_light_marks_get_a_dark_copy() {
        // A white mark on a clear ground.
        let clear = [0u8, 0, 0, 0].repeat(4);
        let mark = rune::Pixels::from_rgba(5, 1, [vec![250, 250, 250, 255], clear.clone()].concat());
        let dark = super::dark_copy(&mark).expect("a dark copy");
        assert_eq!(dark.to_rgba().unwrap().2[..4], [5, 5, 5, 255]);
        // A small cut-out is enough, and a coloured badge keeps its colour.
        let mut px = [250u8, 250, 250, 255].repeat(60);
        px.extend([230, 20, 20, 255]);
        px.extend(&clear);
        let dark = super::dark_copy(&rune::Pixels::from_rgba(65, 1, px)).expect("a dark copy");
        assert_eq!(dark.to_rgba().unwrap().2[240..244], [230, 20, 20, 255]);
        // A black glyph on a nearly white background remains distinct.
        let mut logo = [255u8; 4].repeat(61);
        logo.extend([0, 0, 0, 255]);
        logo.extend(&clear);
        let logo = super::dark_copy(&rune::Pixels::from_rgba(11, 6, logo)).unwrap();
        assert_eq!(logo.to_rgba().unwrap().2[240..248], [0, 0, 0, 255, 255, 255, 255, 255]);
        // A coloured icon, and a solid white square, stay as they are.
        assert!(super::dark_copy(&rune::Pixels::from_rgba(2, 1, vec![230, 20, 20, 255, 0, 0, 0, 0])).is_none());
        assert!(super::dark_copy(&rune::Pixels::from_rgba(1, 1, vec![255, 255, 255, 255])).is_none());
    }
}

/// A small copy of `px`, at most `max` pixels on its longer side (a page's colour for the ambient
/// behind the window: it is blurred to nothing anyway, and a full picture per tab would cost MBs).
pub fn shrink(px: &rune::Pixels, max: u32) -> Option<rune::Pixels> {
    let (w, h, rgba) = px.to_rgba()?;
    if w == 0 || h == 0 { return None }
    let scale = (max as f32 / w.max(h) as f32).min(1.0);
    let (dw, dh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    let row_stride = (w * 4) as usize;
    let x_bounds: Vec<(usize, usize)> = (0..dw).map(|dx| {
        let x0 = (dx * w / dw) as usize;
        let x1 = (((dx + 1) * w / dw).max(dx * w / dw + 1).min(w)) as usize;
        (x0, x1)
    }).collect();
    for dy in 0..dh {
        let y0 = (dy * h / dh) as usize;
        let y1 = (((dy + 1) * h / dh).max(dy * h / dh + 1).min(h)) as usize;
        let out_row = (dy * dw * 4) as usize;
        for (dx, &(x0, x1)) in x_bounds.iter().enumerate() {
            let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            // Every other row and column is plenty for an average.
            for y in (y0..y1).step_by(2) {
                let row = &rgba[y * row_stride..];
                for x in (x0..x1).step_by(2) {
                    let i = x * 4;
                    r += u32::from(row[i]);
                    g += u32::from(row[i + 1]);
                    b += u32::from(row[i + 2]);
                    a += u32::from(row[i + 3]);
                    n += 1;
                }
            }
            let n = n.max(1);
            let o = out_row + dx * 4;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
            out[o + 3] = (a / n) as u8;
        }
    }
    Some(rune::Pixels::from_rgba(dw, dh, out))
}

/// Credential-free HTTP(S) origin for the tab, disk and new-tab artwork.
/// Imported URLs can differ in ASCII case. Keep explicit ports and www.
pub fn origin(url: &str) -> Option<Cow<'_, str>> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") { return None }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.len() > 512 || authority.contains(['@', '\\'])
        || authority.chars().any(|c| c.is_whitespace() || c.is_control()) { return None }
    let site = &url[..url.len() - rest.len() + authority.len()];
    Some(if site.bytes().any(|b| b.is_ascii_uppercase()) { Cow::Owned(site.to_ascii_lowercase()) } else { Cow::Borrowed(site) })
}

/// The old h- names folded ports into underscores and shared HTTP and
/// HTTPS. A fresh namespace prevents treating those entries as trusted
/// origin matches. Digests also avoid Windows filename restrictions.
fn icon_file(url: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let clean = exo_url::without_userinfo(url);
    let source = origin(&clean)?;
    let digest = Sha256::digest(source.as_bytes());
    let mut name = String::with_capacity(2 + 64 + 4);
    name.push_str("o-");
    for &b in &digest {
        name.push(HEX[(b >> 4) as usize] as char);
        name.push(HEX[(b & 0xf) as usize] as char);
    }
    name.push_str(".png");
    Some(name)
}

/// A short background read. Return true to continue when interactive work is done.
type RestoreStep = Box<dyn FnMut() -> bool + Send>;

/// Writes and visible reads run in order. `Done` also waits for earlier restores.
enum Chore {
    Keep { name: String, png: Vec<u8>, request: u64 },
    Read(Box<dyn FnOnce() + Send>),
    Restore(RestoreStep),
    ForgetAll,
    Done(mpsc::Sender<()>),
}

/// Several tabs can ask for an icon on the same origin. The worker
/// writes them in completion order, which can differ from request order.
#[derive(Default)]
struct Writes(std::collections::HashMap<String, u64>);

impl Writes {
    fn accept(&mut self, name: &str, request: u64) -> bool {
        if self.0.get(name).is_some_and(|&old| old >= request) { return false }
        self.0.insert(name.to_owned(), request);
        true
    }
}

/// Icon folders set aside by a clear, still to be deleted ("Icons.gone-…").
fn sweep_set_aside(root: &Path) {
    let Ok(list) = std::fs::read_dir(root) else { return };
    for entry in list.flatten() {
        if entry.file_type().is_ok_and(|ty| ty.is_dir())
            && entry.file_name().to_string_lossy().strip_prefix("Icons.gone-")
                .is_some_and(|id| id.parse::<u64>().is_ok() || id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        { let _ = std::fs::remove_dir_all(entry.path()); }
    }
}

/// Queued work can outlive an entire clear, even the two-second shutdown
/// wait. A clear excludes just one file write, never a batch of reads.
struct Disk {
    root: PathBuf,
    generation: AtomicU64,
    write: Mutex<()>,
    blocked: AtomicBool,
}

impl Disk {
    fn pending(root: &Path) -> PathBuf { root.join("pending-icon-clear") }

    /// Called under the write lock. If Windows has the directory locked,
    /// keep the cache offline and retry before reading it on the next start.
    fn retire(&self) -> bool {
        let marker = Self::pending(&self.root);
        let id = crate::agent::new_token().unwrap_or_else(|| crate::model::now_unix().to_string());
        let aside = self.root.join(format!("Icons.gone-{id}"));
        match std::fs::rename(self.root.join("Icons"), aside) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                self.blocked.store(true, Ordering::Release);
                std::fs::File::create(marker).and_then(|f| f.sync_all()).is_ok()
            }
            _ => {
                let pending = std::fs::remove_file(marker).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound);
                self.blocked.store(pending, Ordering::Release);
                true
            }
        }
    }

    fn sweep(&self) {
        if self.blocked.load(Ordering::Acquire) {
            let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
            if self.blocked.load(Ordering::Acquire) { self.retire(); }
        }
        sweep_set_aside(&self.root);
    }

    fn current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::Acquire) == generation && !self.blocked.load(Ordering::Acquire)
    }

    fn run(&self, rx: mpsc::Receiver<(u64, Chore)>) {
        self.sweep();
        let dir = self.root.join("Icons");
        let mut writes = Writes::default();
        // Restoring a session can touch thousands of files. Between
        // batches, serve live icon writes and visible new-tab tiles first.
        let mut background = std::collections::VecDeque::<(u64, RestoreStep)>::new();
        loop {
            let item = if background.is_empty() { rx.recv().ok() } else { rx.try_recv().ok() };
            let Some((generation, chore)) = item else {
                let Some((generation, mut step)) = background.pop_front() else { break };
                if self.current(generation) && step() { background.push_back((generation, step)); }
                continue
            };
            match chore {
                Chore::Keep { name, png, request } => {
                    if !self.current(generation) || !writes.accept(&name, request) { continue }
                    let path = dir.join(name);
                    if std::fs::read(&path).is_ok_and(|old| old == png) { continue }
                    let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
                    if !self.current(generation) { continue }
                    let _ = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(path, png));
                }
                Chore::Read(read) => if self.current(generation) { read(); },
                Chore::ForgetAll => {
                    writes = Writes::default();
                    self.sweep();
                }
                Chore::Restore(step) => background.push_back((generation, step)),
                Chore::Done(answer) => {
                    for (generation, mut step) in background.drain(..) {
                        while self.current(generation) && step() {}
                    }
                    let _ = answer.send(());
                }
            }
        }
    }
}

struct Cache {
    disk: Arc<Disk>,
    tx: mpsc::Sender<(u64, Chore)>,
}

impl Cache {
    fn open(root: PathBuf) -> Self {
        let pending = Disk::pending(&root).try_exists().unwrap_or(true);
        let disk = Arc::new(Disk { root, generation: AtomicU64::new(0), write: Mutex::new(()), blocked: AtomicBool::new(pending) });
        let (tx, rx) = mpsc::channel();
        let worker = disk.clone();
        std::thread::spawn(move || worker.run(rx));
        Self { disk, tx }
    }

    fn send(&self, chore: Chore) {
        let _ = self.tx.send((self.disk.generation.load(Ordering::Acquire), chore));
    }

    fn forget_all(&self) -> bool {
        let _guard = self.disk.write.lock().unwrap_or_else(|e| e.into_inner());
        self.disk.generation.fetch_add(1, Ordering::AcqRel);
        let recorded = self.disk.retire();
        self.send(Chore::ForgetAll);
        recorded
    }

    fn finish(&self, limit: std::time::Duration) -> bool {
        let (tx, rx) = mpsc::channel();
        self.send(Chore::Done(tx));
        rx.recv_timeout(limit).is_ok()
    }
}

fn cache() -> &'static Cache {
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Cache::open(crate::session::data_dir()))
}

/// Keeps a page's icon for next time (a few KB; a failure only costs the letter at next start).
pub fn remember(url: &str, request: u64, png: &[u8]) {
    let Some(name) = icon_file(url) else { return };
    if png.len() > 256 * 1024 { return }
    cache().send(Chore::Keep { name, png: png.to_vec(), request });
}

/// A new tab reads the results of preceding writes off the UI thread.
pub fn read_batch(read: impl FnOnce() + Send + 'static) { cache().send(Chore::Read(Box::new(read))); }

/// Background restores cooperate with live writes and visible reads.
pub fn restore_in_steps(step: impl FnMut() -> bool + Send + 'static) { cache().send(Chore::Restore(Box::new(step))); }

/// The icon kept for a page's origin.
pub fn recall(url: &str) -> Option<rune::Pixels> {
    let name = icon_file(url)?;
    let disk = &cache().disk;
    if disk.blocked.load(Ordering::Acquire) { return None }
    let bytes = std::fs::read(disk.root.join("Icons").join(name)).ok()?;
    decode_png(&bytes)
}

/// Invalidates queued work and retires the folder before returning. A
/// failed rename leaves a durable retry marker, or reports failure.
pub fn forget_all() -> bool { cache().forget_all() }

pub fn clear_blocked() -> bool { cache().disk.blocked.load(Ordering::Acquire) }

/// Waits (a moment at most) for the icon work asked so far: Exo is closing.
pub fn finish(limit: std::time::Duration) -> bool { cache().finish(limit) }

#[cfg(test)]
mod tests {
    #[test]
    fn restore_yields_to_live_art_and_obeys_clear_and_finish() {
        use super::{Cache, Chore};
        use std::sync::mpsc::channel;
        let wait = std::time::Duration::from_secs(5);
        for clear in [false, true] {
            let root = std::env::temp_dir().join(format!("exo-icons-{}", crate::agent::new_token().unwrap()));
            std::fs::create_dir(&root).unwrap();
            let cache = Cache::open(root.clone());
            let (record, order) = channel();
            let (resume, hold) = channel();
            let background = record.clone();
            let mut step = 0;
            cache.send(Chore::Restore(Box::new(move || {
                step += 1;
                background.send(step).unwrap();
                if step == 1 { hold.recv_timeout(wait).unwrap(); }
                step < 3
            })));
            assert_eq!(order.recv_timeout(wait), Ok(1));
            if clear { assert!(cache.forget_all()); }
            cache.send(Chore::Keep { name: "visible".into(), png: vec![4], request: 30 });
            let path = root.join("Icons").join("visible");
            cache.send(Chore::Read(Box::new(move || {
                assert_eq!(std::fs::read(path).unwrap(), [4]);
                record.send(4).unwrap();
            })));
            let (done, answer) = channel();
            cache.send(Chore::Done(done));
            resume.send(()).unwrap();
            answer.recv_timeout(wait).unwrap();
            let got: Vec<_> = order.try_iter().collect();
            std::fs::remove_dir_all(root).unwrap();
            assert_eq!(got, if clear { vec![4] } else { vec![4, 2, 3] });
        }
    }

    #[test]
    fn clearing_bypasses_a_slow_read_and_invalidates_queued_writes_and_reads() {
        use super::{Cache, Chore};
        use std::sync::mpsc::channel;
        let root = std::env::temp_dir().join(format!("exo-favicon-{}", crate::agent::new_token().unwrap()));
        let icons = root.join("Icons");
        std::fs::create_dir_all(&icons).unwrap();
        std::fs::write(icons.join("old"), [1]).unwrap();
        let cache = Cache::open(root.clone());
        let wait = std::time::Duration::from_secs(5);
        let (entered, ready) = channel();
        let (resume, hold) = channel();
        let (stale, ran) = channel();
        cache.send(Chore::Read(Box::new(move || {
            entered.send(()).unwrap();
            let _ = hold.recv_timeout(wait);
        })));
        ready.recv_timeout(wait).unwrap();
        cache.send(Chore::Keep { name: "late".into(), png: vec![2], request: 30 });
        let late = icons.join("late");
        cache.send(Chore::Read(Box::new(move || { let _ = stale.send(late.exists()); })));
        assert!(cache.forget_all());
        // At this point even an immediate exit must leave no readable old icon.
        assert!(!icons.exists());
        cache.send(Chore::Keep { name: "fresh".into(), png: vec![3], request: 31 });
        resume.send(()).unwrap();
        assert!(cache.finish(wait));
        assert_eq!(std::fs::read(icons.join("fresh")).unwrap(), [3]);
        assert!(!icons.join("late").exists());
        let stale = ran.try_recv().ok();
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(stale, None, "a stale read ran; did the discarded write also land?");
    }

    #[cfg(windows)]
    #[test]
    fn a_clear_interrupted_by_a_locked_folder_recovers_before_any_read() {
        use super::{Cache, Chore, Disk};
        let wait = std::time::Duration::from_secs(5);
        let root = std::env::temp_dir().join(format!("exo-favicon-{}", crate::agent::new_token().unwrap()));
        let icons = root.join("Icons");
        std::fs::create_dir_all(&icons).unwrap();
        std::fs::write(icons.join("old"), [1]).unwrap();
        let pending = Disk::pending(&root);
        // Keep the directory open without FILE_SHARE_DELETE. The UI must
        // record the clear even if the worker's retry also hits the lock.
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE};
            let _lock = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(&icons).unwrap();
            let cache = Cache::open(root.clone());
            assert!(cache.forget_all());
            cache.send(Chore::Keep { name: "blocked".into(), png: vec![9], request: 2 });
            assert!(cache.finish(wait));
            assert!(pending.exists() && !icons.join("blocked").exists());
            assert!(cache.disk.blocked.load(super::Ordering::Acquire));
        }
        let cache = Cache::open(root.clone());
        cache.send(Chore::Keep { name: "fresh".into(), png: vec![2], request: 1 });
        assert!(cache.finish(wait));
        assert!(!pending.exists());
        assert!(!icons.join("old").exists());
        assert_eq!(std::fs::read(icons.join("fresh")).unwrap(), [2]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn another_tab_cannot_write_an_older_reply_over_a_newer_icon() {
        let mut writes = super::Writes::default();
        assert!(writes.accept("first", 40));
        assert!(writes.accept("second", 3));
        assert!(!writes.accept("first", 35));
        assert!(!writes.accept("first", 40));
        assert!(writes.accept("first", 41));
    }

    #[test]
    fn the_icon_cache_separates_schemes_ports_and_special_characters() {
        let key = super::icon_file;
        let https = key("https://docs.test/");
        assert!(https.is_some());
        assert_ne!(https, key("http://docs.test/"));
        assert_ne!(https, key("https://docs.test:444/"));
        assert_ne!(key("https://docs.test_444/"), key("https://docs.test:444/"));
        assert_eq!(https, key("https://DOCS.TEST/reference?id=1"));
        assert_eq!(https, key("HTTpS://Docs.Test/guide"));
        assert_eq!(https, key("https://name:code@docs.test/#top"));
    }

    #[test]
    fn icon_files_have_fixed_safe_names_without_path_or_login_details() {
        let key = super::icon_file;
        for url in ["https://www.youtube.com/watch?v=1", "http://user:pw@Example.COM:8080/x",
            "https://a.test#frag", "https://../x", "http://con/", "https://[::1]:444/doc"] {
            let name = key(url).unwrap();
            let hash = name.strip_prefix("o-").unwrap().strip_suffix(".png").unwrap();
            assert_eq!(hash.len(), 64);
            assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        assert_eq!(key("https://www.youtube.com/watch?v=1"), key("https://www.youtube.com"));
        assert_eq!(key("http://user:pw@Example.COM:8080/x"), key("http://example.com:8080/"));
        assert_eq!(key("https://a.test#frag"), key("https://a.test"));
        assert_eq!(key("about:blank"), None);
        assert_eq!(key("file:///C:/x.html"), None);
        assert_eq!(key("https:///nohost"), None);
    }

    #[test]
    fn shrink_averages_and_preserves_aspect_ratio() {
        let src = rune::Pixels::from_rgba(8, 4, [40u8, 80, 120, 255].repeat(32));
        let small = super::shrink(&src, 4).expect("shrunk pixels");
        let (w, h, rgba) = small.to_rgba().unwrap();
        assert_eq!((w, h), (4, 2));
        assert_eq!(&rgba[..4], &[40, 80, 120, 255]);
    }
}