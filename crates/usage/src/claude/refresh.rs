//! Reads local usage first and asks for newer account usage when the triggering event warrants it.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::schedule::Request;

use super::credentials::Credentials;
use super::desktop::{self, History};
use super::state::{Outcome, Shared};
use super::{USAGE_STALE_AFTER, api, lock};

const PUSH_FRESH: Duration = Duration::from_secs(10);
const APP_FILE_UNREADABLE: &str = "Couldn't read usage from the Claude app";

pub(super) fn refresh(shared: &Mutex<Shared>, request: Request) {
    let mut job = Job::take(&mut lock(shared), request, Instant::now(), SystemTime::now());
    let outcome = job.run();
    job.finish(&mut lock(shared), outcome, Instant::now());
}

struct Job {
    now: SystemTime,
    local_freshness: Duration,
    api_due: bool,
    statusline_fresh: bool,
    started: Instant,
    history: Option<desktop::Cache>,
    credentials: Option<Credentials>,
    api_outcome: Option<Outcome>,
}

impl Job {
    fn take(shared: &mut Shared, request: Request, started: Instant, now: SystemTime) -> Self {
        let local_freshness = if request == Request::Local { USAGE_STALE_AFTER } else { PUSH_FRESH };
        Self {
            now,
            local_freshness,
            api_due: shared.api_due(request, started).is_some_and(|at| at <= started),
            statusline_fresh: shared.statusline_at.is_some_and(|at| is_fresh(at, now, PUSH_FRESH)),
            started,
            history: shared.history.take(),
            credentials: shared.cached.take(),
            api_outcome: None,
        }
    }

    fn run(&mut self) -> Outcome {
        if self.statusline_fresh {
            return Outcome::Unchanged;
        }
        match desktop::load(&mut self.history) {
            History::Found(file) if is_fresh(file.at, self.now, self.local_freshness) => Outcome::Ready(file.into()),
            history if self.api_due => self.ask_api(history),
            History::Found(file) => Outcome::Stale(file.into()),
            History::Unreadable | History::Missing => Outcome::Unchanged,
        }
    }

    fn ask_api(&mut self, history: History) -> Outcome {
        let (api, credentials) = api::fetch(self.credentials.take());
        self.credentials = credentials;
        match (api, history) {
            (Outcome::Ready(usage), _) => {
                self.api_outcome = Some(Outcome::Unchanged);
                Outcome::Ready(usage)
            }
            (outcome, history) => {
                let shown = match history {
                    History::Found(file) => Outcome::Stale(file.into()),
                    History::Unreadable if matches!(outcome, Outcome::Expired | Outcome::SignedOut) => {
                        Outcome::failed(APP_FILE_UNREADABLE)
                    }
                    _ => Outcome::Unchanged,
                };
                if shown == Outcome::Unchanged {
                    // Let the single outcome set both the message and the retry hold.
                    self.api_outcome = Some(Outcome::Unchanged);
                    outcome
                } else {
                    self.api_outcome = Some(outcome);
                    shown
                }
            }
        }
    }

    fn finish(self, shared: &mut Shared, outcome: Outcome, finished: Instant) {
        shared.history = self.history;
        shared.cached = self.credentials;
        if let Some(api) = self.api_outcome {
            shared.last_api = Some(self.started);
            shared.note_hold(&api, finished);
        }
        // Status-line data arriving during the request remains the product's direct observation.
        if shared.statusline_at.is_some_and(|at| at >= self.now) {
            shared.note_hold(&outcome, finished);
        } else {
            shared.apply(outcome, finished);
        }
    }
}

fn is_fresh(at: SystemTime, now: SystemTime, max_age: Duration) -> bool {
    now.duration_since(at).map_or(true, |age| age <= max_age)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::state::Hold;

    #[test]
    fn fresh_statusline_and_cached_desktop_have_different_freshness() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(3600);
        let sample = now - Duration::from_secs(20);
        assert!(!is_fresh(sample, now, PUSH_FRESH));
        assert!(is_fresh(sample, now, USAGE_STALE_AFTER));
        assert!(is_fresh(now + Duration::from_secs(1), now, PUSH_FRESH));
    }

    #[test]
    fn cooldown_starts_when_the_server_replies() {
        let start = Instant::now();
        let end = start + Duration::from_secs(9);
        let mut shared = Shared::default();
        let mut job = Job::take(&mut shared, Request::Activity, start, SystemTime::now());
        let wait = Duration::from_secs(90);
        job.api_outcome = Some(Outcome::Failed { message: String::new(), retry_after: Some(wait) });
        job.finish(&mut shared, Outcome::Unchanged, end);
        assert_eq!(shared.last_api, Some(start));
        assert_eq!(shared.hold, Hold::Until(end + wait));
    }
}
