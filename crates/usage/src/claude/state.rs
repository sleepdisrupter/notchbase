//! What the Claude card shows and how failures are held off. Errors never replace numbers less than 30 minutes old,
//! and a Retry-After or a Keychain refusal pauses automatic requests.

use std::time::{Duration, Instant, SystemTime};

use crate::schedule::Request;

use super::PlanUsage;
use super::credentials::Credentials;
use super::desktop;

const KEEP_STALE: Duration = Duration::from_secs(30 * 60);
const DOCK_API_GAP: Duration = Duration::from_secs(5 * 60);
const ACTIVITY_API_GAP: Duration = Duration::from_secs(60);
const KEYCHAIN_DENIED: &str = "Allow Keychain access to read Claude usage";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Hold {
    #[default]
    None,
    Until(Instant),
    UntilAsked,
}

#[derive(Debug, PartialEq)]
pub(super) enum Outcome {
    Ready(PlanUsage),
    Stale(PlanUsage),
    Unchanged,
    SignedOut,
    Expired,
    KeychainDenied,
    Failed { message: String, retry_after: Option<Duration> },
}

impl Outcome {
    pub(super) fn failed(message: impl Into<String>) -> Self {
        Outcome::Failed { message: message.into(), retry_after: None }
    }
}

#[derive(Default)]
pub(super) struct Shared {
    pub(super) usage: PlanUsage,
    pub(super) version: u64,
    pub(super) in_flight: bool,
    pub(super) hold: Hold,
    pub(super) last_api: Option<Instant>,
    pub(super) cached: Option<Credentials>,
    pub(super) history: Option<desktop::Cache>,
    pub(super) statusline_at: Option<SystemTime>,
}

impl Shared {
    pub(super) fn due(&self, request: Request, now: Instant) -> Option<Instant> {
        if request == Request::Local {
            return Some(now);
        }
        self.api_due(request, now).or((self.hold == Hold::UntilAsked).then_some(now))
    }

    pub(super) fn api_due(&self, request: Request, now: Instant) -> Option<Instant> {
        let gap = if request == Request::Local { DOCK_API_GAP } else { ACTIVITY_API_GAP };
        let at = self.last_api.map_or(now, |last| last + gap);
        match self.hold {
            Hold::UntilAsked if request != Request::Manual => None,
            Hold::Until(until) => Some(at.max(until)),
            _ => Some(at),
        }
    }

    pub(super) fn note_hold(&mut self, outcome: &Outcome, now: Instant) {
        match outcome {
            Outcome::KeychainDenied => self.hold = Hold::UntilAsked,
            Outcome::Failed { retry_after: Some(wait), .. } => {
                self.hold = now.checked_add(*wait).map_or(Hold::UntilAsked, Hold::Until)
            }
            _ => {}
        }
    }

    pub(super) fn apply(&mut self, outcome: Outcome, now: Instant) {
        self.note_hold(&outcome, now);
        let next = match outcome {
            Outcome::Unchanged => return,
            Outcome::Ready(usage) | Outcome::Stale(usage) if self.shows_newer_than(&usage) => return,
            Outcome::Ready(usage) | Outcome::Stale(usage) => usage,
            _ if self.has_recent_numbers() => return,
            Outcome::SignedOut => PlanUsage::SignedOut,
            Outcome::Expired => PlanUsage::Expired,
            Outcome::KeychainDenied => PlanUsage::Error(KEYCHAIN_DENIED.to_owned()),
            Outcome::Failed { message, .. } => PlanUsage::Error(message),
        };
        if next != self.usage {
            self.usage = next;
            self.version += 1;
        }
    }

    fn shows_newer_than(&self, stale: &PlanUsage) -> bool {
        matches!(
            (&self.usage, stale),
            (PlanUsage::Ready { fetched_at: current, .. }, PlanUsage::Ready { fetched_at: stale, .. })
                if current > stale
        )
    }

    fn has_recent_numbers(&self) -> bool {
        matches!(&self.usage, PlanUsage::Ready { fetched_at, .. }
            if fetched_at.elapsed().map_or(true, |age| age < KEEP_STALE))
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn ready_at(fetched_at: SystemTime) -> PlanUsage {
        PlanUsage::Ready { five_hour: None, weekly: None, fetched_at }
    }

    fn ready(secs: u64) -> PlanUsage {
        ready_at(UNIX_EPOCH + Duration::from_secs(secs))
    }

    #[test]
    fn failures_keep_recent_data() {
        let mut shared = Shared::default();
        let now = Instant::now();
        shared.apply(Outcome::failed("Can't reach Anthropic"), now);
        assert_eq!(shared.usage, PlanUsage::Error("Can't reach Anthropic".into()));

        let recent = ready_at(SystemTime::now());
        shared.apply(Outcome::Ready(recent.clone()), now);
        let version = shared.version;
        shared.apply(
            Outcome::Failed {
                message: "Rate limited, try again later".into(),
                retry_after: Some(Duration::from_secs(90)),
            },
            now,
        );
        assert_eq!(shared.usage, recent, "recent data survives a failed refresh");
        assert_eq!(shared.version, version);
        assert_eq!(shared.hold, Hold::Until(now + Duration::from_secs(90)));

        shared.apply(Outcome::Expired, now);
        assert_eq!(shared.usage, recent);
        shared.apply(Outcome::KeychainDenied, now);
        assert_eq!(shared.usage, recent);
        assert_eq!(shared.hold, Hold::UntilAsked);

        let mut shared = Shared::default();
        shared.apply(Outcome::Ready(ready_at(SystemTime::now() - Duration::from_secs(3600))), now);
        shared.apply(Outcome::Expired, now);
        assert_eq!(shared.usage, PlanUsage::Expired, "old numbers give way to the reason");
        shared.apply(Outcome::KeychainDenied, now);
        assert_eq!(shared.usage, PlanUsage::Error(KEYCHAIN_DENIED.into()));
    }

    #[test]
    fn stale_never_replaces_newer() {
        let now = Instant::now();
        let mut shared = Shared::default();
        shared.apply(Outcome::Stale(ready(100)), now);
        assert_eq!(shared.usage, ready(100));
        shared.apply(Outcome::Expired, now);
        shared.apply(Outcome::Stale(ready(100)), now);
        assert_eq!(shared.usage, ready(100));
        shared.apply(Outcome::Ready(ready(500)), now);
        shared.apply(Outcome::Stale(ready(100)), now);
        assert_eq!(shared.usage, ready(500));
        shared.apply(Outcome::Stale(ready(600)), now);
        assert_eq!(shared.usage, ready(600));
        let version = shared.version;
        shared.apply(Outcome::Unchanged, now);
        assert_eq!((shared.usage.clone(), shared.version), (ready(600), version));
    }

    #[test]
    fn requests_share_a_gap_and_manual_respects_retry_after() {
        let now = Instant::now();
        let mut shared = Shared { last_api: Some(now), ..Shared::default() };
        for request in [Request::Open, Request::Activity, Request::Manual] {
            assert_eq!(shared.due(request, now), Some(now + ACTIVITY_API_GAP));
        }
        let retry_after = Duration::from_secs(86_400);
        shared.note_hold(&Outcome::Failed { message: String::new(), retry_after: Some(retry_after) }, now);
        assert_eq!(shared.due(Request::Manual, now), Some(now + retry_after));
        shared.hold = Hold::UntilAsked;
        assert_eq!(shared.api_due(Request::Activity, now), None);
        assert_eq!(shared.api_due(Request::Manual, now), Some(now + ACTIVITY_API_GAP));
    }
}
