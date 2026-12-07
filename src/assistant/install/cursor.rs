//! Cursor's hooks, in `~/.cursor/hooks.json`: progress only. Its permission hooks (beforeShellExecution, preToolUse and
//! the rest) block on a reply that doesn't match their schema, and nothing documents that an allow skips Cursor's own
//! prompt, so none of them are used. The ones here start a turn, finish a tool, end a turn and end a session. Commands
//! run in PowerShell on Windows and time out in seconds.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Shape, Spec};

pub(in crate::assistant) const SETUP: Setup = Setup::new("", ".cursor", "hooks.json", spec);

const TAIL: &str = "hook cursor";
const TIMEOUT_SECS: u64 = 10;

pub(super) fn spec(exe: &str) -> Spec {
    spec_for(exe, cfg!(windows))
}

pub(super) fn spec_for(exe: &str, windows: bool) -> Spec {
    let entry = json!({ "command": exe::line(exe, TAIL, windows, true), "timeout": TIMEOUT_SECS });
    Spec::new(
        vec![
            Group::progress("beforeSubmitPrompt", entry.clone()),
            Group::progress("postToolUse", entry.clone()),
            Group::progress("stop", entry.clone()),
            Group::progress("sessionEnd", entry),
        ],
        ours,
    )
    .shaped(Shape::Flat)
    .seeded("version", json!(1))
}

pub(super) fn ours(entry: &Value) -> bool {
    entry.get("command").and_then(Value::as_str).is_some_and(|command| exe::line_is_ours(command, TAIL))
}
