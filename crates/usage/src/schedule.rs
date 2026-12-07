//! Coalesces refresh requests while a provider is in use. An idle worker sleeps until its next command.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::lock;

pub(crate) const RECENT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Request {
    Local,
    Open,
    Activity,
    Manual,
}

#[derive(Debug, Default)]
pub(crate) struct Demand {
    enabled: bool,
    visible: bool,
    recent_until: Option<Instant>,
    pending: Option<Request>,
}

impl Demand {
    pub(crate) fn set(&mut self, enabled: bool, visible: bool) -> bool {
        let opened = enabled && visible && !(self.enabled && self.visible);
        if !enabled {
            self.recent_until = None;
            self.pending = None;
        }
        self.enabled = enabled;
        self.visible = visible;
        if opened {
            self.queue(Request::Open);
        }
        opened
    }

    pub(crate) fn request(&mut self, request: Request, now: Instant) {
        if self.enabled {
            self.recent_until = Some(now + RECENT);
            self.queue(request);
        }
    }

    fn queue(&mut self, request: Request) {
        self.pending = self.pending.max(Some(request));
    }

    pub(crate) fn active(&self, now: Instant) -> bool {
        self.enabled && (self.visible || self.expires().is_some_and(|until| now < until))
    }

    pub(crate) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn configured(&self) -> (bool, bool) {
        (self.enabled, self.visible)
    }

    pub(crate) fn expires(&self) -> Option<Instant> {
        (!self.visible).then_some(self.recent_until).flatten()
    }

    pub(crate) fn next(&mut self, now: Instant, due: impl FnOnce(Request) -> Option<Instant>) -> Next {
        if !self.active(now) {
            self.pending = None;
        }
        match self.pending {
            Some(request) => match due(request) {
                Some(at) if at > now => Next::Wait(self.expires().map_or(at, |end| end.min(at))),
                Some(_) => {
                    self.pending = None;
                    Next::Run(request)
                }
                None => {
                    self.pending = None;
                    Next::Sleep
                }
            },
            None => Next::Sleep,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Run(Request),
    Wait(Instant),
    Sleep,
}

/// One long-lived, sleeping thread once a source first has work. The condition variable also handles rate-limit deadlines.
#[derive(Default)]
pub(crate) struct Queue {
    state: Arc<(Mutex<State>, Condvar)>,
    started: bool,
}

#[derive(Default)]
struct State {
    demand: Demand,
    closed: bool,
}

impl Queue {
    pub(crate) fn set(&self, enabled: bool, visible: bool) -> bool {
        let (state, changed) = &*self.state;
        let mut state = lock(state);
        let before = (state.demand.enabled, state.demand.visible);
        let opened = state.demand.set(enabled, visible);
        if before != (enabled, visible) {
            changed.notify_one();
        }
        opened
    }

    pub(crate) fn request(&self, request: Request) {
        let (state, changed) = &*self.state;
        lock(state).demand.request(request, Instant::now());
        changed.notify_one();
    }

    pub(crate) fn spawn(
        &mut self,
        name: &str,
        mut due: impl FnMut(Request, Instant) -> Option<Instant> + Send + 'static,
        mut run: impl FnMut(Request) + Send + 'static,
    ) {
        if self.started {
            return;
        }
        let control = Arc::clone(&self.state);
        self.started = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let (state, changed) = &*control;
                let mut state = lock(state);
                while !state.closed {
                    let now = Instant::now();
                    state = match state.demand.next(now, |request| due(request, now)) {
                        Next::Run(request) => {
                            drop(state);
                            run(request);
                            lock(&control.0)
                        }
                        Next::Wait(at) => {
                            changed.wait_timeout(state, at - now).unwrap_or_else(std::sync::PoisonError::into_inner).0
                        }
                        Next::Sleep => changed.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner),
                    };
                }
            })
            .is_ok();
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let (state, changed) = &*self.state;
        lock(state).closed = true;
        changed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worker_asks_once_with_its_own_clock_and_runs_without_spinning() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

        let asked = Arc::new(AtomicUsize::new(0));
        let (ran, done) = mpsc::channel();
        let mut queue = Queue::default();
        let counter = Arc::clone(&asked);
        // A source that is due "now" answers with the instant it was given, as the real ones do on a first request.
        queue.spawn(
            "test",
            move |_, now| {
                counter.fetch_add(1, Ordering::SeqCst);
                Some(now)
            },
            move |request| ran.send(request).unwrap(),
        );
        assert!(queue.set(true, true));
        assert_eq!(done.recv_timeout(Duration::from_secs(10)), Ok(Request::Open));
        assert_eq!(asked.load(Ordering::SeqCst), 1, "due is asked once per decision, not until two clock reads agree");
        assert!(done.recv_timeout(Duration::from_millis(150)).is_err(), "and the worker then sleeps");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn open_prefetches_once_and_close_cancels_a_deferred_prefetch() {
        let now = Instant::now();
        let mut demand = Demand::default();
        assert!(demand.set(true, true));
        assert_eq!(demand.next(now, |_| Some(now)), Next::Run(Request::Open));
        assert!(!demand.set(true, true));
        assert_eq!(demand.next(now, |_| unreachable!()), Next::Sleep);
        demand.set(true, false);
        assert!(demand.set(true, true));
        let later = now + Duration::from_secs(30);
        assert_eq!(demand.next(now, |_| Some(later)), Next::Wait(later));
        demand.set(true, false);
        assert_eq!(demand.next(later, |_| unreachable!()), Next::Sleep);
    }

    #[test]
    fn turn_end_requests_a_refresh_even_when_hidden_and_respects_its_gap() {
        let now = Instant::now();
        let mut demand = Demand::default();
        demand.set(true, false);
        demand.request(Request::Activity, now);
        let due = now + Duration::from_secs(60);
        assert_eq!(demand.next(now, |_| Some(due)), Next::Wait(due));
        demand.request(Request::Activity, now + Duration::from_secs(15));
        assert_eq!(demand.next(due, |_| Some(due)), Next::Run(Request::Activity));
        assert_eq!(demand.next(due, |_| unreachable!()), Next::Sleep);
        assert!(demand.active(due));
        demand.set(false, true);
        assert!(!demand.active(due));
    }

    #[test]
    fn idle_drops_the_work_and_disabled_providers_do_not_prefetch() {
        let now = Instant::now();
        let mut demand = Demand::default();
        assert!(!demand.set(false, true));
        demand.request(Request::Manual, now);
        assert_eq!(demand.next(now, |_| unreachable!()), Next::Sleep);
        demand.set(true, false);
        demand.request(Request::Activity, now);
        assert_eq!(demand.next(now, |_| Some(now + 2 * RECENT)), Next::Wait(now + RECENT));
        assert_eq!(demand.next(now + RECENT, |_| unreachable!()), Next::Sleep);
    }
}
