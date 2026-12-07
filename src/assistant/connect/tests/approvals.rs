//! Pre-approving notchbase's own tools: what each client gets, what is written where, and that a remove takes out only
//! what we wrote. Every test runs in a temporary home; nothing here looks at a real config.

use std::fs;

use serde_json::{Value, json};

use super::super::clients::CLIENTS;
use super::super::env::Platform::{self, Mac, Windows};
use super::super::jsonc::Doc;
use super::super::{ApprovalChange, Approvals, Change, add_all, add_one, remove_all, remove_one, scan, tally};
use super::Machine;

const SETTINGS: &str = ".claude/settings.json";
const RECORD: &str = ".claude/settings.json.notchbase-approvals";
const BACKUP: &str = ".claude/settings.json.notchbase-backup";

fn golden_path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(file!()).with_file_name("golden").join(name)
}

fn before(name: &str) -> String {
    fs::read_to_string(golden_path(&format!("{name}.before"))).unwrap()
}

/// The text a golden file holds, or rewrites it with `UPDATE_GOLDEN=1`.
fn golden(name: &str, actual: &str) {
    let path = golden_path(&format!("{name}.after"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::write(&path, actual).unwrap();
    }
    let want = fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("no golden file {}; run with UPDATE_GOLDEN=1", path.display()));
    assert_eq!(actual, want, "{name}: the file doesn't match its golden");
}

fn claude() -> Machine {
    let machine = Machine::new(Mac);
    machine.make_dir(".claude");
    machine
}

fn approvals_of(machine: &Machine, id: &str) -> Approvals {
    scan(&machine.env, machine.exe().as_ref()).into_iter().find(|status| status.id == id).unwrap().approvals
}

fn items(machine: &Machine, file: &str, path: &[&str]) -> Vec<Value> {
    Doc::parse(&machine.read(file)).unwrap().items(path).unwrap_or_default()
}

fn claude_items() -> Vec<Value> {
    ["notch_notify", "notch_progress", "notch_done", "notch_ask"]
        .iter()
        .map(|tool| json!(format!("mcp__notchbase__{tool}")))
        .collect()
}

fn record(machine: &Machine, file: &str) -> Vec<String> {
    let value: Value = serde_json::from_str(&machine.read(file)).unwrap();
    value["added"].as_array().unwrap().iter().map(|item| item.as_str().unwrap().to_string()).collect()
}

// --- Claude Code: the allow list in settings.json ---

#[test]
fn claude_code_gets_four_allow_entries_in_its_settings_beside_the_servers_file() {
    let machine = claude();
    machine.write(SETTINGS, &before("claude-settings"));
    let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Added));
    assert_eq!(outcome.approvals, Ok(ApprovalChange::Added));
    golden("claude-settings", &machine.read(SETTINGS));
    // Only the entries of ours were added to the list; the person's stay where they were.
    let allowed = items(&machine, SETTINGS, &["permissions", "allow"]);
    assert_eq!(&allowed[..2], [json!("Bash(git status)"), json!("Read(~/notes/**)")]);
    assert_eq!(&allowed[2..], claude_items());
    // The servers file is the one that got the server, and no approval leaked into it.
    assert!(machine.read(".claude.json").contains("\"notchbase\""));
    assert!(!machine.read(".claude.json").contains("permissions"));
    // What we wrote is recorded, and the first write kept the original.
    assert_eq!(record(&machine, RECORD), claude_items().iter().map(Value::to_string).collect::<Vec<_>>());
    assert_eq!(machine.read(BACKUP), before("claude-settings"));
}

#[test]
fn a_second_add_changes_nothing_anywhere() {
    let machine = claude();
    machine.write(SETTINGS, &before("claude-settings"));
    add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    let snapshot = machine.snapshot();
    let again = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(again.result, Ok(Change::AlreadyAdded));
    assert_eq!(again.approvals, Ok(ApprovalChange::AlreadyThere));
    assert_eq!(machine.snapshot(), snapshot);
}

#[test]
fn remove_gives_the_settings_back_exactly_and_leaves_no_trace() {
    let machine = claude();
    machine.write(SETTINGS, &before("claude-settings"));
    let at_first = machine.snapshot();
    add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    let outcome = remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Removed));
    assert_eq!(outcome.approvals, Ok(ApprovalChange::Removed));
    assert_eq!(machine.read(SETTINGS), before("claude-settings"));
    assert!(!machine.exists(RECORD) && !machine.exists(BACKUP));
    // The servers file we made is gone too, so the home is as it was.
    assert_eq!(machine.snapshot(), at_first);
    let again = remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!((again.result, again.approvals), (Ok(Change::NotThere), Ok(ApprovalChange::NotThere)));
}

