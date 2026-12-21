//! Built-in ad/tracker blocker and "hide anything" support for Exo Browser.
//!
//! Network blocking and cosmetic filtering are backed by Brave's `adblock` engine.
//! This crate is UI-free: the shell calls [`Shield::should_block`] on every page
//! sub-request, injects [`Shield::page_css`] via [`Shield::inject_css_js`], and runs
//! [`PICKER_JS`] in pages for the "hide anything" picker.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};

const ENGINE_MAGIC: &[u8; 4] = b"EXS1";
const BLOCK_CACHE_SLOTS: usize = 4096;
const CSS_CACHE_MAX: usize = 64;

const STARTER_LIST: &str = include_str!("starter_list.txt");

/// Run in a browser-owned isolated world. The promise resolves to the
/// selected CSS selector, or an empty string on cancellation.
pub const PICKER_JS: &str = include_str!("picker.js");

const MAX_SELECTOR_LEN: usize = 500;
const MAX_SELECTORS_PER_RULE: usize = 200;

// The picker produces selectors only. Never let a saved rule introduce
// another CSS declaration, at-rule or comment (including from older prefs).
pub fn valid_selector(selector: &str) -> bool {
    !selector.is_empty() && selector.len() <= MAX_SELECTOR_LEN
        && !selector.contains(['{', '}', ';', '@', '\0'])
        && !selector.contains("/*") && !selector.contains("*/")
}

const LIST_SOURCES: [(&str, &str); 4] = [
    ("easylist.txt", "https://easylist.to/easylist/easylist.txt"),
    (
        "easyprivacy.txt",
        "https://easylist.to/easylist/easyprivacy.txt",
    ),
    (
        "peter-lowe.txt",
        "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=0&mimetype=plaintext",
    ),
    // Cookie consent banners hidden (and their scripts kept out): a site then treats the visit
    // as not consenting. A site that breaks is let off with "Allow ads here".
    ("easylist-cookie.txt", "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt"),
];

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Persistent user preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Master switch. Defaults to `true`.
    pub enabled: bool,
    /// Normalized hosts (lowercase, no leading `www.`) where the shield is off.
    pub allowed_sites: BTreeSet<String>,
    /// Per-site user hidden CSS selectors ("hide anything"), keyed by normalized host.
    pub hidden: BTreeMap<String, Vec<String>>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            enabled: true,
            allowed_sites: BTreeSet::new(),
            hidden: BTreeMap::new(),
        }
    }
}

impl Prefs {
    /// Normalizes hosts and drops invalid hidden selectors.
    fn sanitize(&mut self) {
        let sites = std::mem::take(&mut self.allowed_sites);
        for site in sites {
            if let Some(normalized) = normalize_host(&site) {
                self.allowed_sites.insert(normalized);
            }
        }
        let hidden = std::mem::take(&mut self.hidden);
        for (host, selectors) in hidden {
            let Some(host) = normalize_host(&host) else {
                continue;
            };
            let entry = self.hidden.entry(host).or_default();
            for selector in selectors {
                let selector = selector.trim();
                if !valid_selector(selector) {
                    continue;
                }
                if !entry.iter().any(|existing| existing == selector) {
                    entry.push(selector.to_string());
                }
            }
        }
        self.hidden.retain(|_, selectors| !selectors.is_empty());
    }
}

/// Result of [`Shield::update_lists`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReport {
    /// Number of filter rules loaded from the list files.
    pub rules: usize,
    /// Lists that were downloaded and written by this call (file names).
    pub downloaded: Vec<String>,
    /// True when every list was younger than `max_age` and the update was skipped.
    pub skipped_fresh: bool,
}

/// Disk payload read on a background thread so startup can overlap file I/O with window creation.
pub struct Preload {
    prefs: Prefs,
    engine_bytes: Option<Vec<u8>>,
    list_texts: Vec<String>,
}

impl Preload {
    /// Reads `prefs.json` and `engine.dat` (or `lists/*.txt`) from disk without constructing the
    /// non-`Send` `adblock::Engine`. Safe to run on any worker thread.
    pub fn read(dir: &Path) -> Self {
        let prefs = load_prefs(dir);
        let engine_bytes = fs::read(dir.join("engine.dat")).ok().filter(|b| !b.is_empty());
        let list_texts = if engine_bytes.is_some() {
            Vec::new()
        } else {
            read_list_texts(&dir.join("lists"))
        };
        Self { prefs, engine_bytes, list_texts }
    }
}

#[derive(Clone, Copy, Default)]
struct BlockSlot {
    epoch: u32,
    h1: u64,
    h2: u64,
    blocked: bool,
}

#[derive(Default)]
struct CssCache {
    epoch: u32,
    entries: HashMap<String, std::sync::Arc<str>>,
}

/// The shield engine plus its preferences. Cheap to query.
pub struct Shield {
    engine: Engine,
    prefs: Prefs,
    epoch: Cell<u32>,
    block_cache: RefCell<Box<[BlockSlot]>>,
    css_cache: RefCell<CssCache>,
}

impl Shield {
    fn new_with(engine: Engine, prefs: Prefs) -> Self {
        Self {
            engine,
            prefs,
            epoch: Cell::new(1),
            block_cache: RefCell::new(vec![BlockSlot::default(); BLOCK_CACHE_SLOTS].into_boxed_slice()),
            css_cache: RefCell::new(CssCache::default()),
        }
    }

    fn bump_epoch(&self) {
        let next = self.epoch.get().wrapping_add(1);
        if next == 0 {
            self.block_cache.borrow_mut().fill(BlockSlot::default());
            self.css_cache.borrow_mut().entries.clear();
            self.epoch.set(1);
        } else {
            self.epoch.set(next);
        }
    }

    /// Builds a [`Shield`] from a [`Preload`] read on another thread.
    pub fn from_preload(preload: Preload, dir: &Path) -> Shield {
        let mut engine = Engine::default();
        let mut loaded = false;

        if let Some(bytes) = preload.engine_bytes
            && let Some(decoded) = deserialize_engine_bytes(&bytes)
        {
            engine = decoded;
            loaded = true;
        }

        if !loaded {
            let texts = if preload.list_texts.is_empty() {
                read_list_texts(&dir.join("lists"))
            } else {
                preload.list_texts
            };
            if texts.is_empty() {
                engine = build_engine(std::iter::once(STARTER_LIST));
            } else {
                engine = build_engine(texts.iter().map(String::as_str));
            }
        }

        Shield::new_with(engine, preload.prefs)
    }

