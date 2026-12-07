//! Auggie's hooks, in `~/.augment/settings.json`. Progress only: a hook there can only deny a tool. Handlers run
//! through `/bin/sh`, or `cmd.exe` on Windows, and time out in milliseconds.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Spec};

pub(in crate::assistant) const SETUP: Setup = Setup::new("", ".augment", "settings.json", spec);

const TAIL: &str = "hook auggie";
const TIMEOUT_MS: u64 = 10_000;

pub(super) fn spec(exe: &str) -> Spec {
    spec_for(exe, cfg!(windows))
}

pub(super) fn spec_for(exe: &str, windows: bool) -> Spec {
    let command = exe::line(exe, TAIL, windows, false);
    let handler = json!({ "type": "command", "command": command, "timeout": TIMEOUT_MS });
    let tools = json!({ "matcher": "*", "hooks": [handler] });
    let always = json!({ "hooks": [handler] });
    Spec::new(
        vec![
            Group::progress("PostToolUse", tools),
            Group::progress("PromptSubmit", always.clone()),
            Group::progress("Stop", always.clone()),
            Group::progress("SessionEnd", always),
        ],
        ours,
    )
}

pub(super) fn ours(handler: &Value) -> bool {
    handler.get("command").and_then(Value::as_str).is_some_and(|command| exe::line_is_ours(command, TAIL))
}
