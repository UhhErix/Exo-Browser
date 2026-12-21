//! What the address field means: an address, a search, or something in between.

/// A page's host as people say it ("github.com" for https://www.github.com/x), or the address
/// itself when it has none.
pub fn host_label(url: &str) -> String {
    if url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) { return "Data page".into() }
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit('@').next().unwrap_or(host);
    if host.is_empty() && url.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://")) {
        return rest.split(['?', '#']).next().and_then(|path| path.rsplit('/').find(|s| !s.is_empty()))
            .unwrap_or("Local file").to_owned();
    }
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

#[cfg(test)]
pub fn resolve(input: &str) -> String { resolve_with(input, crate::settings::SearchEngine::Google) }

/// Keep pasted login details out of fallback search URLs and suggestions.
/// A bare name:password@host is an address too, including on an intranet.
pub fn safe_input(input: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    let s = input.trim();
    if !s.contains('@') || local_file(s).is_some() { return Cow::Borrowed(s) }
    if has_scheme(s) || s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("http:"))
        || s.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("https:"))
    {
        return exo_url::without_userinfo(s);
    }
    let authority = s.trim_start_matches('/').split(['/', '\\', '?', '#']).next().unwrap_or("");
    if let Some((login, _)) = authority.rsplit_once('@')
        && !login.contains(char::is_whitespace) && login.contains(':') && !login.starts_with("mailto:")
    {
        let full = format!("https://{}", s.trim_start_matches('/'));
        return Cow::Owned(exo_url::without_userinfo(&full).into_owned());
    }
    exo_url::clean_title(s)
}

/// Turns what was typed into a URL to load, searching with `engine` for words.
pub fn resolve_with(input: &str, engine: crate::settings::SearchEngine) -> String {
    let text = safe_input(input);
    let s = text.as_ref();
    if s.is_empty() { return "about:blank".into() }
    if has_scheme(s) { return s.to_string() }
    if let Some(path) = local_file(s) { return path }
    if let Some(b) = bang(s) { return b.url }
    if looks_like_host(s) {
        let local = s.starts_with("localhost") || s.starts_with("127.") || s.starts_with("[::1]");
        return format!("{}://{s}", if local { "http" } else { "https" });
    }
    engine.query_url(&encode(s))
}

/// Sites to search straight from the address field, as `!yt cats` or `cats !yt`; the bang
/// alone opens the site. (bang, site, home, search address the words are added to)
const BANGS: &[(&str, &str, &str, &str)] = &[
    ("g", "Google", "https://www.google.com/", "https://www.google.com/search?q="),
    ("i", "Google Images", "https://images.google.com/", "https://www.google.com/search?tbm=isch&q="),
    ("m", "Google Maps", "https://www.google.com/maps", "https://www.google.com/maps/search/"),
    ("ddg", "DuckDuckGo", "https://duckduckgo.com/", "https://duckduckgo.com/?q="),
    ("b", "Brave Search", "https://search.brave.com/", "https://search.brave.com/search?q="),
    ("bing", "Bing", "https://www.bing.com/", "https://www.bing.com/search?q="),
    ("yt", "YouTube", "https://www.youtube.com/", "https://www.youtube.com/results?search_query="),
    ("w", "Wikipedia", "https://en.wikipedia.org/", "https://en.wikipedia.org/wiki/Special:Search?search="),
    ("r", "Reddit", "https://www.reddit.com/", "https://www.reddit.com/search/?q="),
    ("x", "X", "https://x.com/", "https://x.com/search?q="),
    ("gh", "GitHub", "https://github.com/", "https://github.com/search?q="),
    ("so", "Stack Overflow", "https://stackoverflow.com/", "https://stackoverflow.com/search?q="),
    ("mdn", "MDN", "https://developer.mozilla.org/", "https://developer.mozilla.org/search?q="),
    ("npm", "npm", "https://www.npmjs.com/", "https://www.npmjs.com/search?q="),
    ("crates", "crates.io", "https://crates.io/", "https://crates.io/search?q="),
    ("rs", "docs.rs", "https://docs.rs/", "https://docs.rs/releases/search?query="),
    ("a", "Amazon", "https://www.amazon.com/", "https://www.amazon.com/s?k="),
    ("steam", "Steam", "https://store.steampowered.com/", "https://store.steampowered.com/search/?term="),
    ("imdb", "IMDb", "https://www.imdb.com/", "https://www.imdb.com/find/?q="),
    ("twitch", "Twitch", "https://www.twitch.tv/", "https://www.twitch.tv/search?term="),
];

/// A typed bang: the words without it, and where to go.
pub struct Bang { pub query: String, pub url: String }

/// `!yt cats` or `cats !yt` (first or last word); a bang alone goes to the site. Never for an
/// address with a scheme or a path on this PC (those open as they are).
pub fn bang(input: &str) -> Option<Bang> {
    let s = input.trim();
    if has_scheme(s) || local_file(s).is_some() { return None }
    let words: Vec<&str> = input.split_whitespace().collect();
    let last = words.len().checked_sub(1)?;
    let (at, &(_, _, home, search)) = [0, last].into_iter().find_map(|i| {
        let name = words[i].strip_prefix('!')?.to_ascii_lowercase();
        BANGS.iter().find(|b| b.0 == name).map(|b| (i, b))
    })?;
    let query = words.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, w)| *w).collect::<Vec<_>>().join(" ");
    let url = if query.is_empty() { home.to_string() } else { format!("{search}{}", encode(&query)) };
    Some(Bang { query, url })
}

