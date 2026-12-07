//! Gemini CLI's hook payloads: progress only. Its BeforeTool hook can deny or ask but never approve, so a permission
//! stays Gemini's own to answer. The one notification it sends is that a tool needs permission.

use serde_json::Value;

use super::render::Render;
use super::{Adapter, Plan, describe, fingerprint, text};
use crate::assistant::provider::Provider;
use crate::assistant::wire::Signal;

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

/// The only notification Gemini sends: a tool is waiting for you to allow it.
const TOOL_PERMISSION: &str = "ToolPermission";
const NEEDS_PERMISSION: &str = "Gemini needs your permission";

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    let signal = match text(payload, "hook_event_name")? {
        "BeforeAgent" => Signal::TurnStarted,
        "BeforeTool" => Signal::ToolStarted { tool: text(payload, "tool_name")?.to_owned() },
        "AfterTool" => Signal::ToolDone { key: tool_key(payload)? },
        "AfterAgent" => Signal::TurnEnded { message: describe::message(text(payload, "prompt_response")) },
        "Notification" => notice(payload)?,
        "SessionEnd" => Signal::SessionEnded,
        _ => return None,
    };
    Some(Plan::new(Provider::Gemini, payload, started_ms, signal, Render::silent()))
}

fn tool_key(payload: &Value) -> Option<u64> {
    let tool = text(payload, "tool_name")?;
    Some(fingerprint::key(tool, payload.get("tool_input").unwrap_or(&Value::Null)))
}

fn notice(payload: &Value) -> Option<Signal> {
    if text(payload, "notification_type")? != TOOL_PERMISSION {
        return None;
    }
    let message = describe::message(text(payload, "message"));
    let message = if message.is_empty() { NEEDS_PERMISSION.to_owned() } else { message };
    Some(Signal::Attention { message })
}
