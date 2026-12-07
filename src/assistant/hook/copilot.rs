//! GitHub Copilot's hook payloads, read for the PascalCase event names our file registers: progress only. Its
//! PermissionRequest fires before Copilot's own rules, saved approvals and auto-allow run, so it fires for calls
//! Copilot would never have asked about, and holding every one of those in the notch would stall the agent. Copilot
//! tells us when it does ask, through its permission_prompt notification.

use serde_json::Value;

use super::render::Render;
use super::{Adapter, Plan, describe, fingerprint, text};
use crate::assistant::provider::Provider;
use crate::assistant::wire::Signal;

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

const WAITING: [&str; 2] = ["permission_prompt", "elicitation_dialog"];
const IDLE: &str = "agent_idle";

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    let signal = match text(payload, "hook_event_name")? {
        "PostToolUse" => Signal::ToolDone { key: tool_key(payload)? },
        "UserPromptSubmit" => Signal::TurnStarted,
        "Stop" => Signal::TurnEnded { message: String::new() },
        "Notification" => notice(payload)?,
        "SessionEnd" => Signal::SessionEnded,
        _ => return None,
    };
    Some(Plan::new(Provider::Copilot, payload, started_ms, signal, Render::silent()))
}

fn tool_key(payload: &Value) -> Option<u64> {
    let tool = text(payload, "tool_name")?;
    Some(fingerprint::key(tool, payload.get("tool_input").unwrap_or(&Value::Null)))
}

fn notice(payload: &Value) -> Option<Signal> {
    let kind = text(payload, "notification_type")?;
    if kind == IDLE {
        return Some(Signal::Idle);
    }
    if !WAITING.contains(&kind) {
        return None;
    }
    let message = describe::message(text(payload, "message"));
    (!message.is_empty()).then_some(Signal::Attention { message })
}
