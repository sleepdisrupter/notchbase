//! Gemini CLI quota, read the way the CLI's own `/stats` reads it.
//!
//! Sources (the Gemini CLI is open source, Apache-2.0, https://github.com/google-gemini/gemini-cli):
//! - `packages/core/src/code_assist/server.ts`: `retrieveUserQuota` is `POST https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota`
//!   with `{project}`, and `loadCodeAssist` is the same host and version, which names the project.
//! - `packages/core/src/code_assist/types.ts`: the request and reply shapes (`BucketInfo`).
//! - `packages/core/src/code_assist/oauth-credential-storage.ts`: where the login lives (Keychain item
//!   `gemini-cli-oauth`, account `main-account`, or the older `oauth_creds.json`).
//!
//! The endpoint is Google's internal Code Assist API, not a public one, so this source is marked fragile.
//!
//! notchbase never renews the login itself: that would mean using the Gemini CLI's own OAuth client. When the stored
//! access token has lapsed the row says to open the Gemini CLI, which renews and stores it, and the next read works.

mod credentials;
mod response;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use serde_json::json;

use crate::http::{self, Body, Request, Transport};
use crate::remote::{Fetched, Fetcher};
use crate::source::UsageSource;
use credentials::{Found, Token};

const BASE: &str = "https://cloudcode-pa.googleapis.com/v1internal";
const KEYCHAIN_DENIED: &str = "Allow Keychain access to read Gemini usage";
const KEYCHAIN_HOLD: Duration = Duration::from_secs(6 * 3600);
const NO_PROJECT: &str = "Gemini hasn't named a project for this login";

pub(crate) fn source() -> UsageSource {
    UsageSource::new("gemini", "Gemini", true)
}

pub(crate) struct Gemini {
    /// The CLI's folder, `~/.gemini`.
    dir: Option<PathBuf>,
    keychain: bool,
    /// GOOGLE_CLOUD_PROJECT, which the CLI prefers over the one Code Assist names.
    project_env: Option<String>,
    net: Box<dyn Transport>,
    token: Option<Token>,
    project: Option<String>,
}

impl Gemini {
    pub(crate) fn system() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let home = var("GEMINI_CLI_HOME").or_else(|| var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }));
        let project = ["GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_PROJECT_ID"]
            .into_iter()
            .find_map(var)
            .and_then(|value| value.into_string().ok());
        Self::with(home.map(|home| PathBuf::from(home).join(".gemini")), true, project, Box::new(http::Live))
    }

    pub(crate) fn with(dir: Option<PathBuf>, keychain: bool, project: Option<String>, net: Box<dyn Transport>) -> Self {
        Self { dir, keychain, project_env: project, net, token: None, project: None }
    }

    fn access(&mut self, now: SystemTime) -> Result<String, Fetched> {
        if let Some(token) = self.token.as_ref().filter(|token| token.usable(now)) {
            return Ok(token.access.clone());
        }
        self.token = None;
        let found = match credentials::load(self.dir.as_deref(), self.keychain) {
            Found::Token(token) => token,
            Found::Missing => return Err(Fetched::SignedOut),
            Found::Denied => {
                return Err(Fetched::Failed { message: KEYCHAIN_DENIED.to_owned(), retry_after: Some(KEYCHAIN_HOLD) });
            }
        };
        // A lapsed token is the CLI's to renew: it does that the next time it runs.
        if !found.usable(now) {
            return Err(Fetched::Expired);
        }
        let access = found.access.clone();
        self.token = Some(found);
        Ok(access)
    }

    fn project(&mut self, access: &str) -> Result<String, Fetched> {
        if let Some(project) = self.project_env.clone().or_else(|| self.project.clone()) {
            return Ok(project);
        }
        let body = json!({"metadata": {"ideType": "IDE_UNSPECIFIED", "platform": "PLATFORM_UNSPECIFIED", "pluginType": "GEMINI"}});
        let reply = self.call("loadCodeAssist", access, body)?;
        let project = response::project(&reply).ok_or_else(|| Fetched::failed(NO_PROJECT))?;
        self.project = Some(project.clone());
        Ok(project)
    }

    fn call(&self, method: &str, access: &str, body: serde_json::Value) -> Result<String, Fetched> {
        let url = format!("{BASE}:{method}");
        let request = Request {
            url: &url,
            headers: vec![("Authorization", format!("Bearer {access}")), ("Accept", "application/json".into())],
            body: Body::Json(body.to_string()),
        };
        let reply = self.net.send(&request).map_err(|err| http::unreachable(err, "Google"))?;
        if reply.status == 200 { Ok(reply.body) } else { Err(http::refused(&reply, "Gemini")) }
    }

    fn windows(&mut self, now: SystemTime) -> Result<Fetched, Fetched> {
        let access = self.access(now)?;
        let project = self.project(&access)?;
        let body = self.call("retrieveUserQuota", &access, json!({"project": project}))?;
        response::windows(&body).map(Fetched::Windows).ok_or_else(|| Fetched::failed("Unexpected response from Google"))
    }
}

impl Fetcher for Gemini {
    fn fetch(&mut self, now: SystemTime) -> Fetched {
        let mut result = self.windows(now).unwrap_or_else(|failed| failed);
        if matches!(result, Fetched::Expired) && self.token.take().is_some() {
            // The cached login may be out of date: read the CLI's again, once.
            result = self.windows(now).unwrap_or_else(|failed| failed);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::http::NetError;
    use crate::http::script::{Script, ok, status};
    use crate::lock;

    const QUOTA: &str = include_str!("../../fixtures/gemini-quota.json");
    const LOAD: &str = include_str!("../../fixtures/gemini-load-code-assist.json");
    const CREDS: &str = include_str!("../../fixtures/gemini-oauth-creds.json");
    // 2026-12-01, before the fixture login's expiry.
    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_795_000_000)
    }

