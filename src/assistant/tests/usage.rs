use std::time::Duration;

use serde_json::json;

use crate::assistant::provider::Provider;
use crate::assistant::timing;

use super::{eventually, running};

fn hook(provider: &str, payload: &serde_json::Value, dir: &std::path::Path) {
    crate::assistant::hook::respond(&[provider.to_owned()], payload.to_string().as_bytes(), Some(dir));
}

#[test]
fn a_turn_end_asks_for_a_read_from_every_agent_that_has_usage_to_read() {
    let app = running(timing::hold);
    let dir = app.dir.root();
    hook("claude", &json!({"session_id": "c", "cwd": "/r", "hook_event_name": "Stop"}), dir);
    hook("codex", &json!({"session_id": "x", "cwd": "/r", "hook_event_name": "Stop"}), dir);
    hook(
        "gemini",
        &json!({"session_id": "g", "cwd": "/r", "hook_event_name": "AfterAgent", "prompt_response": "ok"}),
        dir,
    );
    hook("copilot", &json!({"session_id": "p", "cwd": "/r", "hook_event_name": "Stop"}), dir);
    let mut asked = Vec::new();
    eventually("four reads", || {
        asked.extend(app.assistant.usage_asks());
        (asked.len() >= 4).then_some(())
    });
    asked.sort_by_key(|provider| provider.key());
    assert_eq!(asked, [Provider::Claude, Provider::Codex, Provider::Copilot, Provider::Gemini]);
}

#[test]
fn agents_without_usage_and_mcp_clients_ask_for_nothing() {
    let app = running(timing::hold);
    let dir = app.dir.root();
    hook("cursor", &json!({"conversation_id": "u", "workspace_roots": ["/r"], "hook_event_name": "stop"}), dir);
    hook("kiro", &json!({"session_id": "k", "cwd": "/r", "hook_event_name": "Stop"}), dir);
    std::thread::sleep(Duration::from_millis(300));
    assert!(app.assistant.usage_asks().is_empty());
}

#[test]
fn a_finished_tool_asks_too_and_repeats_are_one_ask() {
    let app = running(timing::hold);
    let post = json!({"session_id": "c", "cwd": "/r", "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}});
    for _ in 0..5 {
        hook("claude", &post, app.dir.root());
    }
    eventually("the ask", || (!app.assistant.usage_asks().is_empty()).then_some(()));
    std::thread::sleep(Duration::from_millis(200));
    assert!(app.assistant.usage_asks().len() <= 1, "coalesced: one ask per agent, however many tools");
}

#[test]
fn an_agent_that_is_off_asks_for_nothing() {
    let app = running(timing::hold);
    app.assistant.set_enabled(Provider::Claude, false);
    hook("claude", &json!({"session_id": "c", "cwd": "/r", "hook_event_name": "Stop"}), app.dir.root());
    std::thread::sleep(Duration::from_millis(300));
    assert!(app.assistant.usage_asks().is_empty());
}
