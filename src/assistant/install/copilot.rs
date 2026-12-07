//! GitHub Copilot's hooks, in a file of our own, `~/.copilot/hooks/notchbase.json`, which the CLI and VS Code both read.
//! Events are registered by their PascalCase names so payloads come with `hook_event_name`. Progress only. There is no
//! PreToolUse, since Copilot treats a failing PreToolUse command as a denial and a hook must never block the agent,
//! and no PermissionRequest, which fires for calls Copilot wouldn't ask about. Timeouts are in seconds, and the
//! command is given per shell.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Shape, Spec};

pub(in crate::assistant) const SETUP: Setup = Setup::new("COPILOT_HOME", ".copilot", "hooks/notchbase.json", spec);

const TAIL: &str = "hook copilot";
const QUICK_SECS: u64 = 10;

pub(super) fn spec(exe: &str) -> Spec {
    spec_for(exe, cfg!(windows))
}

pub(super) fn spec_for(exe: &str, windows: bool) -> Spec {
    let field = if windows { "powershell" } else { "bash" };
    let command = exe::line(exe, TAIL, windows, true);
    let entry = |timeout: u64| json!({ "type": "command", (field): command, "timeoutSec": timeout });
    Spec::new(
        vec![
            Group::progress("UserPromptSubmit", entry(QUICK_SECS)),
            Group::progress("PostToolUse", entry(QUICK_SECS)),
            Group::progress("Stop", entry(QUICK_SECS)),
            Group::progress("Notification", entry(QUICK_SECS)),
            Group::progress("SessionEnd", entry(QUICK_SECS)),
        ],
        ours,
    )
    .shaped(Shape::Flat)
    .seeded("version", json!(1))
    .owned()
}

pub(super) fn ours(entry: &Value) -> bool {
    ["bash", "powershell", "command"]
        .iter()
        .filter_map(|field| entry.get(*field)?.as_str())
        .any(|command| exe::line_is_ours(command, TAIL))
}
