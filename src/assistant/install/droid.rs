//! Factory Droid's hooks, in `~/.factory/settings.json` (not `hooks.json`, which would take over from hooks already
//! there). Progress only: its PreToolUse fires for every tool, including the ones it runs without asking, so it can't
//! tell a request from a routine call. Handlers run through `sh`, or `cmd` on Windows, and time out in seconds.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Spec};

pub(in crate::assistant) const SETUP: Setup = Setup::new("", ".factory", "settings.json", spec);

const TAIL: &str = "hook droid";
const TIMEOUT_SECS: u64 = 10;

pub(super) fn spec(exe: &str) -> Spec {
    spec_for(exe, cfg!(windows))
}

pub(super) fn spec_for(exe: &str, windows: bool) -> Spec {
    let command = exe::line(exe, TAIL, windows, false);
    // A failing or slow handler never holds Droid up.
    let handler = json!({ "type": "command", "command": command, "timeout": TIMEOUT_SECS, "onFailure": "continue" });
    let tools = json!({ "matcher": "*", "hooks": [handler] });
    let always = json!({ "hooks": [handler] });
    Spec::new(
        vec![
            Group::progress("PreToolUse", tools.clone()),
            Group::progress("PostToolUse", tools),
            Group::progress("UserPromptSubmit", always.clone()),
            Group::progress("Notification", always.clone()),
            Group::progress("Stop", always.clone()),
            Group::progress("SessionEnd", always),
        ],
        ours,
    )
}

pub(super) fn ours(handler: &Value) -> bool {
    handler.get("command").and_then(Value::as_str).is_some_and(|command| exe::line_is_ours(command, TAIL))
}
