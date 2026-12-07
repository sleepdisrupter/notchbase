//! The GitHub login the Copilot editor plugins keep, `apps.json` (or the older `hosts.json`) in their config folder.
//! Read-only. Only a github.com login counts: an enterprise host would need its own API address. Redacted in Debug.

use std::fmt;
use std::path::Path;

use serde_json::Value;

const FILES: [&str; 2] = ["apps.json", "hosts.json"];
const MAX_FILE_BYTES: u64 = 256 * 1024;

#[derive(PartialEq)]
pub(super) struct Token(pub(super) String);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

pub(super) fn load(dir: &Path) -> Option<Token> {
    FILES.iter().find_map(|name| {
        let path = dir.join(name);
        if std::fs::metadata(&path).ok()?.len() > MAX_FILE_BYTES {
            return None;
        }
        parse(&std::fs::read_to_string(path).ok()?)
    })
}

pub(super) fn parse(json: &str) -> Option<Token> {
    let root: Value = serde_json::from_str(json.trim()).ok()?;
    root.as_object()?
        .iter()
        .filter(|(host, _)| host.as_str() == "github.com" || host.starts_with("github.com:"))
        .filter_map(|(_, login)| login.get("oauth_token")?.as_str())
        .map(str::trim)
        .find(|token| !token.is_empty())
        .map(|token| Token(token.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_github_com_login_counts() {
        let apps = parse(include_str!("../../fixtures/copilot-apps.json")).unwrap();
        assert_eq!(apps.0, "ghu_fixtureToken123");
        let hosts = parse(include_str!("../../fixtures/copilot-hosts.json")).unwrap();
        assert_eq!(hosts.0, "gho_legacyFixture");
        assert_eq!(parse(r#"{"ghe.example.com:x": {"oauth_token": "t"}}"#), None);
        assert_eq!(parse(r#"{"github.com": {"oauth_token": " "}}"#), None);
        assert_eq!(parse("["), None);
        assert!(!format!("{apps:?}").contains("ghu_"));
    }

    #[test]
    fn apps_json_is_read_before_hosts_json() {
        let dir = std::env::temp_dir().join(format!("notchbase-copilot-creds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir), None);
        std::fs::write(dir.join("hosts.json"), include_str!("../../fixtures/copilot-hosts.json")).unwrap();
        assert_eq!(load(&dir).unwrap().0, "gho_legacyFixture");
        std::fs::write(dir.join("apps.json"), include_str!("../../fixtures/copilot-apps.json")).unwrap();
        assert_eq!(load(&dir).unwrap().0, "ghu_fixtureToken123");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
