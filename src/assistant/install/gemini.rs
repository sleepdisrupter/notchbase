//! Gemini CLI's hooks, in `~/.gemini/settings.json`: progress only, since a hook can't approve a tool there. Handlers
//! are run in the CLI's own turn, so each one is quick. Timeouts are in milliseconds, and on Windows the command goes
//! through PowerShell.

use serde_json::{Value, json};

use super::Setup;
use super::exe;
use super::hooks::{Group, Spec};

/// `GEMINI_CLI_HOME` stands in for the home folder, and the config folder sits in it. Antigravity keeps files in
/// `~/.gemini` too, so the folder alone doesn't show Gemini CLI is there.
pub(in crate::assistant) const SETUP: Setup =
    Setup::new("GEMINI_CLI_HOME", ".gemini", "settings.json", spec).env_is_home().proof("settings.json");

const TAIL: &str = "hook gemini";
const NAME: &str = "notchbase";
const TIMEOUT_MS: u64 = 5_000;

pub(super) fn spec(exe: &str) -> Spec {
    spec_for(exe, cfg!(windows))
}

pub(super) fn spec_for(exe: &str, windows: bool) -> Spec {
    let command = exe::line(exe, TAIL, windows, true);
    let handler = json!({ "name": NAME, "type": "command", "command": command, "timeout": TIMEOUT_MS });
    let tools = json!({ "matcher": "*", "hooks": [handler] });
    let lifecycle = json!({ "hooks": [handler] });
    Spec::new(
        vec![
            Group::progress("BeforeAgent", lifecycle.clone()),
            Group::progress("BeforeTool", tools.clone()),
            Group::progress("AfterTool", tools),
            Group::progress("AfterAgent", lifecycle.clone()),
            Group::progress("Notification", lifecycle.clone()),
            Group::progress("SessionEnd", lifecycle),
        ],
        ours,
    )
}

pub(super) fn ours(handler: &Value) -> bool {
    handler.get("command").and_then(Value::as_str).is_some_and(|command| exe::line_is_ours(command, TAIL))
}
