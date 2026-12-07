//! The status line the user had before ours, kept in notchbase's own data folder (never in Claude Code's) so that it
//! can run after ours and be put back when ours is removed.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::assistant::install::exe;

const FILE: &str = "statusline.json";
const MAX_BYTES: u64 = 1024 * 1024;

/// The whole `statusLine` value as it was, with its padding and every other field, or that there was none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::assistant) struct Saved {
    pub(in crate::assistant) had: bool,
    #[serde(default)]
    pub(in crate::assistant) previous: Value,
}

impl Saved {
    pub(in crate::assistant) fn nothing() -> Self {
        Self { had: false, previous: Value::Null }
    }

    pub(in crate::assistant) fn of(previous: &Value) -> Self {
        Self { had: true, previous: previous.clone() }
    }
}

pub(in crate::assistant) fn load(dir: &Path) -> Option<Saved> {
    let file = dir.join(FILE);
    if fs::metadata(&file).ok()?.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

pub(in crate::assistant) fn store(dir: &Path, saved: &Saved) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("Couldn't create {}: {error}", dir.display()))?;
    let file = dir.join(FILE);
    let bytes = serde_json::to_vec_pretty(saved).map_err(|error| error.to_string())?;
    crate::assistant::install::write_private(&file, &bytes)
        .map_err(|error| format!("Couldn't save your status line to {}: {error}", file.display()))
}

pub(in crate::assistant) fn forget(dir: &Path) {
    let _ = fs::remove_file(dir.join(FILE));
}

/// The shell command of the status line to run after ours, if the user had one. Never ours again, so a copy of this
/// file that went wrong can't make the command run itself.
pub(in crate::assistant) fn chained(dir: &Path) -> Option<String> {
    let saved = load(dir).filter(|saved| saved.had)?;
    let command = saved.previous.get("command")?.as_str()?;
    (!command.trim().is_empty() && !exe::line_is_ours(command, super::argument())).then(|| command.to_owned())
}
