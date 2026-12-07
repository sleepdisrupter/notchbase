//! One golden file per config format: what a fresh file and a real one look like after notchbase is added, with
//! comments and other servers untouched. The files are in `golden/`; run with `UPDATE_GOLDEN=1` to rewrite them, then
//! read the diff.

use std::fs;
use std::path::PathBuf;

use super::super::env::Platform::{self, Mac, Windows};
use super::super::{Change, add_one, remove_one};
use super::{Machine, moved_exe_for};

struct Case {
    name: &'static str,
    client: &'static str,
    platform: Platform,
    /// The config file, relative to the home folder.
    file: &'static str,
    /// A folder that shows the client is installed, relative to the home folder.
    marker: &'static str,
    /// Whether the file exists before, with the text in `golden/<name>.before`.
    existing: bool,
}

fn golden(name: &str, kind: &str) -> PathBuf {
    PathBuf::from(file!()).with_file_name("golden").join(format!("{name}.{kind}"))
}

fn expected(case: &Case, text: &str) -> String {
    let path = golden(case.name, "after");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::write(&path, text).unwrap();
    }
    fs::read_to_string(&path).unwrap_or_else(|_| panic!("no golden file {}; run with UPDATE_GOLDEN=1", path.display()))
}

fn before(case: &Case) -> Option<String> {
    case.existing.then(|| fs::read_to_string(golden(case.name, "before")).unwrap())
}

fn machine(case: &Case) -> Machine {
    let machine = Machine::new(case.platform);
    machine.make_dir(case.marker);
    if let Some(text) = before(case) {
        machine.write(case.file, &text);
    }
    machine
}

fn backup(case: &Case) -> String {
    format!("{}.notchbase-backup", case.file)
}

fn run(case: Case) {
    let machine = machine(&case);
    let exe = machine.exe();
    let original = before(&case);

    // A fresh add writes exactly the golden file.
    let outcome = add_one(&machine.env, case.client, exe.as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Added), "{}", case.name);
    let added = machine.read(case.file);
    assert_eq!(added, expected(&case, &added), "{}: the file doesn't match its golden", case.name);

    // The first write keeps the original beside it, once. A file that wasn't there has nothing to keep.
    match &original {
        Some(text) => assert_eq!(&machine.read(&backup(&case)), text, "{}", case.name),
        None => assert!(!machine.exists(&backup(&case)), "{}", case.name),
    }

    // A second add changes nothing, not even a timestamp-free byte.
    let snapshot = machine.snapshot();
    let again = add_one(&machine.env, case.client, exe.as_ref()).unwrap();
    assert_eq!(again.result, Ok(Change::AlreadyAdded), "{}", case.name);
    assert_eq!(machine.snapshot(), snapshot, "{}: a second add changed something", case.name);

    // A moved app updates the one entry, and the result is what a fresh add would have written there.
    let moved = moved_exe_for(case.platform);
    let fresh = self::machine(&case);
    add_one(&fresh.env, case.client, moved.as_ref()).unwrap();
    let outcome = add_one(&machine.env, case.client, moved.as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Updated), "{}", case.name);
    assert_eq!(
        machine.read(case.file),
        fresh.read(case.file),
        "{}: the update isn't what a fresh add writes",
        case.name
    );
    let plain = machine.read(case.file).replace("\\\\", "\\");
    assert!(!plain.contains(exe) && plain.contains(moved), "{}: the old path is still there", case.name);

    // Taking it out gives back the original, byte for byte, with nothing of ours left behind.
    add_one(&machine.env, case.client, exe.as_ref()).unwrap();
    let outcome = remove_one(&machine.env, case.client, exe.as_ref()).unwrap();
    assert_eq!(outcome.result, Ok(Change::Removed), "{}", case.name);
    match &original {
        Some(text) => assert_eq!(&machine.read(case.file), text, "{}: remove didn't restore the file", case.name),
        None => assert!(!machine.exists(case.file), "{}: remove left the file we made", case.name),
    }
    assert!(!machine.exists(&backup(&case)), "{}: the backup was left behind", case.name);
    let left: Vec<_> =
        machine.tree().into_iter().filter(|path| path.to_string_lossy().contains(".notchbase-")).collect();
    assert!(left.is_empty(), "{}: remove left {left:?} behind", case.name);
    let again = remove_one(&machine.env, case.client, exe.as_ref()).unwrap();
    assert_eq!(again.result, Ok(Change::NotThere), "{}", case.name);

    // A file that won't parse is left exactly as it was, and the reason is in words.
    if let Some(text) = original {
        let broken = &text[..text.len() * 2 / 3];
        let other = Machine::new(case.platform);
        other.make_dir(case.marker);
        other.write(case.file, broken);
        let outcome = add_one(&other.env, case.client, exe.as_ref()).unwrap();
        let why = outcome.result.unwrap_err();
        assert!(why.contains("left untouched"), "{}: {why}", case.name);
        assert_eq!(other.read(case.file), broken, "{}", case.name);
        assert!(!other.exists(&backup(&case)), "{}: a broken file was backed up", case.name);
        assert_eq!(other.snapshot().len(), 1, "{}: something was left beside the broken file", case.name);
    }
}