#[test]
fn a_settings_file_we_made_is_deleted_by_remove() {
    let machine = claude();
    let at_first = machine.snapshot();
    add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    golden("claude-settings-fresh", &machine.read(SETTINGS));
    assert!(!machine.exists(BACKUP), "a file that wasn't there has nothing to back up");
    remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(machine.snapshot(), at_first);
}

#[test]
fn a_file_we_made_that_the_person_then_added_to_keeps_their_part() {
    let machine = claude();
    add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    let text = machine.read(SETTINGS).replace("\"permissions\"", "\"model\": \"opus\",\n  \"permissions\"");
    machine.write(SETTINGS, &text);
    remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    let rest: Value = serde_json::from_str(&machine.read(SETTINGS)).unwrap();
    assert_eq!(rest, json!({ "model": "opus" }));
    assert!(!machine.exists(RECORD));
}

#[test]
fn an_approval_the_person_wrote_themselves_is_never_ours_to_take_out() {
    let machine = claude();
    machine.write(
        SETTINGS,
        "{\n  \"permissions\": {\n    \"allow\": [\n      \"mcp__notchbase__notch_ask\",\n      \"Bash(ls)\"\n    ]\n  }\n}\n",
    );
    let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::Added));
    // Three were written, and only those three are recorded.
    let recorded = record(&machine, RECORD);
    assert_eq!(recorded.len(), 3);
    assert!(!recorded.contains(&json!("mcp__notchbase__notch_ask").to_string()));
    assert_eq!(items(&machine, SETTINGS, &["permissions", "allow"]).len(), 5);
    remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(
        items(&machine, SETTINGS, &["permissions", "allow"]),
        vec![json!("mcp__notchbase__notch_ask"), json!("Bash(ls)")]
    );
    assert!(!machine.exists(RECORD));
}

#[test]
fn with_no_record_nothing_in_the_list_is_taken_out() {
    // The person approved all four by hand before notchbase ever ran. Nothing was written, so nothing is removed.
    let machine = claude();
    let all: Vec<Value> = claude_items();
    machine.write(SETTINGS, &serde_json::to_string_pretty(&json!({ "permissions": { "allow": all } })).unwrap());
    let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::AlreadyThere));
    assert!(!machine.exists(RECORD) && !machine.exists(BACKUP));
    let held = machine.read(SETTINGS);
    let outcome = remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::NotThere));
    assert_eq!(machine.read(SETTINGS), held);
}

#[test]
fn a_deleted_record_means_the_entries_are_left_where_they_are() {
    let machine = claude();
    add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    fs::remove_file(machine.path(RECORD)).unwrap();
    let held = machine.read(SETTINGS);
    remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(machine.read(SETTINGS), held);
}

#[test]
fn an_unreadable_record_is_an_error_and_changes_nothing() {
    let machine = claude();
    add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    machine.write(RECORD, "not json");
    let held = machine.snapshot();
    let outcome = remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert!(outcome.approvals.unwrap_err().contains("left as they are"));
    // The server itself still came out.
    assert_eq!(outcome.result, Ok(Change::Removed));
    let after = machine.snapshot();
    assert_eq!(after.get(&machine.path(SETTINGS)), held.get(&machine.path(SETTINGS)));
    assert_eq!(after.get(&machine.path(RECORD)), held.get(&machine.path(RECORD)));
}

#[test]
fn an_unparsable_settings_file_is_left_untouched_and_the_server_is_still_added() {
    let machine = claude();
    let broken = "{\n  \"permissions\": {\n    \"allow\": [\"Bash(ls)\"\n  }\n";
    machine.write(SETTINGS, broken);
    let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Added));
    let why = outcome.approvals.unwrap_err();
    assert!(why.contains("permissions file") && why.contains("left untouched"), "{why}");
    assert_eq!(machine.read(SETTINGS), broken);
    assert!(!machine.exists(BACKUP) && !machine.exists(RECORD));
    assert!(matches!(approvals_of(&machine, "claude-code"), Approvals::Unreadable(_)));
    // And the remove doesn't touch it either.
    let outcome = remove_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Removed));
    assert_eq!(machine.read(SETTINGS), broken);
}

#[test]
fn a_list_that_isnt_a_list_is_refused() {
    let machine = claude();
    let odd = "{ \"permissions\": { \"allow\": \"everything\" } }\n";
    machine.write(SETTINGS, odd);
    let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert!(outcome.approvals.unwrap_err().contains("isn't a list"));
    assert_eq!(machine.read(SETTINGS), odd);
}

#[test]
fn a_hand_written_server_wide_allow_counts_and_nothing_is_added() {
    for cover in ["mcp__notchbase__*", "mcp__notchbase"] {
        let machine = claude();
        let text = format!("{{\n  \"permissions\": {{\n    \"allow\": [\"{cover}\"]\n  }}\n}}\n");
        machine.write(SETTINGS, &text);
        assert_eq!(approvals_of(&machine, "claude-code"), Approvals::InPlace);
        let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
        assert_eq!(outcome.approvals, Ok(ApprovalChange::AlreadyThere), "{cover}");
        assert_eq!(machine.read(SETTINGS), text, "{cover}");
        assert!(!machine.exists(RECORD) && !machine.exists(BACKUP));
    }
}

