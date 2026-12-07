//! The Gemini CLI's Google login, read where the CLI keeps it: `oauth_creds.json` in its folder, or on a Mac the
//! Keychain item the current CLI moved it to. Read-only. Only the access token and its expiry are kept: the refresh
//! token is the CLI's, and is never read into memory here. The debug form is redacted.

use std::fmt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

const FILE_NAME: &str = "oauth_creds.json";
const MAX_FILE_BYTES: u64 = 256 * 1024;
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "gemini-cli-oauth";
#[cfg(target_os = "macos")]
const KEYCHAIN_ACCOUNT: &str = "main-account";

#[derive(Clone, PartialEq)]
pub(super) struct Token {
    pub(super) access: String,
    pub(super) expires_at: Option<SystemTime>,
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Token").field("expires_at", &self.expires_at).finish_non_exhaustive()
    }
}

impl Token {
    /// Whether the access token still has a minute left.
    pub(super) fn usable(&self, now: SystemTime) -> bool {
        self.expires_at.is_none_or(|at| at > now + Duration::from_secs(60))
    }

    fn from_millis(access: &Value, expires: Option<&Value>) -> Option<Self> {
        let access = access.as_str()?.trim();
        if access.is_empty() {
            return None;
        }
        let expires_at = expires
            .and_then(Value::as_f64)
            .filter(|ms| *ms >= 0.0)
            .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms as u64)));
        Some(Self { access: access.to_owned(), expires_at })
    }

    /// The format of `oauth_creds.json`.
    pub(super) fn from_file(json: &str) -> Option<Self> {
        let root: Value = serde_json::from_str(json.trim()).ok()?;
        Self::from_millis(root.get("access_token")?, root.get("expiry_date"))
    }

    /// The format of the Keychain item, which only a Mac has.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn from_keychain(json: &str) -> Option<Self> {
        let root: Value = serde_json::from_str(json.trim()).ok()?;
        let token = root.get("token")?;
        Self::from_millis(token.get("accessToken")?, token.get("expiresAt"))
    }
}

pub(super) enum Found {
    Token(Token),
    Missing,
    /// The Keychain said no, so asking again now would only raise the prompt again.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Denied,
}

pub(super) fn load(dir: Option<&Path>, keychain: bool) -> Found {
    if let Some(token) = dir.and_then(read_file) {
        return Found::Token(token);
    }
    if keychain {
        return from_keychain();
    }
    Found::Missing
}

fn read_file(dir: &Path) -> Option<Token> {
    let path = dir.join(FILE_NAME);
    if std::fs::metadata(&path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    Token::from_file(&std::fs::read_to_string(path).ok()?)
}

#[cfg(target_os = "macos")]
fn from_keychain() -> Found {
    use std::process::{Command, Stdio};

    const ITEM_NOT_FOUND: i32 = 44;
    let output = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", KEYCHAIN_ACCOUNT, "-w"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match output {
        Ok(out) if out.status.success() => String::from_utf8(out.stdout)
            .ok()
            .and_then(|text| Token::from_keychain(&text))
            .map_or(Found::Missing, Found::Token),
        Ok(out) if out.status.code() == Some(ITEM_NOT_FOUND) => Found::Missing,
        Ok(_) => Found::Denied,
        Err(_) => Found::Missing,
    }
}

#[cfg(not(target_os = "macos"))]
fn from_keychain() -> Found {
    Found::Missing
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = include_str!("../../fixtures/gemini-oauth-creds.json");
    const KEYCHAIN: &str = include_str!("../../fixtures/gemini-keychain.json");

    fn at(ms: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(ms)
    }

    #[test]
    fn both_formats_carry_the_same_two_fields() {
        let file = Token::from_file(FILE).unwrap();
        assert_eq!(file.access, "ya29.fixture-access");
        assert_eq!(file.expires_at, Some(at(1_796_000_000_000)));
        let keychain = Token::from_keychain(KEYCHAIN).unwrap();
        assert_eq!(keychain.access, "ya29.fixture-keychain");
        assert_eq!(keychain.expires_at, file.expires_at);
        for bad in ["", "{", "[]", r#"{"access_token": ""}"#, r#"{"access_token": 5}"#] {
            assert_eq!(Token::from_file(bad), None, "{bad:?}");
        }
        assert_eq!(Token::from_keychain(FILE), None, "the file's shape isn't the Keychain's");
    }

    #[test]
    fn a_token_is_usable_until_its_last_minute() {
        let token = Token { access: "a".into(), expires_at: Some(at(100_000)) };
        assert!(token.usable(at(39_999)));
        assert!(!token.usable(at(40_001)));
        assert!(Token { expires_at: None, ..token }.usable(at(u64::MAX / 4)));
    }

    #[test]
    fn debug_never_shows_the_token() {
        let token = Token::from_file(FILE).unwrap();
        let text = format!("{token:?}");
        assert!(!text.contains("fixture"), "{text}");
    }

    #[test]
    fn the_file_is_found_in_the_given_folder_only() {
        let dir = std::env::temp_dir().join(format!("notchbase-gemini-creds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(load(Some(&dir), false), Found::Missing));
        std::fs::write(dir.join(FILE_NAME), FILE).unwrap();
        assert!(matches!(load(Some(&dir), false), Found::Token(token) if token.access == "ya29.fixture-access"));
        std::fs::write(dir.join(FILE_NAME), "{").unwrap();
        assert!(matches!(load(Some(&dir), false), Found::Missing), "a broken file counts as no login");
        assert!(matches!(load(None, false), Found::Missing));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
