//! Turns Claude Code's hook payloads into events: permission requests and questions become prompts, the rest progress.

use serde_json::{Map, Value, json};

use super::render::{DENIED, Render, permission_request};
use super::{Adapter, Plan, describe, fingerprint, text};
use crate::assistant::prompt::PromptKind;
use crate::assistant::provider::Provider;
use crate::assistant::wire::{Answer, Signal};

pub(in crate::assistant) const ADAPTER: Adapter = Adapter { plan, notify: None };

const JOINED: &str = ", ";

/// Notifications that mean Claude is waiting on you.
const NOTICES: [&str; 5] = [
    "permission_prompt",
    "elicitation_dialog",
    "elicitation_url_dialog",
    "agent_needs_input",
    "quota_auto_resume_stale",
];
/// Sent once Claude has sat waiting for input. It ends the run, since Claude skips Stop when a turn is interrupted.
const IDLE: &str = "idle_prompt";
const PLAN_READY: &str = "Plan ready for review";

/// Payloads from the Claude-shaped hooks that other agents run when they import Claude Code's settings. Cursor, Devin
/// and Factory Droid all do (whether Grok does too, and with what payload, isn't documented), so our Claude hooks hear them too. They are their own agents' events, read by their own
/// adapters when those are on, so Claude's reading leaves them alone: no mislabelled sessions, no doubles.
fn foreign(payload: &Value) -> bool {
    const DROID_MODES: [&str; 5] = ["off", "spec", "auto-low", "auto-medium", "auto-high"];
    payload.get("cursor_version").is_some()
        || payload.get("conversation_id").is_some()
        || (payload.get("prompt_id").is_some() && payload.get("transcript_path").is_none())
        || text(payload, "permission_mode").is_some_and(|mode| DROID_MODES.contains(&mode))
}

pub(super) fn plan(payload: &Value, started_ms: u64) -> Option<Plan> {
    if foreign(payload) {
        return None;
    }
    standard(Provider::Claude, payload, started_ms, permission)
}

/// How an agent's permission request reads, or None for one it can't act on.
pub(super) type Permission = fn(&Value) -> Option<(Signal, Render)>;

/// Claude Code's hook payloads, which Qwen Code and Factory Droid send in the same shape, credited to `provider`.
pub(super) fn standard(provider: Provider, payload: &Value, started_ms: u64, permission: Permission) -> Option<Plan> {
    let (signal, render) = match text(payload, "hook_event_name")? {
        "PermissionRequest" => permission(payload)?,
        "PreToolUse" => (Signal::ToolStarted { tool: text(payload, "tool_name")?.to_owned() }, Render::silent()),
        "PostToolUse" | "PostToolUseFailure" => (Signal::ToolDone { key: tool_key(payload)? }, Render::silent()),
        "UserPromptSubmit" => (Signal::TurnStarted, Render::silent()),
        "Stop" => {
            let message = describe::message(text(payload, "last_assistant_message"));
            (Signal::TurnEnded { message }, Render::silent())
        }
        "Notification" => (notice(payload)?, Render::silent()),
        "SessionEnd" => (Signal::SessionEnded, Render::silent()),
        _ => return None,
    };
    Some(Plan::new(provider, payload, started_ms, signal, render))
}

fn permission(payload: &Value) -> Option<(Signal, Render)> {
    let tool = text(payload, "tool_name")?;
    let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
    let suggestions = payload
        .get("permission_suggestions")
        .filter(|suggestions| suggestions.as_array().is_some_and(|list| !list.is_empty()))
        .cloned();
    let prompt = match tool {
        "AskUserQuestion" => describe::questions(&input, true)?,
        "ExitPlanMode" => PromptKind::Attention { message: PLAN_READY.to_owned() },
        _ => describe::permission(tool, &input, suggestions.is_some()),
    };
    let signal = Signal::Ask { key: fingerprint::key(tool, &input), prompt };
    Some((signal, reply(input, suggestions)))
}

pub(super) fn tool_key(payload: &Value) -> Option<u64> {
    let tool = text(payload, "tool_name")?;
    Some(fingerprint::key(tool, payload.get("tool_input").unwrap_or(&Value::Null)))
}

pub(super) fn notice(payload: &Value) -> Option<Signal> {
    let kind = text(payload, "notification_type")?;
    if kind == IDLE {
        return Some(Signal::Idle);
    }
    if !NOTICES.contains(&kind) {
        return None;
    }
    let message = describe::message(text(payload, "message"));
    (!message.is_empty()).then_some(Signal::Attention { message })
}

/// The PermissionRequest decision for an answer. Always grants what the suggestions offer, and answers a question by
/// adding the picks to the tool's input.
fn reply(input: Value, suggestions: Option<Value>) -> Render {
    Render::replying(move |answer| {
        let decision = match (answer, &suggestions) {
            (Answer::Release, _) => return None,
            (Answer::Always, Some(suggestions)) => json!({ "behavior": "allow", "updatedPermissions": suggestions }),
            (Answer::Allow | Answer::Always, _) => json!({ "behavior": "allow" }),
            (Answer::Deny, _) => json!({ "behavior": "deny", "message": DENIED, "interrupt": true }),
            (Answer::Answers { picks }, _) => json!({ "behavior": "allow", "updatedInput": answered(&input, picks)? }),
        };
        Some(permission_request(decision))
    })
}

/// Claude's AskUserQuestion input with an answers map added: each question's text to the chosen labels.
fn answered(input: &Value, picks: &[Vec<usize>]) -> Option<Value> {
    let questions = input.get("questions")?.as_array()?;
    if questions.len() != picks.len() {
        return None;
    }
    let mut answers = Map::new();
    for (question, picked) in questions.iter().zip(picks) {
        let text = question.get("question")?.as_str()?;
        let options = question.get("options")?.as_array()?;
        let labels: Option<Vec<&str>> = picked.iter().map(|index| label(options.get(*index)?)).collect();
        let labels = labels.filter(|labels| !labels.is_empty())?;
        answers.insert(text.to_owned(), Value::from(labels.join(JOINED)));
    }
    let mut updated = input.as_object()?.clone();
    updated.insert("answers".to_owned(), Value::Object(answers));
    Some(Value::Object(updated))
}

fn label(option: &Value) -> Option<&str> {
    option.get("label").and_then(Value::as_str).or_else(|| option.as_str())
}