macro_rules! cases {
    ($($test:ident: $name:literal, $client:literal, $platform:expr, $file:literal, $marker:literal, $existing:literal;)*) => {
        $(
            #[test]
            fn $test() {
                run(Case { name: $name, client: $client, platform: $platform, file: $file, marker: $marker, existing: $existing });
            }
        )*
    };
}

cases! {
    gemini_json_with_comments: "gemini-mac", "gemini-cli", Mac, ".gemini/settings.json", ".gemini", true;
    cursor_four_space_json: "cursor-mac", "cursor", Mac, ".cursor/mcp.json", ".cursor", true;
    vscode_tabs_and_servers_key: "vscode-mac", "vscode", Mac, "Library/Application Support/Code/User/mcp.json", "Library/Application Support/Code/User", true;
    zed_windows_trailing_commas: "zed-win", "zed", Windows, "AppData/Roaming/Zed/settings.json", "AppData/Roaming/Zed", true;
    opencode_command_array: "opencode-win", "opencode", Windows, ".config/opencode/opencode.jsonc", ".config/opencode", true;
    amp_flat_dotted_key: "amp-mac", "amp", Mac, ".config/amp/settings.json", ".config/amp", true;
    codex_toml_mac: "codex-mac", "codex", Mac, ".codex/config.toml", ".codex", true;
    codex_toml_windows: "codex-win", "codex", Windows, ".codex/config.toml", ".codex", true;
    claude_desktop_strict_json: "claude-desktop-mac", "claude-desktop", Mac, "Library/Application Support/Claude/claude_desktop_config.json", "Library/Application Support/Claude", true;
    claude_code_file_when_no_command: "claude-code-mac", "claude-code", Mac, ".claude.json", ".claude", true;
    zed_with_agent_settings: "zed-mac-agent", "zed", Mac, ".config/zed/settings.json", ".config/zed", true;
    zed_fresh: "zed-mac-fresh", "zed", Mac, ".config/zed/settings.json", ".config/zed", false;
    crush_with_permissions: "crush-mac-perms", "crush", Mac, ".config/crush/crush.json", ".config/crush", true;
    auggie_with_tool_permissions: "auggie-mac-perms", "auggie", Mac, ".augment/settings.json", ".augment", true;
    kilo_with_permission: "kilo-mac-perms", "kilo-code", Mac, ".config/kilo/kilo.jsonc", ".config/kilo", true;
    kiro_with_auto_approve: "kiro-mac", "kiro", Mac, ".kiro/settings/mcp.json", ".kiro", true;
    qwen_with_trust: "qwen-mac", "qwen-code", Mac, ".qwen/settings.json", ".qwen", true;
    kilo_jsonc_array: "kilo-mac", "kilo-code", Mac, ".config/kilo/kilo.jsonc", ".config/kilo", true;
    windsurf_plain: "windsurf-mac", "windsurf", Mac, ".codeium/windsurf/mcp_config.json", ".codeium/windsurf", true;
    crush_fresh: "crush-mac-fresh", "crush", Mac, ".config/crush/crush.json", ".config/crush", false;
    codex_fresh: "codex-mac-fresh", "codex", Mac, ".codex/config.toml", ".codex", false;
    continue_drop_in_fresh: "continue-mac-fresh", "continue", Mac, ".continue/mcpServers/notchbase.json", ".continue", false;
    claude_desktop_store_fresh: "claude-desktop-store-fresh", "claude-desktop", Windows, "AppData/Local/Packages/Claude_pzs8sxrjxfjjc/LocalCache/Roaming/Claude/claude_desktop_config.json", "AppData/Local/Packages/Claude_pzs8sxrjxfjjc", false;
    copilot_cli_fresh: "copilot-cli-mac-fresh", "copilot-cli", Mac, ".copilot/mcp-config.json", ".copilot", false;
    roo_strict_fresh: "roo-mac-fresh", "roo-code", Mac, "Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/mcp_settings.json", "Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline", false;
    cline_seconds_fresh: "cline-win-fresh", "cline", Windows, ".cline/data/settings/cline_mcp_settings.json", ".cline", false;
}
