//! Qwen Code's hook payloads, which are Claude Code's, and its PermissionRequest reply, which is Claude's too. Its own
//! question tool always asks the user and can't be answered by a hook, so that one is only shown.

use serde_json::{Value, json};

use super::render::{DENIED, Render, permission_request};
use super::{Adapter, Plan, claude, describe, fingerprint, text};
use crate::assistant::provider::Provider;
use crate::assistant::wire::{Answer, Signal};

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

const QUESTION_TOOL: &str = "ask_user_question";
const HAS_QUESTION: &str = "Qwen Code has a question for you";

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    claude::standard(Provider::Qwen, payload, started_ms, permission)
}

fn permission(payload: &Value) -> Option<(Signal, Render)> {
    let tool = text(payload, "tool_name")?;
    if tool == QUESTION_TOOL {
        return Some((Signal::Attention { message: HAS_QUESTION.to_owned() }, Render::silent()));
    }
    let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
    let signal = Signal::Ask { key: fingerprint::key(tool, &input), prompt: describe::permission(tool, &input, false) };
    Some((signal, reply()))
}

/// Allow or deny. A release prints nothing, and Qwen shows its own dialog.
fn reply() -> Render {
    Render::replying(|answer| {
        let decision = match answer {
            Answer::Allow | Answer::Always => json!({ "behavior": "allow" }),
            Answer::Deny => json!({ "behavior": "deny", "message": DENIED }),
            Answer::Answers { .. } | Answer::Release => return None,
        };
        Some(permission_request(decision))
    })
}
