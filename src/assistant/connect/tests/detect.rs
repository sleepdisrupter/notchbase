//! How each client is told to be installed, and which file it gets: apps, programs, command line tools, the folders a
//! client's own environment variable can move, and the odd places (the Store build of Claude Desktop, LM Studio).

use std::fs;

use super::super::env::Platform::{Mac, Windows};
use super::super::{Change, State, add_one, scan};
use super::Machine;

fn state(machine: &Machine, id: &str) -> State {
    scan(&machine.env, machine.exe().as_ref()).into_iter().find(|status| status.id == id).unwrap().state
}

fn file_of(machine: &Machine, id: &str) -> Option<std::path::PathBuf> {
    scan(&machine.env, machine.exe().as_ref()).into_iter().find(|status| status.id == id).unwrap().file
}

fn touch(machine: &Machine, relative: &str) {
    machine.write(relative, "");
}

#[test]
fn mac_apps_are_found_by_their_bundles() {
    for (id, bundle, folder) in [
        ("cursor", "Cursor.app", ".cursor"),
        ("windsurf", "Windsurf.app", ".codeium/windsurf"),
        ("windsurf", "Devin.app", ".codeium/windsurf"),
        ("vscode", "Visual Studio Code.app", "Library/Application Support/Code/User"),
        ("zed", "Zed.app", ".config/zed"),
        ("claude-desktop", "Claude.app", "Library/Application Support/Claude"),
        ("warp", "Warp.app", ".warp"),
        ("lm-studio", "LM Studio.app", ".lmstudio"),
    ] {
        let machine = Machine::new(Mac);
        machine.make_dir(&format!("Applications/{bundle}"));
        assert_eq!(state(&machine, id), State::NotAdded, "{bundle}");
        // The client's folder isn't there yet, and adding makes it: it is installed, just never opened.
        assert!(!machine.exists(folder));
        assert_eq!(add_one(&machine.env, id, machine.exe().as_ref()).unwrap().result, Ok(Change::Added), "{bundle}");
        assert!(machine.exists(folder), "{bundle}");
    }
    // An app's data folder alone counts, for the apps that leave one.
    let machine = Machine::new(Mac);
    machine.make_dir("Library/Application Support/Windsurf");
    assert_eq!(state(&machine, "windsurf"), State::NotAdded);
    let machine = Machine::new(Mac);
    machine.make_dir("Library/Application Support/Devin");
    assert_eq!(state(&machine, "windsurf"), State::NotAdded);
    assert_eq!(state(&machine, "devin"), State::NotInstalled);
}

#[test]
fn windows_programs_are_found_by_their_exe() {
    for (id, exe, folder) in [
        ("cursor", "AppData/Local/Programs/cursor/Cursor.exe", ".cursor"),
        ("vscode", "AppData/Local/Programs/Microsoft VS Code/Code.exe", "AppData/Roaming/Code/User"),
        ("zed", "AppData/Local/Programs/Zed/Zed.exe", "AppData/Roaming/Zed"),
        ("kiro", "AppData/Local/Programs/Kiro/Kiro.exe", ".kiro"),
    ] {
        let machine = Machine::new(Windows);
        touch(&machine, exe);
        assert_eq!(state(&machine, id), State::NotAdded, "{id}");
        assert_eq!(add_one(&machine.env, id, machine.exe().as_ref()).unwrap().result, Ok(Change::Added), "{id}");
        assert!(machine.exists(folder), "{id}");
    }
    // A Mac app bundle means nothing on Windows, and a Windows exe nothing on a Mac.
    let machine = Machine::new(Windows);
    machine.make_dir("Applications/Cursor.app");
    assert_eq!(state(&machine, "cursor"), State::NotInstalled);
    let machine = Machine::new(Mac);
    touch(&machine, "AppData/Local/Programs/cursor/Cursor.exe");
    assert_eq!(state(&machine, "cursor"), State::NotInstalled);
}

