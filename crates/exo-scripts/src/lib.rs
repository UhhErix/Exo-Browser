//! JavaScript that Exo Browser injects into pages for its built-in features.
//!
//! The scripts are plain classic scripts meant to be evaluated in the page's
//! main world (for example through WebView2's `ExecuteScriptAsync`). They never
//! throw and report results back through
//! `window.chrome.webview.postMessage(JSON.stringify(...))`.

/// Reader mode: Mozilla Readability (0.6.0, Apache-2.0) followed by the Exo
/// reader runner. Evaluating it on an article replaces the page with a clean
/// reader view; evaluating it again restores the original page. Posts
/// `{type:"exo-reader", ok, title}` on completion (with `active` set to whether
/// the reader view is now shown).
pub const READER_JS: &str = concat!(
    include_str!("js/Readability.js"),
    "\n",
    include_str!("js/reader.js")
);

/// Floating video toggle: finds the best video on the page and enters or exits
/// Picture-in-Picture. Posts `{type:"exo-pip", ok, reason}`.
pub const PIP_JS: &str = include_str!("js/pip.js");

/// Automatic Picture-in-Picture start script (top-level frame only): enters PiP
/// when the page becomes hidden while a video is playing, and exits it when the
/// page becomes visible again.
pub const AUTO_PIP_JS: &str = include_str!("js/auto_pip.js");

/// Returns the script that adds (`on = true`) or removes (`on = false`) the
/// `__exo-darken__` style. The "on" script skips pages whose `html`/`body`
/// background luminance is at most 0.6, and both variants are idempotent.
/// Turns automatic floating video on or off in a page that already runs [`AUTO_PIP_JS`]; also
/// used as a start script so new pages follow the setting.
/// Exo's look inside every page: a thin scrollbar, and the background a plain page asks for.
/// Runs at document start.
pub const LOOK_JS: &str = include_str!("js/look.js");

/// Start script: WebView2 substitutes a private nonce for `__EXO_KEY_NONCE__`
/// when creating each view. Only the focused frame's trusted key listener
/// offers a press, and only an unconsumed event returns its native ticket.
pub const KEYS_JS: &str = include_str!("js/keys.js");

pub fn auto_pip_flag_js(on: bool) -> String { format!("window.__exoAutoPip = {on};") }

pub fn darken_js(on: bool) -> String {
    if on {
        include_str!("js/darken.js").to_owned()
    } else {
        include_str!("js/undarken.js").to_owned()
    }
}

/// Parses a WebView message that is either a JSON object or a JSON string
/// containing a JSON object.
fn message_value(json: &str) -> Option<serde_json::Value> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    match value {
        serde_json::Value::String(inner) => serde_json::from_str(&inner).ok(),
        other => Some(other),
    }
}

/// Returns the `type` field of a page message, unwrapping the JSON-string
/// encoding used by `postMessage(JSON.stringify(...))`. Returns `None` for
/// malformed input or messages without a non-empty string `type`.
pub fn message_kind(json: &str) -> Option<String> {
    let value = message_value(json)?;
    let kind = value.as_object()?.get("type")?.as_str()?;
    if kind.is_empty() {
        None
    } else {
        Some(kind.to_owned())
    }
}

