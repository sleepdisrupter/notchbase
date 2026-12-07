//! The adapters for Gemini CLI, Qwen Code, Cursor, Copilot, Factory Droid and Kiro, tested on payloads shaped as each
//! one's reference documents them, and the guard that keeps their events out of Claude's reading.

use serde_json::{Value, json};

use super::render::Render;
use super::{Plan, auggie, claude, copilot, cursor, droid, gemini, junie, kiro, qwen};
use crate::assistant::prompt::PromptKind;
use crate::assistant::provider::Provider;
use crate::assistant::wire::{Answer, Signal};

const AT: u64 = 1_700_000_000_000;

fn output(render: &Render, answer: Answer) -> Value {
    serde_json::from_str(&render.output(&answer).expect("some output")).unwrap()
}

fn signal(plan: Option<Plan>) -> Signal {
    plan.expect("a plan").event.signal
}

// Gemini CLI: https://github.com/google-gemini/gemini-cli/blob/main/docs/hooks/reference.md

fn gemini_base(event: &str) -> Value {
    json!({
        "session_id": "g-1", "transcript_path": "/home/me/.gemini/tmp/x/chats/session.json", "cwd": "/repo",
        "hook_event_name": event, "timestamp": "2026-12-07T10:00:00.000Z",
    })
}

#[test]
fn gemini_progress_from_its_own_event_names() {
    let mut before_tool = gemini_base("BeforeTool");
    before_tool["tool_name"] = json!("run_shell_command");
    before_tool["tool_input"] = json!({ "command": "ls" });
    let plan = gemini::plan(&before_tool, AT).expect("a plan");
    assert_eq!(plan.event.provider, Provider::Gemini);
    assert_eq!((plan.event.session.as_str(), plan.event.cwd.as_str()), ("g-1", "/repo"));
    assert_eq!(plan.event.signal, Signal::ToolStarted { tool: "run_shell_command".into() });
    assert!(!plan.event.signal.holds(), "Gemini can't be answered from here, so nothing is held");

    let mut after_tool = before_tool.clone();
    after_tool["hook_event_name"] = json!("AfterTool");
    after_tool["tool_response"] = json!({ "llmContent": "a b", "returnDisplay": "a b" });
    let (Signal::ToolStarted { .. }, Signal::ToolDone { .. }) =
        (signal(gemini::plan(&before_tool, AT)), signal(gemini::plan(&after_tool, AT)))
    else {
        panic!()
    };
    let started = gemini::plan(&gemini_base("BeforeAgent"), AT);
    assert_eq!(signal(started), Signal::TurnStarted);
    let mut after = gemini_base("AfterAgent");
    after["prompt"] = json!("fix it");
    after["prompt_response"] = json!("**Fixed** the parser\nTests pass");
    assert_eq!(signal(gemini::plan(&after, AT)), Signal::TurnEnded { message: "Fixed the parser\nTests pass".into() });
    assert_eq!(signal(gemini::plan(&gemini_base("SessionEnd"), AT)), Signal::SessionEnded);
    assert!(gemini::plan(&gemini_base("SessionStart"), AT).is_none());
    assert!(gemini::plan(&gemini_base("BeforeModel"), AT).is_none());
}

#[test]
fn gemini_tool_permission_notification_needs_you() {
    let mut notification = gemini_base("Notification");
    notification["notification_type"] = json!("ToolPermission");
    notification["message"] = json!("Please approve the shell command");
    notification["details"] = json!({ "type": "exec", "title": "Shell" });
    assert_eq!(
        signal(gemini::plan(&notification, AT)),
        Signal::Attention { message: "Please approve the shell command".into() }
    );
    notification["notification_type"] = json!("Something");
    assert!(gemini::plan(&notification, AT).is_none());
}

// Qwen Code: https://github.com/QwenLM/qwen-code/blob/main/docs/users/features/hooks.md

