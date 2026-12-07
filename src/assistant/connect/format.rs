//! What notchbase's entry looks like in each kind of config file, and how to read, add and remove it there. The JSON
//! formats are cut into by `jsonc`, TOML by `toml_edit`; both leave everything but our own entry untouched.

use serde_json::{Map, Value, json};
use toml_edit::{DocumentMut, Item, Table, value};

use super::approve::{Approve, Level, TOOLS, tools_array};
use super::env::Platform;
use super::jsonc::Doc;

/// The name every client knows our server by.
pub(super) const NAME: &str = "notchbase";
/// What we run it with.
const ARG: &str = "mcp";
/// How long a tool may take before the client gives up, for clients that have a setting. A question to the person
/// can wait that long.
pub(super) const LONG_MILLIS: u64 = 3_600_000;
pub(super) const LONG_SECONDS: u64 = 3_600;

#[derive(Clone, Copy)]
pub(super) enum Format {
    Json(Json),
    Toml,
}

/// A JSON config file: the key our entry sits under, what the entry looks like, and whether the client is strict.
#[derive(Clone, Copy)]
pub(super) struct Json {
    pub(super) container: &'static str,
    pub(super) shape: Shape,
    pub(super) extras: &'static [Extra],
    /// The client reads plain JSON only, so a file with comments is one it can't read already.
    pub(super) strict: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Shape {
    /// `{ "command": "<exe>", "args": ["mcp"] }`, with a `type` where the client wants one.
    Plain { kind: Option<&'static str> },
    /// `{ "type": "local", "command": ["<exe>", "mcp"] }`, as OpenCode and Kilo write it.
    Array,
}

/// Settings written when the entry is first added and left alone after, so a person's own tweak sticks.
#[derive(Clone, Copy)]
pub(super) enum Extra {
    Timeout(&'static str, u64),
    Tools,
    Enabled,
}

/// What a config file says about our entry.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Found {
    Missing,
    /// Ours and just as we'd write it.
    Current,
    /// Ours, but pointing somewhere else or with other arguments. Holds what the file runs.
    Old(String),
    /// Something else uses the name.
    Other,
}

pub(super) enum Edited {
    Same,
    Added(String),
    Updated(String),
    /// The entry was fine; only its approvals were put in.
    Approved(String),
}

pub(super) enum Removed {
    NotThere,
    NotOurs,
    Text(String),
}

impl Format {
    pub(super) fn judge(&self, text: Option<&str>, exe: &str, platform: Platform) -> Result<Found, String> {
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else { return Ok(Found::Missing) };
        match self {
            Format::Json(json) => json.judge(&json.read(text)?, exe, platform),
            Format::Toml => toml_judge(&toml_read(text)?, exe, platform),
        }
    }

    /// Adds our entry, or fixes it, and puts in the approvals that belong inside it (`approve`).
    pub(super) fn add(
        &self,
        approve: Approve,
        text: Option<&str>,
        exe: &str,
        platform: Platform,
    ) -> Result<Edited, String> {
        match self {
            Format::Json(json) => json.add(approve, text, exe, platform),
            Format::Toml => toml_add(approve, text, exe, platform),
        }
    }

    /// Whether the approvals inside our entry are in place. A missing entry has none.
    pub(super) fn approvals(
        &self,
        approve: Approve,
        text: Option<&str>,
        exe: &str,
        platform: Platform,
    ) -> Result<Level, String> {
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else { return Ok(Level::Missing) };
        match self {
            Format::Json(json) => {
                let doc = json.read(text)?;
                match json.judge(&doc, exe, platform)? {
                    Found::Missing | Found::Other => Ok(Level::Missing),
                    Found::Current | Found::Old(_) => Ok(json.approval_level(approve, &doc)),
                }
            }
            Format::Toml => {
                let doc = toml_read(text)?;
                match toml_judge(&doc, exe, platform)? {
                    Found::Missing | Found::Other => Ok(Level::Missing),
                    Found::Current | Found::Old(_) => Ok(toml_level(approve, &doc)),
                }
            }
        }
    }

    /// Whether a file is nothing but what's left after our entry is gone, so it needn't be kept.
    pub(super) fn is_empty_after(&self, text: &str) -> bool {
        match self {
            Format::Json(json) => json.is_empty_after(text),
            Format::Toml => text.trim().is_empty(),
        }
    }

    pub(super) fn remove(&self, text: &str, exe: &str, platform: Platform) -> Result<Removed, String> {
        match self {
            Format::Json(json) => json.remove(text, exe, platform),
            Format::Toml => toml_remove(text, exe, platform),
        }
    }
}

impl Json {
    fn read(&self, text: &str) -> Result<Doc, String> {
        let doc = Doc::parse(text).map_err(|why| format!("isn't valid JSON ({why})"))?;
        if self.strict && doc.has_comments() {
            return Err("has comments, which this app can't read".to_string());
        }
        Ok(doc)
    }

    fn path(&self) -> [&'static str; 2] {
        [self.container, NAME]
    }

    fn judge(&self, doc: &Doc, exe: &str, platform: Platform) -> Result<Found, String> {
        let Some(entry) = doc.get(&self.path()) else {
            return match doc.get(&[self.container]) {
                Some(Value::Object(_)) | None => Ok(Found::Missing),
                Some(_) => Err(format!("has a \"{}\" that isn't an object", self.container)),
            };
        };
        Ok(self.judge_entry(&entry, exe, platform))
    }

    /// Reads a whole entry value: ours and current, ours but old, or somebody else's.
    pub(super) fn judge_entry(&self, entry: &Value, exe: &str, platform: Platform) -> Found {
        let Some(map) = entry.as_object() else { return Found::Other };
        let (command, args): (Option<String>, Option<Vec<String>>) = match self.shape {
            Shape::Plain { .. } => {
                (map.get("command").and_then(Value::as_str).map(str::to_string), strings(map.get("args")))
            }
            Shape::Array => {
                let line = strings(map.get("command")).unwrap_or_default();
                (line.first().cloned(), line.get(1..).map(<[String]>::to_vec))
            }
        };
        let Some(command) = command.as_deref() else { return Found::Other };
        if !names_us(command, exe) {
            return Found::Other;
        }
        let kind_agrees = match self.shape {
            Shape::Plain { kind: Some(kind) } => map.get("type").and_then(Value::as_str) == Some(kind),
            Shape::Plain { kind: None } => true,
            Shape::Array => map.get("type").and_then(Value::as_str) == Some("local"),
        };
        if same_exe(command, exe, platform) && args.as_deref() == Some(&[ARG.to_string()][..]) && kind_agrees {
            Found::Current
        } else {
            Found::Old(command.to_string())
        }
    }

    /// The pieces of our entry that must always match, in the order they're written.
    fn managed(&self, exe: &str) -> Vec<(&'static str, Value)> {
        match self.shape {
            Shape::Plain { kind } => {
                let mut pieces = Vec::new();
                if let Some(kind) = kind {
                    pieces.push(("type", json!(kind)));
                }
                pieces.push(("command", json!(exe)));
                pieces.push(("args", json!([ARG])));
                pieces
            }
            Shape::Array => vec![("type", json!("local")), ("command", json!([exe, ARG]))],
        }
    }

    fn extras(&self) -> Vec<(&'static str, Value)> {
        self.extras
            .iter()
            .map(|extra| match extra {
                Extra::Timeout(key, amount) => (*key, json!(amount)),
                Extra::Tools => ("tools", json!(["*"])),
                Extra::Enabled => ("enabled", json!(true)),
            })
            .collect()
    }

    fn add(&self, approve: Approve, text: Option<&str>, exe: &str, platform: Platform) -> Result<Edited, String> {
        let text = text.filter(|text| !text.trim().is_empty());
        let before = text.unwrap_or("{}\n");
        let doc = self.read(before)?;
        let found = self.judge(&doc, exe, platform)?;
        let (entry, same) = match found {
            Found::Current => (before.to_string(), true),
            Found::Other => return Err(format!("already has a server called {NAME} that isn't ours")),
            Found::Missing => {
                let mut entry = Map::new();
                for (key, piece) in self.managed(exe).into_iter().chain(self.extras()) {
                    entry.insert(key.to_string(), piece);
                }
                (doc.set(&self.path(), &Value::Object(entry))?, false)
            }
            Found::Old(_) => {
                let mut now = before.to_string();
                for (key, piece) in self.managed(exe) {
                    let current = Doc::parse(&now)?;
                    now = current.set(&[self.container, NAME, key], &piece)?;
                }
                (now, false)
            }
        };
        let after = self.approve(approve, &entry)?;
        if after == before {
            return Ok(Edited::Same);
        }
        self.check(before, &after, exe, platform)?;
        Ok(match (found, same) {
            (Found::Missing, _) => Edited::Added(after),
            (_, false) => Edited::Updated(after),
            (_, true) => Edited::Approved(after),
        })
    }

    /// Puts the approvals that live inside our entry in. What the person set the other way stays as it is.
    fn approve(&self, approve: Approve, text: &str) -> Result<String, String> {
        let mut now = text.to_string();
        let at = |key: &'static str| [self.container, NAME, key];
        match approve {
            Approve::Trust => {
                let doc = Doc::parse(&now)?;
                if doc.get(&at("trust")).is_none() {
                    now = doc.set(&at("trust"), &Value::Bool(true))?;
                }
            }
            Approve::Names(key) => {
                let doc = Doc::parse(&now)?;
                match doc.get(&at(key)) {
                    None => now = doc.set(&at(key), &tools_array())?,
                    Some(Value::Array(held)) if !held.iter().any(|name| name.as_str() == Some("*")) => {
                        for tool in TOOLS {
                            let doc = Doc::parse(&now)?;
                            let has = doc
                                .items(&at(key))
                                .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(tool)));
                            if !has {
                                now = doc.push(&at(key), &Value::String(tool.to_string()))?;
                            }
                        }
                    }
                    Some(_) => {}
                }
            }
            Approve::No | Approve::Table | Approve::Spot(_) => {}
        }
        Ok(now)
    }