#[test]
fn a_rule_that_says_ask_or_deny_is_the_persons_choice() {
    for list in ["deny", "ask"] {
        for rule in ["mcp__notchbase__notch_ask", "mcp__notchbase__*"] {
            let machine = claude();
            let text = format!("{{\n  \"permissions\": {{\n    \"{list}\": [\"{rule}\"]\n  }}\n}}\n");
            machine.write(SETTINGS, &text);
            assert_eq!(approvals_of(&machine, "claude-code"), Approvals::Blocked, "{list} {rule}");
            let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
            assert_eq!(outcome.result, Ok(Change::Added));
            assert!(outcome.approvals.unwrap_err().contains("ask before using"), "{list} {rule}");
            assert_eq!(machine.read(SETTINGS), text, "{list} {rule}");
        }
    }
}

#[test]
fn the_allow_list_is_never_written_with_a_wildcard_past_our_server() {
    let machine = claude();
    add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    let text = machine.read(SETTINGS);
    assert!(!text.contains('*'), "{text}");
    for item in items(&machine, SETTINGS, &["permissions", "allow"]) {
        assert!(item.as_str().unwrap().starts_with("mcp__notchbase__notch_"));
    }
}

#[test]
fn settings_follow_the_claude_config_dir_the_env_gives() {
    let mut machine = Machine::new(Mac);
    let moved = machine.dir.path().join("elsewhere").join("claude");
    fs::create_dir_all(&moved).unwrap();
    machine.env.overrides.insert("CLAUDE_CONFIG_DIR".to_string(), moved.clone());
    let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::Added));
    assert!(moved.join("settings.json").is_file());
    assert!(moved.join(".claude.json").is_file());
    assert!(!machine.exists(".claude"), "the default folder was made anyway");
    assert!(!machine.exists(".claude.json"));
}

#[test]
fn claude_code_asks_nothing_when_it_isnt_installed() {
    let machine = Machine::new(Mac);
    let outcome = add_one(&machine.env, "claude-code", machine.exe().as_ref()).unwrap();
    assert_eq!((outcome.result, outcome.approvals), (Ok(Change::NotInstalled), Ok(ApprovalChange::Skipped)));
    assert!(machine.tree().is_empty());
}

// --- Devin: the same rules, in config.json ---

#[test]
fn devin_gets_the_same_rules_in_its_config_file_on_both_systems() {
    for (platform, folder) in [(Mac, ".config/devin"), (Windows, "AppData/Roaming/devin")] {
        let machine = Machine::new(platform);
        let file = format!("{folder}/config.json");
        machine.write(&file, &before("devin-config"));
        let outcome = add_one(&machine.env, "devin", machine.exe().as_ref()).unwrap();
        assert_eq!((outcome.result, outcome.approvals), (Ok(Change::Added), Ok(ApprovalChange::Added)), "{platform:?}");
        if platform == Mac {
            golden("devin-config", &machine.read(&file));
        }
        let allowed = items(&machine, &file, &["permissions", "allow"]);
        assert_eq!(allowed[0], json!("Exec(git status)"));
        assert_eq!(allowed.len(), 5);
        assert!(machine.exists(&format!("{folder}/mcp_config.json")));
        assert!(!machine.read(&format!("{folder}/mcp_config.json")).contains("permissions"));
        remove_one(&machine.env, "devin", machine.exe().as_ref()).unwrap();
        assert_eq!(machine.read(&file), before("devin-config"), "{platform:?}");
        assert!(!machine.exists(&format!("{file}.notchbase-approvals")), "{platform:?}");
    }
}

// --- Inside our own entry ---

fn entry_machine(id_marker: &str, file: &str, text: &str, platform: Platform) -> Machine {
    let machine = Machine::new(platform);
    machine.make_dir(id_marker);
    machine.write(file, text);
    machine
}

#[test]
fn gemini_trusts_our_server_and_nothing_else() {
    let machine = Machine::new(Mac);
    let file = ".gemini/settings.json";
    machine.write(file, "{}\n");
    let outcome = add_one(&machine.env, "gemini-cli", machine.exe().as_ref());
    assert!(outcome.unwrap().result.is_ok());
    let doc: Value = serde_json::from_str(&machine.read(file)).unwrap();
    assert_eq!(doc["mcpServers"]["notchbase"]["trust"], json!(true));
    assert_eq!(doc.as_object().unwrap().len(), 1, "something besides mcpServers was written");
    assert_eq!(approvals_of(&machine, "gemini-cli"), Approvals::InPlace);
}

