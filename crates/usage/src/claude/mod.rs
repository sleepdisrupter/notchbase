//! Claude plan usage from status-line events, the desktop cache and the account usage endpoint.

mod api;
mod credentials;
mod desktop;
mod json;
mod refresh;
mod response;
pub(crate) mod rfc3339;
mod state;
mod statusline;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::schedule::{Queue, Request};
use crate::{Wake, lock};
use state::{Outcome, Shared};

/// Usage older than this is stale. The app's history isn't used as is, and the card shows the age more plainly.
pub const USAGE_STALE_AFTER: Duration = Duration::from_secs(20 * 60);
const REFRESH_EVERY: Duration = Duration::from_secs(3);

/// One usage window: the share used, when it resets, its length in minutes, and whether any of that is guessed.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageWindow {
    pub used: f32,
    pub resets_at: Option<SystemTime>,
    pub estimated: bool,
    pub minutes: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum PlanUsage {
    #[default]
    Loading,
    Ready {
        five_hour: Option<UsageWindow>,
        weekly: Option<UsageWindow>,
        fetched_at: SystemTime,
    },
    SignedOut,
    Expired,
    Error(String),
}

pub struct Claude {
    shared: Arc<Mutex<Shared>>,
    wake: Wake,
    queue: Queue,
    last_poll: Option<Instant>,
    seen_version: u64,
}

impl Claude {
    pub fn new(wake: Wake) -> Self {
        Self { shared: Arc::default(), wake, queue: Queue::default(), last_poll: None, seen_version: 0 }
    }

    /// The dock drives this on visible frames. Stats uses page transitions and turn events.
    pub fn poll(&mut self) {
        let now = Instant::now();
        if self.last_poll.is_none_or(|at| now.duration_since(at) >= REFRESH_EVERY) {
            self.last_poll = Some(now);
            self.set_demand(true, false);
            self.queue.request(Request::Local);
            self.start();
        }
    }

    pub fn set_demand(&mut self, enabled: bool, visible: bool) {
        if self.queue.set(enabled, visible) {
            self.start();
        }
    }

    pub fn activity(&mut self) {
        self.queue.request(Request::Activity);
        self.start();
    }

    pub fn force(&mut self) {
        self.queue.request(Request::Manual);
        self.start();
    }

    /// Receives the `rate_limits` sent to a configured Claude Code status-line command.
    pub fn statusline(&self, input: &serde_json::Value, observed_at: SystemTime) -> bool {
        let Some(usage) = statusline::parse(input, observed_at) else { return false };
        let mut shared = lock(&self.shared);
        if shared.statusline_at.is_some_and(|current| current > observed_at) {
            return false;
        }
        shared.statusline_at = Some(observed_at);
        let version = shared.version;
        shared.apply(Outcome::Ready(usage), Instant::now());
        let changed = shared.version != version;
        drop(shared);
        if changed {
            (self.wake)();
        }
        true
    }

    pub fn busy(&self) -> bool {
        lock(&self.shared).in_flight
    }

    pub fn latest(&mut self) -> Option<PlanUsage> {
        let shared = lock(&self.shared);
        (shared.version != self.seen_version).then(|| {
            self.seen_version = shared.version;
            shared.usage.clone()
        })
    }

    fn start(&mut self) {
        let schedule = Arc::clone(&self.shared);
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        self.queue.spawn(
            "notchbase-claude",
            move |request, now| lock(&schedule).due(request, now),
            move |request| {
                lock(&shared).in_flight = true;
                refresh::refresh(&shared, request);
                lock(&shared).in_flight = false;
                wake();
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::UNIX_EPOCH;

    use super::*;

    fn push(five_hour: f64, resets_at: u64) -> serde_json::Value {
        serde_json::json!({"rate_limits": {"five_hour": {"used_percentage": five_hour, "resets_at": resets_at}}})
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn a_status_line_push_publishes_at_once_and_wakes_the_page() {
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&woken);
        let mut claude = Claude::new(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!(claude.latest(), None);
        assert!(claude.statusline(&push(40.0, 5000), at(1000)));
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        let Some(PlanUsage::Ready { five_hour: Some(window), fetched_at, .. }) = claude.latest() else {
            panic!("the push is on screen")
        };
        assert_eq!((window.used, fetched_at), (0.4, at(1000)));
        assert!(!claude.statusline(&serde_json::json!({"hook_event_name": "Stop"}), at(1001)), "no limits, no change");
    }

    #[test]
    fn an_older_push_never_replaces_a_newer_one() {
        let mut claude = Claude::new(Arc::new(|| {}));
        assert!(claude.statusline(&push(50.0, 9000), at(2000)));
        assert!(!claude.statusline(&push(10.0, 9000), at(1500)), "late delivery is dropped");
        let Some(PlanUsage::Ready { five_hour: Some(window), .. }) = claude.latest() else { panic!() };
        assert_eq!(window.used, 0.5);
        assert!(claude.statusline(&push(60.0, 9000), at(2100)));
        let Some(PlanUsage::Ready { five_hour: Some(window), .. }) = claude.latest() else { panic!() };
        assert_eq!(window.used, 0.6);
    }
}
