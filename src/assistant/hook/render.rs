//! What a hook prints back. Each agent builds a `Render` for its own reply format, and a release prints nothing, so the
//! agent asks on its own.

use serde_json::{Value, json};

use crate::assistant::wire::Answer;

pub(super) const DENIED: &str = "The user denied this request from notchbase.";

type Reply = Box<dyn Fn(&Answer) -> Option<String>>;

pub(super) struct Render(Option<Reply>);

impl Render {
    pub(super) fn silent() -> Self {
        Self(None)
    }

    /// Prints whatever `reply` makes of an answer. Anything but a release goes to it.
    pub(super) fn replying(reply: impl Fn(&Answer) -> Option<String> + 'static) -> Self {
        Self(Some(Box::new(reply)))
    }

    pub(super) fn output(&self, answer: &Answer) -> Option<String> {
        match (&self.0, answer) {
            (None, _) | (_, Answer::Release) => None,
            (Some(reply), answer) => reply(answer),
        }
    }
}

/// The PermissionRequest decision Claude Code and Codex both read.
pub(super) fn permission_request(decision: Value) -> String {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        }
    })
    .to_string()
}

/// The same decision for an agent that wants it without `hookEventName`, like Kiro.
pub(super) fn bare_permission_request(decision: Value) -> String {
    json!({ "hookSpecificOutput": { "decision": decision } }).to_string()
}
