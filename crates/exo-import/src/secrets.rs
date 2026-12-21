//! Chromium's sealed values on Windows. A profile's key sits in `Local State`
//! (`os_crypt.encrypted_key`), wrapped by DPAPI for this Windows user; it opens the profile's
//! v10/v11 cookies and passwords (AES-256-GCM). v20 values are sealed with Chrome's app-bound key,
//! which only Chrome's own service opens: those stay where they are.

use std::path::Path;

use aes_gcm::aead::{Aead, Generate, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use zeroize::Zeroize;

/// A Chromium profile key (AES-256). Wiped from memory when dropped.
pub struct Key([u8; 32]);

impl Key {
    pub fn from_bytes(bytes: [u8; 32]) -> Key { Key(bytes) }
}

impl Drop for Key {
    fn drop(&mut self) { self.0.zeroize(); }
}

/// What opening a sealed value gave.
#[derive(PartialEq)]
pub enum Opened {
    Plain(Vec<u8>),
    /// Sealed with Chrome's app-bound key (v20).
    AppBound,
    Unreadable,
}

/// The plain value is a secret: never printed.
impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Opened::Plain(v) => write!(f, "Plain({} bytes)", v.len()),
            Opened::AppBound => f.write_str("AppBound"),
            Opened::Unreadable => f.write_str("Unreadable"),
        }
    }
}

/// The key of the Chromium user data folder that holds `Local State`.
pub fn profile_key(user_data: &Path) -> Result<Key, String> {
    let text = std::fs::read_to_string(user_data.join("Local State"))
        .map_err(|e| format!("no Local State in {}: {e}", user_data.display()))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("Local State unreadable: {e}"))?;
    let b64 = json.pointer("/os_crypt/encrypted_key").and_then(|v| v.as_str()).ok_or("no profile key")?;
    let wrapped = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| format!("profile key: {e}"))?;
    let wrapped = wrapped.strip_prefix(b"DPAPI").ok_or("profile key is not DPAPI-wrapped")?;
    let mut raw = unprotect(wrapped).ok_or("this Windows user can't open the profile key")?;
    let key = <[u8; 32]>::try_from(raw.as_slice()).map(Key).map_err(|_| "profile key has the wrong length".to_string());
    raw.zeroize();
    key
}

/// Opens a sealed cookie or password value.
pub fn open(key: Option<&Key>, blob: &[u8]) -> Opened {
    if blob.is_empty() { return Opened::Plain(Vec::new()) }
    if blob.starts_with(b"v20") { return Opened::AppBound }
    if blob.starts_with(b"v10") || blob.starts_with(b"v11") {
        let Some(key) = key else { return Opened::Unreadable };
        if blob.len() < 3 + 12 + 16 { return Opened::Unreadable }
        let cipher = Aes256Gcm::new_from_slice(&key.0).expect("32-byte key");
        let Ok(nonce) = Nonce::try_from(&blob[3..15]) else { return Opened::Unreadable };
        return match cipher.decrypt(&nonce, &blob[15..]) {
            Ok(plain) => Opened::Plain(plain),
            Err(_) => Opened::Unreadable,
        };
    }
    // Before v10: DPAPI directly.
    unprotect(blob).map_or(Opened::Unreadable, Opened::Plain)
}

/// Seals a value as Chromium writes it (v10, a fresh nonce).
pub fn seal(key: &Key, plain: &[u8]) -> Vec<u8> {
    let cipher = Aes256Gcm::new_from_slice(&key.0).expect("32-byte key");
    let nonce = Nonce::generate();
    let sealed = cipher.encrypt(&nonce, plain).expect("AES-GCM sealing does not fail");
    let mut out = Vec::with_capacity(3 + 12 + sealed.len());
    out.extend_from_slice(b"v10");
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    out
}

/// DPAPI for this Windows user: what the import keeps on disk between steps is sealed with it.
#[cfg(windows)]
pub fn protect(data: &[u8]) -> Option<Vec<u8>> { dpapi(data, true) }

#[cfg(windows)]
pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> { dpapi(data, false) }

#[cfg(windows)]
fn dpapi(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: input points at `data` for the call; output is filled by the API and freed below.
    let ok = unsafe {
        if seal {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if ok == 0 || output.pbData.is_null() { return None }
    // SAFETY: the API returned cbData bytes at pbData, allocated with LocalAlloc and ours alone.
    let given = unsafe { std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
    let out = given.to_vec();
    // What was opened doesn't stay behind in freed memory.
    given.zeroize();
    // SAFETY: pbData came from LocalAlloc inside the API.
    unsafe { LocalFree(output.pbData as _) };
    Some(out)
}

#[cfg(not(windows))]
pub fn protect(_data: &[u8]) -> Option<Vec<u8>> { None }

#[cfg(not(windows))]
pub fn unprotect(_data: &[u8]) -> Option<Vec<u8>> { None }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_values_open_with_their_key() {
        let key = Key([7; 32]);
        let sealed = seal(&key, b"hunter2");
        assert!(sealed.starts_with(b"v10"));
        assert_eq!(open(Some(&key), &sealed), Opened::Plain(b"hunter2".to_vec()));
        assert_eq!(open(Some(&Key([8; 32])), &sealed), Opened::Unreadable);
        assert_eq!(open(Some(&key), b"v20abcdefghijklmnopqrstuvwxyz0123"), Opened::AppBound);
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trips_for_this_user() {
        let sealed = protect(b"session").expect("protect");
        assert_eq!(unprotect(&sealed).as_deref(), Some(&b"session"[..]));
    }
}
