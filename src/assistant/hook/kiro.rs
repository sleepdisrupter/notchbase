//! Kiro's hook payloads (`hook_event_name`, `cwd`, `session_id`, and `tool_name` with `tool_input` on tool events) and
//! its PermissionRequest reply: Claude's decision without the event name. PreToolUse isn't used, so a tool shows
//! up when it's done.

use serde_json::{Value, json};

use super::render::{DENIED, Render, bare_permission_request};
use super::{Adapter, Plan, describe, fingerprint, text};
use crate::assistant::provider::Provider;
use crate::assistant::wire::{Answer, Signal};

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    let (signal, render) = match text(payload, "hook_event_name")? {
        "PermissionRequest" => permission(payload)?,
        "PostToolUse" => (Signal::ToolDone { key: tool_key(payload)? }, Render::silent()),
        "UserPromptSubmit" => (Signal::TurnStarted, Render::silent()),
        "Stop" => (Signal::TurnEnded { message: String::new() }, Render::silent()),
        "SessionEnd" => (Signal::SessionEnded, Render::silent()),
        _ => return None,
    };
    Some(Plan::new(Provider::Kiro, payload, started_ms, signal, render))
}

fn tool_key(payload: &Value) -> Option<u64> {
    let tool = text(payload, "tool_name")?;
    Some(fingerprint::key(tool, payload.get("tool_input").unwrap_or(&Value::Null)))
}

fn permission(payload: &Value) -> Option<(Signal, Render)> {
    let tool = text(payload, "tool_name")?;
    let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
    let signal = Signal::Ask { key: fingerprint::key(tool, &input), prompt: describe::permission(tool, &input, false) };
    Some((signal, reply()))
}

/// Allow or deny. A release prints nothing, and Kiro shows its own prompt.
fn reply() -> Render {
    Render::replying(|answer| {
        let decision = match answer {
            Answer::Allow | Answer::Always => json!({ "behavior": "allow" }),
            Answer::Deny => json!({ "behavior": "deny", "message": DENIED }),
            Answer::Answers { .. } | Answer::Release => return None,
        };
        Some(bare_permission_request(decision))
    })
}
