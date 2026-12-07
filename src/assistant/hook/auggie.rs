//! Auggie's hook payloads: progress only, since a hook can only deny there. A conversation is named by
//! `conversation_id` on every event, and the project by the first of `workspace_roots`.

use serde_json::Value;

use super::render::Render;
use super::{Adapter, Plan, fingerprint, text};
use crate::assistant::provider::Provider;
use crate::assistant::wire::Signal;

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

const UNKNOWN_TOOL: &str = "tool";

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    let signal = match text(payload, "hook_event_name")? {
        "PromptSubmit" => Signal::TurnStarted,
        "PostToolUse" => Signal::ToolDone { key: tool_key(payload) },
        "Stop" => Signal::TurnEnded { message: String::new() },
        "SessionEnd" => Signal::SessionEnded,
        _ => return None,
    };
    let conversation = text(payload, "conversation_id")?;
    let mut payload = payload.clone();
    payload["session_id"] = Value::from(conversation);
    Some(Plan::new(Provider::Auggie, &payload, started_ms, signal, Render::silent()))
}

fn tool_key(payload: &Value) -> u64 {
    fingerprint::key(
        text(payload, "tool_name").unwrap_or(UNKNOWN_TOOL),
        payload.get("tool_input").unwrap_or(&Value::Null),
    )
}
