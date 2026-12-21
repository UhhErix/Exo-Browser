//! URL handling shared by the address field, persistent store and WebView2.
//! Navigation identity follows the same WHATWG rules as the browser.

use std::borrow::Cow;

use url::Url;

/// A fragment jump can change the source without a NavigationStarting event.
/// Match the full address, including path, query and fragment.
pub fn same_address(requested: &str, shown: &str) -> bool {
    requested == shown || matches!((Url::parse(requested), Url::parse(shown)), (Ok(a), Ok(b)) if a == b)
}

/// A link preview is a web document only. No implicit credentials, local
/// paths, custom protocols, script, data, or embedded control characters.
pub fn previewable(input: &str) -> bool {
    input.len() <= 32 * 1024 && !input.contains(['\\', '\r', '\n', '\t', '\0'])
        && input.split_once("://").is_some_and(|(scheme, rest)| {
            (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
                && !rest.starts_with('/') && !rest.split(['/', '?', '#']).next().unwrap_or("").contains('@')
        })
        && Url::parse(input).is_ok_and(|u| u.has_host() && u.username().is_empty() && u.password().is_none())
}

/// Drop username and password from a network address. Leave ordinary URLs
/// byte for byte intact (paths, queries and fragments can legitimately use
/// '@'). Invalid addresses containing an apparent login fail closed.
pub fn without_userinfo(input: &str) -> Cow<'_, str> {
    if !input.contains('@') { return Cow::Borrowed(input) }
    let mut raw = input.trim();
    let mut prefix = "";
    // Handle the outer wrappers that can contain another URL as their path.
    while let Some((scheme, inner)) = raw.split_once(':') {
        if !["view-source", "blob", "filesystem"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) { break }
        raw = inner;
        prefix = &input.trim()[..input.trim().len() - raw.len()];
    }
    if raw.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:")) { return Cow::Borrowed(input) }
    let Ok(mut url) = Url::parse(raw) else {
        if has_login(raw) { return Cow::Borrowed("about:blank") }
        return Cow::Borrowed(input);
    };
    if url.username().is_empty() && url.password().is_none() { return Cow::Borrowed(input) }
    if url.set_password(None).is_err() || url.set_username("").is_err() { return Cow::Borrowed("about:blank") }
    Cow::Owned(format!("{prefix}{url}"))
}

/// A data URL contains the downloaded bytes themselves. Keep its public
/// label instead of copying the payload into the list, disk or search.
pub fn download_source(input: &str) -> Cow<'_, str> {
    // WHATWG ignores leading C0 controls and space, and removes
    // ASCII tab/CR/LF even inside the scheme. Inspect just the scheme:
    // normalising the entire string would copy the inline payload.
    let scheme_is = |scheme: &str, name: &str| {
        scheme.bytes().filter(|b| !matches!(*b, b'\t' | b'\r' | b'\n'))
            .map(|b| b.to_ascii_lowercase()).eq(name.bytes())
    };
    let mut raw = input;
    while let Some((scheme, rest)) = raw.trim_start_matches(|c: char| c <= ' ' || c.is_whitespace()).split_once(':') {
        if scheme_is(scheme, "data") { return Cow::Borrowed("Data page") }
        if !["view-source", "blob", "filesystem"].iter().any(|s| scheme_is(scheme, s)) { break }
        raw = rest;
    }
    without_userinfo(input)
}

pub fn visible_url(value: String) -> String {
    if !value.contains('@') { return value }
    without_userinfo(&value).into_owned()
}

pub fn visible_title(value: String) -> String {
    if !value.contains('@') { return value }
    clean_title(&value).into_owned()
}

fn has_login(s: &str) -> bool {
    s.split_once(':').is_some_and(|(_, tail)| {
        tail.trim_start_matches(['/', '\\']).split(['/', '\\', '?', '#']).next().is_some_and(|a| a.contains('@'))
    })
}

