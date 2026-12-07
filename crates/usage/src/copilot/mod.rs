//! GitHub Copilot's premium-request allowance, from the same endpoint the Copilot editor plugins call for their quota
//! display: `GET https://api.github.com/copilot_internal/user`, answered with `quota_snapshots`.
//!
//! This endpoint is not in GitHub's REST documentation (the documented billing endpoints need a billing-scoped token
//! that no Copilot login has), so the source is marked fragile and only runs when Copilot is switched on. Its reply
//! shape is the one the open-source CodexBar documents (https://github.com/steipete/CodexBar/blob/main/docs/copilot.md).
//! The login is read from the editor plugins' `apps.json` or `hosts.json` (`~/.config/github-copilot`, on Windows
//! `%LOCALAPPDATA%\github-copilot`), read-only. The Copilot CLI keeps its login elsewhere, which isn't read.

mod credentials;
mod response;

use std::path::PathBuf;
use std::time::SystemTime;

use crate::http::{self, Body, Request, Transport};
use crate::remote::{Fetched, Fetcher};
use crate::source::UsageSource;

const URL: &str = "https://api.github.com/copilot_internal/user";
const API_VERSION: &str = "2025-04-01";

pub(crate) fn source() -> UsageSource {
    UsageSource::new("copilot", "Copilot", true)
}

pub(crate) struct Copilot {
    dir: Option<PathBuf>,
    net: Box<dyn Transport>,
}

impl Copilot {
    pub(crate) fn system() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let dir = if cfg!(windows) {
            var("LOCALAPPDATA")
        } else {
            var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|home| home.join(".config")))
        };
        Self::with(dir.map(|dir| dir.join("github-copilot")), Box::new(http::Live))
    }

    pub(crate) fn with(dir: Option<PathBuf>, net: Box<dyn Transport>) -> Self {
        Self { dir, net }
    }
}

impl Fetcher for Copilot {
    fn fetch(&mut self, _now: SystemTime) -> Fetched {
        let Some(token) = self.dir.as_deref().and_then(credentials::load) else { return Fetched::SignedOut };
        let request = Request {
            url: URL,
            headers: vec![
                ("Authorization", format!("token {}", token.0)),
                ("Accept", "application/json".into()),
                ("X-GitHub-Api-Version", API_VERSION.into()),
                ("Editor-Version", concat!("notchbase/", env!("CARGO_PKG_VERSION")).into()),
                ("Editor-Plugin-Version", concat!("notchbase-usage/", env!("CARGO_PKG_VERSION")).into()),
            ],
            body: Body::None,
        };
        match self.net.send(&request) {
            Ok(reply) if reply.status == 200 => response::windows(&reply.body)
                .map_or_else(|| Fetched::failed("Unexpected response from GitHub"), Fetched::Windows),
            Ok(reply) => http::refused(&reply, "GitHub"),
            Err(err) => http::unreachable(err, "GitHub"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::http::NetError;
    use crate::http::script::{Script, ok, status};
    use crate::lock;

    const USER: &str = include_str!("../../fixtures/copilot-user.json");

    struct Home(PathBuf);

    impl Home {
        fn new(apps: Option<&str>) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "notchbase-copilot-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            if let Some(apps) = apps {
                std::fs::write(dir.join("apps.json"), apps).unwrap();
            }
            Self(dir)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn copilot(home: &Home, script: &Script) -> Copilot {
        Copilot::with(Some(home.0.clone()), Box::new(script.clone()))
    }

    #[test]
    fn reads_the_allowance_with_the_plugins_login() {
        let home = Home::new(Some(include_str!("../../fixtures/copilot-apps.json")));
        let script = Script::of(vec![ok(USER)]);
        let Fetched::Windows(windows) = copilot(&home, &script).fetch(SystemTime::now()) else { panic!() };
        assert_eq!(windows[0].label, "Premium requests");
        assert_eq!(script.urls(), ["https://api.github.com/copilot_internal/user"]);
        let seen = lock(&script.seen);
        assert!(seen[0].1.contains(&("Authorization", "token ghu_fixtureToken123".into())));
        assert!(seen[0].1.iter().any(|(name, value)| *name == "Editor-Version" && value.starts_with("notchbase/")));
    }

    #[test]
    fn no_login_expired_rate_limited_and_offline_read_plainly() {
        let nobody = Home::new(None);
        assert!(matches!(copilot(&nobody, &Script::default()).fetch(SystemTime::now()), Fetched::SignedOut));
        assert!(matches!(
            Copilot::with(None, Box::new(Script::default())).fetch(SystemTime::now()),
            Fetched::SignedOut
        ));
        let home = Home::new(Some(include_str!("../../fixtures/copilot-apps.json")));
        let run = |reply| copilot(&home, &Script::of(vec![reply])).fetch(SystemTime::now());
        assert!(matches!(run(status(401, None)), Fetched::Expired));
        let Fetched::Failed { retry_after, .. } = run(status(429, Some(300))) else { panic!() };
        assert_eq!(retry_after, Some(Duration::from_secs(300)));
        let Fetched::Failed { message, .. } = run(Err(NetError::Offline)) else { panic!() };
        assert_eq!(message, "Can't reach GitHub");
        let Fetched::Failed { message, .. } = run(ok("{}")) else { panic!() };
        assert_eq!(message, "Unexpected response from GitHub");
        let Fetched::Failed { message, .. } = run(status(404, None)) else { panic!() };
        assert_eq!(
            message, "Unexpected response (HTTP 404)",
            "a vanished endpoint reads as a failure, not a login problem"
        );
    }
}