#[test]
fn command_line_tools_are_found_where_they_install() {
    let machine = Machine::new(Mac);
    for tool in [
        "claude", "codex", "gemini", "qwen", "copilot", "opencode", "amp", "droid", "kiro-cli", "cline", "junie",
        "crush", "auggie", "kilo", "devin",
    ] {
        touch(&machine, &format!(".local/bin/{tool}"));
    }
    let found: Vec<_> = scan(&machine.env, machine.exe().as_ref())
        .into_iter()
        .filter(|status| status.state != State::NotInstalled)
        .map(|status| status.id)
        .collect();
    for id in [
        "claude-code",
        "codex",
        "gemini-cli",
        "qwen-code",
        "copilot-cli",
        "opencode",
        "amp",
        "droid",
        "kiro",
        "cline",
        "junie",
        "crush",
        "auggie",
        "kilo-code",
        "devin",
    ] {
        assert!(found.contains(&id), "{id} not found in {found:?}");
    }
    assert_eq!(found.len(), 15, "{found:?}");

    // Windows: npm's folder, with the .cmd shim, and the folders Devin and Claude Code use.
    let mut machine = Machine::new(Windows);
    let npm = machine.path("AppData/Roaming/npm");
    machine.env.path_dirs.push(npm);
    touch(&machine, "AppData/Roaming/npm/gemini.cmd");
    assert_eq!(state(&machine, "gemini-cli"), State::NotAdded);
    assert_eq!(add_one(&machine.env, "gemini-cli", machine.exe().as_ref()).unwrap().result, Ok(Change::Added));
    assert!(machine.exists(".gemini/settings.json"));
    // Without the shim's extension it's not a Windows program.
    let mut machine = Machine::new(Windows);
    let npm = machine.path("AppData/Roaming/npm");
    machine.env.path_dirs.push(npm);
    touch(&machine, "AppData/Roaming/npm/gemini");
    assert_eq!(state(&machine, "gemini-cli"), State::NotInstalled);
}

#[test]
fn a_gemini_folder_alone_is_not_gemini_because_antigravity_has_one() {
    let machine = Machine::new(Mac);
    machine.make_dir(".gemini/antigravity");
    assert_eq!(state(&machine, "gemini-cli"), State::NotInstalled);
    machine.write(".gemini/settings.json", "{}");
    assert_eq!(state(&machine, "gemini-cli"), State::NotAdded);
}

#[test]
fn claude_desktop_on_windows_prefers_the_store_copy() {
    let store = "AppData/Local/Packages/Claude_pzs8sxrjxfjjc/LocalCache/Roaming/Claude/claude_desktop_config.json";
    let roaming = "AppData/Roaming/Claude/claude_desktop_config.json";

    let machine = Machine::new(Windows);
    machine.make_dir("AppData/Local/Packages/Claude_pzs8sxrjxfjjc");
    machine.make_dir("AppData/Roaming/Claude");
    assert_eq!(file_of(&machine, "claude-desktop"), Some(machine.path(store)));
    assert_eq!(add_one(&machine.env, "claude-desktop", machine.exe().as_ref()).unwrap().result, Ok(Change::Added));
    assert!(machine.exists(store) && !machine.exists(roaming));

    let machine = Machine::new(Windows);
    machine.make_dir("AppData/Roaming/Claude");
    assert_eq!(file_of(&machine, "claude-desktop"), Some(machine.path(roaming)));

    let machine = Machine::new(Windows);
    machine.make_dir("AppData/Local/AnthropicClaude");
    assert_eq!(file_of(&machine, "claude-desktop"), Some(machine.path(roaming)));

    // Another app's package doesn't count, and neither does a package file that isn't a folder.
    let machine = Machine::new(Windows);
    machine.make_dir("AppData/Local/Packages/Microsoft.Windows_x");
    touch(&machine, "AppData/Local/Packages/Claude_file");
    assert_eq!(state(&machine, "claude-desktop"), State::NotInstalled);

    // On a Mac there are no packages.
    let machine = Machine::new(Mac);
    machine.make_dir("AppData/Local/Packages/Claude_pzs8sxrjxfjjc");
    assert_eq!(state(&machine, "claude-desktop"), State::NotInstalled);
}

#[test]
fn lm_studio_uses_whichever_folder_it_really_has() {
    let machine = Machine::new(Mac);
    machine.make_dir(".lmstudio");
    machine.write(".cache/lm-studio/mcp.json", "{}");
    assert_eq!(file_of(&machine, "lm-studio"), Some(machine.path(".lmstudio/mcp.json")));

    let machine = Machine::new(Mac);
    machine.write(".cache/lm-studio/mcp.json", "{}");
    assert_eq!(file_of(&machine, "lm-studio"), Some(machine.path(".cache/lm-studio/mcp.json")));

    let machine = Machine::new(Mac);
    machine.make_dir(".cache/lm-studio");
    assert_eq!(file_of(&machine, "lm-studio"), Some(machine.path(".lmstudio/mcp.json")));
}