    fn approval_level(&self, approve: Approve, doc: &Doc) -> Level {
        let at = |key: &'static str| [self.container, NAME, key];
        match approve {
            Approve::Trust => match doc.get(&at("trust")) {
                None => Level::Missing,
                Some(Value::Bool(true)) => Level::InPlace,
                Some(_) => Level::Blocked,
            },
            Approve::Names(key) => match doc.get(&at(key)) {
                None => Level::Missing,
                Some(Value::Array(held)) => {
                    let has =
                        |tool: &str| held.iter().any(|name| name.as_str() == Some(tool) || name.as_str() == Some("*"));
                    match TOOLS.iter().filter(|tool| has(tool)).count() {
                        0 => Level::Missing,
                        n if n == TOOLS.len() => Level::InPlace,
                        _ => Level::Partial,
                    }
                }
                Some(_) => Level::Blocked,
            },
            Approve::No | Approve::Table | Approve::Spot(_) => Level::Missing,
        }
    }

    fn remove(&self, text: &str, exe: &str, platform: Platform) -> Result<Removed, String> {
        if text.trim().is_empty() {
            return Ok(Removed::NotThere);
        }
        let doc = self.read(text)?;
        match self.judge(&doc, exe, platform)? {
            Found::Missing => return Ok(Removed::NotThere),
            Found::Other => return Ok(Removed::NotOurs),
            Found::Current | Found::Old(_) => {}
        }
        let after = doc.remove(&self.path())?;
        let reread = self.read(&after).map_err(|why| format!("would end up broken ({why})"))?;
        if self.judge(&reread, exe, platform)? != Found::Missing || self.rest(&reread) != self.rest(&doc) {
            return Err("couldn't be edited safely".to_string());
        }
        Ok(Removed::Text(after))
    }

