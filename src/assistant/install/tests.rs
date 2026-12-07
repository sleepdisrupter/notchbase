use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::{
    Hooks, auggie, claude, codex, copilot, cursor, droid, exe, gemini, install_file, installed_file, junie, kiro, qwen,
    uninstall_file,
};
use crate::assistant::tests::TempDir;

const EXE: &str = "C:\\Program Files\\notch base\\notchbase.exe";
const MOVED_EXE: &str = "D:\\Apps\\notchbase.exe";

fn read(file: &PathBuf) -> Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

fn user_settings() -> Value {
    json!({
        "model": "opus",
        "permissions": { "allow": ["Bash(git status)"] },
        "hooks": {
            "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }],
            "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "guard.sh" }] }]
        },
        "statusLine": { "type": "command", "command": "line.sh" }
    })
}

fn ours_in(settings: &Value, event: &str) -> usize {
    settings["hooks"][event]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .flat_map(|group| group["hooks"].as_array().cloned().unwrap_or_default())
                .filter(claude::ours)
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn install_merges_and_keeps_the_rest() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    let original = serde_json::to_string_pretty(&user_settings()).unwrap();
    fs::write(&file, &original).unwrap();

    install_file(&file, &claude::spec(EXE)).unwrap();
    let merged = read(&file);
    assert_eq!(merged["model"], "opus");
    assert_eq!(merged["permissions"], user_settings()["permissions"]);
    assert_eq!(merged["statusLine"], user_settings()["statusLine"]);
    assert_eq!(merged["hooks"]["PreToolUse"][0], user_settings()["hooks"]["PreToolUse"][0]);
    assert_eq!(merged["hooks"]["PreToolUse"][1]["hooks"][0]["async"], true);
    assert_eq!(merged["hooks"]["Stop"][0], user_settings()["hooks"]["Stop"][0]);
    let events = ["PermissionRequest", "PreToolUse", "PostToolUse", "PostToolUseFailure", "UserPromptSubmit", "Stop"];
    for event in events.into_iter().chain(["Notification"]) {
        assert_eq!(ours_in(&merged, event), 1, "{event}");
    }
    let blocking = &merged["hooks"]["PermissionRequest"][0]["hooks"][0];
    assert_eq!(blocking["command"], EXE);
    assert_eq!(blocking["args"], json!(["hook", "claude"]));
    assert!(blocking["timeout"].as_u64().unwrap() >= 60 * 60);
    assert_eq!(merged["hooks"]["Stop"][1]["hooks"][0]["async"], true);
    let keys: Vec<&String> = merged.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["model", "permissions", "hooks", "statusLine"]);

    assert_eq!(fs::read_to_string(dir.path("settings.json.notchbase.bak")).unwrap(), original);
    assert!(installed_file(&file, &claude::spec(EXE)));
    assert!(!installed_file(&file, &claude::spec(MOVED_EXE)));
}

#[test]
fn idempotent_and_follows_moved_exe() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    fs::write(&file, serde_json::to_string_pretty(&user_settings()).unwrap()).unwrap();
    install_file(&file, &claude::spec(EXE)).unwrap();
    let first = fs::read_to_string(&file).unwrap();
    install_file(&file, &claude::spec(EXE)).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), first);

    install_file(&file, &claude::spec(MOVED_EXE)).unwrap();
    let moved = read(&file);
    assert_eq!(ours_in(&moved, "PermissionRequest"), 1);
    assert_eq!(moved["hooks"]["PermissionRequest"][0]["hooks"][0]["command"], MOVED_EXE);
    assert!(!fs::read_to_string(&file).unwrap().contains("notch base"));
    assert_eq!(read(&dir.path("settings.json.notchbase.bak")), user_settings());
}