#[test]
fn json_and_jsonc_files_are_chosen_the_way_the_client_would() {
    let machine = Machine::new(Mac);
    machine.make_dir(".config/opencode");
    assert_eq!(file_of(&machine, "opencode"), Some(machine.path(".config/opencode/opencode.json")));
    machine.write(".config/opencode/opencode.jsonc", "{}");
    assert_eq!(file_of(&machine, "opencode"), Some(machine.path(".config/opencode/opencode.jsonc")));
    // When one of the two already holds our entry, that's the one.
    machine.write(
        ".config/opencode/opencode.json",
        "{\"mcp\": {\"notchbase\": {\"type\": \"local\", \"command\": [\"/old/notchbase\", \"mcp\"]}}}",
    );
    assert_eq!(file_of(&machine, "opencode"), Some(machine.path(".config/opencode/opencode.json")));
    assert!(matches!(state(&machine, "opencode"), State::OldPath(_)));

    let machine = Machine::new(Mac);
    machine.write(".config/amp/settings.jsonc", "{\n  // mine\n}\n");
    assert_eq!(file_of(&machine, "amp"), Some(machine.path(".config/amp/settings.jsonc")));
    let machine = Machine::new(Mac);
    machine.make_dir(".config/kilo");
    assert_eq!(file_of(&machine, "kilo-code"), Some(machine.path(".config/kilo/kilo.json")));
}

#[test]
fn environment_overrides_move_the_config_folders() {
    let mut machine = Machine::new(Mac);
    let root = machine.env.home.join("elsewhere");
    let elsewhere = |name: &str| root.join(name);
    for name in ["CODEX_HOME", "COPILOT_HOME", "KIRO_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME"] {
        fs::create_dir_all(elsewhere(name)).unwrap();
        machine.env.overrides.insert(name.to_string(), elsewhere(name));
    }
    // The default folders don't exist, so the overrides are what get found.
    fs::create_dir_all(elsewhere("XDG_CONFIG_HOME").join("opencode")).unwrap();
    fs::create_dir_all(elsewhere("XDG_CONFIG_HOME").join("devin")).unwrap();
    assert_eq!(file_of(&machine, "codex"), Some(elsewhere("CODEX_HOME").join("config.toml")));
    assert_eq!(file_of(&machine, "copilot-cli"), Some(elsewhere("COPILOT_HOME").join("mcp-config.json")));
    assert_eq!(file_of(&machine, "kiro"), Some(elsewhere("KIRO_HOME").join("settings").join("mcp.json")));
    assert_eq!(file_of(&machine, "claude-code"), Some(elsewhere("CLAUDE_CONFIG_DIR").join(".claude.json")));
    assert_eq!(
        file_of(&machine, "opencode"),
        Some(elsewhere("XDG_CONFIG_HOME").join("opencode").join("opencode.json"))
    );
    assert_eq!(file_of(&machine, "devin"), Some(elsewhere("XDG_CONFIG_HOME").join("devin").join("mcp_config.json")));
    assert_eq!(add_one(&machine.env, "codex", machine.exe().as_ref()).unwrap().result, Ok(Change::Added));
    assert!(elsewhere("CODEX_HOME").join("config.toml").is_file());
    assert!(!machine.exists(".codex"));
    // The default home folder holds nothing new.
    assert!(!machine.exists(".claude.json"));
}

#[test]
fn windows_tools_that_follow_the_dot_config_rule_live_under_the_user_profile() {
    let machine = Machine::new(Windows);
    machine.make_dir(".config/opencode");
    machine.make_dir(".config/amp");
    machine.make_dir(".config/crush");
    machine.make_dir(".config/kilo");
    for (id, file) in [
        ("opencode", ".config/opencode/opencode.json"),
        ("amp", ".config/amp/settings.json"),
        ("crush", ".config/crush/crush.json"),
        ("kilo-code", ".config/kilo/kilo.json"),
    ] {
        assert_eq!(file_of(&machine, id), Some(machine.path(file)), "{id}");
    }
    // Zed and Devin follow Windows' own rule instead.
    let machine = Machine::new(Windows);
    machine.make_dir(".config/zed");
    machine.make_dir(".config/devin");
    assert_eq!(state(&machine, "zed"), State::NotInstalled);
    assert_eq!(state(&machine, "devin"), State::NotInstalled);
}