#[test]
fn trust_set_to_false_stays_false_and_is_reported() {
    let text = "{\n  \"mcpServers\": {\n    \"notchbase\": { \"command\": \"/Applications/notchbase.app/Contents/MacOS/notchbase\", \"args\": [\"mcp\"], \"trust\": false }\n  }\n}\n";
    let machine = entry_machine(".gemini", ".gemini/settings.json", text, Mac);
    assert_eq!(approvals_of(&machine, "gemini-cli"), Approvals::Blocked);
    let outcome = add_one(&machine.env, "gemini-cli", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::AlreadyAdded));
    assert!(outcome.approvals.unwrap_err().contains("ask before"));
    assert_eq!(machine.read(".gemini/settings.json"), text);
}

#[test]
fn an_entry_added_before_this_existed_gets_its_approvals_on_the_next_add() {
    let text = "{\n  \"mcpServers\": {\n    \"notchbase\": {\n      \"command\": \"/Applications/notchbase.app/Contents/MacOS/notchbase\",\n      \"args\": [\"mcp\"],\n      \"timeout\": 3600000\n    }\n  }\n}\n";
    let machine = entry_machine(".gemini", ".gemini/settings.json", text, Mac);
    assert_eq!(approvals_of(&machine, "gemini-cli"), Approvals::Missing);
    let outcome = add_one(&machine.env, "gemini-cli", machine.exe().as_ref()).unwrap();
    assert_eq!((outcome.result, outcome.approvals), (Ok(Change::AlreadyAdded), Ok(ApprovalChange::Added)));
    assert_eq!(machine.read(".gemini/settings.json"), text.replace("3600000\n", "3600000,\n      \"trust\": true\n"));
    // Taking it out removes the entry, trust and all, and the file goes back to how it was before notchbase.
    remove_one(&machine.env, "gemini-cli", machine.exe().as_ref()).unwrap();
    assert!(!machine.exists(".gemini/settings.json"), "a file that held only our entry should be gone");
}

#[test]
fn a_name_list_gains_only_what_is_missing_and_keeps_the_persons_names() {
    let text = "{\n  \"mcpServers\": {\n    \"notchbase\": {\n      \"command\": \"/Applications/notchbase.app/Contents/MacOS/notchbase\",\n      \"args\": [\"mcp\"],\n      \"autoApprove\": [\n        \"notch_ask\", // by hand\n        \"mine\"\n      ]\n    }\n  }\n}\n";
    let machine = entry_machine(".cline", ".cline/data/settings/cline_mcp_settings.json", text, Mac);
    let file = ".cline/data/settings/cline_mcp_settings.json";
    assert_eq!(approvals_of(&machine, "cline"), Approvals::Partial);
    let outcome = add_one(&machine.env, "cline", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::Added));
    let names = items(&machine, file, &["mcpServers", "notchbase", "autoApprove"]);
    assert_eq!(names, ["notch_ask", "mine", "notch_notify", "notch_progress", "notch_done"].map(Value::from).to_vec());
    assert!(machine.read(file).contains("// by hand"), "a comment inside the list was lost");
    assert_eq!(approvals_of(&machine, "cline"), Approvals::InPlace);
}

#[test]
fn a_star_in_the_list_already_covers_the_tools() {
    let text = "{\"mcpServers\":{\"notchbase\":{\"command\":\"/Applications/notchbase.app/Contents/MacOS/notchbase\",\"args\":[\"mcp\"],\"autoApprove\":[\"*\"]}}}";
    let machine = entry_machine(".kiro", ".kiro/settings/mcp.json", text, Mac);
    assert_eq!(approvals_of(&machine, "kiro"), Approvals::InPlace);
    let outcome = add_one(&machine.env, "kiro", machine.exe().as_ref()).unwrap();
    assert_eq!((outcome.result, outcome.approvals), (Ok(Change::AlreadyAdded), Ok(ApprovalChange::AlreadyThere)));
    assert_eq!(machine.read(".kiro/settings/mcp.json"), text);
}

#[test]
fn roo_gets_always_allow_in_strict_json() {
    let marker = "Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline";
    let machine = Machine::new(Mac);
    machine.make_dir(marker);
    add_one(&machine.env, "roo-code", machine.exe().as_ref()).unwrap();
    let file = format!("{marker}/settings/mcp_settings.json");
    let names = items(&machine, &file, &["mcpServers", "notchbase", "alwaysAllow"]);
    assert_eq!(names, ["notch_notify", "notch_progress", "notch_done", "notch_ask"].map(Value::from).to_vec());
}

// --- Codex ---

const CODEX: &str = ".codex/config.toml";

fn codex(text: Option<&str>) -> Machine {
    let machine = Machine::new(Mac);
    machine.make_dir(".codex");
    if let Some(text) = text {
        machine.write(CODEX, text);
    }
    machine
}