#[test]
fn uninstall_removes_only_ours() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    fs::write(&file, serde_json::to_string_pretty(&user_settings()).unwrap()).unwrap();
    install_file(&file, &claude::spec(EXE)).unwrap();
    let mut shared_group = read(&file);
    shared_group["hooks"]["Notification"][0]["hooks"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": "command", "command": "notify.sh" }));
    fs::write(&file, serde_json::to_string_pretty(&shared_group).unwrap()).unwrap();

    uninstall_file(&file, &claude::spec(EXE)).unwrap();
    let cleaned = read(&file);
    let mut expected = user_settings();
    expected["hooks"]["Notification"] = json!([{ "hooks": [{ "type": "command", "command": "notify.sh" }] }]);
    assert_eq!(cleaned, expected);
}

#[test]
fn uninstall_drops_emptied_containers() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    fs::write(&file, "{\n  \"model\": \"opus\"\n}\n").unwrap();
    install_file(&file, &claude::spec(EXE)).unwrap();
    uninstall_file(&file, &claude::spec(EXE)).unwrap();
    assert_eq!(read(&file), json!({ "model": "opus" }));
    assert!(fs::read_to_string(&file).unwrap().ends_with('\n'));
}

#[test]
fn creates_missing_or_empty_settings() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    install_file(&file, &claude::spec(EXE)).unwrap();
    assert_eq!(ours_in(&read(&file), "PermissionRequest"), 1);
    assert!(!dir.path("settings.json.notchbase.bak").exists());

    let empty = dir.path("empty.json");
    fs::write(&empty, "\u{feff}  \n").unwrap();
    install_file(&empty, &claude::spec(EXE)).unwrap();
    assert_eq!(ours_in(&read(&empty), "Stop"), 1);
}

#[test]
fn invalid_settings_are_left_alone() {
    let dir = TempDir::new();
    for (name, body) in [
        ("broken.json", "{ \"model\": "),
        ("array.json", "[1, 2]"),
        ("hooks.json", "{ \"hooks\": [] }"),
        ("event.json", "{ \"hooks\": { \"Stop\": {} } }"),
    ] {
        let file = dir.path(name);
        fs::write(&file, body).unwrap();
        assert!(install_file(&file, &claude::spec(EXE)).is_err(), "{name}");
        assert_eq!(fs::read_to_string(&file).unwrap(), body, "{name}");
        assert!(!dir.path(&format!("{name}.notchbase.bak")).exists(), "{name}");
    }
}

#[test]
fn claude_recognizes_only_our_handlers() {
    let ours = |handler: Value| claude::ours(&handler);
    assert!(ours(
        json!({ "command": "/Applications/Notchbase.app/Contents/MacOS/notchbase", "args": ["hook", "claude"] })
    ));
    assert!(ours(json!({ "command": "\"C:\\x\\notchbase.exe\" hook claude" })));
    assert!(!ours(json!({ "command": "/usr/bin/other", "args": ["hook", "claude"] })));
    assert!(!ours(json!({ "command": "notchbase", "args": ["hook", "codex"] })));
    assert!(!ours(json!({ "command": "say done" })));
    assert!(!ours(json!({ "type": "http", "url": "http://x" })));
}

#[test]
fn codex_hooks_file_round_trip() {
    let dir = TempDir::new();
    let file = dir.path("hooks.json");
    let existing = json!({
        "description": "mine",
        "hooks": { "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "python3 policy.py" }] }] }
    });
    fs::write(&file, existing.to_string()).unwrap();
    let spec = codex::spec_for("/Applications/Notch's.app/Contents/MacOS/notchbase", false);
    install_file(&file, &spec).unwrap();
    let merged = read(&file);
    let command = merged["hooks"]["PermissionRequest"][0]["hooks"][0]["command"].as_str().unwrap().to_owned();
    assert_eq!(command, "'/Applications/Notch'\\''s.app/Contents/MacOS/notchbase' hook codex");
    assert_eq!(merged["hooks"]["PreToolUse"][0], existing["hooks"]["PreToolUse"][0]);
    assert_eq!(merged["hooks"]["PreToolUse"][1]["matcher"], "^request_user_input$");
    assert_eq!(merged["hooks"]["PostToolUse"][0]["hooks"][0]["async"], true);
    assert!(installed_file(&file, &spec));

    uninstall_file(&file, &codex::spec_for(EXE, true)).unwrap();
    assert_eq!(read(&file), existing);
}

#[test]
fn progress_alone_never_blocks() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    fs::write(&file, user_settings().to_string()).unwrap();
    install_file(&file, &claude::spec(EXE)).unwrap();
    install_file(&file, &claude::spec(EXE).reaching(Hooks::Progress)).unwrap();
    let settings = read(&file);
    assert_eq!(ours_in(&settings, "PermissionRequest"), 0);
    for event in ["UserPromptSubmit", "Stop", "PostToolUse", "Notification", "SessionEnd"] {
        assert_eq!(ours_in(&settings, event), 1, "{event}");
    }
    assert!(installed_file(&file, &claude::spec(EXE).reaching(Hooks::Progress)));
    assert!(!installed_file(&file, &claude::spec(EXE).reaching(Hooks::Questions)));

    let codex = codex::spec_for(EXE, false).reaching(Hooks::Progress);
    let events: Vec<&str> = codex.groups.iter().map(|group| group.event).collect();
    assert!(!events.contains(&"PermissionRequest") && !events.contains(&"PreToolUse"));
    assert!(events.contains(&"Stop") && events.contains(&"UserPromptSubmit"));
}

