//! A provider whose usage comes from its account service. It asks only when something warrants it: the Stats page
//! opening, an agent's turn ending or the refresh button, never more than once a minute, and it sleeps otherwise.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::schedule::{Queue, Request};
use crate::source::{State, UsageSource, Window};
use crate::{Wake, lock};

/// The least time between two requests for one provider, so a busy agent never turns into a poll.
pub(crate) const MIN_GAP: Duration = Duration::from_secs(60);
/// The refresh button may ask sooner, but not in a burst.
const MANUAL_GAP: Duration = Duration::from_secs(10);
/// Numbers this fresh stay on screen through a failed request. Older ones give way to the reason.
const KEEP_STALE: Duration = Duration::from_secs(30 * 60);

pub(crate) enum Fetched {
    Windows(Vec<Window>),
    SignedOut,
    Expired,
    Failed { message: String, retry_after: Option<Duration> },
}

impl Fetched {
    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Fetched::Failed { message: message.into(), retry_after: None }
    }
}

/// One provider's way of reading its usage. It owns whatever it caches, and runs on the provider's thread.
pub(crate) trait Fetcher: Send + 'static {
    fn fetch(&mut self, now: SystemTime) -> Fetched;
}

struct Shared {
    source: UsageSource,
    gap: Duration,
    version: u64,
    started: Option<Instant>,
    hold: Option<Instant>,
    in_flight: bool,
}

impl Shared {
    /// When a request of this kind may go out, given the last one and any Retry-After.
    fn due(&self, request: Request, now: Instant) -> Option<Instant> {
        let gap = if request == Request::Manual { MANUAL_GAP } else { self.gap };
        let at = self.started.map_or(now, |started| started + gap);
        Some(match self.hold {
            Some(until) if request != Request::Manual => at.max(until),
            _ => at,
        })
    }

    fn apply(&mut self, fetched: Fetched, at: SystemTime, now: Instant) {
        let keeping = self.keeping_numbers();
        let next = match fetched {
            Fetched::Windows(windows) => {
                self.hold = None;
                Some((State::Ready, windows, Some(at)))
            }
            Fetched::Failed { message, retry_after } => {
                self.hold = retry_after.and_then(|wait| now.checked_add(wait));
                (!keeping).then(|| (State::Error(message), Vec::new(), None))
            }
            Fetched::Expired => (!keeping).then(|| (State::Expired, Vec::new(), None)),
            Fetched::SignedOut => Some((State::SignedOut, Vec::new(), None)),
        };
        let Some((state, windows, updated_at)) = next else { return };
        let changed =
            self.source.state != state || self.source.windows != windows || self.source.updated_at != updated_at;
        self.source.state = state;
        self.source.windows = windows;
        self.source.updated_at = updated_at;
        if changed {
            self.version += 1;
        }
    }

    fn keeping_numbers(&self) -> bool {
        self.source.state == State::Ready
            && self.source.updated_at.is_some_and(|at| at.elapsed().map_or(true, |age| age < KEEP_STALE))
    }
}

pub struct Remote {
    id: &'static str,
    shared: Arc<Mutex<Shared>>,
    wake: Wake,
    queue: Queue,
    fetcher: Option<Box<dyn Fetcher>>,
    seen: u64,
}

impl Remote {
    pub(crate) fn new(source: UsageSource, fetcher: impl Fetcher, wake: Wake) -> Self {
        let shared = Shared { source, gap: MIN_GAP, version: 0, started: None, hold: None, in_flight: false };
        Self {
            id: shared.source.id,
            shared: Arc::new(Mutex::new(shared)),
            wake,
            queue: Queue::default(),
            fetcher: Some(Box::new(fetcher)),
            seen: 0,
        }
    }