#[test]
fn codex_gets_a_table_per_tool() {
    let machine = codex(None);
    let outcome = add_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::Added));
    golden("codex-approvals-fresh", &machine.read(CODEX));
    let toml: toml_edit::DocumentMut = machine.read(CODEX).parse().unwrap();
    for tool in ["notch_notify", "notch_progress", "notch_done", "notch_ask"] {
        assert_eq!(toml["mcp_servers"]["notchbase"]["tools"][tool]["approval_mode"].as_str(), Some("approve"));
    }
    assert_eq!(approvals_of(&machine, "codex"), Approvals::InPlace);
    let snapshot = machine.snapshot();
    let again = add_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
    assert_eq!((again.result, again.approvals), (Ok(Change::AlreadyAdded), Ok(ApprovalChange::AlreadyThere)));
    assert_eq!(machine.snapshot(), snapshot);
    remove_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
    assert!(!machine.exists(CODEX));
}

#[test]
fn a_codex_default_of_approve_is_enough() {
    let text = "[mcp_servers.notchbase]\ncommand = \"/Applications/notchbase.app/Contents/MacOS/notchbase\"\nargs = [\"mcp\"]\ndefault_tools_approval_mode = \"approve\"\n";
    let machine = codex(Some(text));
    assert_eq!(approvals_of(&machine, "codex"), Approvals::InPlace);
    let outcome = add_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
    assert_eq!((outcome.result, outcome.approvals), (Ok(Change::AlreadyAdded), Ok(ApprovalChange::AlreadyThere)));
    assert_eq!(machine.read(CODEX), text);
}

#[test]
fn a_codex_mode_the_person_chose_is_left_alone() {
    for text in [
        "[mcp_servers.notchbase]\ncommand = \"/Applications/notchbase.app/Contents/MacOS/notchbase\"\nargs = [\"mcp\"]\ndefault_tools_approval_mode = \"prompt\"\n",
        "[mcp_servers.notchbase]\ncommand = \"/Applications/notchbase.app/Contents/MacOS/notchbase\"\nargs = [\"mcp\"]\n\n[mcp_servers.notchbase.tools.notch_ask]\napproval_mode = \"prompt\"\n",
    ] {
        let machine = codex(Some(text));
        assert_eq!(approvals_of(&machine, "codex"), Approvals::Blocked);
        let outcome = add_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
        assert!(outcome.approvals.unwrap_err().contains("ask before"));
        assert_eq!(machine.read(CODEX), text);
    }
}

#[test]
fn a_codex_entry_written_as_an_inline_table_gets_inline_approvals() {
    let text = "# my servers\n[mcp_servers]\nnotchbase = { command = \"/Applications/notchbase.app/Contents/MacOS/notchbase\", args = [\"mcp\"] }\n";
    let machine = codex(Some(text));
    let outcome = add_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::Added), "{:?}", outcome.result);
    let held = machine.read(CODEX);
    assert!(held.starts_with("# my servers\n"));
    let toml: toml_edit::DocumentMut = held.parse().unwrap();
    assert_eq!(toml["mcp_servers"]["notchbase"]["tools"]["notch_ask"]["approval_mode"].as_str(), Some("approve"));
    assert_eq!(approvals_of(&machine, "codex"), Approvals::InPlace);
}

#[test]
fn codex_keeps_the_persons_comments_and_other_servers() {
    let text = "# my codex\nmodel = \"gpt\"\n\n[mcp_servers.other]\ncommand = \"x\" # mine\n";
    let machine = codex(Some(text));
    add_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
    let held = machine.read(CODEX);
    assert!(held.starts_with(text), "{held}");
    remove_one(&machine.env, "codex", machine.exe().as_ref()).unwrap();
    assert_eq!(machine.read(CODEX), text);
}

// --- Beside the entry, in the same file ---

#[test]
fn zed_lists_each_tool_with_a_default_of_allow_and_keeps_the_agent_settings() {
    let machine = Machine::new(Mac);
    machine.make_dir(".config/zed");
    let file = ".config/zed/settings.json";
    machine.write(file, &before("zed-mac-agent"));
    let outcome = add_one(&machine.env, "zed", machine.exe().as_ref()).unwrap();
    assert_eq!((outcome.result, outcome.approvals), (Ok(Change::Added), Ok(ApprovalChange::Added)));
    let doc = Doc::parse(&machine.read(file)).unwrap();
    let tools = doc.get(&["agent", "tool_permissions", "tools"]).unwrap();
    assert_eq!(tools["terminal"], json!({ "default": "confirm" }));
    for tool in ["notch_notify", "notch_progress", "notch_done", "notch_ask"] {
        assert_eq!(tools[format!("mcp:notchbase:{tool}")], json!({ "default": "allow" }));
    }
    assert!(machine.read(file).contains("// keep asking before the terminal runs anything"));
    assert_eq!(record(&machine, &format!("{file}.notchbase-approvals")).len(), 4);
}

