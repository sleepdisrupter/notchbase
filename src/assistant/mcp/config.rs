//! The limits and waits of a session, in one place so tests can shorten them.

use std::time::Duration;

use super::limits::Rate;

#[derive(Clone, Debug)]
pub(super) struct Config {
    /// How long `notch_ask` waits when the model doesn't say. Short on purpose: Copilot gives up after 30 seconds and
    /// Claude Desktop, Cline, Zed and Pi after 60.
    pub(super) ask_default: Duration,
    pub(super) ask_min: Duration,
    pub(super) ask_max: Duration,
    /// Extra time on top of an ask's wait, so the app's own "timed out" reply normally arrives first.
    pub(super) ask_grace: Duration,
    /// How often a waiting ask reports progress to a client that asked for it.
    pub(super) beat_every: Duration,
    /// How long a notice, progress or done may take to be accepted.
    pub(super) accept_within: Duration,
    pub(super) notify: Rate,
    pub(super) progress: Rate,
    pub(super) done: Rate,
    pub(super) ask: Rate,
    /// Questions waiting in the notch at once.
    pub(super) open_asks: usize,
    /// Tool calls running at once.
    pub(super) workers: usize,
}

impl Config {
    pub(super) fn standard() -> Self {
        Self {
            ask_default: Duration::from_secs(25),
            ask_min: Duration::from_secs(5),
            ask_max: Duration::from_secs(300),
            ask_grace: Duration::from_millis(1500),
            beat_every: Duration::from_secs(5),
            accept_within: Duration::from_secs(5),
            notify: Rate { max: 10, per: Duration::from_secs(60) },
            progress: Rate { max: 8, per: Duration::from_secs(2) },
            done: Rate { max: 20, per: Duration::from_secs(60) },
            ask: Rate { max: 6, per: Duration::from_secs(60) },
            open_asks: 3,
            workers: 16,
        }
    }
}
