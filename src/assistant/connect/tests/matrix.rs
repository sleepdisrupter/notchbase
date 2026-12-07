//! Every client on both operating systems: found only when installed, written where its docs say, and back to how it
//! was after a remove. The table of paths here is stated independently of the code under test, so a path that drifts
//! fails.

use super::super::clients::CLIENTS;
use super::super::env::Platform::{self, Mac, Windows};
use super::super::{Change, State, add_all, add_one, remove_all, scan, tally};
use super::Machine;

/// A client's id, where its install shows (a folder, or a file when it ends in `.json`), and the file we edit; for Mac
/// and Windows, relative to the home folder.
struct Row {
    id: &'static str,
    mac: (&'static str, &'static str),
    windows: (&'static str, &'static str),
}

const fn same(id: &'static str, marker: &'static str, file: &'static str) -> Row {
    Row { id, mac: (marker, file), windows: (marker, file) }
}

const VSCODE_MAC: &str = "Library/Application Support/Code/User";
const VSCODE_WIN: &str = "AppData/Roaming/Code/User";

fn rows() -> Vec<Row> {
    vec![
        same("claude-code", ".claude", ".claude.json"),
        same("codex", ".codex", ".codex/config.toml"),
        same("gemini-cli", ".gemini/settings.json", ".gemini/settings.json"),
        same("cursor", ".cursor", ".cursor/mcp.json"),
        same("windsurf", ".codeium/windsurf", ".codeium/windsurf/mcp_config.json"),
        same("windsurf-next", ".codeium/windsurf-next", ".codeium/windsurf-next/mcp_config.json"),
        Row {
            id: "devin",
            mac: (".config/devin", ".config/devin/mcp_config.json"),
            windows: ("AppData/Roaming/devin", "AppData/Roaming/devin/mcp_config.json"),
        },
        Row {
            id: "vscode",
            mac: (VSCODE_MAC, "Library/Application Support/Code/User/mcp.json"),
            windows: (VSCODE_WIN, "AppData/Roaming/Code/User/mcp.json"),
        },
        same("copilot-cli", ".copilot", ".copilot/mcp-config.json"),
        Row {
            id: "zed",
            mac: (".config/zed", ".config/zed/settings.json"),
            windows: ("AppData/Roaming/Zed", "AppData/Roaming/Zed/settings.json"),
        },
        Row {
            id: "claude-desktop",
            mac: (
                "Library/Application Support/Claude",
                "Library/Application Support/Claude/claude_desktop_config.json",
            ),
            windows: ("AppData/Roaming/Claude", "AppData/Roaming/Claude/claude_desktop_config.json"),
        },
        same("qwen-code", ".qwen", ".qwen/settings.json"),
        same("opencode", ".config/opencode", ".config/opencode/opencode.json"),
        same("amp", ".config/amp", ".config/amp/settings.json"),
        same("droid", ".factory", ".factory/mcp.json"),
        same("kiro", ".kiro", ".kiro/settings/mcp.json"),
        same("cline", ".cline", ".cline/data/settings/cline_mcp_settings.json"),
        Row {
            id: "roo-code",
            mac: (
                "Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline",
                "Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/mcp_settings.json",
            ),
            windows: (
                "AppData/Roaming/Code/User/globalStorage/rooveterinaryinc.roo-cline",
                "AppData/Roaming/Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/mcp_settings.json",
            ),
        },
        same("continue", ".continue", ".continue/mcpServers/notchbase.json"),
        same("lm-studio", ".lmstudio", ".lmstudio/mcp.json"),
        same("junie", ".junie", ".junie/mcp/mcp.json"),
        same("crush", ".config/crush", ".config/crush/crush.json"),
        same("auggie", ".augment", ".augment/settings.json"),
        same("pi", ".pi/agent", ".pi/agent/mcp.json"),
        same("warp", ".warp", ".warp/.mcp.json"),
        same("kilo-code", ".config/kilo", ".config/kilo/kilo.json"),
        same("void", ".void-editor", ".void-editor/mcp.json"),
    ]
}

fn spot(row: &Row, platform: Platform) -> (&'static str, &'static str) {
    match platform {
        Mac => row.mac,
        Windows => row.windows,
    }
}

/// Makes a client look installed: a folder, or for Gemini a settings file that was already there.
fn install(machine: &Machine, marker: &str) {
    if marker.ends_with(".json") {
        machine.write(marker, "{\n  \"theme\": \"dark\"\n}\n");
    } else {
        machine.make_dir(marker);
    }
}

#[test]
fn the_table_names_every_client_once() {
    let mut want: Vec<&str> = rows().iter().map(|row| row.id).collect();
    let mut have: Vec<&str> = CLIENTS.iter().map(|client| client.id).collect();
    want.sort();
    have.sort();
    assert_eq!(want, have);
    have.dedup();
    assert_eq!(have.len(), CLIENTS.len(), "two clients share an id");
}