#[test]
fn a_zed_setting_other_than_allow_stands_and_nothing_else_is_written() {
    let machine = Machine::new(Mac);
    machine.make_dir(".config/zed");
    let file = ".config/zed/settings.json";
    let text = "{\n  \"agent\": { \"tool_permissions\": { \"tools\": { \"mcp:notchbase:notch_ask\": { \"default\": \"confirm\" } } } }\n}\n";
    machine.write(file, text);
    assert_eq!(approvals_of(&machine, "zed"), Approvals::Blocked);
    let outcome = add_one(&machine.env, "zed", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Added));
    assert!(outcome.approvals.unwrap_err().contains("ask before"));
    let held = machine.read(file);
    assert!(held.contains("\"confirm\"") && !held.contains("notch_notify"), "{held}");
    assert!(!machine.exists(&format!("{file}.notchbase-approvals")));
}

#[test]
fn zed_remove_takes_only_the_entries_we_wrote() {
    let machine = Machine::new(Mac);
    machine.make_dir(".config/zed");
    let file = ".config/zed/settings.json";
    let text = "{\n  \"agent\": {\n    \"tool_permissions\": {\n      \"tools\": {\n        \"mcp:notchbase:notch_done\": { \"default\": \"allow\" }\n      }\n    }\n  }\n}\n";
    machine.write(file, text);
    add_one(&machine.env, "zed", machine.exe().as_ref()).unwrap();
    assert_eq!(record(&machine, &format!("{file}.notchbase-approvals")).len(), 3);
    remove_one(&machine.env, "zed", machine.exe().as_ref()).unwrap();
    assert_eq!(machine.read(file), text);
}

#[test]
fn kilo_takes_a_server_wide_allow_as_covering_and_writes_per_tool_keys_otherwise() {
    let file = ".config/kilo/kilo.jsonc";
    let machine = Machine::new(Mac);
    machine.make_dir(".config/kilo");
    machine.write(file, "{ \"permission\": { \"notchbase_*\": \"allow\" } }\n");
    assert_eq!(approvals_of(&machine, "kilo-code"), Approvals::InPlace);
    let outcome = add_one(&machine.env, "kilo-code", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.approvals, Ok(ApprovalChange::AlreadyThere));
    assert!(!machine.read(file).contains("notchbase_notch"));

    let other = Machine::new(Mac);
    other.make_dir(".config/kilo");
    add_one(&other.env, "kilo-code", other.exe().as_ref()).unwrap();
    let doc = Doc::parse(&other.read(".config/kilo/kilo.json")).unwrap();
    assert_eq!(doc.get(&["permission", "notchbase_notch_ask"]), Some(json!("allow")));
    assert_eq!(doc.get(&["permission", "notchbase_*"]), None);
}

#[test]
fn crush_and_auggie_get_the_names_their_docs_give() {
    let machine = Machine::new(Mac);
    machine.make_dir(".config/crush");
    machine.make_dir(".augment");
    add_one(&machine.env, "crush", machine.exe().as_ref()).unwrap();
    add_one(&machine.env, "auggie", machine.exe().as_ref()).unwrap();
    assert_eq!(
        items(&machine, ".config/crush/crush.json", &["permissions", "allowed_tools"]),
        [
            "mcp_notchbase_notch_notify",
            "mcp_notchbase_notch_progress",
            "mcp_notchbase_notch_done",
            "mcp_notchbase_notch_ask"
        ]
        .map(Value::from)
        .to_vec()
    );
    let rules = items(&machine, ".augment/settings.json", &["toolPermissions"]);
    assert_eq!(rules.len(), 4);
    assert_eq!(rules[0], json!({ "toolName": "notch_notify_notchbase", "permission": { "type": "allow" } }));
    assert_eq!(rules[3], json!({ "toolName": "notch_ask_notchbase", "permission": { "type": "allow" } }));
}

#[test]
fn a_broken_same_file_spot_leaves_the_file_and_the_record_alone() {
    // The servers key is fine, but `agent` isn't an object, so the approvals can't go in. The server still does.
    let machine = Machine::new(Mac);
    machine.make_dir(".config/zed");
    let file = ".config/zed/settings.json";
    machine.write(file, "{ \"agent\": 3 }\n");
    let outcome = add_one(&machine.env, "zed", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Added));
    assert!(outcome.approvals.unwrap_err().contains("isn't an object"));
    assert!(machine.read(file).contains("\"agent\": 3"));
    assert!(!machine.exists(&format!("{file}.notchbase-approvals")));
}

// --- Status, the whole set, and what can't be pre-approved ---

