//! Factory Droid's hook payloads, which are Claude Code's with Droid's own tool names. Progress only: there is no
//! PermissionRequest event, and PreToolUse fires for every call, so nothing here answers.

use serde_json::Value;

use super::render::Render;
use super::{Adapter, Plan, claude};
use crate::assistant::provider::Provider;
use crate::assistant::wire::Signal;

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    claude::standard(Provider::Droid, payload, started_ms, no_request)
}

fn no_request(_: &Value) -> Option<(Signal, Render)> {
    None
}