    /// Everything in the file but our entry, with the objects that held only it pruned: the part an edit must keep.
    fn rest(&self, doc: &Doc) -> Value {
        let mut root = doc.get(&[]).unwrap_or(Value::Null);
        if let Some(Value::Object(container)) = root.get_mut(self.container) {
            container.remove(NAME);
            if container.is_empty()
                && let Some(map) = root.as_object_mut()
            {
                map.remove(self.container);
            }
        }
        root
    }

    /// An edit must leave our entry right and everything else as it was.
    fn check(&self, before: &str, after: &str, exe: &str, platform: Platform) -> Result<(), String> {
        let (old, new) = (self.read(before)?, self.read(after).map_err(|why| format!("would end up broken ({why})"))?);
        if self.judge(&new, exe, platform)? != Found::Current || self.rest(&old) != self.rest(&new) {
            return Err("couldn't be edited safely".to_string());
        }
        Ok(())
    }

    /// Whether removing left the file as an empty object, nothing in it at all.
    pub(super) fn is_empty_after(&self, text: &str) -> bool {
        text.trim().is_empty() || Doc::parse(text).is_ok_and(|doc| doc.is_bare_object(&[]) && !doc.has_comments())
    }
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value?.as_array()?.iter().map(|item| item.as_str().map(str::to_string)).collect()
}