/// Parses an `exo-reader` message into `(ok, title)`.
///
/// Returns `None` unless the message is an `exo-reader` object with a boolean
/// `ok` field. A missing, null or non-string `title` yields `None` for the
/// title.
pub fn reader_ok(json: &str) -> Option<(bool, Option<String>)> {
    let value = message_value(json)?;
    let object = value.as_object()?;
    if object.get("type")?.as_str()? != "exo-reader" {
        return None;
    }
    let ok = object.get("ok")?.as_bool()?;
    let title = object
        .get("title")
        .and_then(|value| value.as_str())
        .map(str::to_owned);
    Some((ok, title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_are_populated_and_carry_key_markers() {
        assert!(!READER_JS.is_empty());
        assert!(READER_JS.contains("Copyright (c) 2010 Arc90 Inc"));
        assert!(READER_JS.contains("Apache License"));
        assert!(READER_JS.contains("function Readability"));
        assert!(READER_JS.contains("cloneNode(true)"));
        assert!(READER_JS.contains("new Readability(clone).parse()"));
        assert!(READER_JS.contains("exo-reader"));
        assert!(READER_JS.contains("postMessage"));
        assert!(READER_JS.contains("prefers-color-scheme: light"));
        assert!(READER_JS.contains("#000000"));
        assert!(READER_JS.contains("#f2f2f4"));
        assert!(READER_JS.contains("max-width: 68ch"));
        assert!(READER_JS.contains("font-size: 19px"));
        assert!(READER_JS.contains("line-height: 1.6"));
        assert!(READER_JS.contains("max-width: 100%"));
        assert!(READER_JS.contains("overflow-x: auto"));
        assert!(READER_JS.contains("min read"));

        assert!(!PIP_JS.is_empty());
        assert!(PIP_JS.contains("requestPictureInPicture"));
        assert!(PIP_JS.contains("exitPictureInPicture"));
        assert!(PIP_JS.contains("disablePictureInPicture"));
        assert!(PIP_JS.contains("pictureInPictureElement"));
        assert!(PIP_JS.contains("exo-pip"));

        assert!(!AUTO_PIP_JS.is_empty());
        assert!(AUTO_PIP_JS.contains("window.top !== window"));
        assert!(AUTO_PIP_JS.contains("visibilitychange"));
        assert!(AUTO_PIP_JS.contains("requestPictureInPicture"));
        assert!(AUTO_PIP_JS.contains("exitPictureInPicture"));
        assert!(AUTO_PIP_JS.contains("__exoAutoPipInstalled"));
    }

    #[test]
    fn darken_scripts_add_and_remove_the_style() {
        let on = darken_js(true);
        let off = darken_js(false);

        assert!(on.contains("__exo-darken__"));
        assert!(on.contains("invert(0.96) hue-rotate(180deg)"));
        assert!(on.contains("img, video, picture, canvas, svg image"));
        assert!(on.contains("[style*=\\\"background-image\\\"]"));
        assert!(on.contains("getComputedStyle"));
        assert!(on.contains("lum > 0.6"));
        assert!(on.contains("document.createElement(\"style\")"));

        assert!(off.contains("__exo-darken__"));
        assert!(off.contains("removeChild"));
        assert!(!off.contains("invert("));
        assert!(!off.contains("createElement"));
    }

    #[test]
    fn message_kind_handles_objects_strings_and_garbage() {
        let direct = r#"{"type":"exo-pip","ok":true,"reason":"entered"}"#;
        assert_eq!(message_kind(direct).as_deref(), Some("exo-pip"));

        let inner = r#"{"type":"exo-reader","ok":true,"title":"Hello"}"#;
        let wrapped = serde_json::to_string(inner).unwrap();
        assert_eq!(message_kind(&wrapped).as_deref(), Some("exo-reader"));

        let reader_fail = r#"{"type":"exo-reader","ok":false}"#;
        assert_eq!(
            message_kind(&serde_json::to_string(reader_fail).unwrap()).as_deref(),
            Some("exo-reader")
        );

        assert_eq!(message_kind(""), None);
        assert_eq!(message_kind("not json"), None);
        assert_eq!(message_kind("null"), None);
        assert_eq!(message_kind("42"), None);
        assert_eq!(message_kind("[]"), None);
        assert_eq!(message_kind("[1,2,3]"), None);
        assert_eq!(message_kind("{}"), None);
        assert_eq!(message_kind(r#"{"type":123}"#), None);
        assert_eq!(message_kind(r#"{"type":""}"#), None);
        assert_eq!(message_kind(r#""not an object""#), None);
        assert_eq!(message_kind(r#""{\"type\":1}""#), None);
        assert_eq!(message_kind("\"{\"malformed\""), None);
    }

    #[test]
    fn reader_ok_parses_reader_messages() {
        let direct = r#"{"type":"exo-reader","ok":true,"title":"An Article"}"#;
        assert_eq!(
            reader_ok(direct),
            Some((true, Some("An Article".to_owned())))
        );

        let wrapped = serde_json::to_string(
            r#"{"type":"exo-reader","ok":false,"reason":"no-article"}"#,
        )
        .unwrap();
        assert_eq!(reader_ok(&wrapped), Some((false, None)));

        let null_title = r#"{"type":"exo-reader","ok":false,"title":null}"#;
        assert_eq!(reader_ok(null_title), Some((false, None)));

        let non_string_title = r#"{"type":"exo-reader","ok":true,"title":7}"#;
        assert_eq!(reader_ok(non_string_title), Some((true, None)));

        let other_type = r#"{"type":"exo-pip","ok":true,"title":"x"}"#;
        assert_eq!(reader_ok(other_type), None);

        let missing_type = r#"{"ok":true,"title":"x"}"#;
        assert_eq!(reader_ok(missing_type), None);

        let non_bool_ok = r#"{"type":"exo-reader","ok":"yes","title":"x"}"#;
        assert_eq!(reader_ok(non_bool_ok), None);

        assert_eq!(reader_ok("garbage"), None);
        assert_eq!(reader_ok(""), None);
        assert_eq!(reader_ok("[]"), None);
        assert_eq!(reader_ok("null"), None);
    }

    #[test]
    #[ignore = "requires node on PATH"]
    fn frame_shortcuts_with_node() {
        let output = std::process::Command::new("node")
            .args(["--test", "tests/keys.test.cjs"])
            .output().unwrap();
        assert!(output.status.success(), "{}{}",
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    #[ignore = "requires node on PATH"]
    fn scripts_syntax_check_with_node() {
        let readability = include_str!("js/Readability.js").to_owned();
        let reader_runner = include_str!("js/reader.js").to_owned();
        let scripts = [
            ("reader", READER_JS.to_owned()),
            ("readability", readability),
            ("reader_runner", reader_runner),
            ("pip", PIP_JS.to_owned()),
            ("auto_pip", AUTO_PIP_JS.to_owned()),
            ("keys", KEYS_JS.to_owned()),
            ("darken_on", darken_js(true)),
            ("darken_off", darken_js(false)),
        ];
        let dir = std::env::temp_dir();
        for (name, source) in &scripts {
            let path = dir.join(format!(
                "exo-scripts-{}-{}.js",
                std::process::id(),
                name
            ));
            std::fs::write(&path, source).unwrap();
            let output = std::process::Command::new("node")
                .arg("--check")
                .arg(&path)
                .output();
            let _ = std::fs::remove_file(&path);
            match output {
                Ok(output) => {
                    assert!(
                        output.status.success(),
                        "node --check failed for {name}: {}{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    );
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!("node not found on PATH; skipping node --check");
                    return;
                }
                Err(error) => panic!("failed to run node for {name}: {error}"),
            }
        }
    }
}