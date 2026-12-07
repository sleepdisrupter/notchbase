//! `notchbase statusline`: the command Claude Code runs to draw its status line, and the exact source of Claude's plan
//! usage. Claude Code pipes it the session as JSON on every update. It forwards only the `rate_limits` of that to the
//! running app, over the loopback the hooks use, then runs the status line the user had before (if any) with the same
//! input and prints its output unchanged. Nothing here ever fails the status line: with the app away it still prints
//! the chained output, in a few milliseconds. See [README.md](../README.md).

mod chain;
mod forward;
pub(super) mod saved;

#[cfg(test)]
mod tests;

use std::ffi::OsStr;
use std::io::{IsTerminal, Read};

use serde_json::{Map, Value};

const STATUSLINE: &str = "statusline";
/// The windows Claude Code reports, and the two numbers of each that anyone needs.
const WINDOWS: [&str; 2] = ["five_hour", "seven_day"];

pub(super) fn is_launch(first: Option<&OsStr>) -> bool {
    first.is_some_and(|first| first == STATUSLINE)
}

/// The argument Claude Code's `statusLine` command ends with.
pub(super) const fn argument() -> &'static str {
    STATUSLINE
}

/// Runs the forwarder when the first argument is `statusline`. None means this is another kind of launch.
pub(super) fn run_from_args() -> Option<i32> {
    if !is_launch(std::env::args_os().nth(1).as_deref()) {
        return None;
    }
    let dir = crate::platform::data_dir();
    let stdin = std::io::stdin();
    // Run by hand there is nothing to read, and waiting for a person to type would hang.
    let input: Box<dyn Read + Send> = if stdin.is_terminal() { Box::new(std::io::empty()) } else { Box::new(stdin) };
    let mut out = std::io::stdout().lock();
    Some(forward::run(input, &mut out, dir.as_deref()))
}

/// Keeps what the app can use of one status-line input: `rate_limits.five_hour` and `seven_day` with their
/// `used_percentage` and `resets_at`, as numbers. Everything else the input carries (paths, the transcript's location,
/// the model, costs, the session) is dropped here, on both ends of the wire. None when no window is left.
pub(super) fn sanitize(input: &Value) -> Option<Value> {
    let limits = input.get("rate_limits")?.as_object()?;
    let mut kept = Map::new();
    for key in WINDOWS {
        let Some(window) = limits.get(key).and_then(Value::as_object) else { continue };
        let Some(used) = window.get("used_percentage").filter(|used| used.as_f64().is_some_and(f64::is_finite)) else {
            continue;
        };
        let mut clean = Map::new();
        clean.insert("used_percentage".to_owned(), used.clone());
        if let Some(resets) = window.get("resets_at").filter(|resets| resets.is_u64()) {
            clean.insert("resets_at".to_owned(), resets.clone());
        }
        kept.insert(key.to_owned(), Value::Object(clean));
    }
    if kept.is_empty() {
        return None;
    }
    let mut root = Map::new();
    root.insert("rate_limits".to_owned(), Value::Object(kept));
    Some(Value::Object(root))
}