#[test]
fn codex_windows_command_is_cmd_quoted() {
    let spec = codex::spec_for(EXE, true);
    let group = &spec.groups[0].value;
    assert_eq!(group["hooks"][0]["command"], format!("\"{EXE}\" hook codex"));
    assert!(codex::ours(&group["hooks"][0]));
    assert!(!codex::ours(&json!({ "command": "python3 notchbase.py hook codex" })));
    assert!(!codex::ours(&json!({ "command": "notchbasehook codex" })));
}

#[test]
fn exe_names() {
    assert!(exe::names_us("C:\\Tools\\NOTCHBASE.EXE"));
    assert!(exe::names_us("'/opt/notchbase'"));
    assert!(!exe::names_us("/opt/notchbase-helper"));
    assert!(!exe::names_us(".exe"));
    assert_eq!(exe::shell_command("C:\\a b\\n.exe", "hook codex", true), "\"C:\\a b\\n.exe\" hook codex");
}

#[test]
fn every_agent_keeps_its_own_hooks_and_leaves_alone() {
    use crate::assistant::provider::Provider;

    let (claude_dir, codex_dir) = (TempDir::new(), TempDir::new());
    fs::write(claude_dir.path("settings.json"), serde_json::to_string_pretty(&user_settings()).unwrap()).unwrap();
    let both = [(Provider::Claude, &claude_dir), (Provider::Codex, &codex_dir)];
    for (provider, dir) in both {
        assert!(!super::installed_in(dir.root(), provider, EXE, Hooks::Questions));
        super::install_in(dir.root(), provider, EXE, Hooks::Questions).unwrap();
        assert!(super::installed_in(dir.root(), provider, EXE, Hooks::Questions), "{provider:?}");
    }
    assert!(codex_dir.path("hooks.json").exists(), "each agent has its own file");

    // Turning Codex off takes out its hooks and nothing of Claude's.
    super::uninstall_in(codex_dir.root(), Provider::Codex).unwrap();
    assert!(!super::installed_in(codex_dir.root(), Provider::Codex, EXE, Hooks::Questions));
    assert!(super::installed_in(claude_dir.root(), Provider::Claude, EXE, Hooks::Questions));
    assert_eq!(read(&codex_dir.path("hooks.json")), json!({}));
    super::uninstall_in(claude_dir.root(), Provider::Claude).unwrap();
    assert_eq!(read(&claude_dir.path("settings.json")), user_settings(), "the user's own hooks are all that's left");

    // Progress alone never holds an agent up, whichever it is.
    for (provider, dir) in both {
        super::install_in(dir.root(), provider, EXE, Hooks::Progress).unwrap();
        assert!(super::installed_in(dir.root(), provider, EXE, Hooks::Progress));
        assert!(!super::installed_in(dir.root(), provider, EXE, Hooks::Questions));
    }
    // An agent that was never set up has nothing to remove.
    let nothing = TempDir::new();
    super::uninstall_in(nothing.root(), Provider::Codex).unwrap();
    assert!(!nothing.path("hooks.json").exists());
}