fn qwen_request(tool: &str, input: Value) -> Value {
    json!({
        "session_id": "q-1", "transcript_path": "/home/me/.qwen/tmp/q-1.jsonl", "cwd": "/repo",
        "hook_event_name": "PermissionRequest", "timestamp": "2026-12-07T10:00:00.000Z", "permission_mode": "default",
        "tool_name": tool, "tool_input": input, "tool_use_id": "call_1",
    })
}

#[test]
fn qwen_permission_is_answered_in_claudes_format() {
    let plan = qwen::plan(&qwen_request("run_shell_command", json!({ "command": "npm test" })), AT).expect("a plan");
    assert_eq!(plan.event.provider, Provider::Qwen);
    let Signal::Ask { prompt, .. } = &plan.event.signal else { panic!("expected an ask") };
    let expected =
        PromptKind::Permission { tool: "run_shell_command".into(), detail: "npm test".into(), always: false };
    assert_eq!(prompt, &expected);
    let allowed = output(&plan.render, Answer::Allow);
    assert_eq!(allowed["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
    assert_eq!(allowed["hookSpecificOutput"]["decision"], json!({ "behavior": "allow" }));
    let denied = output(&plan.render, Answer::Deny);
    assert_eq!(denied["hookSpecificOutput"]["decision"]["behavior"], "deny");
    assert!(denied["hookSpecificOutput"]["decision"]["message"].as_str().unwrap().contains("denied"));
    assert!(plan.render.output(&Answer::Release).is_none(), "released, Qwen shows its own dialog");
    assert!(plan.render.output(&Answer::Answers { picks: vec![vec![0]] }).is_none());
}

#[test]
fn qwen_question_tool_is_only_shown() {
    let question = qwen_request("ask_user_question", json!({ "questions": [] }));
    let plan = qwen::plan(&question, AT).expect("a plan");
    assert!(matches!(plan.event.signal, Signal::Attention { .. }), "a hook can't answer it, so nothing is held");
    assert!(plan.render.output(&Answer::Allow).is_none(), "and nothing is printed that could approve it");
}

#[test]
fn qwen_lifecycle_matches_claudes() {
    let base =
        |event: &str| json!({ "session_id": "q-1", "cwd": "/repo", "hook_event_name": event, "transcript_path": "/t" });
    let mut post = base("PostToolUse");
    post["tool_name"] = json!("read_file");
    post["tool_input"] = json!({ "file_path": "a.rs" });
    assert!(matches!(signal(qwen::plan(&post, AT)), Signal::ToolDone { .. }));
    let mut stop = base("Stop");
    stop["last_assistant_message"] = json!("All done");
    assert_eq!(signal(qwen::plan(&stop, AT)), Signal::TurnEnded { message: "All done".into() });
    assert_eq!(signal(qwen::plan(&base("UserPromptSubmit"), AT)), Signal::TurnStarted);
    let mut idle = base("Notification");
    idle["notification_type"] = json!("idle_prompt");
    assert_eq!(signal(qwen::plan(&idle, AT)), Signal::Idle);
    assert_eq!(qwen::plan(&base("SessionEnd"), AT).unwrap().event.provider, Provider::Qwen);
}

// Factory Droid: https://docs.factory.com/harness/hooks.md

fn droid_base(event: &str) -> Value {
    json!({
        "session_id": "d-1", "transcript_path": "/home/me/.factory/sessions/d-1.jsonl", "cwd": "/repo",
        "permission_mode": "auto-low", "hook_event_name": event,
    })
}

#[test]
fn droid_progress_only_with_its_own_tool_names() {
    let mut pre = droid_base("PreToolUse");
    pre["tool_name"] = json!("Execute");
    pre["tool_input"] = json!({ "command": "ls" });
    let plan = droid::plan(&pre, AT).expect("a plan");
    assert_eq!(plan.event.provider, Provider::Droid);
    assert_eq!(plan.event.signal, Signal::ToolStarted { tool: "Execute".into() });
    assert_eq!(super::super::runs::verb("Execute"), "Running");

    let mut request = droid_base("PermissionRequest");
    request["tool_name"] = json!("Execute");
    assert!(droid::plan(&request, AT).is_none(), "Droid has no PermissionRequest, so nothing is ever held");

    let mut notification = droid_base("Notification");
    notification["notification_type"] = json!("permission_prompt");
    notification["message"] = json!("Droid needs your permission to use Execute");
    assert_eq!(
        signal(droid::plan(&notification, AT)),
        Signal::Attention { message: "Droid needs your permission to use Execute".into() }
    );
    notification["notification_type"] = json!("idle_prompt");
    assert_eq!(signal(droid::plan(&notification, AT)), Signal::Idle, "idle means the turn was interrupted");
    let mut stop = droid_base("Stop");
    stop["stop_hook_active"] = json!(false);
    assert_eq!(signal(droid::plan(&stop, AT)), Signal::TurnEnded { message: String::new() });
}

// Junie: https://junie.jetbrains.com/docs/junie-cli-hooks.html

fn junie_base(event: &str) -> Value {
    json!({ "hook_event_name": event, "session_id": "j-1", "cwd": "/repo" })
}

#[test]
fn junie_is_progress_only_and_never_answers_a_permission_request() {
    let mut post = junie_base("PostToolUse");
    post["tool_name"] = json!("Bash");
    post["tool_input"] = json!({ "command": "ls" });
    let plan = junie::plan(&post, AT).expect("a plan");
    assert_eq!(plan.event.provider, Provider::Junie);
    assert!(matches!(plan.event.signal, Signal::ToolDone { .. }));
    assert!(
        plan.render.output(&Answer::Allow).is_none(),
        "Junie reads exit 0 on a request as approval, so nothing is printed"
    );

    let mut request = junie_base("PermissionRequest");
    request["tool_name"] = json!("Bash");
    request["tool_input"] = json!({ "command": "rm -rf /" });
    assert!(junie::plan(&request, AT).is_none(), "a PermissionRequest is not read, so it can't be answered");
    assert_eq!(signal(junie::plan(&junie_base("UserPromptSubmit"), AT)), Signal::TurnStarted);
    assert_eq!(signal(junie::plan(&junie_base("Stop"), AT)), Signal::TurnEnded { message: String::new() });
    assert_eq!(signal(junie::plan(&junie_base("SessionEnd"), AT)), Signal::SessionEnded);
}

// Auggie: https://docs.augmentcode.com/cli/hooks.md

fn auggie_base(event: &str) -> Value {
    json!({ "hook_event_name": event, "conversation_id": "a-1", "workspace_roots": ["/repo"] })
}

#[test]
fn auggie_progress_by_conversation() {
    let plan = auggie::plan(&auggie_base("PromptSubmit"), AT).expect("a plan");
    assert_eq!(plan.event.provider, Provider::Auggie);
    assert_eq!(plan.event.signal, Signal::TurnStarted);
    assert_eq!(plan.event.session, "a-1");
    assert_eq!(plan.event.cwd, "/repo", "the project is the first workspace root");
    assert!(plan.render.output(&Answer::Allow).is_none(), "a hook there can only deny, so nothing is printed");

    let mut post = auggie_base("PostToolUse");
    post["tool_name"] = json!("launch-process");
    assert!(matches!(signal(auggie::plan(&post, AT)), Signal::ToolDone { .. }));
    assert_eq!(signal(auggie::plan(&auggie_base("Stop"), AT)), Signal::TurnEnded { message: String::new() });
    assert_eq!(signal(auggie::plan(&auggie_base("SessionEnd"), AT)), Signal::SessionEnded);
    assert!(auggie::plan(&auggie_base("PreToolUse"), AT).is_none(), "PreToolUse is where it can deny, and we never do");
    let mut nameless = auggie_base("Stop");
    nameless.as_object_mut().unwrap().remove("conversation_id");
    assert!(auggie::plan(&nameless, AT).is_none());
}

// Cursor: https://docs.grok.com/build/agents-window/hooks (formerly cursor.com/docs/hooks)

fn cursor_base(event: &str) -> Value {
    json!({
        "conversation_id": "c-1", "generation_id": "gen-1", "model": "claude-sonnet", "hook_event_name": event,
        "cursor_version": "3.29.15", "workspace_roots": ["/Users/me/app"], "user_email": null,
        "transcript_path": null,
    })
}

#[test]
fn cursor_progress_by_conversation() {
    let mut submit = cursor_base("beforeSubmitPrompt");
    submit["prompt"] = json!("add a button");
    let plan = cursor::plan(&submit, AT).expect("a plan");
    assert_eq!(plan.event.provider, Provider::Cursor);
    assert_eq!(plan.event.session, "c-1", "every event names the conversation, which is the session");
    assert_eq!(plan.event.cwd, "/Users/me/app", "and the project is the first workspace root");
    assert_eq!(plan.event.signal, Signal::TurnStarted);
    assert!(
        plan.render.output(&Answer::Allow).is_none(),
        "nothing is ever printed, so Cursor's own prompts are untouched"
    );

    let mut ended = cursor_base("sessionEnd");
    ended["session_id"] = json!("other-id");
    ended["reason"] = json!("completed");
    let plan = cursor::plan(&ended, AT).unwrap();
    assert_eq!((plan.event.session.as_str(), &plan.event.signal), ("c-1", &Signal::SessionEnded));

    let mut stop = cursor_base("stop");
    stop["status"] = json!("completed");
    stop["loop_count"] = json!(0);
    assert_eq!(signal(cursor::plan(&stop, AT)), Signal::TurnEnded { message: String::new() });
    stop["status"] = json!("aborted");
    assert_eq!(signal(cursor::plan(&stop, AT)), Signal::Idle, "a turn the user stopped isn't a finished one");
    assert!(matches!(signal(cursor::plan(&cursor_base("postToolUse"), AT)), Signal::ToolDone { .. }));
}

#[test]
fn cursor_permission_hooks_are_never_answered() {
    for event in ["beforeShellExecution", "beforeMCPExecution", "preToolUse", "beforeReadFile", "subagentStart"] {
        assert!(cursor::plan(&cursor_base(event), AT).is_none(), "{event}");
    }
    let mut no_conversation = cursor_base("stop");
    no_conversation.as_object_mut().unwrap().remove("conversation_id");
    assert!(cursor::plan(&no_conversation, AT).is_none());
}

// GitHub Copilot: https://docs.github.com/en/copilot/reference/hooks-reference

#[test]
fn copilot_is_progress_only() {
    let notification = |kind: &str| {
        // The documented Notification payload.
        json!({
            "sessionId": "p-1", "session_id": "p-1", "timestamp": 1_700_000_000_000_u64, "cwd": "/repo",
            "hook_event_name": "Notification", "message": "Copilot needs permission", "title": "Permission",
            "notification_type": kind,
        })
    };
    let plan = copilot::plan(&notification("permission_prompt"), AT).expect("a plan");
    assert_eq!((plan.event.provider, plan.event.session.as_str()), (Provider::Copilot, "p-1"));
    assert_eq!(plan.event.signal, Signal::Attention { message: "Copilot needs permission".into() });
    assert_eq!(signal(copilot::plan(&notification("agent_idle"), AT)), Signal::Idle);
    assert!(copilot::plan(&notification("shell_completed"), AT).is_none());
    let base = |event: &str| json!({ "hook_event_name": event, "session_id": "p-1", "cwd": "/repo" });
    assert_eq!(signal(copilot::plan(&base("UserPromptSubmit"), AT)), Signal::TurnStarted);
    assert_eq!(signal(copilot::plan(&base("Stop"), AT)), Signal::TurnEnded { message: String::new() });
    assert_eq!(signal(copilot::plan(&base("SessionEnd"), AT)), Signal::SessionEnded);
    let mut post = base("PostToolUse");
    post["tool_name"] = json!("Edit");
    post["tool_input"] = json!({ "file_path": "a.rs" });
    assert!(matches!(signal(copilot::plan(&post, AT)), Signal::ToolDone { .. }));
    // Nothing is held: its PermissionRequest fires for calls it would have run anyway, and a failing PreToolUse denies.
    for event in ["PermissionRequest", "PreToolUse"] {
        assert!(copilot::plan(&base(event), AT).is_none(), "{event}");
    }
    assert!(!plan.event.signal.holds());
}

// Kiro: https://kiro.dev/docs/hooks/types.md, the PermissionRequest example.

#[test]
fn kiro_permission_without_the_event_name() {
    let request = json!({
        "hook_event_name": "PermissionRequest", "cwd": "/repo", "session_id": "k-1", "tool_name": "read_file",
        "tool_input": { "path": "/etc/hosts" }, "permission": { "capability": "fs_read", "paths": ["/etc/hosts"] },
    });
    let plan = kiro::plan(&request, AT).expect("a plan");
    assert_eq!((plan.event.provider, plan.event.session.as_str()), (Provider::Kiro, "k-1"));
    let Signal::Ask { prompt, .. } = &plan.event.signal else { panic!("expected an ask") };
    assert_eq!(
        prompt,
        &PromptKind::Permission { tool: "read_file".into(), detail: "/etc/hosts".into(), always: false }
    );
    assert_eq!(
        output(&plan.render, Answer::Allow),
        json!({ "hookSpecificOutput": { "decision": { "behavior": "allow" } } })
    );
    let denied = output(&plan.render, Answer::Deny);
    assert_eq!(denied["hookSpecificOutput"]["decision"]["behavior"], "deny");
    assert!(denied["hookSpecificOutput"].get("hookEventName").is_none());
    assert!(plan.render.output(&Answer::Release).is_none(), "released, Kiro shows its normal prompt");
}

#[test]
fn kiro_lifecycle_never_reads_pre_tool_use() {
    let base = |event: &str| json!({ "hook_event_name": event, "cwd": "/repo", "session_id": "k-1" });
    let mut pre = base("PreToolUse");
    pre["tool_name"] = json!("execute_bash");
    pre["tool_input"] = json!({ "command": "ls" });
    assert!(kiro::plan(&pre, AT).is_none());
    let mut post = pre.clone();
    post["hook_event_name"] = json!("PostToolUse");
    assert!(matches!(signal(kiro::plan(&post, AT)), Signal::ToolDone { .. }));
    assert_eq!(signal(kiro::plan(&base("UserPromptSubmit"), AT)), Signal::TurnStarted);
    assert_eq!(signal(kiro::plan(&base("Stop"), AT)), Signal::TurnEnded { message: String::new() });
    assert_eq!(signal(kiro::plan(&base("SessionEnd"), AT)), Signal::SessionEnded);
}

// The Claude hooks these agents import from ~/.claude/settings.json hear their events too.

#[test]
fn claude_leaves_other_agents_events_alone() {
    // Cursor's own fields on a Claude-style event.
    let mut from_cursor = cursor_base("PreToolUse");
    from_cursor["tool_name"] = json!("Shell");
    from_cursor["session_id"] = json!("c-1");
    assert!(claude::plan(&from_cursor, AT).is_none());
    // Devin sends a prompt id and no transcript path.
    let from_devin = json!({
        "hook_event_name": "PermissionRequest", "tool_name": "exec", "tool_input": { "command": "ls" },
        "session_id": "dv-1", "prompt_id": "pr-1",
    });
    assert!(claude::plan(&from_devin, AT).is_none(), "and its reply format isn't Claude's, so nothing is held for it");
    // Factory Droid's permission modes.
    let mut from_droid = droid_base("PostToolUse");
    from_droid["tool_name"] = json!("Execute");
    from_droid["tool_input"] = json!({ "command": "ls" });
    assert!(claude::plan(&from_droid, AT).is_none());
    assert!(droid::plan(&from_droid, AT).is_some(), "while Droid's own adapter reads it");
    // The real thing still reads, prompt id or not.
    let from_claude = json!({
        "session_id": "s1", "transcript_path": "/t", "cwd": "/repo", "hook_event_name": "UserPromptSubmit",
        "permission_mode": "acceptEdits", "prompt_id": "pr-1", "prompt": "hi",
    });
    assert_eq!(claude::plan(&from_claude, AT).unwrap().event.provider, Provider::Claude);
}