    /// Loads quickly at startup: deserializes `dir/engine.dat` if present and
    /// valid, else builds from the list files in `dir/lists/*.txt`, else from
    /// the small built-in starter list. Loads `dir/prefs.json` (missing or
    /// corrupt files fall back to defaults). Never panics on bad files.
    pub fn load(dir: &Path) -> Shield {
        Self::from_preload(Preload::read(dir), dir)
    }

    /// Downloads EasyList, EasyPrivacy, Peter Lowe's list and EasyList Cookie into `dir/lists`,
    /// writing each atomically only when the download succeeded and looks like
    /// a filter list, then builds the engine and writes `dir/engine.dat`
    /// atomically. Blocking; intended for a background thread. Skips
    /// everything when all lists exist and are younger than `max_age`.
    pub fn update_lists(dir: &Path, max_age: Duration) -> Result<UpdateReport, String> {
        let lists_dir = dir.join("lists");

        if lists_are_fresh(&lists_dir, max_age) {
            let texts = read_list_texts(&lists_dir);
            let rules = texts.iter().map(|text| count_rules(text)).sum();
            return Ok(UpdateReport {
                rules,
                downloaded: Vec::new(),
                skipped_fresh: true,
            });
        }

        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(45)))
            .user_agent("ExoBrowser/0.1 (+exo-shield)")
            .http_status_as_error(false)
            .build();
        let agent: ureq::Agent = config.into();

        let mut meta = load_list_meta(&lists_dir);
        let mut downloaded = Vec::new();
        let mut not_modified = 0usize;
        let mut errors = Vec::new();
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        for (name, url) in LIST_SOURCES {
            let prev = meta.get(name);
            let etag = prev.and_then(|m| m.etag.as_deref());
            let last_mod = prev.and_then(|m| m.last_modified.as_deref());
            let has_local = list_file_exists(&lists_dir, name);
            match download_list(&agent, url, if has_local { etag } else { None }, if has_local { last_mod } else { None }) {
                Ok(DownloadOutcome::NotModified) => {
                    not_modified += 1;
                    touch_list_file(&lists_dir, name);
                    if let Some(entry) = meta.get_mut(name) {
                        entry.checked_unix = now_unix;
                    }
                }
                Ok(DownloadOutcome::Updated { text, etag, last_modified }) => {
                    let rule_count = count_rules(&text);
                    match write_compressed_list(&lists_dir, name, text.as_bytes()) {
                        Ok(()) => {
                            let _ = fs::remove_file(lists_dir.join(name));
                            downloaded.push(name.to_string());
                            meta.insert(name.to_string(), ListMeta {
                                etag,
                                last_modified,
                                rules: rule_count,
                                checked_unix: now_unix,
                            });
                        }
                        Err(err) => errors.push(format!("{name}: {err}")),
                    }
                }
                Err(err) => errors.push(format!("{name}: {err}")),
            }
        }

        let _ = save_list_meta(&lists_dir, &meta);

        if downloaded.is_empty() && not_modified == 0 {
            return Err(format!("no lists downloaded: {}", errors.join("; ")));
        }

        if downloaded.is_empty() && dir.join("engine.dat").is_file() {
            let rules = LIST_SOURCES.iter().map(|(n, _)| meta.get(*n).map_or(0, |m| m.rules)).sum();
            return Ok(UpdateReport {
                rules,
                downloaded,
                skipped_fresh: true,
            });
        }

        let texts = read_list_texts(&lists_dir);
        if texts.is_empty() {
            return Err("no filter lists available after update".to_string());
        }
        let rules = texts.iter().map(|text| count_rules(text)).sum();
        let engine = build_engine(texts.iter().map(String::as_str));
        let encoded = serialize_engine_compressed(&engine);
        write_atomic(&dir.join("engine.dat"), &encoded)?;

        Ok(UpdateReport {
            rules,
            downloaded,
            skipped_fresh: false,
        })
    }

    /// Hot path, called for every sub-request. `kind` is one of `document`,
    /// `subdocument`, `stylesheet`, `script`, `image`, `font`, `media`,
    /// `xmlhttprequest`, `fetch`, `websocket`, `ping`, `other`. Never blocks
    /// a top-level `document`. Returns `false` when disabled or when the page's
    /// site is allowed.
    pub fn should_block(&self, url: &str, page_url: &str, kind: &str) -> bool {
        if !self.prefs.enabled {
            return false;
        }
        if kind.eq_ignore_ascii_case("document") {
            return false;
        }
        if is_non_network_url(url) {
            return false;
        }
        if self.is_allowed(page_url) {
            return false;
        }
        let (request_type, kind_tag) = normalize_kind(kind);
        let epoch = self.epoch.get();
        let (h1, h2) = hash_request(url.as_bytes(), page_url.as_bytes(), kind_tag);
        let slot_idx = (h1 as usize) & (BLOCK_CACHE_SLOTS - 1);
        {
            let cache = self.block_cache.borrow();
            let slot = cache[slot_idx];
            if slot.epoch == epoch && slot.h1 == h1 && slot.h2 == h2 {
                return slot.blocked;
            }
        }
        let blocked = match Request::new(url, page_url, request_type, "get") {
            Ok(request) => self.engine.check_network_request(&request).should_block(),
            Err(_) => false,
        };
        let mut cache = self.block_cache.borrow_mut();
        cache[slot_idx] = BlockSlot { epoch, h1, h2, blocked };
        blocked
    }

    #[cfg(test)]
    fn should_block_uncached(&self, url: &str, page_url: &str, kind: &str) -> bool {
        if !self.prefs.enabled || kind.eq_ignore_ascii_case("document") || is_non_network_url(url) || self.is_allowed(page_url) {
            return false;
        }
        let (request_type, _) = normalize_kind(kind);
        match Request::new(url, page_url, request_type, "get") {
            Ok(request) => self.engine.check_network_request(&request).should_block(),
            Err(_) => false,
        }
    }

    /// Current preferences.
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    /// Fast check for whether the blocker is active (lets callers skip work before URL parsing).
    pub fn is_enabled(&self) -> bool {
        self.prefs.enabled
    }

    /// Turns the shield on or off.
    pub fn set_enabled(&mut self, on: bool) {
        if self.prefs.enabled != on {
            self.prefs.enabled = on;
            self.bump_epoch();
        }
    }

    /// Adds or removes a site from the allow-list. `host` is normalized:
    /// lowercase, no leading `www.`.
    pub fn allow_site(&mut self, host: &str, allowed: bool) {
        let Some(host) = normalize_host(host) else {
            return;
        };
        let changed = if allowed {
            self.prefs.allowed_sites.insert(host)
        } else {
            self.prefs.allowed_sites.remove(&host)
        };
        if changed {
            self.bump_epoch();
        }
    }

    /// True when the site of `page_url` is on the allow-list.
    pub fn is_allowed(&self, page_url: &str) -> bool {
        if self.prefs.allowed_sites.is_empty() {
            return false;
        }
        let Some(host) = host_ref(page_url) else {
            return false;
        };
        let host = strip_www(host);
        if !host.bytes().any(|b| b.is_ascii_uppercase()) {
            self.prefs.allowed_sites.contains(host)
        } else {
            let lower = host.to_ascii_lowercase();
            self.prefs.allowed_sites.contains(&lower)
        }
    }

    /// Remembers a CSS selector to hide on that site. Empty or over-long
    /// (> 500 chars) selectors are ignored; duplicates are not stored twice.
    pub fn hide_on_site(&mut self, host: &str, selector: &str) {
        let Some(host) = normalize_host(host) else {
            return;
        };
        let selector = selector.trim();
        if !valid_selector(selector) {
            return;
        }
        let entry = self.prefs.hidden.entry(host).or_default();
        if !entry.iter().any(|existing| existing == selector) {
            entry.push(selector.to_string());
            self.bump_epoch();
        }
    }

    /// Save only after confirmation in the browser. On failure the in-memory
    /// preferences roll back too, so a later unrelated save cannot keep it.
    pub fn save_hidden(&mut self, host: &str, selector: &str, dir: &Path) -> Result<(), String> {
        let site = normalize_host(host).ok_or("invalid host")?;
        if !valid_selector(selector.trim()) { return Err("invalid selector".into()); }
        let previous = self.prefs.hidden.get(&site).cloned();
        self.hide_on_site(&site, selector);
        if let Err(e) = self.save_prefs(dir) {
            if let Some(old) = previous { self.prefs.hidden.insert(site, old); }
            else { self.prefs.hidden.remove(&site); }
            self.bump_epoch();
            return Err(e);
        }
        Ok(())
    }

    /// Forgets every user-hidden selector for that site.
    pub fn unhide_all_on_site(&mut self, host: &str) {
        let Some(host) = normalize_host(host) else {
            return;
        };
        if self.prefs.hidden.remove(&host).is_some() {
            self.bump_epoch();
        }
    }

    /// Shared zero-copy cached cosmetic CSS for `page_url` (empty when disabled or allowed).
    pub fn page_css_arc(&self, page_url: &str) -> std::sync::Arc<str> {
        static EMPTY: std::sync::OnceLock<std::sync::Arc<str>> = std::sync::OnceLock::new();
        let empty = || std::sync::Arc::clone(EMPTY.get_or_init(|| std::sync::Arc::from("")));
        if !self.prefs.enabled || self.is_allowed(page_url) {
            return empty();
        }
        let host = host_ref(page_url);
        let epoch = self.epoch.get();
        if let Some(h) = host {
            let cache = self.css_cache.borrow();
            if cache.epoch == epoch {
                if !h.bytes().any(|b| b.is_ascii_uppercase()) {
                    if let Some(hit) = cache.entries.get(h) {
                        return std::sync::Arc::clone(hit);
                    }
                } else {
                    let lower = h.to_ascii_lowercase();
                    if let Some(hit) = cache.entries.get(&lower) {
                        return std::sync::Arc::clone(hit);
                    }
                }
            }
        }
        let css: std::sync::Arc<str> = std::sync::Arc::from(self.compute_page_css(page_url));
        if let Some(h) = host {
            let mut cache = self.css_cache.borrow_mut();
            if cache.epoch != epoch || cache.entries.len() >= CSS_CACHE_MAX {
                cache.entries.clear();
                cache.epoch = epoch;
            }
            cache.entries.insert(h.to_ascii_lowercase(), std::sync::Arc::clone(&css));
        }
        css
    }

    /// CSS to inject into this page: the engine's cosmetic hide selectors for
    /// the URL (exceptions honored by adblock) plus the user's hidden selectors
    /// for that site, grouped into rules of at most 200 selectors. Empty when
    /// disabled or allowed.
    pub fn page_css(&self, page_url: &str) -> String {
        self.page_css_arc(page_url).to_string()
    }

    fn compute_page_css(&self, page_url: &str) -> String {
        let mut selectors: BTreeSet<String> = self
            .engine
            .url_cosmetic_resources(page_url)
            .hide_selectors
            .into_iter()
            .collect();

        if let Some(site) = site_of(page_url)
            && let Some(user_selectors) = self.prefs.hidden.get(&site)
        {
            for selector in user_selectors {
                selectors.insert(selector.clone());
            }
        }

        if selectors.is_empty() {
            return String::new();
        }

        let mut css = String::with_capacity(selectors.len() * 24);
        let mut iter = selectors.iter();
        loop {
            let mut in_rule = 0;
            for selector in iter.by_ref().take(MAX_SELECTORS_PER_RULE) {
                if in_rule == 0 {
                    if !css.is_empty() {
                        css.push('\n');
                    }
                } else {
                    css.push_str(", ");
                }
                css.push_str(selector);
                in_rule += 1;
            }
            if in_rule == 0 {
                break;
            }
            css.push_str(" { display: none !important; }");
        }
        css
    }

    /// A self-contained JavaScript snippet that, run at document start, adds a
    /// `<style>` element with `css` as early as possible (waiting for
    /// `documentElement`/`head` via MutationObserver when needed) and keeps it
    /// last in `<head>`.
    pub fn inject_css_js(css: &str) -> String {
        let encoded = serde_json::to_string(css)
            .unwrap_or_else(|_| "\"\"".to_string())
            .replace("</", "<\\/");
        format!(
            r#"(function() {{
  var css = {encoded};
  if (!css) return;
  var ID = "__exo-shield-style__";
  var style = null;
  function ensure() {{
    try {{
      var head = document.head;
      var root = head || document.documentElement;
      if (!root) return;
      if (!style || !style.isConnected) {{
        var existing = document.getElementById(ID);
        style = existing || document.createElement("style");
        style.id = ID;
        style.textContent = css;
      }}
      if (head) {{
        if (style.parentNode !== head || head.lastElementChild !== style) head.appendChild(style);
      }} else if (style.parentNode !== root) {{
        root.appendChild(style);
      }}
    }} catch (e) {{}}
  }}
  var observer = new MutationObserver(function() {{ ensure(); watch(); }});
  function watch() {{
    try {{
      observer.disconnect();
      if (document.documentElement) {{
        observer.observe(document.documentElement, {{ childList: true }});
      }} else {{
        observer.observe(document, {{ childList: true }});
      }}
      if (document.head) observer.observe(document.head, {{ childList: true }});
      ensure();
    }} catch (e) {{}}
  }}
  ensure();
  watch();
  if (document.readyState === "loading") {{
    document.addEventListener("DOMContentLoaded", function() {{ ensure(); watch(); }}, {{ once: true }});
  }}
}})();"#,
            encoded = encoded
        )
    }

    /// Atomically writes `prefs.json` into `dir`.
    pub fn save_prefs(&self, dir: &Path) -> Result<(), String> {
        let mut bytes = serde_json::to_vec_pretty(&self.prefs)
            .map_err(|err| format!("serialize prefs: {err}"))?;
        bytes.push(b'\n');
        write_atomic(&dir.join("prefs.json"), &bytes)
    }
}

