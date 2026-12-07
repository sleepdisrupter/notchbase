//! Claude Code's hooks: a blocking PermissionRequest, background ones for progress and a quick SessionEnd.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Spec};
use crate::assistant::provider::Provider;
use crate::assistant::timing;

pub(in crate::assistant) const SETUP: Setup = Setup::new("CLAUDE_CONFIG_DIR", ".claude", "settings.json", spec);

const KEY: &str = "claude";

pub(super) fn spec(exe: &str) -> Spec {
    Spec::new(groups(exe, KEY, Some(timing::hook_timeout_secs(Provider::Claude))), ours)
}

/// The hooks of an agent that reads Claude Code's settings format: a blocking PermissionRequest when it has one,
/// background ones for progress and a quick SessionEnd. Each handler runs `exe hook <key>` as plain arguments.
pub(super) fn groups(exe: &str, key: &str, permission_timeout: Option<u64>) -> Vec<Group> {
    let args = ["hook", key];
    let background = json!({ "type": "command", "command": exe, "args": args, "async": true });
    let quick = json!({ "type": "command", "command": exe, "args": args });
    let every_tool = |handler: &Value| json!({ "matcher": "*", "hooks": [handler] });
    let always = |handler: &Value| json!({ "hooks": [handler] });
    let mut groups = Vec::new();
    if let Some(timeout) = permission_timeout {
        let blocking = json!({ "type": "command", "command": exe, "args": args, "timeout": timeout });
        groups.push(Group::answering("PermissionRequest", every_tool(&blocking)));
    }
    groups.extend([
        Group::progress("PreToolUse", every_tool(&background)),
        Group::progress("PostToolUse", every_tool(&background)),
        Group::progress("PostToolUseFailure", every_tool(&background)),
        Group::progress("UserPromptSubmit", always(&background)),
        Group::progress("Stop", always(&background)),
        Group::progress("Notification", always(&background)),
        Group::progress("SessionEnd", always(&quick)),
    ]);
    groups
}

/// Our handlers run the notchbase executable with `hook claude`, as arguments or at the end of a shell line.
pub(super) fn ours(handler: &Value) -> bool {
    ours_for(handler, KEY)
}

pub(super) fn ours_for(handler: &Value, key: &str) -> bool {
    let Some(command) = handler.get("command").and_then(Value::as_str) else {
        return false;
    };
    let mut args = handler.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    if args.next() == Some("hook") && args.next() == Some(key) {
        return exe::names_us(command);
    }
    exe::line_is_ours(command, &format!("hook {key}"))
}