    struct Home(PathBuf);

    impl Home {
        fn with(creds: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "notchbase-gemini-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("oauth_creds.json"), creds).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn gemini(home: &Home, script: &Script, project: Option<&str>) -> Gemini {
        Gemini::with(Some(home.path().to_path_buf()), false, project.map(str::to_owned), Box::new(script.clone()))
    }

    fn labels(fetched: Fetched) -> Vec<String> {
        match fetched {
            Fetched::Windows(windows) => windows.into_iter().map(|w| w.label).collect(),
            _ => panic!("expected windows"),
        }
    }

    #[test]
    fn asks_for_the_project_then_the_quota_with_the_clis_own_token() {
        let home = Home::with(CREDS);
        let script = Script::of(vec![ok(LOAD), ok(QUOTA)]);
        let mut gemini = gemini(&home, &script, None);
        assert_eq!(labels(gemini.fetch(now())), ["gemini-2.5-flash", "gemini-2.5-pro"]);
        assert_eq!(
            script.urls(),
            [
                "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist",
                "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota"
            ]
        );
        let seen = lock(&script.seen);
        assert!(
            seen.iter()
                .all(|(_, headers, _)| headers.contains(&("Authorization", "Bearer ya29.fixture-access".into())))
        );
        assert_eq!(seen[1].2, r#"{"project":"tidy-grove-4f2a1"}"#);
        drop(seen);
        let again = Script::of(vec![ok(QUOTA)]);
        gemini.net = Box::new(again.clone());
        assert_eq!(labels(gemini.fetch(now())).len(), 2);
        assert_eq!(again.urls().len(), 1, "the project is remembered");
    }

    #[test]
    fn the_environment_project_skips_the_lookup() {
        let home = Home::with(CREDS);
        let script = Script::of(vec![ok(QUOTA)]);
        let mut gemini = gemini(&home, &script, Some("my-own-project"));
        gemini.fetch(now());
        assert_eq!(script.urls(), ["https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota"]);
        assert_eq!(lock(&script.seen)[0].2, r#"{"project":"my-own-project"}"#);
    }

    #[test]
    fn a_lapsed_token_is_never_renewed_here() {
        let lapsed = CREDS.replace("1796000000000", "1000");
        let home = Home::with(&lapsed);
        let script = Script::default();
        let mut gemini = gemini(&home, &script, Some("p"));
        assert!(matches!(gemini.fetch(now()), Fetched::Expired));
        assert!(script.urls().is_empty(), "no request, and above all none to Google's token endpoint");
        let on_disk = std::fs::read_to_string(home.path().join("oauth_creds.json")).unwrap();
        assert_eq!(on_disk, lapsed, "the CLI's file is never written");
        let no_refresh = r#"{"access_token": "a", "expiry_date": 1000}"#;
        let home = Home::with(no_refresh);
        assert!(matches!(self::gemini(&home, &Script::default(), Some("p")).fetch(now()), Fetched::Expired));
    }

    #[test]
    fn the_cli_renewing_its_login_fixes_the_row_on_the_next_read() {
        let home = Home::with(&CREDS.replace("1796000000000", "1000"));
        let script = Script::of(vec![ok(QUOTA)]);
        let mut gemini = gemini(&home, &script, Some("p"));
        assert!(matches!(gemini.fetch(now()), Fetched::Expired));
        std::fs::write(home.path().join("oauth_creds.json"), CREDS).unwrap();
        assert_eq!(labels(gemini.fetch(now())).len(), 2);
    }

    #[test]
    fn a_rejected_token_is_retried_once_from_the_clis_file() {
        let home = Home::with(CREDS);
        let script = Script::of(vec![status(401, None), ok(QUOTA)]);
        let mut gemini = gemini(&home, &script, Some("p"));
        assert_eq!(labels(gemini.fetch(now())).len(), 2);
        let refused = Script::of(vec![status(401, None), status(401, None)]);
        gemini.token = None;
        gemini.net = Box::new(refused.clone());
        assert!(matches!(gemini.fetch(now()), Fetched::Expired));
        assert_eq!(refused.urls().len(), 2, "one retry, not a loop");
    }

    #[test]
    fn no_login_rate_limits_and_offline_read_plainly() {
        let empty = std::env::temp_dir().join("notchbase-gemini-nothing-here");
        let mut nobody = Gemini::with(Some(empty), false, None, Box::new(Script::default()));
        assert!(matches!(nobody.fetch(now()), Fetched::SignedOut));
        let home = Home::with(CREDS);
        let limited = Script::of(vec![status(429, Some(120))]);
        let Fetched::Failed { message, retry_after } = gemini(&home, &limited, Some("p")).fetch(now()) else {
            panic!()
        };
        assert_eq!((message.as_str(), retry_after), ("Rate limited, try again later", Some(Duration::from_secs(120))));
        let offline = Script::of(vec![Err(NetError::Offline)]);
        let Fetched::Failed { message, .. } = gemini(&home, &offline, Some("p")).fetch(now()) else { panic!() };
        assert_eq!(message, "Can't reach Google");
        let nonsense = Script::of(vec![ok("<html>")]);
        let Fetched::Failed { message, .. } = gemini(&home, &nonsense, Some("p")).fetch(now()) else { panic!() };
        assert_eq!(message, "Unexpected response from Google");
        let no_project = Script::of(vec![ok("{}")]);
        let Fetched::Failed { message, .. } = gemini(&home, &no_project, None).fetch(now()) else { panic!() };
        assert_eq!(message, NO_PROJECT);
    }
}