/// Host of a URL, lowercased, without a leading `www.` and without port.
pub fn site_of(url: &str) -> Option<String> {
    let host = host_ref(url)?;
    Some(strip_www(host).to_ascii_lowercase())
}

/// Borrowed host slice of a URL (may include a leading `www.`, original case,
/// no port, no trailing dot).
fn host_ref(url: &str) -> Option<&str> {
    let s = url.trim();
    if s.is_empty() {
        return None;
    }

    let after_scheme = if let Some(index) = s.find("://") {
        // Only after a real scheme: "data:text/html,https://x" names no site.
        let scheme = &s[..index];
        if !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)) {
            return None;
        }
        &s[index + 3..]
    } else if let Some(rest) = s.strip_prefix("//") {
        rest
    } else if s.starts_with('[') && s.ends_with(']') {
        // A site key can already be a bracketed IPv6 address.
        s
    } else {
        // Schemeless host (possibly with port). Reject opaque schemes like
        // "about:blank", "mailto:user@example.com" or "data:1,@example.org:80/": everything after
        // the authority's first colon must be a port's digits.
        let end = s.find(['/', '\\', '?', '#']).unwrap_or(s.len());
        if let Some(colon) = s[..end].find(':')
            && !s[colon + 1..end].bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let authority = &s[..end];
        if let Some(colon) = authority.rfind(':') {
            let port = &authority[colon + 1..];
            if port.is_empty() || port.bytes().all(|b| b.is_ascii_digit()) {
                s
            } else {
                return None;
            }
        } else {
            s
        }
    };

    let authority_end = after_scheme
        .find(['/', '\\', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let host_port = match authority.rfind('@') {
        Some(index) => &authority[index + 1..],
        None => authority,
    };
    let host = if host_port.starts_with('[') {
        let end = host_port.find(']')?;
        &host_port[..=end]
    } else {
        match host_port.find(':') {
            Some(index) => &host_port[..index],
            None => host_port,
        }
    };
    let host = host.trim_end_matches('.');
    if host.is_empty() || host.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control()) {
        None
    } else {
        Some(host)
    }
}