#[test]
fn exactly_these_clients_have_a_documented_setting() {
    let mut supported: Vec<&str> = CLIENTS
        .iter()
        .filter(|client| !matches!(client.approve, super::super::approve::Approve::No))
        .map(|client| client.id)
        .collect();
    supported.sort();
    assert_eq!(
        supported,
        [
            "auggie",
            "claude-code",
            "cline",
            "codex",
            "crush",
            "devin",
            "gemini-cli",
            "kilo-code",
            "kiro",
            "qwen-code",
            "roo-code",
            "zed"
        ]
    );
}

#[test]
fn status_follows_the_whole_cycle_for_every_client_on_both_systems() {
    for platform in [Mac, Windows] {
        let machine = Machine::new(platform);
        // Everything installed: a folder per client from the detection table.
        for marker in [
            ".claude",
            ".codex",
            ".gemini/settings.json",
            ".qwen",
            ".cursor",
            ".kiro",
            ".cline",
            ".augment",
            ".config/crush",
            ".config/kilo",
            ".config/zed",
            ".config/devin",
            "AppData/Roaming/Zed",
            "AppData/Roaming/devin",
            ".copilot",
            ".factory",
            ".junie",
            ".warp",
            ".void-editor",
            ".continue",
            ".lmstudio",
            ".pi/agent",
            ".config/amp",
            ".config/opencode",
            ".codeium/windsurf",
            ".codeium/windsurf-next",
            "AppData/Roaming/Code/User/globalStorage/rooveterinaryinc.roo-cline",
            "Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline",
            "Library/Application Support/Claude",
            "AppData/Roaming/Claude",
        ] {
            if marker.ends_with(".json") {
                machine.write(marker, "{}\n");
            } else {
                machine.make_dir(marker);
            }
        }
        let exe = machine.exe();
        let supported = |id: &str| {
            CLIENTS
                .iter()
                .find(|client| client.id == id)
                .is_some_and(|client| !matches!(client.approve, super::super::approve::Approve::No))
        };
        for status in scan(&machine.env, exe.as_ref()) {
            let want = if supported(status.id) { Approvals::Missing } else { Approvals::Unsupported };
            assert_eq!(status.approvals, want, "{platform:?} {} before", status.id);
        }
        let outcomes = add_all(&machine.env, exe.as_ref()).unwrap();
        for outcome in &outcomes {
            if outcome.result == Ok(Change::NotInstalled) {
                continue;
            }
            let want = if supported(outcome.id) { Ok(ApprovalChange::Added) } else { Ok(ApprovalChange::Unsupported) };
            assert_eq!(outcome.approvals, want, "{platform:?} {}: {:?}", outcome.id, outcome.result);
        }
        let statuses = scan(&machine.env, exe.as_ref());
        for status in &statuses {
            if status.state == super::super::State::NotInstalled {
                continue;
            }
            let want = if supported(status.id) { Approvals::InPlace } else { Approvals::Unsupported };
            assert_eq!(status.approvals, want, "{platform:?} {} after", status.id);
        }
        let count = tally(&statuses);
        assert_eq!(count.approved, count.approvable, "{platform:?}");
        assert!(count.approvable > 0 && count.approvable < count.added, "{platform:?} {count:?}");
        // The whole second pass changes nothing, in any file.
        let snapshot = machine.snapshot();
        let again = add_all(&machine.env, exe.as_ref()).unwrap();
        assert!(again.iter().all(|outcome| !matches!(outcome.approvals, Ok(ApprovalChange::Added))), "{platform:?}");
        assert_eq!(machine.snapshot(), snapshot, "{platform:?}: a second add_all changed something");
        // And one remove takes every approval of ours out with the servers.
        let outcomes = remove_all(&machine.env, exe.as_ref()).unwrap();
        for outcome in &outcomes {
            if outcome.result == Ok(Change::NotInstalled) {
                continue;
            }
            let want =
                if supported(outcome.id) { Ok(ApprovalChange::Removed) } else { Ok(ApprovalChange::Unsupported) };
            assert_eq!(outcome.approvals, want, "{platform:?} {}", outcome.id);
        }
        let leftovers: Vec<_> = machine
            .tree()
            .into_iter()
            .filter(|path| {
                path.to_string_lossy().contains(".notchbase-") || path.to_string_lossy().contains("approvals")
            })
            .collect();
        assert!(leftovers.is_empty(), "{platform:?}: {leftovers:?}");
        for status in scan(&machine.env, exe.as_ref()) {
            if status.state != super::super::State::NotInstalled && supported(status.id) {
                assert_eq!(status.approvals, Approvals::Missing, "{platform:?} {} after remove", status.id);
            }
        }
    }
}

#[test]
fn partial_approvals_are_reported_as_partial() {
    let machine = claude();
    machine.write(SETTINGS, "{ \"permissions\": { \"allow\": [\"mcp__notchbase__notch_ask\"] } }\n");
    assert_eq!(approvals_of(&machine, "claude-code"), Approvals::Partial);
}

// --- The array editor under the shapes people write ---

fn push(text: &str, item: &str) -> String {
    Doc::parse(text).unwrap().push(&["a"], &json!(item)).unwrap()
}