const POSIX_EXE: &str = "/Applications/notchbase.app/Contents/MacOS/notchbase";

fn commands_in(settings: &Value, event: &str) -> Vec<String> {
    let mut found = Vec::new();
    let groups = settings["hooks"][event].as_array().cloned().unwrap_or_default();
    for group in groups {
        let handlers = group["hooks"].as_array().cloned().unwrap_or_else(|| vec![group.clone()]);
        found.extend(handlers.iter().filter_map(|handler| handler["command"].as_str().map(str::to_owned)));
    }
    found
}

#[test]
fn gemini_hooks_are_millisecond_powershell_commands_on_windows() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    let existing = json!({
        "theme": "dark",
        "hooks": { "BeforeTool": [{ "matcher": "write_file", "hooks": [{ "type": "command", "command": "lint.sh" }] }] },
    });
    fs::write(&file, existing.to_string()).unwrap();
    let spec = gemini::spec_for(POSIX_EXE, false);
    install_file(&file, &spec).unwrap();
    let merged = read(&file);
    assert_eq!(merged["theme"], "dark");
    assert_eq!(merged["hooks"]["BeforeTool"][0], existing["hooks"]["BeforeTool"][0]);
    for event in ["BeforeAgent", "BeforeTool", "AfterTool", "AfterAgent", "Notification", "SessionEnd"] {
        let ours: Vec<String> =
            commands_in(&merged, event).into_iter().filter(|c| c.ends_with("hook gemini")).collect();
        assert_eq!(ours.len(), 1, "{event}");
    }
    let handler = &merged["hooks"]["AfterAgent"][0]["hooks"][0];
    assert_eq!(handler["type"], "command");
    assert_eq!(handler["timeout"], 5_000, "Gemini counts timeouts in milliseconds");
    assert!(handler.get("async").is_none(), "Gemini has no async flag");
    assert_eq!(handler["command"], format!("'{POSIX_EXE}' hook gemini"));
    assert!(installed_file(&file, &spec));

    let windows = gemini::spec_for(EXE, true);
    let command = windows.groups[0].value["hooks"][0]["command"].as_str().unwrap().to_owned();
    assert_eq!(command, format!("& '{EXE}' hook gemini"), "PowerShell needs the call operator to run a path");
    assert!(gemini::ours(&json!({ "command": command })));
    assert!(!gemini::ours(&json!({ "command": "python notchbase.py hook gemini" })));
    install_file(&file, &windows).unwrap();
    assert_eq!(commands_in(&read(&file), "AfterAgent").len(), 1, "a moved exe replaces ours, never doubles it");

    uninstall_file(&file, &windows).unwrap();
    assert_eq!(read(&file), existing);
}

#[test]
fn qwen_hooks_run_the_exe_directly_with_second_timeouts() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    fs::write(&file, json!({ "model": "qwen3-coder" }).to_string()).unwrap();
    install_file(&file, &qwen::spec(EXE)).unwrap();
    let merged = read(&file);
    let blocking = &merged["hooks"]["PermissionRequest"][0]["hooks"][0];
    assert_eq!((&blocking["command"], &blocking["args"]), (&json!(EXE), &json!(["hook", "qwen"])));
    let timeout = blocking["timeout"].as_u64().unwrap();
    assert!((60..1000).contains(&timeout), "Qwen reads 1000 and up as milliseconds, got {timeout}");
    assert_eq!(merged["hooks"]["Stop"][0]["hooks"][0]["async"], true);
    assert!(qwen::ours(blocking) && !claude::ours(blocking));
    assert!(!qwen::ours(&claude::spec(EXE).groups[0].value["hooks"][0]));
    uninstall_file(&file, &qwen::spec(EXE)).unwrap();
    assert_eq!(read(&file), json!({ "model": "qwen3-coder" }));
}