fn strip_www(host: &str) -> &str {
    // A repeated prefix is a distinct subdomain. Keep it intact so saving
    // and reloading an already-normalized site never broadens a rule.
    if host.len() > 4 && host.as_bytes()[..4].eq_ignore_ascii_case(b"www.")
        && !host.as_bytes().get(4..8).is_some_and(|p| p.eq_ignore_ascii_case(b"www."))
    {
        &host[4..]
    } else {
        host
    }
}

fn normalize_host(host: &str) -> Option<String> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return None;
    }
    site_of(trimmed)
}

fn load_prefs(dir: &Path) -> Prefs {
    let Ok(raw) = fs::read_to_string(dir.join("prefs.json")) else {
        return Prefs::default();
    };
    let Ok(mut prefs) = serde_json::from_str::<Prefs>(&raw) else {
        return Prefs::default();
    };
    prefs.sanitize();
    prefs
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ListMeta {
    etag: Option<String>,
    last_modified: Option<String>,
    rules: usize,
    checked_unix: u64,
}

enum DownloadOutcome {
    NotModified,
    Updated {
        text: String,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

#[inline]
fn is_non_network_url(url: &str) -> bool {
    let b = url.as_bytes();
    if b.len() < 5 {
        return false;
    }
    if (b[0] | 0x20) == b'h' && b[..4].eq_ignore_ascii_case(b"http") {
        return false;
    }
    let prefix = |lit: &[u8]| b.len() >= lit.len() && b[..lit.len()].eq_ignore_ascii_case(lit);
    prefix(b"data:")
        || prefix(b"blob:")
        || prefix(b"about:")
        || prefix(b"javascript:")
        || prefix(b"file:")
        || prefix(b"mailto:")
        || prefix(b"chrome-extension:")
}

#[inline]
fn normalize_kind(kind: &str) -> (&str, u8) {
    match kind {
        "fetch" => ("xmlhttprequest", 1),
        "xmlhttprequest" => ("xmlhttprequest", 1),
        "subdocument" => ("subdocument", 2),
        "stylesheet" => ("stylesheet", 3),
        "script" => ("script", 4),
        "image" => ("image", 5),
        "font" => ("font", 6),
        "media" => ("media", 7),
        "websocket" => ("websocket", 8),
        "ping" => ("ping", 9),
        "other" => ("other", 10),
        _ => ("other", 10),
    }
}

#[inline]
fn mix_bytes(h1: &mut u64, h2: &mut u64, bytes: &[u8]) {
    const K1: u64 = 0x517cc1b727220a95;
    const K2: u64 = 0x9e3779b97f4a7c15;
    let (chunks, rem) = bytes.as_chunks::<8>();
    for chunk in chunks {
        let v = u64::from_ne_bytes(*chunk);
        *h1 = (h1.rotate_left(5) ^ v).wrapping_mul(K1);
        *h2 = (h2.rotate_left(13) ^ v.wrapping_mul(K2)).wrapping_mul(K2);
    }
    if !rem.is_empty() {
        let mut tail = 0u64;
        for (i, &b) in rem.iter().enumerate() {
            tail |= (b as u64) << (i * 8);
        }
        *h1 = (h1.rotate_left(5) ^ tail).wrapping_mul(K1);
        *h2 = (h2.rotate_left(13) ^ tail).wrapping_mul(K2);
    }
}

#[inline]
fn hash_request(url: &[u8], page_url: &[u8], kind_tag: u8) -> (u64, u64) {
    let mut h1 = 0xcbf29ce484222325u64 ^ (kind_tag as u64) ^ ((url.len() as u64) << 32);
    let mut h2 = 0x94d049bb133111ebu64 ^ ((page_url.len() as u64) << 16) ^ (kind_tag as u64);
    mix_bytes(&mut h1, &mut h2, url);
    h1 ^= 0xff51afd7ed558ccd;
    h2 ^= 0xc4ceb9fe1a85ec53;
    mix_bytes(&mut h1, &mut h2, page_url);
    h1 ^= h1 >> 33;
    h2 ^= h2 >> 31;
    (h1, h2)
}

fn serialize_engine_compressed(engine: &Engine) -> Vec<u8> {
    let raw = engine.serialize();
    let mut encoder = ZlibEncoder::new(Vec::with_capacity(raw.len() / 3 + 4), Compression::fast());
    if encoder.write_all(&raw).is_ok()
        && let Ok(compressed) = encoder.finish()
        && compressed.len() + ENGINE_MAGIC.len() < raw.len()
    {
        let mut out = Vec::with_capacity(ENGINE_MAGIC.len() + compressed.len());
        out.extend_from_slice(ENGINE_MAGIC);
        out.extend_from_slice(&compressed);
        return out;
    }
    raw
}

fn deserialize_engine_bytes(bytes: &[u8]) -> Option<Engine> {
    let mut engine = Engine::default();
    if bytes.starts_with(ENGINE_MAGIC) {
        let mut decoder = ZlibDecoder::new(&bytes[ENGINE_MAGIC.len()..]);
        let mut raw = Vec::new();
        decoder.read_to_end(&mut raw).ok()?;
        engine.deserialize(&raw).ok()?;
    } else {
        engine.deserialize(bytes).ok()?;
    }
    Some(engine)
}

fn load_list_meta(lists_dir: &Path) -> BTreeMap<String, ListMeta> {
    fs::read_to_string(lists_dir.join("meta.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_list_meta(lists_dir: &Path, meta: &BTreeMap<String, ListMeta>) -> Result<(), String> {
    let bytes = serde_json::to_vec(meta).map_err(|e| e.to_string())?;
    write_atomic(&lists_dir.join("meta.json"), &bytes)
}

fn compressed_list_path(lists_dir: &Path, name: &str) -> PathBuf {
    lists_dir.join(format!("{name}.gz"))
}

fn list_file_exists(lists_dir: &Path, name: &str) -> bool {
    let gz = compressed_list_path(lists_dir, name);
    let raw = lists_dir.join(name);
    [gz, raw].iter().any(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0))
}

fn touch_list_file(lists_dir: &Path, name: &str) {
    let now = SystemTime::now();
    for p in [compressed_list_path(lists_dir, name), lists_dir.join(name)] {
        if let Ok(f) = fs::File::options().write(true).open(&p) {
            let _ = f.set_modified(now);
            break;
        }
    }
}

fn write_compressed_list(lists_dir: &Path, name: &str, raw: &[u8]) -> Result<(), String> {
    let mut enc = ZlibEncoder::new(Vec::with_capacity(raw.len() / 4), Compression::fast());
    enc.write_all(raw).map_err(|e| e.to_string())?;
    let bytes = enc.finish().map_err(|e| e.to_string())?;
    write_atomic(&compressed_list_path(lists_dir, name), &bytes)
}

fn read_list_texts(lists_dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(lists_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("gz"))
        })
        .collect();
    paths.sort();
    let mut texts = Vec::new();
    for path in paths {
        let Ok(bytes) = fs::read(&path) else { continue };
        let decoded = if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("gz")) {
            let mut dec = ZlibDecoder::new(bytes.as_slice());
            let mut raw = Vec::new();
            if dec.read_to_end(&mut raw).is_ok() { raw } else { continue }
        } else {
            bytes
        };
        let text = String::from_utf8_lossy(&decoded).into_owned();
        if !text.trim().is_empty() {
            texts.push(text);
        }
    }
    texts
}

fn build_engine<'a>(lists: impl Iterator<Item = &'a str>) -> Engine {
    let mut set = FilterSet::new(false);
    for list in lists {
        set.add_filter_list(list.to_string(), ParseOptions::default());
    }
    Engine::new_with_filter_set(set)
}