/// The site a bang's search address belongs to, to name it beside the words.
pub fn bang_site(url: &str) -> Option<&'static str> {
    BANGS.iter().find(|b| url.starts_with(b.3)).map(|b| b.1)
}

/// A path to a file on this PC (`C:\pages\a.html`, `\\server\share\a.pdf`), as a file URL.
pub fn local_file(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    let unc = s.starts_with("\\\\");
    if !drive && !unc { return None }
    let path = s.trim_matches('"').replace('\\', "/");
    let mut out = String::from("file:///");
    for ch in path.trim_start_matches('/').chars() {
        match ch {
            ' ' => out.push_str("%20"),
            '#' => out.push_str("%23"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
    if unc { out = out.replacen("file:///", "file://", 1); }
    Some(out)
}

/// An address as shown, without a user name or password in it.
pub fn public_url(url: &str) -> String {
    if url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) { return "Data page".into() }
    exo_url::without_userinfo(url).into_owned()
}

/// A compact site name for the chrome, without credentials or inline data.
pub fn display(url: &str) -> String { host_label(url) }

/// A tab opened in the background has no document title yet. Distinguish
/// its destination using a short readable path, without loading the page.
/// Keep the site visible and leave out queries, fragments and encoded IDs.
pub fn unloaded_label(url: &str) -> Option<(String, String)> {
    let origin = crate::icons::origin(url)?;
    let path = url.get(origin.len()..)?.split(['?', '#']).next()?;
    let leaf = path.trim_end_matches('/').rsplit('/').next()?;
    let leaf = leaf.strip_suffix(".html").unwrap_or(leaf);
    if !(2..=40).contains(&leaf.len()) || leaf.eq_ignore_ascii_case("index")
        || !leaf.split(['-', '_']).all(|word| (1..=18).contains(&word.len()) && word.bytes().all(|c| c.is_ascii_alphabetic()))
    { return None }
    let mut name = leaf.replace(['-', '_'], " ");
    name[..1].make_ascii_uppercase();
    Some((name, host_label(&origin)))
}

fn has_scheme(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    ["http://", "https://", "file://", "about:", "edge://", "data:", "view-source:"].iter().any(|p| lower.starts_with(p))
}

fn looks_like_host(s: &str) -> bool {
    if s.contains(char::is_whitespace) { return false }
    let host = s.split(['/', '?', '#']).next().unwrap_or(s);
    if host.contains('@') { return false }
    let name = host.split(':').next().unwrap_or(host);
    if name == "localhost" || name.starts_with('[') { return true }
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() >= 2 && parts.iter().all(|p| !p.is_empty())
        && parts.last().is_some_and(|tld| tld.chars().all(|c| c.is_ascii_alphanumeric()) && !tld.chars().all(|c| c.is_ascii_digit()) || parts.iter().all(|p| p.parse::<u8>().is_ok()))
}

pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_addresses_open_and_words_search() {
        assert_eq!(resolve("example.com"), "https://example.com");
        assert_eq!(resolve("https://a.b/c"), "https://a.b/c");
        assert_eq!(resolve("localhost:3000"), "http://localhost:3000");
        assert_eq!(resolve("192.168.1.1"), "https://192.168.1.1");
        assert_eq!(resolve("rust borrow checker"), "https://www.google.com/search?q=rust+borrow+checker");
        assert_eq!(resolve("c++"), "https://www.google.com/search?q=c%2B%2B");
        assert_eq!(display("https://www.github.com/x?y"), "github.com");
        assert_eq!(resolve("C:\\My Pages\\a.html"), "file:///C:/My%20Pages/a.html");
        assert_eq!(resolve("\\\\server\\share\\a.pdf"), "file://server/share/a.pdf");
        assert_eq!(resolve_with("cats", crate::settings::SearchEngine::DuckDuckGo), "https://duckduckgo.com/?q=cats");
    }

    #[test]
    fn bangs_search_a_site_from_either_end_and_alone_open_it() {
        assert_eq!(resolve("!yt lofi beats"), "https://www.youtube.com/results?search_query=lofi+beats");
        assert_eq!(resolve("rust iter !RS"), "https://docs.rs/releases/search?query=rust+iter");
        assert_eq!(resolve("!gh"), "https://github.com/");
        assert_eq!(bang_site("https://www.youtube.com/results?search_query=x"), Some("YouTube"));
        // Not a bang: unknown, or in the middle of the words.
        assert_eq!(resolve("!nope cats"), "https://www.google.com/search?q=%21nope+cats");
        assert_eq!(resolve("what !w is"), "https://www.google.com/search?q=what+%21w+is");
        // An address or a file stays one, whatever its last word.
        assert!(bang("C:\\pages\\a b !g").is_none());
        assert!(bang("https://a.test/x !g").is_none());
    }
}