    pub fn id(&self) -> &'static str {
        self.id
    }

    /// Whether this provider is switched on, and whether its numbers are on screen. Opening prefetches.
    pub fn set_demand(&mut self, enabled: bool, visible: bool) {
        if self.queue.set(enabled, visible) {
            self.start();
        }
    }

    /// An agent turn ended: its usage just changed.
    pub fn activity(&mut self) {
        self.queue.request(Request::Activity);
        self.start();
    }

    pub fn force(&mut self) {
        self.queue.request(Request::Manual);
        self.start();
    }

    pub fn busy(&self) -> bool {
        lock(&self.shared).in_flight
    }

    pub fn source(&self) -> UsageSource {
        lock(&self.shared).source.clone()
    }

    pub fn latest(&mut self) -> Option<UsageSource> {
        let shared = lock(&self.shared);
        (shared.version != self.seen).then(|| {
            self.seen = shared.version;
            shared.source.clone()
        })
    }

    fn start(&mut self) {
        let Some(mut fetcher) = self.fetcher.take() else { return };
        let (schedule, shared, wake) = (Arc::clone(&self.shared), Arc::clone(&self.shared), Arc::clone(&self.wake));
        self.queue.spawn(
            "notchbase-usage",
            move |request, now| lock(&schedule).due(request, now),
            move |_| {
                {
                    let mut shared = lock(&shared);
                    shared.in_flight = true;
                    shared.started = Some(Instant::now());
                }
                let fetched = fetcher.fetch(SystemTime::now());
                let mut shared = lock(&shared);
                shared.in_flight = false;
                shared.apply(fetched, SystemTime::now(), Instant::now());
                drop(shared);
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

    fn shared() -> Shared {
        Shared {
            source: UsageSource::new("gemini", "Gemini", true),
            gap: MIN_GAP,
            version: 0,
            started: None,
            hold: None,
            in_flight: false,
        }
    }

    fn windows(used: f32) -> Fetched {
        Fetched::Windows(vec![Window { used: Some(used), ..Window::new("gemini-2.5-pro") }])
    }

    #[test]
    fn a_request_waits_out_the_minimum_gap_and_a_retry_after() {
        let now = Instant::now();
        let mut shared = shared();
        for request in [Request::Open, Request::Activity, Request::Manual] {
            assert_eq!(shared.due(request, now), Some(now), "the first one goes at once");
        }
        shared.started = Some(now);
        assert_eq!(shared.due(Request::Activity, now), Some(now + MIN_GAP));
        assert_eq!(shared.due(Request::Open, now), Some(now + MIN_GAP));
        assert_eq!(shared.due(Request::Manual, now), Some(now + MANUAL_GAP));
        shared.apply(
            Fetched::Failed { message: "x".into(), retry_after: Some(Duration::from_secs(600)) },
            SystemTime::now(),
            now,
        );
        assert_eq!(shared.due(Request::Activity, now), Some(now + Duration::from_secs(600)));
        assert_eq!(shared.due(Request::Manual, now), Some(now + MANUAL_GAP), "asking by hand skips the hold");
        shared.apply(windows(0.1), SystemTime::now(), now);
        assert_eq!(shared.due(Request::Activity, now), Some(now + MIN_GAP), "a good reply lifts the hold");
    }

    #[test]
    fn failures_keep_fresh_numbers_and_replace_old_ones() {
        let now = Instant::now();
        let mut shared = shared();
        shared.apply(Fetched::failed("Can't reach Google"), SystemTime::now(), now);
        assert_eq!(shared.source.state, State::Error("Can't reach Google".into()));
        shared.apply(windows(0.5), SystemTime::now(), now);
        let version = shared.version;
        for failure in [Fetched::failed("offline"), Fetched::Expired] {
            shared.apply(failure, SystemTime::now(), now);
            assert_eq!(shared.source.state, State::Ready);
            assert_eq!(shared.version, version, "fresh numbers survive a failed request");
        }
        shared.apply(windows(0.5), UNIX_EPOCH + Duration::from_secs(1), now);
        shared.apply(Fetched::Expired, SystemTime::now(), now);
        assert_eq!((shared.source.state.clone(), shared.source.windows.len()), (State::Expired, 0));
        shared.apply(Fetched::SignedOut, SystemTime::now(), now);
        assert_eq!(shared.source.state, State::SignedOut);
    }

    #[test]
    fn a_new_reading_moves_the_version_and_stamps_the_time() {
        let mut shared = shared();
        let now = Instant::now();
        let at = UNIX_EPOCH + Duration::from_secs(5);
        shared.apply(windows(0.2), at, now);
        assert_eq!((shared.version, shared.source.updated_at), (1, Some(at)));
        let later = at + Duration::from_secs(60);
        shared.apply(windows(0.2), later, now);
        assert_eq!(
            (shared.version, shared.source.updated_at),
            (2, Some(later)),
            "the age moves even when the share doesn't"
        );
    }

    struct Counting(Arc<AtomicUsize>);

    impl Fetcher for Counting {
        fn fetch(&mut self, _: SystemTime) -> Fetched {
            self.0.fetch_add(1, Ordering::SeqCst);
            windows(0.3)
        }
    }

    fn settle(count: &AtomicUsize, want: usize) -> bool {
        for _ in 0..1000 {
            if count.load(Ordering::SeqCst) >= want {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_turn_ending_asks_again_once_the_gap_has_passed_even_with_the_page_closed() {
        let count = Arc::new(AtomicUsize::new(0));
        let mut remote =
            Remote::new(UsageSource::new("gemini", "Gemini", true), Counting(Arc::clone(&count)), Arc::new(|| {}));
        lock(&remote.shared).gap = Duration::from_millis(80);
        remote.set_demand(true, false);
        assert_eq!(count.load(Ordering::SeqCst), 0, "a hidden provider that has seen no activity stays asleep");
        remote.activity();
        assert!(settle(&count, 1), "the first turn ends: read at once");
        remote.activity();
        assert!(settle(&count, 2), "the next one is read as soon as the gap is over, not on a timer");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(count.load(Ordering::SeqCst), 2, "and then it sleeps again");
    }

    #[test]
    fn open_prefetches_once_and_a_switched_off_provider_never_asks() {
        let count = Arc::new(AtomicUsize::new(0));
        let mut remote =
            Remote::new(UsageSource::new("gemini", "Gemini", true), Counting(Arc::clone(&count)), Arc::new(|| {}));
        remote.set_demand(false, true);
        remote.activity();
        remote.force();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count.load(Ordering::SeqCst), 0, "switched off means no request and no thread");
        remote.set_demand(true, true);
        assert!(settle(&count, 1), "opening the page prefetches");
        remote.set_demand(true, true);
        remote.activity();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(count.load(Ordering::SeqCst), 1, "a turn ending right after waits out the minimum gap");
        let mut latest = None;
        for _ in 0..1000 {
            latest = latest.or_else(|| remote.latest());
            if latest.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let latest = latest.expect("the prefetch published its numbers");
        assert_eq!((latest.state, latest.windows.len()), (State::Ready, 1));
        assert!(remote.latest().is_none(), "nothing new until the next reading");
        remote.force();
        assert!(!settle_gap(&count), "the refresh button still keeps its own short gap");
    }

    fn settle_gap(count: &AtomicUsize) -> bool {
        std::thread::sleep(Duration::from_millis(150));
        count.load(Ordering::SeqCst) > 1
    }
}
