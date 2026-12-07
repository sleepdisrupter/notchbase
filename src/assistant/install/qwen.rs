//! Qwen Code's hooks, in `~/.qwen/settings.json`: Claude Code's format, so the same groups. Handlers run the
//! executable directly with arguments, which skips whatever shell Windows would pick. Timeouts are in seconds, and
//! Qwen reads any value from 1000 up as milliseconds, so the hold stays well below that.

use serde_json::Value;

use super::Setup;
use super::claude;
use super::hooks::Spec;
use crate::assistant::provider::Provider;
use crate::assistant::timing;

pub(in crate::assistant) const SETUP: Setup = Setup::new("QWEN_HOME", ".qwen", "settings.json", spec);

const KEY: &str = "qwen";

pub(super) fn spec(exe: &str) -> Spec {
    Spec::new(claude::groups(exe, KEY, Some(timing::hook_timeout_secs(Provider::Qwen))), ours)
}

pub(super) fn ours(handler: &Value) -> bool {
    claude::ours_for(handler, KEY)
}
