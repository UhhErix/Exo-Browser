//! What Exo Browser and its agent companion share: where the browser keeps its data and the
//! name of the pipe they talk on. Messages are one JSON object per line each way.

use std::path::{Path, PathBuf};

/// Exo Browser's data folder (`EXO_BROWSER_DATA` overrides it, as for the browser).
pub fn data_dir() -> PathBuf {
    std::env::var_os("EXO_BROWSER_DATA").map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("ExoBrowser")
    })
}

/// The pipe a running Exo Browser listens on for this Windows user and data folder.
pub fn pipe_name(data_dir: &Path) -> String {
    let user = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in user.bytes().chain([0]).chain(data_dir.to_string_lossy().to_lowercase().bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    format!(r"\\.\pipe\exo-browser-agent-{h:016x}")
}

/// The longest message either side reads (a page's text or a run with many steps fits well
/// inside).
pub const MAX_MESSAGE: usize = 8 << 20;

/// A blank locator is never a request for the page's first control.
/// JavaScript's string trimming also removes the byte order mark.
pub fn locator_has_text(s: &str) -> bool {
    s.chars().any(|c| !c.is_whitespace() && c != '\u{feff}')
}

/// A client name is also the label on a signed-in permission. Visually
/// equivalent Unicode spellings and spacing share one permission and one
/// token file. Preserve controls and line separators for validation.
pub fn canonical_name(name: &str) -> String {
    let name = name.split(|c: char| c.is_whitespace() && !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
        .filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    icu_normalizer::ComposingNormalizer::new_nfc().normalize(&name).into_owned()
}

/// A file-name-safe form of an agent's name, for its token file.
pub fn slug(name: &str) -> String {
    let s: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "agent".into() } else { s.chars().take(40).collect() }
}

/// Where an agent's pairing token is kept: its slug plus 128 bits of the whole name's SHA-256,
/// so two names that slug alike ("Claude Code" and "claude-code") never share a file.
pub fn token_file(data_dir: &Path, name: &str) -> PathBuf {
    use sha2::Digest;
    let name = canonical_name(name);
    let digest = sha2::Sha256::digest(name.as_bytes());
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    data_dir.join("agents").join(format!("{}-{hex}.token", slug(&name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivalent_permission_labels_share_the_same_token_path() {
        let dir = Path::new("scratch");
        let n = "Café Agent";
        for alias in ["  Café  Agent ", "Cafe\u{0301} Agent", "Café\u{00a0}Agent", "Café\u{2003}Agent"] {
            assert_eq!(canonical_name(alias), n);
            assert_eq!(token_file(dir, alias), token_file(dir, n));
        }
        for invalid in ["A\nB", "A\u{2028}B", "A\tB"] {
            assert_eq!(canonical_name(invalid), invalid);
        }
    }

    #[test]
    fn names_are_stable_and_safe() {
        let a = pipe_name(Path::new(r"C:\Users\x\AppData\Local\ExoBrowser"));
        assert_eq!(a, pipe_name(Path::new(r"c:\users\x\appdata\local\exobrowser")));
        assert!(a.starts_with(r"\\.\pipe\exo-browser-agent-"));
        assert_eq!(slug("Claude Code"), "claude-code");
        assert_eq!(slug("../../x"), "x");
        assert_eq!(slug("  "), "agent");
        let d = Path::new(r"C:\x");
        assert_ne!(token_file(d, "Claude Code"), token_file(d, "claude-code"));
        assert_eq!(token_file(d, "Claude Code"), token_file(d, " Claude Code "));
    }
}