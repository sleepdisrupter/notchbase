//! A named thread and its interruptible wait.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use super::{Wake, lock};

#[derive(Default)]
struct State {
    stopped: bool,
    generation: u64,
}

#[derive(Default)]
struct Signal {
    state: Mutex<State>,
    changed: Condvar,
}

impl Signal {
    fn wake(&self) {
        let mut state = lock(&self.state);
        state.generation = state.generation.wrapping_add(1);
        self.changed.notify_one();
    }
}

pub struct Shift<S> {
    signal: Arc<Signal>,
    state: S,
}

impl<S> Shift<S> {
    /// True until the worker is dropped.
    pub fn on_duty(&self) -> bool {
        !lock(&self.signal.state).stopped
    }

    pub fn state(&self) -> &S {
        &self.state
    }

    /// Take this before reading shared work so a concurrent wake cannot get lost before the next wait.
    pub fn checkpoint(&self) -> u64 {
        lock(&self.signal.state).generation
    }

    /// Wait for a wake after the checkpoint, for the deadline, or for the worker to be dropped.
    pub fn wait(&self, checkpoint: u64, until: Option<Instant>) {
        let state = lock(&self.signal.state);
        let still = |state: &mut State| !state.stopped && state.generation == checkpoint;
        if let Some(until) = until {
            drop(self.signal.changed.wait_timeout_while(state, until.saturating_duration_since(Instant::now()), still));
        } else {
            drop(self.signal.changed.wait_while(state, still));
        }
    }

    /// A callback that can wake the worker without retaining its work or keeping its thread alive.
    pub fn waker(&self) -> Wake {
        let signal = Arc::downgrade(&self.signal);
        Arc::new(move || {
            if let Some(signal) = signal.upgrade() {
                signal.wake();
            }
        })
    }
}

/// Owns the thread's shift. Dropping it tells the thread to stop, without joining it.
pub struct Worker<S> {
    shift: Arc<Shift<S>>,
}

impl<S: Send + Sync + 'static> Worker<S> {
    pub fn start(thread: &str, state: S, work: impl FnOnce(&Shift<S>) + Send + 'static) -> Self {
        let shift = Arc::new(Shift { signal: Arc::default(), state });
        let working = Arc::clone(&shift);
        let _ = std::thread::Builder::new().name(thread.into()).spawn(move || work(&working));
        Self { shift }
    }
}

impl<S> Worker<S> {
    pub fn state(&self) -> &S {
        &self.shift.state
    }

    pub fn wake(&self) {
        self.shift.signal.wake();
    }
}

impl<S> Drop for Worker<S> {
    fn drop(&mut self) {
        lock(&self.shift.signal.state).stopped = true;
        self.shift.signal.changed.notify_one();
    }
}
