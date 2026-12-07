//! Junie's hook payloads, which are Claude Code's. Progress only: on its PermissionRequest, exiting 0 approves, so
//! nothing here is ever registered for it or answers one.

use serde_json::Value;

use super::render::Render;
use super::{Adapter, Plan, claude};
use crate::assistant::provider::Provider;
use crate::assistant::wire::Signal;

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    claude::standard(Provider::Junie, payload, started_ms, no_request)
}

fn no_request(_: &Value) -> Option<(Signal, Render)> {
    None
}
