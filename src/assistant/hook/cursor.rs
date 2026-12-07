//! Cursor's hook payloads: progress only. A conversation is named by `conversation_id` on every event, and the project
//! by the first of `workspace_roots`. Its permission hooks aren't used, so nothing here answers.

use serde_json::Value;

use super::render::Render;
use super::{Adapter, Plan, fingerprint, text};
use crate::assistant::provider::Provider;
use crate::assistant::wire::Signal;

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

const STOPPED: &str = "aborted";
const UNKNOWN_TOOL: &str = "tool";

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    let signal = match text(payload, "hook_event_name")? {
        "beforeSubmitPrompt" => Signal::TurnStarted,
        "postToolUse" => Signal::ToolDone { key: tool_key(payload) },
        // A turn the user stopped isn't a finished one.
        "stop" if text(payload, "status") == Some(STOPPED) => Signal::Idle,
        "stop" => Signal::TurnEnded { message: String::new() },
        "sessionEnd" => Signal::SessionEnded,
        _ => return None,
    };
    let conversation = text(payload, "conversation_id")?;
    let mut payload = payload.clone();
    payload["session_id"] = Value::from(conversation);
    Some(Plan::new(Provider::Cursor, &payload, started_ms, signal, Render::silent()))
}

fn tool_key(payload: &Value) -> u64 {
    fingerprint::key(
        text(payload, "tool_name").unwrap_or(UNKNOWN_TOOL),
        payload.get("tool_input").unwrap_or(&Value::Null),
    )
}
