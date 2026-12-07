//! Replay uses native capture and hardware encoding on supported operating systems.

use std::sync::Arc;

use super::{Display, Gate, Shared};

pub(super) struct Observer;

impl Observer {
    pub fn start(_: Arc<Gate>) -> Result<Self, String> {
        Err("Instant Replay is unavailable on this system".into())
    }
}

pub(super) fn safe() -> bool {
    false
}

pub(super) fn run(_: &Arc<Shared>, _: Display) -> Result<(), String> {
    Err("Instant Replay is unavailable on this system".into())
}