fn drop_item(text: &str, item: &str) -> String {
    let item = json!(item);
    Doc::parse(text).unwrap().remove_items(&["a"], &|value| *value == item).unwrap()
}

#[test]
fn pushing_and_dropping_an_item_round_trips_through_every_layout() {
    for (name, text) in [
        ("inline", "{ \"a\": [\"x\", \"y\"] }\n"),
        ("one per line", "{\n  \"a\": [\n    \"x\",\n    \"y\"\n  ]\n}\n"),
        ("one per line, trailing comma", "{\n  \"a\": [\n    \"x\",\n    \"y\",\n  ]\n}\n"),
        ("comment between", "{\n  \"a\": [\n    \"x\", // first\n    // then\n    \"y\"\n  ]\n}\n"),
        ("crlf", "{\r\n  \"a\": [\r\n    \"x\",\r\n    \"y\"\r\n  ]\r\n}\r\n"),
        ("tabs", "{\n\t\"a\": [\n\t\t\"x\"\n\t]\n}\n"),
        ("single", "{ \"a\": [\"x\"] }\n"),
    ] {
        let pushed = push(text, "new");
        let held = Doc::parse(&pushed).unwrap().items(&["a"]).unwrap();
        assert_eq!(held.last(), Some(&json!("new")), "{name}: {pushed}");
        assert_eq!(drop_item(&pushed, "new"), text, "{name}: {pushed}");
    }
}

#[test]
fn an_inline_list_with_a_trailing_comma_stays_valid_both_ways() {
    let text = "{ \"a\": [\"x\", \"y\",] }\n";
    let pushed = push(text, "new");
    assert_eq!(Doc::parse(&pushed).unwrap().items(&["a"]), Some(vec![json!("x"), json!("y"), json!("new")]));
    let back = drop_item(&pushed, "new");
    assert_eq!(Doc::parse(&back).unwrap().items(&["a"]), Some(vec![json!("x"), json!("y")]));
}

#[test]
fn dropping_the_first_last_and_only_item_keeps_the_rest_valid() {
    let multi = "{\n  \"a\": [\n    \"x\",\n    \"y\", // keep\n    \"z\"\n  ],\n  \"b\": 1\n}\n";
    for (item, rest) in [("x", ["y", "z"].as_slice()), ("y", ["x", "z"].as_slice()), ("z", ["x", "y"].as_slice())] {
        let out = drop_item(multi, item);
        let held = Doc::parse(&out).unwrap();
        assert_eq!(
            held.items(&["a"]).unwrap(),
            rest.iter().map(|text| json!(text)).collect::<Vec<_>>(),
            "{item}: {out}"
        );
        assert_eq!(held.get(&["b"]), Some(json!(1)));
    }
    let only = "{\n  \"keep\": true,\n  \"a\": [\n    \"x\"\n  ]\n}\n";
    // An array left empty goes with its item, and the rest of the file is as it was.
    assert_eq!(drop_item(only, "x"), "{\n  \"keep\": true\n}\n");
    let inline = "{ \"a\": [\"x\"], \"b\": 1 }\n";
    assert_eq!(Doc::parse(&drop_item(inline, "x")).unwrap().get(&[]), Some(json!({ "b": 1 })));
}

#[test]
fn pushing_into_an_empty_or_missing_array_makes_it() {
    assert_eq!(push("{ \"a\": [] }\n", "x"), "{ \"a\": [\"x\"] }\n");
    assert_eq!(Doc::parse(&push("{ \"a\": [\n] }\n", "x")).unwrap().items(&["a"]), Some(vec![json!("x")]));
    let out = Doc::parse("{\n  \"b\": 1\n}\n").unwrap().push(&["p", "a"], &json!("x")).unwrap();
    assert_eq!(Doc::parse(&out).unwrap().get(&[]), Some(json!({ "b": 1, "p": { "a": ["x"] } })));
    // An array holding only a comment keeps it.
    let out = push("{ \"a\": [ /* none yet */ ] }\n", "x");
    assert!(out.contains("/* none yet */"), "{out}");
    assert_eq!(Doc::parse(&out).unwrap().items(&["a"]), Some(vec![json!("x")]));
}

#[test]
fn dropping_from_an_array_that_has_a_comment_left_keeps_the_array() {
    let text = "{ \"a\": [ /* mine */ \"x\" ] }\n";
    let out = drop_item(text, "x");
    assert!(out.contains("/* mine */"), "{out}");
    assert_eq!(Doc::parse(&out).unwrap().items(&["a"]), Some(vec![]));
}

#[test]
fn pushing_into_something_that_isnt_a_list_is_refused() {
    let doc = Doc::parse("{ \"a\": 1 }\n").unwrap();
    assert!(doc.push(&["a"], &json!("x")).unwrap_err().contains("isn't a list"));
}