fn count_rules(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let line = line.trim();
            !line.is_empty() && !line.starts_with('!') && !line.starts_with('[')
        })
        .count()
}

fn lists_are_fresh(lists_dir: &Path, max_age: Duration) -> bool {
    LIST_SOURCES.iter().all(|(name, _)| {
        let candidates = [compressed_list_path(lists_dir, name), lists_dir.join(name)];
        candidates.iter().any(|path| {
            let Ok(meta) = fs::metadata(path) else { return false };
            if !meta.is_file() || meta.len() == 0 { return false }
            meta.modified()
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age < max_age)
        })
    })
}

fn looks_like_filter_list(text: &str) -> bool {
    if text.len() < 64 || text.contains('\0') {
        return false;
    }
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first.is_empty() || first.starts_with('<') {
        return false;
    }
    let mut rules = 0usize;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
            continue;
        }
        if line.starts_with('<') {
            return false;
        }
        rules += 1;
        if rules >= 10 {
            return true;
        }
    }
    false
}

fn download_list(
    agent: &ureq::Agent,
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<DownloadOutcome, String> {
    let mut req = agent.get(url).header("Accept", "text/plain,*/*");
    if let Some(tag) = etag {
        req = req.header("If-None-Match", tag);
    }
    if let Some(lm) = last_modified {
        req = req.header("If-Modified-Since", lm);
    }
    let mut response = req.call().map_err(|err| err.to_string())?;
    let status = response.status().as_u16();
    if status == 304 {
        return Ok(DownloadOutcome::NotModified);
    }
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let next_etag = response.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_string);
    let next_lm = response.headers().get("last-modified").and_then(|v| v.to_str().ok()).map(str::to_string);
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|err| err.to_string())?;
    if !looks_like_filter_list(&text) {
        return Err("response does not look like a filter list".to_string());
    }
    Ok(DownloadOutcome::Updated { text, etag: next_etag, last_modified: next_lm })
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(
        ".{file_name}.tmp-{}-{seq}-{nanos}",
        std::process::id()
    ));
    // On disk before it takes the old file's place: a power cut never leaves it empty.
    let written = fs::File::create(&tmp).and_then(|mut f| {
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all()
    });
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {err}", tmp.display()));
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("rename {}: {err}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "exo-shield-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn blocks_known_ad_urls_from_starter_list() {
        let dir = temp_dir("starter");
        let shield = Shield::load(&dir);
        assert!(shield.should_block(
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "https://example.com/",
            "script"
        ));
        assert!(shield.should_block(
            "https://ad.doubleclick.net/ddm/trackimp",
            "https://news.example.com/",
            "image"
        ));
        assert!(shield.should_block(
            "https://www.google-analytics.com/analytics.js",
            "https://example.com/",
            "script"
        ));
        assert!(!shield.should_block(
            "https://example.com/collect?x=1",
            "https://example.com/",
            "fetch"
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn never_blocks_documents() {
        let dir = temp_dir("docs");
        let shield = Shield::load(&dir);
        assert!(!shield.should_block(
            "https://ad.doubleclick.net/landing",
            "https://example.com/",
            "document"
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn allow_list_disables_blocking_and_css() {
        let dir = temp_dir("allow");
        let mut shield = Shield::load(&dir);
        shield.hide_on_site("example.com", ".banner");
        assert!(shield.should_block(
            "https://ad.doubleclick.net/x.js",
            "https://www.example.com/",
            "script"
        ));
        shield.allow_site("WWW.Example.COM", true);
        assert!(shield.prefs().allowed_sites.contains("example.com"));
        assert!(shield.is_allowed("https://www.example.com/page"));
        assert!(!shield.should_block(
            "https://ad.doubleclick.net/x.js",
            "https://example.com/",
            "script"
        ));
        assert!(shield.page_css("https://example.com/").is_empty());
        shield.allow_site("www.example.com", false);
        assert!(!shield.is_allowed("https://example.com/"));
        assert!(shield.page_css("https://example.com/").contains(".banner"));
        shield.set_enabled(false);
        assert!(!shield.should_block(
            "https://ad.doubleclick.net/x.js",
            "https://example.com/",
            "script"
        ));
        assert!(shield.page_css("https://example.com/").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefs_json_round_trip_and_corrupt_fallback() {
        let dir = temp_dir("prefs");
        let mut shield = Shield::load(&dir);
        shield.allow_site("https://www.Example.com/path", true);
        shield.hide_on_site("www.news.com", ".ad-box");
        shield.hide_on_site("news.com", "#promo");
        shield.hide_on_site("news.com", "#promo");
        shield.hide_on_site("news.com", "");
        shield.hide_on_site("news.com", &"x".repeat(501));
        shield.hide_on_site("news.com", ".box { color: red; }");
        shield.hide_on_site("news.com", ".banner /*");
        shield.set_enabled(false);
        shield.save_prefs(&dir).unwrap();

        let reloaded = Shield::load(&dir);
        assert_eq!(reloaded.prefs(), shield.prefs());
        assert!(!reloaded.prefs().enabled);
        assert!(reloaded.prefs().allowed_sites.contains("example.com"));
        assert_eq!(reloaded.prefs().hidden["news.com"], vec![".ad-box", "#promo"]);

        fs::write(dir.join("prefs.json"), "{ not json").unwrap();
        let fallback = Shield::load(&dir);
        assert_eq!(fallback.prefs(), &Prefs::default());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_css_contains_user_selectors_and_groups() {
        let dir = temp_dir("css");
        let mut shield = Shield::load(&dir);
        for i in 0..401 {
            shield.hide_on_site("example.com", &format!(".ad-{i}"));
        }
        shield.hide_on_site("example.com", ".ad-0");
        let css = shield.page_css("https://www.example.com/page");
        assert!(css.contains(".ad-0"));
        assert!(css.contains(".ad-400"));
        assert_eq!(css.matches("{ display: none !important; }").count(), 3);
        assert!(css.contains(" { display: none !important; }"));

        shield.unhide_all_on_site("www.example.com");
        assert!(!shield.page_css("https://example.com/").contains(".ad-0"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn inject_css_js_escapes_special_text() {
        let css = " .x::after { content: \"a\\nb\"; } </script>";
        let js = Shield::inject_css_js(css);
        assert!(!js.contains("</script>"));
        assert!(js.contains("<\\/script>"));
        assert!(js.contains("\\\"a\\\\nb\\\""), "the backslash in the CSS is escaped once more");
        assert!(js.contains("MutationObserver"));
        assert!(js.contains("lastElementChild"));
    }

    #[test]
    fn hidden_rules_are_bound_to_one_stable_site_and_roll_back_on_failure() {
        let dir = temp_dir("confirmation");
        let mut shield = Shield::load(&dir);
        let url = "https://www.www.Example.com/home";
        let key = site_of(url).unwrap();
        assert_eq!(site_of(&key).unwrap(), key);
        assert_eq!(site_of("[::1]").as_deref(), Some("[::1]"));
        shield.save_hidden(&key, ".promo", &dir).unwrap();
        assert!(shield.page_css(url).contains(".promo"));
        assert!(!shield.page_css("https://example.com").contains(".promo"));
        let file = dir.join("prefs.json");
        assert!(shield.save_hidden(&key, ".ad", &file).is_err());
        assert_eq!(shield.prefs().hidden[&key], vec![".promo"]);
        shield.allow_site(&key, true);
        shield.save_prefs(&dir).unwrap();
        let loaded = Shield::load(&dir);
        assert!(loaded.is_allowed(url));
        assert!(!loaded.is_allowed("https://example.com"));
        assert_eq!(loaded.prefs().hidden[&key], vec![".promo"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn site_of_cases() {
        assert_eq!(site_of("https://www.Example.com:8080/x"), Some("example.com".to_string()));
        assert_eq!(site_of("http://sub.example.com"), Some("sub.example.com".to_string()));
        assert_eq!(site_of("www.google.com/path"), Some("google.com".to_string()));
        assert_eq!(site_of("https://user:pass@www.foo.bar/"), Some("foo.bar".to_string()));
        assert_eq!(site_of("//cdn.example.net/a"), Some("cdn.example.net".to_string()));
        assert_eq!(site_of("data:text/html,https://example.org/<div>"), None);
        assert_eq!(site_of("data:text/html,hello"), None);
        assert_eq!(site_of("data:,@example.org:80/"), None);
        assert_eq!(site_of("data:1,@example.org:80/"), None);
        assert_eq!(site_of("1x://example.org/"), None);
        assert_eq!(site_of("example.org:8080/x"), Some("example.org".to_string()));
        assert_eq!(site_of("localhost:3000"), Some("localhost".to_string()));
        assert_eq!(site_of("https://cdn.www.example.com/a"), Some("cdn.www.example.com".to_string()));
        assert_eq!(site_of("https://[::1]:8080/"), Some("[::1]".to_string()));
        assert_eq!(site_of("https://example.com."), Some("example.com".to_string()));
        assert_eq!(site_of("about:blank"), None);
        assert_eq!(site_of("mailto:user@example.com"), None);
        assert_eq!(site_of(""), None);
        assert_eq!(site_of("   "), None);
    }

    #[test]
    fn engine_dat_round_trip() {
        let dir = temp_dir("engine");
        let shield = Shield::load(&dir);
        let url = "https://ad.doubleclick.net/ddm/trackimp";
        let page = "https://example.com/";
        let before = shield.should_block(url, page, "script");
        assert!(before);

        let serialized = shield.engine.serialize();
        write_atomic(&dir.join("engine.dat"), &serialized).unwrap();

        let reloaded = Shield::load(&dir);
        assert_eq!(reloaded.should_block(url, page, "script"), before);
        assert!(reloaded.should_block(
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            page,
            "script"
        ));

        fs::write(dir.join("engine.dat"), b"garbage").unwrap();
        let fallback = Shield::load(&dir);
        assert!(fallback.should_block(url, page, "script"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_lists_dir_instead_of_starter() {
        let dir = temp_dir("lists");
        let lists = dir.join("lists");
        fs::create_dir_all(&lists).unwrap();
        fs::write(lists.join("custom.txt"), "||tracker.test^\n").unwrap();
        let shield = Shield::load(&dir);
        assert!(shield.should_block("https://tracker.test/pixel", "https://example.com/", "image"));
        assert!(!shield.should_block("https://ad.doubleclick.net/x.js", "https://example.com/", "script"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_lists_skips_when_fresh() {
        let dir = temp_dir("fresh");
        let lists = dir.join("lists");
        fs::create_dir_all(&lists).unwrap();
        for (name, _) in LIST_SOURCES {
            fs::write(lists.join(name), "||tracker.test^\n").unwrap();
        }
        let report = Shield::update_lists(&dir, Duration::from_secs(3600)).unwrap();
        assert!(report.skipped_fresh);
        assert!(report.downloaded.is_empty());
        assert_eq!(report.rules, LIST_SOURCES.len());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn picker_js_looks_complete() {
        assert!(PICKER_JS.contains("resolve(selector)"));
        assert!(PICKER_JS.contains("e.isTrusted"));
        assert!(!PICKER_JS.contains("postMessage"));
        assert!(PICKER_JS.contains("querySelectorAll"));
        assert!(PICKER_JS.contains("Escape"));
    }

    #[test]
    fn preload_round_trips_and_allow_list_matches_case_insensitively() {
        let dir = temp_dir("preload");
        let lists = dir.join("lists");
        fs::create_dir_all(&lists).unwrap();
        fs::write(lists.join("custom.txt"), "||tracker.test^\n").unwrap();
        let mut shield = Shield::load(&dir);
        shield.allow_site("Example.ORG", true);
        shield.save_prefs(&dir).unwrap();
        let preloaded = Shield::from_preload(Preload::read(&dir), &dir);
        assert!(preloaded.is_enabled());
        assert!(preloaded.is_allowed("https://www.EXAMPLE.org/article"));
        assert!(!preloaded.is_allowed("https://other.org/"));
        assert!(preloaded.should_block("https://tracker.test/pixel", "https://other.org/", "image"));
        assert!(!preloaded.should_block("https://tracker.test/pixel", "https://EXAMPLE.org/", "image"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "workload benchmark"]
    fn bench_shield_hot_paths() {
        let dir = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
            .join("ExoBrowser")
            .join("Shield");
        let t_load = std::time::Instant::now();
        let shield = if dir.join("engine.dat").is_file() {
            Shield::load(&dir)
        } else {
            Shield::load(&temp_dir("bench-fallback"))
        };
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

        let sites = [
            "https://github.com/rust-lang/rust",
            "https://news.ycombinator.com/news",
            "https://www.reddit.com/r/rust/",
            "https://en.wikipedia.org/wiki/Rust_(programming_language)",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://docs.rs/tokio/latest/tokio/",
            "https://x.com/home",
            "https://store.steampowered.com/app/1245620/",
        ];
        let subresources = [
            ("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", "script"),
            ("https://ad.doubleclick.net/ddm/trackimp", "image"),
            ("https://www.google-analytics.com/analytics.js", "script"),
            ("https://cdn.jsdelivr.net/npm/app.js", "script"),
            ("https://avatars.githubusercontent.com/u/1?v=4", "image"),
            ("https://static.example.com/styles/main.css", "stylesheet"),
            ("data:image/png;base64,iVBORw0KGgo=", "image"),
            ("blob:https://www.youtube.com/1234-5678", "media"),
            ("https://api.example.com/v1/feed", "fetch"),
            ("https://www.googletagmanager.com/gtm.js?id=GTM-1234", "script"),
        ];

        let mut blocked = 0usize;
        let t_req = std::time::Instant::now();
        let total_reqs = 50_000usize;
        for i in 0..total_reqs {
            let page = sites[i % sites.len()];
            let (url, kind) = subresources[(i * 7 + (i / 10)) % subresources.len()];
            if std::hint::black_box(shield.should_block(url, page, kind)) {
                blocked += 1;
            }
        }
        let req_ms = t_req.elapsed().as_secs_f64() * 1000.0;

        let mut css_bytes = 0usize;
        let t_css = std::time::Instant::now();
        let total_navs = 200usize;
        for i in 0..total_navs {
            let page = sites[i % sites.len()];
            css_bytes += std::hint::black_box(shield.page_css_arc(page)).len();
        }
        let css_ms = t_css.elapsed().as_secs_f64() * 1000.0;

        eprintln!(
            "[exo-shield-bench] load={load_ms:.2}ms | should_block({total_reqs})={req_ms:.2}ms ({:.3}us/op, blocked={blocked}) | page_css({total_navs})={css_ms:.2}ms ({:.1}us/op, bytes={css_bytes})",
            (req_ms * 1000.0) / total_reqs as f64,
            (css_ms * 1000.0) / total_navs as f64,
        );
    }

    #[test]
    fn backslash_authority_confusion_cannot_bypass_allow_list() {
        let dir = temp_dir("backslash");
        let mut shield = Shield::load(&dir);
        shield.allow_site("allowed.com", true);
        assert_eq!(site_of(r"https://evil.com\@allowed.com/"), Some("evil.com".into()));
        assert_eq!(site_of(r"evil.com\@allowed.com"), Some("evil.com".into()));
        assert!(!shield.is_allowed(r"https://evil.com\@allowed.com/"));
        assert!(shield.should_block(
            "https://ad.doubleclick.net/x.js",
            r"https://evil.com\@allowed.com/",
            "script",
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compressed_engine_dat_round_trip_and_shrinks_storage() {
        let dir = temp_dir("exs1");
        let shield = Shield::load(&dir);
        let raw = shield.engine.serialize();
        let compressed = serialize_engine_compressed(&shield.engine);
        assert!(compressed.starts_with(ENGINE_MAGIC));
        assert!(compressed.len() < raw.len());
        write_atomic(&dir.join("engine.dat"), &compressed).unwrap();
        let reloaded = Shield::load(&dir);
        assert!(reloaded.should_block(
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "https://example.com/",
            "script",
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    proptest::proptest! {
        #[test]
        fn prop_valid_selector_never_permits_css_injection(s in "\\PC{0,600}") {
            if valid_selector(&s) {
                let forbidden = s.contains(['{', '}', ';', '@', '\0']);
                proptest::prop_assert!(!s.is_empty());
                proptest::prop_assert!(s.len() <= MAX_SELECTOR_LEN);
                proptest::prop_assert!(!forbidden);
                proptest::prop_assert!(!s.contains("/*") && !s.contains("*/"));
            }
        }

        #[test]
        fn prop_site_of_is_idempotent_and_ignores_backslash_suffix(
            host in "[a-zA-Z0-9]{1,12}\\.[a-zA-Z]{2,6}",
            suffix in "[a-zA-Z0-9_@.:/?#\\\\]{0,30}",
            www in proptest::bool::ANY,
        ) {
            let full_host = if www { format!("www.{host}") } else { host.clone() };
            let url = format!("https://{full_host}\\{suffix}");
            let got = site_of(&url);
            let expected = host.to_ascii_lowercase();
            proptest::prop_assert_eq!(got.as_deref(), Some(expected.as_str()));
            if let Some(site) = got {
                proptest::prop_assert_eq!(site_of(&site), Some(site));
            }
        }

        #[test]
        fn prop_prefs_sanitize_is_idempotent(
            enabled in proptest::bool::ANY,
            sites in proptest::collection::vec("[a-zA-Z0-9.:/@\\\\ ]{0,40}", 0..8),
            hidden_pairs in proptest::collection::vec(
                ("[a-zA-Z0-9.:/@ ]{0,30}", proptest::collection::vec("\\PC{0,30}", 0..6)),
                0..6,
            ),
        ) {
            let mut prefs = Prefs {
                enabled,
                allowed_sites: sites.into_iter().collect(),
                hidden: hidden_pairs.into_iter().collect(),
            };
            prefs.sanitize();
            let once = prefs.clone();
            prefs.sanitize();
            proptest::prop_assert_eq!(prefs, once);
        }

        #[test]
        fn prop_should_block_and_page_css_caches_match_uncached_across_mutations(
            ops in proptest::collection::vec((0u8..6, 0usize..6, 0usize..6, 0usize..5), 1..40)
        ) {
            let dir = temp_dir("prop-cache");
            let mut shield = Shield::load(&dir);
            let pages = [
                "https://example.com/a",
                "https://www.example.com/b",
                "https://news.test/story/1",
                "https://news.test/story/2",
                "https://docs.test/guide",
                "about:blank",
            ];
            let urls = [
                "https://ad.doubleclick.net/ddm/trackimp",
                "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
                "https://example.com/app.js",
                "data:image/png;base64,AAAA",
                "blob:https://example.com/123",
                "https://www.google-analytics.com/analytics.js",
            ];
            let kinds = ["script", "image", "fetch", "document", "stylesheet"];
            for (op, p_i, u_i, k_i) in ops {
                let page = pages[p_i];
                let url = urls[u_i];
                let kind = kinds[k_i];
                match op {
                    0 => shield.set_enabled(!shield.is_enabled()),
                    1 => shield.allow_site(page, true),
                    2 => shield.allow_site(page, false),
                    3 => shield.hide_on_site(page, ".promo-box"),
                    4 => shield.unhide_all_on_site(page),
                    _ => {}
                }
                let cached = shield.should_block(url, page, kind);
                let uncached = shield.should_block_uncached(url, page, kind);
                proptest::prop_assert_eq!(cached, uncached);
                if kind == "document" {
                    proptest::prop_assert!(!cached);
                }
                let css_cached = shield.page_css(page);
                let css_uncached = if !shield.prefs.enabled || shield.is_allowed(page) {
                    String::new()
                } else {
                    shield.compute_page_css(page)
                };
                proptest::prop_assert_eq!(css_cached, css_uncached);
            }
            let _ = fs::remove_dir_all(&dir);
        }
    }
}
