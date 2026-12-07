//! Kiro's hooks, in a file of our own, `~/.kiro/hooks/notchbase.json`: a version and a list of entries, each with its
//! trigger and a command action. PreToolUse is left out on purpose, since a hook that exits 0 there reads as an allow
//! and could skip Kiro's own prompt. Timeouts are in seconds.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Shape, Spec};
use crate::assistant::provider::Provider;
use crate::assistant::timing;

pub(in crate::assistant) const SETUP: Setup = Setup::new("KIRO_HOME", ".kiro", "hooks/notchbase.json", spec);

const TAIL: &str = "hook kiro";
const NAME: &str = "notchbase";
const QUICK_SECS: u64 = 10;

pub(super) fn spec(exe: &str) -> Spec {
    spec_for(exe, cfg!(windows))
}

pub(super) fn spec_for(exe: &str, windows: bool) -> Spec {
    let command = exe::line(exe, TAIL, windows, false);
    let entry = |trigger: &str, timeout: u64| {
        json!({
            "name": format!("{NAME}-{}", trigger.to_ascii_lowercase()),
            "trigger": trigger,
            "action": { "type": "command", "command": command },
            "timeout": timeout,
        })
    };
    Spec::new(
        vec![
            Group::answering(
                "PermissionRequest",
                entry("PermissionRequest", timing::hook_timeout_secs(Provider::Kiro)),
            ),
            Group::progress("UserPromptSubmit", entry("UserPromptSubmit", QUICK_SECS)),
            Group::progress("PostToolUse", entry("PostToolUse", QUICK_SECS)),
            Group::progress("Stop", entry("Stop", QUICK_SECS)),
            Group::progress("SessionEnd", entry("SessionEnd", QUICK_SECS)),
        ],
        ours,
    )
    .shaped(Shape::List)
    .seeded("version", json!("v1"))
    .owned()
}

pub(super) fn ours(entry: &Value) -> bool {
    entry
        .get("action")
        .and_then(|action| action.get("command"))
        .and_then(Value::as_str)
        .is_some_and(|command| exe::line_is_ours(command, TAIL))
}
