//! Junie's hooks, in `~/.junie/config.json`. Progress only, and never a PermissionRequest or PreToolUse hook: on a
//! PermissionRequest, a handler that exits 0 approves the request. Handlers run through `cmd /c` on Windows and time
//! out in seconds.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Spec};

pub(in crate::assistant) const SETUP: Setup = Setup::new("", ".junie", "config.json", spec);

const TAIL: &str = "hook junie";
const TIMEOUT_SECS: u64 = 10;

pub(super) fn spec(exe: &str) -> Spec {
    spec_for(exe, cfg!(windows))
}

pub(super) fn spec_for(exe: &str, windows: bool) -> Spec {
    let command = exe::line(exe, TAIL, windows, false);
    let handler = json!({ "type": "command", "command": command, "timeout": TIMEOUT_SECS });
    let tools = json!({ "matcher": "*", "hooks": [handler] });
    let always = json!({ "hooks": [handler] });
    Spec::new(
        vec![
            Group::progress("PostToolUse", tools),
            Group::progress("UserPromptSubmit", always.clone()),
            Group::progress("Stop", always.clone()),
            Group::progress("SessionEnd", always),
        ],
        ours,
    )
}

pub(super) fn ours(handler: &Value) -> bool {
    handler.get("command").and_then(Value::as_str).is_some_and(|command| exe::line_is_ours(command, TAIL))
}