#[test]
fn a_computer_with_none_of_them_is_left_exactly_as_it_is() {
    for platform in [Mac, Windows] {
        let machine = Machine::new(platform);
        let before = machine.tree();
        let statuses = scan(&machine.env, machine.exe().as_ref());
        assert!(statuses.iter().all(|status| status.state == State::NotInstalled), "{platform:?}");
        assert!(statuses.iter().all(|status| status.file.is_none()));
        let outcomes = add_all(&machine.env, machine.exe().as_ref()).unwrap();
        assert!(outcomes.iter().all(|outcome| outcome.result == Ok(Change::NotInstalled)), "{platform:?}");
        let outcomes = remove_all(&machine.env, machine.exe().as_ref()).unwrap();
        assert!(outcomes.iter().all(|outcome| outcome.result == Ok(Change::NotInstalled)));
        assert_eq!(machine.tree(), before, "{platform:?}: something was created");
        assert_eq!(tally(&statuses).installed, 0);
    }
}

#[test]
fn each_client_is_found_by_its_own_install_and_nothing_else() {
    for platform in [Mac, Windows] {
        for row in rows() {
            let (marker, file) = spot(&row, platform);
            let machine = Machine::new(platform);
            install(&machine, marker);
            let statuses = scan(&machine.env, machine.exe().as_ref());
            let found: Vec<(&str, &State)> = statuses
                .iter()
                .filter(|status| status.state != State::NotInstalled)
                .map(|status| (status.id, &status.state))
                .collect();
            // Roo Code lives inside VS Code's user folder, so finding it means VS Code is there too.
            let mut want = vec![row.id];
            if row.id == "roo-code" {
                want.push("vscode");
            }
            let mut got: Vec<&str> = found.iter().map(|(id, _)| *id).collect();
            got.sort();
            want.sort();
            assert_eq!(got, want, "{platform:?} {}", row.id);
            assert!(found.iter().all(|(_, state)| **state == State::NotAdded), "{platform:?} {}", row.id);
            let status = statuses.iter().find(|status| status.id == row.id).unwrap();
            assert_eq!(status.file.as_deref(), Some(machine.path(file).as_path()), "{platform:?} {}", row.id);
        }
    }
}

#[test]
fn add_everywhere_twice_then_remove_everywhere() {
    for platform in [Mac, Windows] {
        let machine = Machine::new(platform);
        let exe = machine.exe();
        for row in rows() {
            install(&machine, spot(&row, platform).0);
        }
        let installed = machine.snapshot();

        let outcomes = add_all(&machine.env, exe.as_ref()).unwrap();
        for outcome in &outcomes {
            assert_eq!(outcome.result, Ok(Change::Added), "{platform:?} {}", outcome.id);
        }
        for row in rows() {
            let file = machine.path(spot(&row, platform).1);
            assert!(file.is_file(), "{platform:?} {}: nothing at {}", row.id, file.display());
        }
        let statuses = scan(&machine.env, exe.as_ref());
        assert!(statuses.iter().all(|status| status.state == State::Added), "{platform:?}");
        assert_eq!(tally(&statuses).added, CLIENTS.len());

        // Again: nothing changes anywhere.
        let snapshot = machine.snapshot();
        let outcomes = add_all(&machine.env, exe.as_ref()).unwrap();
        assert!(outcomes.iter().all(|outcome| outcome.result == Ok(Change::AlreadyAdded)), "{platform:?}");
        assert_eq!(machine.snapshot(), snapshot, "{platform:?}: a second add_all changed a file");

        // Removing puts every file back as it was and leaves no backup or temporary file behind.
        let outcomes = remove_all(&machine.env, exe.as_ref()).unwrap();
        assert!(outcomes.iter().all(|outcome| outcome.result == Ok(Change::Removed)), "{platform:?}");
        assert_eq!(machine.snapshot(), installed, "{platform:?}: remove didn't restore everything");
        let statuses = scan(&machine.env, exe.as_ref());
        assert!(statuses.iter().all(|status| status.state == State::NotAdded), "{platform:?}");
    }
}

#[test]
fn a_new_exe_path_updates_every_entry_in_place() {
    for platform in [Mac, Windows] {
        let machine = Machine::new(platform);
        for row in rows() {
            install(&machine, spot(&row, platform).0);
        }
        add_all(&machine.env, machine.exe().as_ref()).unwrap();
        let moved = super::moved_exe_for(platform);
        let statuses = scan(&machine.env, moved.as_ref());
        assert!(statuses.iter().all(|status| matches!(status.state, State::OldPath(_))), "{platform:?}");
        let outcomes = add_all(&machine.env, moved.as_ref()).unwrap();
        assert!(outcomes.iter().all(|outcome| outcome.result == Ok(Change::Updated)), "{platform:?}");
        assert!(scan(&machine.env, moved.as_ref()).iter().all(|status| status.state == State::Added));
    }
}

#[test]
fn one_client_can_be_added_by_id() {
    let machine = Machine::new(Mac);
    machine.make_dir(".cursor");
    machine.make_dir(".codex");
    let outcome = add_one(&machine.env, "cursor", machine.exe().as_ref()).unwrap();
    assert_eq!(outcome.name, "Cursor");
    assert_eq!(outcome.result, Ok(Change::Added));
    assert!(!machine.exists(".codex/config.toml"));
    assert!(add_one(&machine.env, "nope", machine.exe().as_ref()).is_err());
}
