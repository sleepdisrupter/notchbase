//! Pre-approving notchbase's own tools, so a client doesn't ask before the first `notch_*` call. The four tools only
//! show something in the notch or ask the person a question; they can't run anything, which is why this is safe to ask
//! of a client at all. Only clients whose own docs name a per-tool or per-server allow are listed (`clients.rs` says
//! where each one is from). The rest keep asking, and `Approve::No` says so.
//!
//! Where the allow lives decides how it's kept track of:
//!
//! - **Inside our entry** (`Trust`, `Names`, `Table`): a key of the `notchbase` server entry itself, written and
//!   removed with it. `format.rs` does these, so one edit writes both and a remove leaves the file as it was.
//! - **Beside it** (`Spot`): a list or a map elsewhere in the same file, or in another file of the client's. Those are
//!   shared with the person's own settings, so every item we write is recorded in a small file beside it
//!   (`<file>.notchbase-approvals`). Remove takes out exactly those items, and nothing the person wrote, even an
//!   identical line they added by hand first.
//!
//! Never written: a wildcard that reaches past our server, or the server-wide form. A hand-written server-wide form
//! (`mcp__notchbase__*`) counts as already approved, and a rule that says ask or deny counts as the person's choice and
//! is left alone.

use serde_json::{Map, Value};

use super::format::NAME;
use super::jsonc::Doc;

/// The tools `notchbase mcp` offers. They only show things in the notch or ask the person.
pub(super) const TOOLS: [&str; 4] = ["notch_notify", "notch_progress", "notch_done", "notch_ask"];

/// How a client lets a server's tools skip its confirmation.
#[derive(Clone, Copy)]
pub(super) enum Approve {
    /// No documented setting: the client asks before the first call, and that stays.
    No,
    /// `"trust": true` in our entry (Gemini CLI, Qwen Code).
    Trust,
    /// A list of tool names under this key of our entry (`autoApprove`, `alwaysAllow`).
    Names(&'static str),
    /// Codex: `[mcp_servers.notchbase.tools.<tool>] approval_mode = "approve"`.
    Table,
    /// A list or a map beside our entry.
    Spot(Spot),
}

#[derive(Clone, Copy)]
pub(super) enum Spot {
    List(List),
    Members(Members),
}

/// An array of allowed things, such as Claude Code's `permissions.allow`.
#[derive(Clone, Copy)]
pub(super) struct List {
    pub(super) path: &'static [&'static str],
    /// What one tool looks like in the list.
    pub(super) item: fn(&str) -> Value,
    /// Hand-written items that already allow all of our tools.
    pub(super) covers: &'static [&'static str],
    /// Sibling lists in the same object where our tool's name means the person said no (`deny`, `ask`).
    pub(super) vetoes: &'static [&'static str],
}

/// A map of tool to setting, such as Zed's `agent.tool_permissions.tools`.
#[derive(Clone, Copy)]
pub(super) struct Members {
    pub(super) path: &'static [&'static str],
    pub(super) key: fn(&str) -> String,
    pub(super) value: fn() -> Value,
    /// Keys that already allow all of our tools, when their value is ours.
    pub(super) covers: &'static [&'static str],
}

/// How much of our four tools a client is told to trust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    Missing,
    Partial,
    InPlace,
    /// The person set it the other way (`trust: false`, an ask or deny rule), so it stays that way.
    Blocked,
}

/// What adding to a file would do.
pub(super) enum Plan {
    /// Nothing to write: already as wanted, or the person said no.
    Nothing(Level),
    Write {
        text: String,
        /// What was newly written, as `Spot::remove` will recognise it.
        wrote: Vec<String>,
    },
}

fn read(text: Option<&str>) -> Result<Doc, String> {
    let text = text.filter(|text| !text.trim().is_empty()).unwrap_or("{}\n");
    Doc::parse(text).map_err(|why| format!("isn't valid JSON ({why})"))
}

/// A list of tools under a key of our entry, or a flag, has to be the right kind of value to be touched.
pub(super) fn tools_array() -> Value {
    Value::Array(TOOLS.iter().map(|tool| Value::String((*tool).to_string())).collect())
}

