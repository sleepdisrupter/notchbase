//! ChatGPT plan usage from the local Codex rollout logs.

#[cfg(test)]
mod fixture;
mod home;
mod live;
mod refresh;
mod rollouts;
mod scan;
mod slots;
mod snapshot;
mod state;
mod tail;
mod timestamp;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::schedule::Request;
use crate::{PlanUsage, UsageWindow, Wake, lock};
use state::Shared;

pub struct Codex {
    shared: Arc<Mutex<Shared>>,
    live: live::Control,
    last_poll: Option<Instant>,
    seen_version: u64,
}

impl Codex {
    pub fn new(wake: Wake) -> Self {
        let shared = Arc::default();
        Self { live: live::Control::new(Arc::clone(&shared), wake), shared, last_poll: None, seen_version: 0 }
    }

    /// The dock signals demand while its menu is visible.
    pub fn poll(&mut self) {
        let now = Instant::now();
        if self.last_poll.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(3)) {
            self.last_poll = Some(now);
            self.set_demand(true, false);
            self.live.request(Request::Local);
        }
    }

    pub fn set_demand(&mut self, enabled: bool, visible: bool) {
        self.live.set(enabled, visible);
    }

    pub fn activity(&mut self) {
        self.live.request(Request::Activity);
    }

    pub fn force(&mut self) {
        self.live.request(Request::Manual);
    }

    pub fn busy(&self) -> bool {
        self.live.busy()
    }

    pub fn latest(&mut self) -> Option<PlanUsage> {
        let shared = lock(&self.shared);
        (shared.version != self.seen_version).then(|| {
            self.seen_version = shared.version;
            shared.usage.clone()
        })
    }
}