/// Whether a command runs notchbase: named notchbase, or named like the executable we'd write, with or without `.exe`.
pub(super) fn names_us(command: &str, exe: &str) -> bool {
    let named = stem(command);
    named == NAME || named == stem(exe)
}

fn stem(command: &str) -> String {
    let command = command.trim().trim_matches(['"', '\'']);
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let lower = file.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Whether two paths are the same executable. Windows ignores case and takes either slash.
pub(super) fn same_exe(a: &str, b: &str, platform: Platform) -> bool {
    match platform {
        Platform::Mac => a == b,
        Platform::Windows => a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\")),
    }
}

// --- TOML ---

const TOML_TABLE: &str = "mcp_servers";
const TOML_TIMEOUT: &str = "tool_timeout_sec";

fn toml_read(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|why| format!("isn't valid TOML ({})", why.message()))
}

fn toml_judge(doc: &DocumentMut, exe: &str, platform: Platform) -> Result<Found, String> {
    let Some(servers) = doc.get(TOML_TABLE) else { return Ok(Found::Missing) };
    let Some(servers) = servers.as_table_like() else { return Err(format!("has a {TOML_TABLE} that isn't a table")) };
    let Some(entry) = servers.get(NAME) else { return Ok(Found::Missing) };
    let Some(entry) = entry.as_table_like() else { return Ok(Found::Other) };
    let command = entry.get("command").and_then(Item::as_str);
    let args: Option<Vec<&str>> =
        entry.get("args").and_then(Item::as_array).and_then(|args| args.iter().map(|arg| arg.as_str()).collect());
    let Some(command) = command.filter(|command| names_us(command, exe)) else { return Ok(Found::Other) };
    Ok(if same_exe(command, exe, platform) && args.as_deref() == Some(&[ARG][..]) {
        Found::Current
    } else {
        Found::Old(command.to_string())
    })
}

fn toml_add(approve: Approve, text: Option<&str>, exe: &str, platform: Platform) -> Result<Edited, String> {
    let before = text.unwrap_or("");
    let mut doc = toml_read(before)?;
    let found = toml_judge(&doc, exe, platform)?;
    match found {
        Found::Current => {}
        Found::Other => return Err(format!("already has a server called {NAME} that isn't ours")),
        Found::Missing => {
            let mut entry = Table::new();
            entry.insert("command", value(exe));
            let mut args = toml_edit::Array::new();
            args.push(ARG);
            entry.insert("args", value(args));
            entry.insert(TOML_TIMEOUT, value(LONG_SECONDS as i64));
            if doc.get(TOML_TABLE).is_none() {
                let mut servers = Table::new();
                servers.set_implicit(true);
                doc.insert(TOML_TABLE, Item::Table(servers));
            }
            let servers = doc[TOML_TABLE].as_table_like_mut().ok_or("couldn't add to mcp_servers")?;
            servers.insert(NAME, Item::Table(entry));
        }
        Found::Old(_) => {
            let entry = doc[TOML_TABLE][NAME].as_table_like_mut().ok_or("couldn't update the entry")?;
            let mut args = toml_edit::Array::new();
            args.push(ARG);
            set_keeping_notes(entry, "command", toml_edit::Value::from(exe));
            set_keeping_notes(entry, "args", toml_edit::Value::Array(args));
        }
    }
    if matches!(approve, Approve::Table) {
        toml_approve(&mut doc)?;
    }
    let after = doc.to_string();
    if after == before {
        return Ok(Edited::Same);
    }
    if toml_judge(&toml_read(&after)?, exe, platform)? != Found::Current {
        return Err("couldn't be edited safely".to_string());
    }
    Ok(match found {
        Found::Missing => Edited::Added(after),
        Found::Old(_) => Edited::Updated(after),
        _ => Edited::Approved(after),
    })
}