/// Document titles and search text can repeat a full URL or a bare
/// user:password@host. Leave email addresses and path/query '@' signs alone.
pub fn clean_title(title: &str) -> Cow<'_, str> {
    if !title.contains('@') { return Cow::Borrowed(title) }
    let mut out = String::new();
    let mut copied = 0;
    let mut offset = 0;
    for word in title.split_inclusive(char::is_whitespace) {
        let start = offset;
        offset += word.len();
        if !word.contains('@') { continue }
        // A search can contain both a bare login and another URL in its
        // query. Remove the leading login before walking later authorities.
        let host = word.split(['/', '\\', '?', '#']).next().unwrap_or("");
        if let Some((login, _)) = host.rsplit_once('@') && let Some((user, _)) = login.split_once(':')
            && !user.is_empty() && !user.eq_ignore_ascii_case("mailto")
        {
            out.push_str(&title[copied..start]);
            copied = start + login.len() + 1;
        }
        let mut rest = word;
        // Find a network authority anywhere in the token, including inside
        // wrappers (view-source:, blob:) and protocol-relative URLs.
        while let Some(pos) = rest.as_bytes().windows(2).position(|p| matches!(p, [b'/' | b'\\', b'/' | b'\\'])) {
            let prefix = start + word.len() - rest.len() + pos + 2;
            let authority = rest[pos + 2..].trim_start_matches(['/', '\\']);
            let end = authority.find(['/', '\\', '?', '#']).unwrap_or(authority.len());
            let opener = &word[..prefix - start - 2];
            if (opener.is_empty() || opener.ends_with([':', '(', '[', '<', '{', '=', '"', '\'', '`', '“', '‘', '«']))
                && let Some(at) = authority[..end].rfind('@')
            {
                out.push_str(&title[copied..prefix]);
                copied = start + word.len() - authority.len() + at + 1;
            }
            rest = &authority[end..];
        }
    }
    if copied == 0 { return Cow::Borrowed(title) }
    out.push_str(&title[copied..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_download_sources_follow_browser_scheme_normalization() {
        for raw in [
            "DaTa:text/plain,secret", " \t\u{1f}\r\nda\tta:secret", "vIEw-\rSource:blob:Da\nta:secret",
            "filesystem:\0DATA:secret", "blob:\n view-source:\tda\rta:secret", "d\ra\nt\ta:secret",
            "\u{a0}data:text/plain,secret", "blob:\u{2003}data:,secret",
        ] {
            assert_eq!(download_source(raw), "Data page", "{raw:?}");
        }
        for raw in ["https://files.test/?from=data:", "https://files.test/data:,note", "database:files"] {
            assert_eq!(download_source(raw), raw);
        }
    }

    #[test]
    fn url_credentials_do_not_reach_labels_or_saved_addresses() {
        assert_eq!(without_userinfo("https://a:p%40ss@example.org/a?b=c@d"), "https://example.org/a?b=c@d");
        assert_eq!(without_userinfo("HTTPS:////one@two:p@example.org/"), "https://example.org/");
        assert_eq!(without_userinfo("view-source:https://one:p@example.org/"), "view-source:https://example.org/");
        assert_eq!(without_userinfo("https://a:p@"), "about:blank");
        assert_eq!(without_userinfo("https://example.org/a@b#ok"), "https://example.org/a@b#ok");
        assert_eq!(clean_title("Login — https://one:p@example.org/p and http://b:2@other.test/"),
                   "Login — https://example.org/p and http://other.test/");
        assert_eq!(clean_title("Open view-source:https://user:p@host.test/ then //one:two@site.test"), "Open view-source:https://host.test/ then //site.test");
        assert_eq!(clean_title("See user:p@host.test/Page and person@example.test"), "See host.test/Page and person@example.test");
        for separator in ["//", r"\\", r"/\", r"\/"] {
            for (left, right) in [("\"", "\""), ("'", "'"), ("`", "`"), ("“", "”"), ("{", "}")] {
                let s = format!("!g {left}{separator}user:needle@example.test/path@home{right}");
                assert_eq!(clean_title(&s), format!("!g {left}{separator}example.test/path@home{right}"));
            }
        }
        assert_eq!(clean_title(r"!g alice:needle@example.test/?next=/\contact@example.org"),
                   r"!g example.test/?next=/\example.org");
        assert_eq!(clean_title("//user@site.test/path"), "//site.test/path");
        assert_eq!(clean_title("https://site.test/path//hi@somewhere"), "https://site.test/path//hi@somewhere");
        assert_eq!(clean_title("https://site.test/path:hi@somewhere"), "https://site.test/path:hi@somewhere");
        assert_eq!(clean_title("https://example.org for help@site.test"), "https://example.org for help@site.test");
        assert_eq!(clean_title("Mail jane@site.test · https://example.org/a@b"), "Mail jane@site.test · https://example.org/a@b");
    }

    #[test]
    fn sources_must_match_the_requested_fragment_too() {
        assert!(same_address("https://EXAMPLE.org:443#news", "https://example.org/#news"));
        assert!(!same_address("https://example.org/#old", "https://example.org/#new"));
        assert!(!same_address("invalid", "also invalid"));
    }

    #[test]
    fn only_explicit_web_links_without_logins_are_previewable() {
        for good in ["https://example.org/path@1?a=@a#b", "http://[::1]:8080/", "HTTPS://example.org"] {
            assert!(previewable(good), "{good}");
        }
        for bad in ["javascript:alert(1)", "file:///C:/a", "https:///bad", "https://", "http://a@\u{0}b",
            "https://bad\\@example.com/", "mailto:person@example.org", "https://a:b@example.test/",
            "data:text/html,https://foo", "https://example.com:99999", "https://@host", "//host"] {
            assert!(!previewable(bad), "{bad}");
        }
    }

    proptest::proptest! {
        #[test]
        fn prop_without_userinfo_never_leaks_credentials(
            scheme in proptest::prop_oneof![proptest::strategy::Just("http"), proptest::strategy::Just("https")],
            wrapper in proptest::prop_oneof![
                proptest::strategy::Just(""),
                proptest::strategy::Just("view-source:"),
                proptest::strategy::Just("blob:"),
            ],
            user in "[a-zA-Z0-9]{1,8}",
            pass in "[a-zA-Z0-9]{4,10}",
            host in "[a-z]{2,8}\\.[a-z]{2,4}",
            path in "/[a-z0-9/]{0,16}",
        ) {
            let secret = format!("s3cr3t{pass}");
            let raw = format!("{wrapper}{scheme}://{user}:{secret}@{host}{path}");
            let cleaned = without_userinfo(&raw);
            proptest::prop_assert!(!cleaned.contains(&secret), "leaked secret in {cleaned}");
            let cleaned2 = without_userinfo(&cleaned);
            proptest::prop_assert_eq!(cleaned2.as_ref(), cleaned.as_ref());
        }

        #[test]
        fn prop_clean_title_never_leaks_embedded_passwords(
            prefix in "[a-zA-Z0-9 ]{0,12}",
            sep in proptest::prop_oneof![
                proptest::strategy::Just("https://"),
                proptest::strategy::Just("http://"),
                proptest::strategy::Just("//"),
                proptest::strategy::Just("view-source:https://"),
            ],
            user in "[a-zA-Z]{2,6}",
            pass in "[a-zA-Z0-9]{5,10}",
            host in "[a-z]{2,8}\\.[a-z]{2,4}",
        ) {
            let secret = format!("pw{pass}");
            let title = format!("{prefix} {sep}{user}:{secret}@{host}/index");
            let cleaned = clean_title(&title);
            proptest::prop_assert!(!cleaned.contains(&secret), "leaked secret in {cleaned}");
        }

        #[test]
        fn prop_download_source_redacts_arbitrary_data_url_variants(
            lead in "[ \t\r\n]{0,4}",
            d in proptest::prop_oneof![proptest::strategy::Just("d"), proptest::strategy::Just("D")],
            a1 in proptest::prop_oneof![proptest::strategy::Just("a"), proptest::strategy::Just("A")],
            t in proptest::prop_oneof![proptest::strategy::Just("t"), proptest::strategy::Just("T")],
            a2 in proptest::prop_oneof![proptest::strategy::Just("a"), proptest::strategy::Just("A")],
            payload in "[a-zA-Z0-9,;/+=]{0,64}",
        ) {
            let raw = format!("{lead}{d}\t{a1}\r{t}\n{a2}:{payload}");
            proptest::prop_assert_eq!(download_source(&raw), "Data page");
        }

        #[test]
        fn prop_previewable_rejects_backslashes_controls_and_credentials(s in "\\PC{0,128}") {
            if previewable(&s) {
                proptest::prop_assert!(!s.contains(['\\', '\r', '\n', '\t', '\0']));
                let parsed = Url::parse(&s).unwrap();
                proptest::prop_assert!(parsed.scheme() == "http" || parsed.scheme() == "https");
                proptest::prop_assert!(parsed.has_host());
                proptest::prop_assert!(parsed.username().is_empty());
                proptest::prop_assert!(parsed.password().is_none());
            }
        }
    }
}