impl Spot {
    fn path(&self) -> &'static [&'static str] {
        match self {
            Spot::List(list) => list.path,
            Spot::Members(members) => members.path,
        }
    }

    /// Where the file stands. An error says what is wrong with it, in words that follow "the file".
    pub(super) fn level(&self, text: Option<&str>) -> Result<Level, String> {
        let doc = read(text)?;
        self.judge(&doc)
    }

    fn judge(&self, doc: &Doc) -> Result<Level, String> {
        let path = self.path();
        for depth in 1..path.len() {
            if doc.get(&path[..depth]).is_some_and(|value| !value.is_object()) {
                return Err(format!("has a \"{}\" that isn't an object", path[..depth].join(".")));
            }
        }
        match self {
            Spot::List(list) => {
                let items = match doc.get(path) {
                    None => Vec::new(),
                    Some(Value::Array(items)) => items,
                    Some(_) => return Err(format!("has a \"{}\" that isn't a list", path.join("."))),
                };
                let wanted: Vec<Value> = TOOLS.iter().map(|tool| (list.item)(tool)).collect();
                if list.vetoed(doc, &wanted) {
                    return Ok(Level::Blocked);
                }
                if list.covers.iter().any(|cover| items.contains(&Value::String((*cover).to_string()))) {
                    return Ok(Level::InPlace);
                }
                Ok(level_of(wanted.iter().filter(|item| items.contains(item)).count()))
            }
            Spot::Members(members) => {
                let held = match doc.get(path) {
                    None => Map::new(),
                    Some(Value::Object(map)) => map,
                    Some(_) => return Err(format!("has a \"{}\" that isn't an object", path.join("."))),
                };
                let ours = (members.value)();
                let mut have = 0;
                for tool in TOOLS {
                    match held.get(&(members.key)(tool)) {
                        None => {}
                        Some(value) if *value == ours => have += 1,
                        Some(_) => return Ok(Level::Blocked),
                    }
                }
                for cover in members.covers {
                    match held.get(*cover) {
                        None => {}
                        Some(value) if *value == ours => return Ok(Level::InPlace),
                        Some(_) => return Ok(Level::Blocked),
                    }
                }
                Ok(level_of(have))
            }
        }
    }

    /// Plans adding what's missing. Items already there are left, whoever wrote them.
    pub(super) fn add(&self, text: Option<&str>) -> Result<Plan, String> {
        let doc = read(text)?;
        let level = self.judge(&doc)?;
        if matches!(level, Level::InPlace | Level::Blocked) {
            return Ok(Plan::Nothing(level));
        }
        let before = doc.get(&[]).unwrap_or(Value::Null);
        let mut now = text.filter(|text| !text.trim().is_empty()).unwrap_or("{}\n").to_string();
        let mut wrote = Vec::new();
        for tool in TOOLS {
            let doc = Doc::parse(&now)?;
            match self {
                Spot::List(list) => {
                    let item = (list.item)(tool);
                    if doc.items(self.path()).is_some_and(|items| items.contains(&item)) {
                        continue;
                    }
                    now = doc.push(self.path(), &item)?;
                    wrote.push(item.to_string());
                }
                Spot::Members(members) => {
                    let key = (members.key)(tool);
                    let at: Vec<&str> = self.path().iter().copied().chain([key.as_str()]).collect();
                    if doc.get(&at).is_some() {
                        continue;
                    }
                    now = doc.set(&at, &(members.value)())?;
                    wrote.push(key);
                }
            }
        }
        self.check_add(&before, &now, &wrote)?;
        Ok(Plan::Write { text: now, wrote })
    }

    /// Takes out the items recorded as ours that are still there as we wrote them. `None` when nothing changed.
    pub(super) fn remove(&self, text: &str, owned: &[String]) -> Result<Option<String>, String> {
        if owned.is_empty() || text.trim().is_empty() {
            return Ok(None);
        }
        let doc = read(Some(text))?;
        self.judge(&doc)?;
        let after = match self {
            Spot::List(_) => {
                let drop = |item: &Value| owned.contains(&item.to_string());
                doc.remove_items(self.path(), &drop)?
            }
            Spot::Members(members) => {
                let ours = (members.value)();
                let mut now = text.to_string();
                for key in owned {
                    let doc = Doc::parse(&now)?;
                    let at: Vec<&str> = self.path().iter().copied().chain([key.as_str()]).collect();
                    if doc.get(&at).is_some_and(|value| value == ours) {
                        now = doc.remove(&at)?;
                    }
                }
                now
            }
        };
        if after == text {
            return Ok(None);
        }
        self.check_remove(&doc, &after, owned)?;
        Ok(Some(after))
    }

    /// An edit must add exactly what was planned and leave everything else as it was.
    fn check_add(&self, before: &Value, after: &str, wrote: &[String]) -> Result<(), String> {
        let new = Doc::parse(after).map_err(|why| format!("would end up broken ({why})"))?;
        let new_value = new.get(&[]).unwrap_or(Value::Null);
        let same = strip(before, self.path()) == strip(&new_value, self.path());
        let held = |value: &Value| leaf(value, self.path()).cloned();
        let leaf_ok = match self {
            Spot::List(_) => {
                let mut expected = match held(before) {
                    Some(Value::Array(items)) => items,
                    _ => Vec::new(),
                };
                expected.extend(wrote.iter().filter_map(|item| serde_json::from_str::<Value>(item).ok()));
                held(&new_value) == Some(Value::Array(expected))
            }
            Spot::Members(members) => {
                let mut expected = match held(before) {
                    Some(Value::Object(map)) => map,
                    _ => Map::new(),
                };
                for key in wrote {
                    expected.insert(key.clone(), (members.value)());
                }
                held(&new_value) == Some(Value::Object(expected))
            }
        };
        if same && leaf_ok { Ok(()) } else { Err("couldn't be edited safely".to_string()) }
    }

    fn check_remove(&self, before: &Doc, after: &str, owned: &[String]) -> Result<(), String> {
        let new = Doc::parse(after).map_err(|why| format!("would end up broken ({why})"))?;
        let (old_value, new_value) = (before.get(&[]).unwrap_or(Value::Null), new.get(&[]).unwrap_or(Value::Null));
        let same = strip(&old_value, self.path()) == strip(&new_value, self.path());
        let left = |value: &Value| leaf(value, self.path()).cloned();
        let leaf_ok = match self {
            Spot::List(_) => {
                let kept: Vec<Value> = match left(&old_value) {
                    Some(Value::Array(items)) => {
                        items.into_iter().filter(|item| !owned.contains(&item.to_string())).collect()
                    }
                    _ => Vec::new(),
                };
                match left(&new_value) {
                    None => kept.is_empty(),
                    Some(Value::Array(items)) => items == kept,
                    Some(_) => false,
                }
            }
            Spot::Members(members) => {
                let ours = (members.value)();
                let kept: Map<String, Value> = match left(&old_value) {
                    Some(Value::Object(map)) => {
                        map.into_iter().filter(|(key, value)| !(owned.contains(key) && *value == ours)).collect()
                    }
                    _ => Map::new(),
                };
                match left(&new_value) {
                    None => kept.is_empty(),
                    Some(Value::Object(map)) => map == kept,
                    Some(_) => false,
                }
            }
        };
        if same && leaf_ok { Ok(()) } else { Err("couldn't be edited safely".to_string()) }
    }
}