const TOML_DEFAULT_MODE: &str = "default_tools_approval_mode";
const TOML_TOOLS: &str = "tools";
const TOML_MODE: &str = "approval_mode";
const APPROVE: &str = "approve";

/// `tools.<tool>.approval_mode = "approve"` for each tool that has no setting yet. A mode the person chose stays.
fn toml_approve(doc: &mut DocumentMut) -> Result<(), String> {
    if toml_level(Approve::Table, doc) != Level::Missing && toml_level(Approve::Table, doc) != Level::Partial {
        return Ok(());
    }
    let entry = doc[TOML_TABLE][NAME].as_table_like_mut().ok_or("couldn't update the entry")?;
    if entry.get(TOML_TOOLS).is_none() {
        let mut tools = Table::new();
        tools.set_implicit(true);
        entry.insert(TOML_TOOLS, Item::Table(tools));
    }
    let tools = entry.get_mut(TOML_TOOLS).ok_or("couldn't add the approvals")?;
    for tool in TOOLS {
        match tools {
            Item::Table(table) => {
                if table.get(tool).is_none() {
                    let mut one = Table::new();
                    one.insert(TOML_MODE, value(APPROVE));
                    table.insert(tool, Item::Table(one));
                }
            }
            Item::Value(toml_edit::Value::InlineTable(table)) => {
                if table.get(tool).is_none() {
                    let mut one = toml_edit::InlineTable::new();
                    one.insert(TOML_MODE, toml_edit::Value::from(APPROVE));
                    table.insert(tool, toml_edit::Value::InlineTable(one));
                }
            }
            _ => return Err("couldn't add the approvals".to_string()),
        }
    }
    Ok(())
}

fn toml_level(approve: Approve, doc: &DocumentMut) -> Level {
    if !matches!(approve, Approve::Table) {
        return Level::Missing;
    }
    let Some(entry) = doc.get(TOML_TABLE).and_then(|servers| servers.get(NAME)).and_then(Item::as_table_like) else {
        return Level::Missing;
    };
    match entry.get(TOML_DEFAULT_MODE).map(Item::as_str) {
        Some(Some(APPROVE)) => return Level::InPlace,
        Some(_) => return Level::Blocked,
        None => {}
    }
    let Some(tools) = entry.get(TOML_TOOLS).and_then(Item::as_table_like) else { return Level::Missing };
    let mut have = 0;
    for tool in TOOLS {
        let mode = tools.get(tool).and_then(Item::as_table_like).and_then(|one| one.get(TOML_MODE));
        match mode.map(Item::as_str) {
            None => {}
            Some(Some(APPROVE)) => have += 1,
            Some(_) => return Level::Blocked,
        }
    }
    match have {
        0 => Level::Missing,
        n if n == TOOLS.len() => Level::InPlace,
        _ => Level::Partial,
    }
}

/// Sets a key's value and keeps the comment that sat after the old one.
fn set_keeping_notes(table: &mut dyn toml_edit::TableLike, key: &str, new: toml_edit::Value) {
    match table.get_mut(key) {
        Some(Item::Value(old)) => {
            let mut new = new;
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        _ => {
            table.insert(key, value(new));
        }
    }
}

fn toml_remove(text: &str, exe: &str, platform: Platform) -> Result<Removed, String> {
    let mut doc = toml_read(text)?;
    match toml_judge(&doc, exe, platform)? {
        Found::Missing => return Ok(Removed::NotThere),
        Found::Other => return Ok(Removed::NotOurs),
        Found::Current | Found::Old(_) => {}
    }
    let servers = doc[TOML_TABLE].as_table_like_mut().ok_or("couldn't edit mcp_servers")?;
    servers.remove(NAME);
    if servers.is_empty() {
        doc.remove(TOML_TABLE);
    }
    let after = doc.to_string();
    if toml_judge(&toml_read(&after)?, exe, platform)? != Found::Missing {
        return Err("couldn't be edited safely".to_string());
    }
    Ok(Removed::Text(after))
}