#[test]
fn droid_hooks_never_block_and_leave_the_users_alone() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    let existing = json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }] } });
    fs::write(&file, existing.to_string()).unwrap();
    install_file(&file, &droid::spec_for(POSIX_EXE, false)).unwrap();
    let merged = read(&file);
    let handler = &merged["hooks"]["PreToolUse"][0]["hooks"][0];
    assert_eq!((&handler["onFailure"], &handler["timeout"]), (&json!("continue"), &json!(10)));
    assert!(merged["hooks"].get("PermissionRequest").is_none(), "Droid has no PermissionRequest");
    assert_eq!(merged["hooks"]["Stop"][0], existing["hooks"]["Stop"][0]);
    assert_eq!(commands_in(&merged, "Stop").len(), 2);
    assert_eq!(droid::spec_for(EXE, true).groups[0].value["hooks"][0]["command"], format!("\"{EXE}\" hook droid"));
    uninstall_file(&file, &droid::spec_for(EXE, false)).unwrap();
    assert_eq!(read(&file), existing);
}

#[test]
fn junie_hooks_never_include_a_permission_request() {
    let dir = TempDir::new();
    let file = dir.path("config.json");
    let existing = json!({ "model": "junie-pro", "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "say done" }] }] } });
    fs::write(&file, existing.to_string()).unwrap();
    install_file(&file, &junie::spec_for(POSIX_EXE, false)).unwrap();
    let merged = read(&file);
    for event in ["PermissionRequest", "PreToolUse"] {
        assert!(merged["hooks"].get(event).is_none(), "{event}: exit 0 there would approve");
    }
    assert_eq!(commands_in(&merged, "Stop").len(), 2);
    assert_eq!(junie::spec_for(EXE, true).groups[0].value["hooks"][0]["command"], format!("\"{EXE}\" hook junie"));
    uninstall_file(&file, &junie::spec_for(EXE, false)).unwrap();
    assert_eq!(read(&file), existing);
}

#[test]
fn auggie_hooks_time_out_in_milliseconds_and_leave_the_users_alone() {
    let dir = TempDir::new();
    let file = dir.path("settings.json");
    let existing = json!({ "mcpServers": { "x": { "command": "x" } } });
    fs::write(&file, existing.to_string()).unwrap();
    install_file(&file, &auggie::spec_for(POSIX_EXE, false)).unwrap();
    let merged = read(&file);
    assert_eq!(merged["hooks"]["PromptSubmit"][0]["hooks"][0]["timeout"], 10_000);
    assert!(merged["hooks"].get("PreToolUse").is_none(), "the one event that can deny isn't used");
    assert_eq!(merged["mcpServers"], existing["mcpServers"]);
    uninstall_file(&file, &auggie::spec_for(EXE, false)).unwrap();
    assert_eq!(read(&file), existing);
}

#[test]
fn cursor_hooks_are_flat_with_a_version() {
    let dir = TempDir::new();
    let file = dir.path("hooks.json");
    install_file(&file, &cursor::spec_for(POSIX_EXE, false)).unwrap();
    let fresh = read(&file);
    assert_eq!(fresh["version"], 1);
    let keys: Vec<&String> = fresh["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["beforeSubmitPrompt", "postToolUse", "stop", "sessionEnd"], "no permission hooks");
    assert_eq!(fresh["hooks"]["stop"][0], json!({ "command": format!("'{POSIX_EXE}' hook cursor"), "timeout": 10 }));
    assert_eq!(
        cursor::spec_for(EXE, true).groups[0].value["command"],
        format!("& '{EXE}' hook cursor"),
        "Cursor's desktop app runs commands in PowerShell on Windows"
    );

    // A user's own entries stay, in the same events and others.
    let theirs = json!({
        "version": 1,
        "hooks": {
            "stop": [{ "command": "./audit.sh" }],
            "beforeShellExecution": [{ "command": "./guard.sh", "timeout": 30 }]
        }
    });
    fs::write(&file, theirs.to_string()).unwrap();
    let spec = cursor::spec_for(POSIX_EXE, false);
    install_file(&file, &spec).unwrap();
    install_file(&file, &spec).unwrap();
    let merged = read(&file);
    assert_eq!(merged["hooks"]["stop"].as_array().unwrap().len(), 2);
    assert_eq!(merged["hooks"]["beforeShellExecution"], theirs["hooks"]["beforeShellExecution"]);
    assert!(installed_file(&file, &spec));
    uninstall_file(&file, &spec).unwrap();
    assert_eq!(read(&file), theirs);
}

#[test]
fn a_version_the_user_already_had_stays() {
    let dir = TempDir::new();
    let file = dir.path("hooks.json");
    fs::write(&file, json!({ "version": 1 }).to_string()).unwrap();
    let spec = cursor::spec_for(POSIX_EXE, false);
    install_file(&file, &spec).unwrap();
    uninstall_file(&file, &spec).unwrap();
    assert_eq!(read(&file), json!({ "version": 1 }), "Cursor needs the version, so it stays in a file that was theirs");
}

#[test]
fn copilot_hooks_live_in_a_file_of_our_own() {
    let dir = TempDir::new();
    let file = dir.path("hooks/notchbase.json");
    let spec = copilot::spec_for(POSIX_EXE, false);
    install_file(&file, &spec).unwrap();
    let written = read(&file);
    assert_eq!(written["version"], 1);
    assert_eq!(written["hooks"]["Stop"][0]["bash"], format!("'{POSIX_EXE}' hook copilot"));
    assert!(written["hooks"].get("PreToolUse").is_none(), "a failing PreToolUse denies in Copilot, so it isn't used");
    assert!(written["hooks"].get("PermissionRequest").is_none(), "it fires for calls Copilot wouldn't ask about");
    assert_eq!(written["hooks"]["Stop"][0]["timeoutSec"], 10);
    let windows = copilot::spec_for(EXE, true);
    assert_eq!(windows.groups[0].value["powershell"], format!("& '{EXE}' hook copilot"));
    assert!(windows.groups[0].value.get("bash").is_none());
    assert!(copilot::ours(&windows.groups[0].value));
    assert!(copilot::ours(&json!({ "type": "command", "command": format!("\"{EXE}\" hook copilot") })));
    assert!(installed_file(&file, &spec));

    uninstall_file(&file, &spec).unwrap();
    assert!(!file.exists(), "a file that's all ours goes when ours do");

    // Anything the user added to it stays, and so does the file.
    install_file(&file, &spec).unwrap();
    let mut mixed = read(&file);
    mixed["hooks"]["Stop"].as_array_mut().unwrap().push(json!({ "type": "command", "bash": "./mine.sh" }));
    fs::write(&file, mixed.to_string()).unwrap();
    uninstall_file(&file, &spec).unwrap();
    assert_eq!(read(&file), json!({ "version": 1, "hooks": { "Stop": [{ "type": "command", "bash": "./mine.sh" }] } }));
}

#[test]
fn kiro_hooks_are_a_list_in_a_file_of_our_own() {
    let dir = TempDir::new();
    let file = dir.path("hooks/notchbase.json");
    let spec = kiro::spec_for(POSIX_EXE, false);
    install_file(&file, &spec).unwrap();
    let written = read(&file);
    assert_eq!(written["version"], "v1");
    let entries = written["hooks"].as_array().unwrap();
    let triggers: Vec<&str> = entries.iter().map(|entry| entry["trigger"].as_str().unwrap()).collect();
    assert_eq!(triggers, ["PermissionRequest", "UserPromptSubmit", "PostToolUse", "Stop", "SessionEnd"]);
    assert!(!triggers.contains(&"PreToolUse"), "an exit 0 there reads as an allow");
    assert_eq!(entries[0]["action"], json!({ "type": "command", "command": format!("'{POSIX_EXE}' hook kiro") }));
    assert_eq!(entries[0]["name"], "notchbase-permissionrequest");
    assert!(kiro::ours(&entries[1]));
    assert!(!kiro::ours(
        &json!({ "name": "x", "trigger": "Stop", "action": { "type": "command", "command": "./a.sh" } })
    ));
    assert!(installed_file(&file, &spec));
    assert!(!installed_file(&file, &kiro::spec_for(MOVED_EXE, false)));
    install_file(&file, &spec).unwrap();
    assert_eq!(read(&file)["hooks"].as_array().unwrap().len(), 5, "installing twice changes nothing");

    uninstall_file(&file, &spec).unwrap();
    assert!(!file.exists());
    let mine = json!({ "name": "mine", "trigger": "Stop", "action": { "type": "command", "command": "./a.sh" } });
    fs::write(&file, json!({ "version": "v1", "hooks": [mine] }).to_string()).unwrap();
    install_file(&file, &spec).unwrap();
    assert_eq!(read(&file)["hooks"][0], mine);
    uninstall_file(&file, &spec).unwrap();
    assert_eq!(read(&file), json!({ "version": "v1", "hooks": [mine] }));
}

#[test]
fn every_agent_installs_cleanly_in_its_own_folder() {
    use crate::assistant::provider::Provider;

    for provider in Provider::all() {
        let dir = TempDir::new();
        assert!(!super::installed_in(dir.root(), provider, EXE, Hooks::Questions), "{provider:?} starts clean");
        super::install_in(dir.root(), provider, EXE, Hooks::Questions).unwrap();
        assert!(super::installed_in(dir.root(), provider, EXE, Hooks::Questions), "{provider:?}");
        super::install_in(dir.root(), provider, EXE, Hooks::Progress).unwrap();
        assert!(super::installed_in(dir.root(), provider, EXE, Hooks::Progress), "{provider:?}");
        // What's left after turning one off is nothing of its own.
        super::uninstall_in(dir.root(), provider).unwrap();
        assert!(!super::installed_in(dir.root(), provider, EXE, Hooks::Progress), "{provider:?}");
        let (spec, _) = ((super::registry::entry(provider).install.spec)(EXE), ());
        let leftover = super::registry::entry(provider).install.file;
        let file = dir.path(leftover);
        if file.exists() {
            let root = read(&file);
            assert!(root.get("hooks").is_none(), "{provider:?} left {root}");
        }
        let answering = spec.groups.iter().any(|group| group.answers);
        let wants_answers = provider.approvals() != crate::assistant::Approvals::Progress;
        assert_eq!(answering, wants_answers, "{provider:?}: only an agent that can be answered has a holding hook");
    }
}

#[test]
fn config_folders_follow_their_variables() {
    use crate::assistant::provider::Provider;

    let vars = |name: &str| match name {
        "HOME" | "USERPROFILE" => Some(std::path::PathBuf::from("/home/me")),
        "GEMINI_CLI_HOME" => Some(std::path::PathBuf::from("/srv/gemini")),
        "KIRO_HOME" => Some(std::path::PathBuf::from("/srv/kiro")),
        _ => None,
    };
    let dir = |provider| super::config_dir_with(provider, &vars).unwrap();
    assert_eq!(
        dir(Provider::Gemini),
        std::path::PathBuf::from("/srv/gemini/.gemini"),
        "the variable names the home folder"
    );
    assert_eq!(dir(Provider::Kiro), std::path::PathBuf::from("/srv/kiro"), "the variable names the folder itself");
    assert_eq!(dir(Provider::Cursor), std::path::PathBuf::from("/home/me/.cursor"));
    assert_eq!(dir(Provider::Claude), std::path::PathBuf::from("/home/me/.claude"));
}

#[test]
fn shell_lines() {
    assert_eq!(exe::powershell_command("C:\\a b\\it's.exe", "hook x"), "& 'C:\\a b\\it''s.exe' hook x");
    assert!(exe::line_is_ours("& 'C:\\Program Files\\notchbase\\notchbase.exe' hook x", "hook x"));
    assert!(exe::line_is_ours("'/opt/notchbase' hook x", "hook x"));
    assert!(exe::line_is_ours("\"C:\\a b\\notchbase.exe\" hook x", "hook x"));
    assert!(!exe::line_is_ours("/opt/other hook x", "hook x"));
    assert!(!exe::line_is_ours("/opt/notchbase hook xy", "hook x"));
    assert!(!exe::line_is_ours("/opt/notchbasehook x", "hook x"));
}
