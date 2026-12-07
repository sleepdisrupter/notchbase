//! Claude Code is added through its own command. The tests give it a stand-in that records what it was asked and edits
//! a pretend `~/.claude.json`; the real `claude` is never run.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::super::env::Runner;
use super::super::{Change, State, add_all, add_one, remove_one, scan};
use super::{MAC_EXE, MOVED_MAC_EXE, Machine};

/// What the stand-in was asked to run.
type Calls = Arc<Mutex<Vec<(PathBuf, Vec<String>)>>>;

struct Pretend {
    calls: Calls,
    file: PathBuf,
    /// Fails every call with this, when set.
    fail: Option<&'static str>,
    /// Says yes but changes nothing.
    lie: bool,
}

impl Runner for Pretend {
    fn run(&self, program: &Path, args: &[String]) -> Result<String, String> {
        self.calls.lock().unwrap().push((program.to_path_buf(), args.to_vec()));
        if let Some(why) = self.fail {
            return Err(why.to_string());
        }
        if self.lie {
            return Ok(String::new());
        }
        let mut root: Value = fs::read_to_string(&self.file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| json!({}));
        let servers = root.as_object_mut().unwrap().entry("mcpServers").or_insert_with(|| json!({}));
        match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["mcp", "add-json", "--scope", "user", name, entry] => {
                if servers.get(*name).is_some() {
                    return Err(format!("MCP server {name} already exists in user config"));
                }
                servers[*name] = serde_json::from_str(entry).map_err(|error| error.to_string())?;
            }
            ["mcp", "remove", "--scope", "user", name] => {
                servers.as_object_mut().unwrap().remove(*name);
            }
            other => return Err(format!("unexpected arguments {other:?}")),
        }
        fs::write(&self.file, serde_json::to_string_pretty(&root).unwrap()).map_err(|error| error.to_string())?;
        Ok(String::new())
    }
}

fn with_cli(fail: Option<&'static str>, lie: bool) -> (Machine, Calls) {
    let mut machine = Machine::new(super::super::env::Platform::Mac);
    machine.write(".local/bin/claude", "");
    let calls = Calls::default();
    machine.env.runner = Arc::new(Pretend { calls: calls.clone(), file: machine.path(".claude.json"), fail, lie });
    (machine, calls)
}

fn args(calls: &Calls) -> Vec<Vec<String>> {
    calls.lock().unwrap().iter().map(|(_, args)| args.clone()).collect()
}

fn add_json(exe: &str) -> Vec<String> {
    let entry = json!({ "type": "stdio", "command": exe, "args": ["mcp"] }).to_string();
    ["mcp", "add-json", "--scope", "user", "notchbase", &entry].iter().map(|arg| arg.to_string()).collect()
}

fn remove_args() -> Vec<String> {
    ["mcp", "remove", "--scope", "user", "notchbase"].iter().map(|arg| arg.to_string()).collect()
}

#[test]
fn adds_through_the_claude_command_in_user_scope() {
    let (machine, calls) = with_cli(None, false);
    let outcome = add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Added));
    assert_eq!(args(&calls), vec![add_json(MAC_EXE)]);
    assert_eq!(calls.lock().unwrap()[0].0, machine.path(".local/bin/claude"));
    assert_eq!(state(&machine), State::Added);
    // The command did the writing, and the tools were pre-approved in the settings file: no backup of ours, and the
    // record that says what we put there.
    assert_eq!(outcome.approvals, Ok(super::super::ApprovalChange::Added));
    assert_eq!(machine.snapshot().len(), 4);
    assert!(machine.exists(".claude/settings.json") && machine.exists(".claude/settings.json.notchbase-approvals"));
}

fn state(machine: &Machine) -> State {
    scan(&machine.env, MAC_EXE.as_ref()).into_iter().find(|status| status.id == "claude-code").unwrap().state
}

#[test]
fn a_second_add_runs_nothing() {
    let (machine, calls) = with_cli(None, false);
    add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap();
    calls.lock().unwrap().clear();
    assert_eq!(add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result, Ok(Change::AlreadyAdded));
    assert!(args(&calls).is_empty());
}

#[test]
fn an_old_path_is_removed_then_added() {
    let (machine, calls) = with_cli(None, false);
    add_one(&machine.env, "claude-code", MOVED_MAC_EXE.as_ref()).unwrap();
    calls.lock().unwrap().clear();
    assert!(matches!(state(&machine), State::OldPath(_)));
    assert_eq!(add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Updated));
    assert_eq!(args(&calls), vec![remove_args(), add_json(MAC_EXE)]);
    assert_eq!(state(&machine), State::Added);
}

#[test]
fn removes_through_the_command_and_only_when_there() {
    let (machine, calls) = with_cli(None, false);
    assert_eq!(remove_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result, Ok(Change::NotThere));
    assert!(args(&calls).is_empty());
    add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap();
    calls.lock().unwrap().clear();
    assert_eq!(remove_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Removed));
    assert_eq!(args(&calls), vec![remove_args()]);
    assert_eq!(state(&machine), State::NotAdded);
}

#[test]
fn leaves_someone_elses_server_of_the_same_name_alone() {
    let (machine, calls) = with_cli(None, false);
    machine.write(".claude.json", "{\"mcpServers\": {\"notchbase\": {\"command\": \"npx\", \"args\": [\"x\"]}}}");
    assert!(add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result.unwrap_err().contains("isn't ours"));
    assert!(
        remove_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result.unwrap_err().contains("left alone")
    );
    assert!(args(&calls).is_empty());
}

#[test]
fn a_failing_command_is_reported_and_the_file_is_not_touched() {
    let (machine, _calls) = with_cli(Some("claude said: unknown option"), false);
    machine.write(".claude.json", "{\"numStartups\": 3}\n");
    let why = add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result.unwrap_err();
    assert!(why.contains("unknown option"), "{why}");
    assert_eq!(machine.read(".claude.json"), "{\"numStartups\": 3}\n");
}

#[test]
fn a_command_that_says_yes_but_changes_nothing_is_caught() {
    let (machine, _calls) = with_cli(None, true);
    let why = add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result.unwrap_err();
    assert!(why.contains("isn't in its settings yet"), "{why}");
}

#[test]
fn a_scan_reads_the_file_and_never_runs_anything() {
    let (machine, calls) = with_cli(None, false);
    machine.write(".claude.json", &format!("{{\"mcpServers\": {{\"notchbase\": {{\"type\": \"stdio\", \"command\": \"{MAC_EXE}\", \"args\": [\"mcp\"]}}}}}}"));
    assert_eq!(state(&machine), State::Added);
    assert!(args(&calls).is_empty());
}

#[test]
fn add_all_uses_the_command_only_for_claude_code() {
    let (machine, calls) = with_cli(None, false);
    machine.make_dir(".cursor");
    let outcomes = add_all(&machine.env, MAC_EXE.as_ref()).unwrap();
    assert_eq!(outcomes.iter().filter(|outcome| outcome.result == Ok(Change::Added)).count(), 2);
    assert_eq!(args(&calls).len(), 1);
    assert!(machine.read(".cursor/mcp.json").contains("notchbase"));
}

#[test]
fn without_a_command_the_file_is_edited_directly() {
    let machine = Machine::new(super::super::env::Platform::Mac);
    machine.make_dir(".claude");
    assert_eq!(add_one(&machine.env, "claude-code", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Added));
    let file: Value = serde_json::from_str(&machine.read(".claude.json")).unwrap();
    assert_eq!(file["mcpServers"]["notchbase"], json!({ "type": "stdio", "command": MAC_EXE, "args": ["mcp"] }));
}