impl List {
    /// Whether a sibling list (`deny`, `ask`) names one of our tools, or all of the server's.
    fn vetoed(&self, doc: &Doc, wanted: &[Value]) -> bool {
        let Some((_, parent)) = self.path.split_last() else { return false };
        self.vetoes.iter().any(|sibling| {
            let at: Vec<&str> = parent.iter().copied().chain([*sibling]).collect();
            doc.items(&at).is_some_and(|items| {
                items.iter().any(|item| {
                    wanted.contains(item)
                        || item
                            .as_str()
                            .is_some_and(|text| text == format!("mcp__{NAME}__*") || text == format!("mcp__{NAME}"))
                })
            })
        })
    }
}

fn level_of(have: usize) -> Level {
    match have {
        0 => Level::Missing,
        n if n >= TOOLS.len() => Level::InPlace,
        _ => Level::Partial,
    }
}

/// The value at a path of object keys.
fn leaf<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |value, key| value.as_object()?.get(*key))
}

/// The document without the value at the path, and without the objects that held only it: what an edit must keep.
fn strip(value: &Value, path: &[&str]) -> Value {
    let mut copy = value.clone();
    strip_in(&mut copy, path);
    copy
}

fn strip_in(value: &mut Value, path: &[&str]) {
    let Some((first, rest)) = path.split_first() else { return };
    let Some(map) = value.as_object_mut() else { return };
    if rest.is_empty() {
        map.remove(*first);
        return;
    }
    if let Some(inner) = map.get_mut(*first) {
        strip_in(inner, rest);
        if inner.as_object().is_some_and(Map::is_empty) {
            map.remove(*first);
        }
    }
}
