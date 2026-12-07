//! What a scan says, what an add refuses, and the small promises around saving: backups, permissions, odd paths.

use std::fs;

use super::super::clients::CLIENTS;
use super::super::env::Platform::{Mac, Windows};
use super::super::format::{names_us, same_exe};
use super::super::{Change, State, add_all, add_one, remove_one, scan, tally};
use super::{MAC_EXE, MOVED_MAC_EXE, Machine, WIN_EXE};

fn state(machine: &Machine, id: &str) -> State {
    scan(&machine.env, machine.exe().as_ref()).into_iter().find(|status| status.id == id).unwrap().state
}

#[test]
fn a_scan_tells_the_five_states_apart() {
    let machine = Machine::new(Mac);
    machine.write(".cursor/mcp.json", &format!("{{\"mcpServers\": {{\"notchbase\": {{\"type\": \"stdio\", \"command\": \"{MAC_EXE}\", \"args\": [\"mcp\"]}}}}}}"));
    machine.write(
        ".config/zed/settings.json",
        &format!(
            "{{\"context_servers\": {{\"notchbase\": {{\"command\": \"{MOVED_MAC_EXE}\", \"args\": [\"mcp\"]}}}}}}"
        ),
    );
    machine.write(
        ".gemini/settings.json",
        "{\"mcpServers\": {\"notchbase\": {\"command\": \"npx\", \"args\": [\"other\"]}}}",
    );
    machine.write(".config/kilo/kilo.json", "{\"mcp\": {");
    machine.write(".codex/config.toml", "mcp_servers = \"nope\"\n");
    machine.make_dir(".config/crush");

    assert_eq!(state(&machine, "cursor"), State::Added);
    assert_eq!(state(&machine, "zed"), State::OldPath(MOVED_MAC_EXE.to_string()));
    assert_eq!(state(&machine, "gemini-cli"), State::NameTaken);
    assert!(
        matches!(state(&machine, "kilo-code"), State::Unreadable(why) if why.contains("isn't valid JSON") && why.contains("kilo.json"))
    );
    assert!(matches!(state(&machine, "codex"), State::Unreadable(why) if why.contains("isn't a table")));
    assert_eq!(state(&machine, "crush"), State::NotAdded);
    assert_eq!(state(&machine, "warp"), State::NotInstalled);

    let statuses = scan(&machine.env, machine.exe().as_ref());
    assert_eq!(tally(&statuses).installed, 6);
    assert_eq!(tally(&statuses).added, 1);
}

#[test]
fn another_servers_name_is_never_overwritten() {
    let machine = Machine::new(Mac);
    let text = "{\n  \"mcpServers\": {\n    \"notchbase\": { \"command\": \"npx\", \"args\": [\"theirs\"] }\n  }\n}\n";
    machine.write(".cursor/mcp.json", text);
    let outcome = add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
    assert!(outcome.result.unwrap_err().contains("isn't ours"));
    let outcome = remove_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
    assert!(outcome.result.unwrap_err().contains("left alone"));
    assert_eq!(machine.read(".cursor/mcp.json"), text);
    assert_eq!(machine.snapshot().len(), 1);
}

#[test]
fn a_broken_file_is_named_in_words_and_never_touched() {
    let machine = Machine::new(Mac);
    let text = "{\n  \"mcpServers\": {\n    \"a\": 1\n    \"b\": 2\n  }\n}\n";
    machine.write(".cursor/mcp.json", text);
    let outcome = add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
    let why = outcome.result.unwrap_err();
    assert!(why.starts_with("Cursor's settings file ("), "{why}");
    assert!(why.contains("line 4, column 5") && why.ends_with("so it was left untouched."), "{why}");
    assert_eq!(machine.read(".cursor/mcp.json"), text);
    assert_eq!(machine.snapshot().len(), 1);

    machine.write(".codex/config.toml", "model = \n");
    let why = add_one(&machine.env, "codex", MAC_EXE.as_ref()).unwrap().result.unwrap_err();
    assert!(why.contains("isn't valid TOML") && why.contains("left untouched"), "{why}");
    assert_eq!(machine.read(".codex/config.toml"), "model = \n");

    machine.write(".junie/mcp/mcp.json", "[1, 2]");
    assert!(
        add_one(&machine.env, "junie", MAC_EXE.as_ref()).unwrap().result.unwrap_err().contains("isn't a JSON object")
    );
    machine.write(".junie/mcp/mcp.json", "{\"mcpServers\": [1]}");
    assert!(add_one(&machine.env, "junie", MAC_EXE.as_ref()).unwrap().result.unwrap_err().contains("isn't an object"));
    assert_eq!(machine.read(".junie/mcp/mcp.json"), "{\"mcpServers\": [1]}");
}

#[test]
fn a_file_that_is_not_text_is_left_alone() {
    let machine = Machine::new(Mac);
    let file = machine.path(".cursor/mcp.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, [0xff, 0xfe, 0x00, 0x80]).unwrap();
    let why = add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap().result.unwrap_err();
    assert!(why.contains("isn't text"), "{why}");
    assert_eq!(fs::read(&file).unwrap(), [0xff, 0xfe, 0x00, 0x80]);
}

#[test]
fn strict_clients_refuse_a_file_with_comments_and_others_keep_them() {
    let machine = Machine::new(Mac);
    let text = "{\n  // my servers\n  \"mcpServers\": {}\n}\n";
    machine.write("Library/Application Support/Claude/claude_desktop_config.json", text);
    let why = add_one(&machine.env, "claude-desktop", MAC_EXE.as_ref()).unwrap().result.unwrap_err();
    assert!(why.contains("has comments") && why.contains("left untouched"), "{why}");
    assert_eq!(machine.read("Library/Application Support/Claude/claude_desktop_config.json"), text);

    machine.write(".cursor/mcp.json", text);
    assert_eq!(add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Added));
    assert!(machine.read(".cursor/mcp.json").starts_with("{\n  // my servers\n"));
}

#[test]
fn empty_and_blank_files_count_as_empty_objects_and_come_back_as_they_were() {
    for original in ["", "\n", "  \n\n", "{}", "{}\n"] {
        let machine = Machine::new(Mac);
        machine.write(".cursor/mcp.json", original);
        assert_eq!(state(&machine, "cursor"), State::NotAdded);
        assert_eq!(
            add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap().result,
            Ok(Change::Added),
            "{original:?}"
        );
        assert_eq!(remove_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Removed));
        assert_eq!(machine.read(".cursor/mcp.json"), original, "{original:?}");
        assert_eq!(machine.snapshot().len(), 1, "{original:?}: a backup was left");
    }
    let machine = Machine::new(Mac);
    machine.write(".codex/config.toml", "");
    add_one(&machine.env, "codex", MAC_EXE.as_ref()).unwrap();
    remove_one(&machine.env, "codex", MAC_EXE.as_ref()).unwrap();
    assert_eq!(machine.read(".codex/config.toml"), "");
}

#[test]
fn what_the_exe_path_must_be() {
    let mac = Machine::new(Mac);
    mac.make_dir(".cursor");
    let win = Machine::new(Windows);
    win.make_dir(".cursor");
    for bad in [
        "notchbase",
        "./notchbase",
        "Applications/notchbase",
        "/private/var/folders/xy/AppTranslocation/AB/d/notchbase.app/Contents/MacOS/notchbase",
        "/Volumes/notchbase/notchbase.app/Contents/MacOS/notchbase",
    ] {
        assert!(add_all(&mac.env, bad.as_ref()).is_err(), "{bad}");
        assert!(scan(&mac.env, bad.as_ref()).len() == CLIENTS.len());
    }
    for bad in ["notchbase.exe", r"..\notchbase.exe", r"\Users\a\notchbase.exe", "C:notchbase.exe"] {
        assert!(add_all(&win.env, bad.as_ref()).is_err(), "{bad}");
    }
    for good in
        [r"C:\Program Files\notchbase\notchbase.exe", "C:/Users/a/notchbase.exe", r"\\server\share\notchbase.exe"]
    {
        assert!(add_all(&win.env, good.as_ref()).is_ok(), "{good}");
    }
    assert!(remove_one(&win.env, "cursor", "relative".as_ref()).is_err());
    assert_eq!(mac.snapshot().len(), 0, "a refused path still wrote something");
}

#[test]
fn paths_with_spaces_apostrophes_and_unicode_survive_each_format() {
    let exes = [
        WIN_EXE,
        r"C:\Users\O'Brien\Apps\notch base\notchbase.exe",
        "/Users/Zoë Ólafsdóttir/My Apps/notchbase.app/Contents/MacOS/notchbase",
        "/Users/o'brien/Apps/notchbase",
        "/Users/a \"quoted\" b/notchbase",
        r"C:\Users\x\back\slash\notchbase.exe",
    ];
    for exe in exes {
        let platform = if exe.contains(':') { Windows } else { Mac };
        let machine = Machine::new(platform);
        for id in ["cursor", "codex", "opencode", "zed", "continue"] {
            let marker = match id {
                "cursor" => ".cursor",
                "codex" => ".codex",
                "opencode" => ".config/opencode",
                "zed" if platform == Mac => ".config/zed",
                "zed" => "AppData/Roaming/Zed",
                _ => ".continue",
            };
            machine.make_dir(marker);
            assert_eq!(add_one(&machine.env, id, exe.as_ref()).unwrap().result, Ok(Change::Added), "{id} {exe}");
        }
        let statuses = scan(&machine.env, exe.as_ref());
        for id in ["cursor", "codex", "opencode", "zed", "continue"] {
            let status = statuses.iter().find(|status| status.id == id).unwrap();
            assert_eq!(status.state, State::Added, "{id} {exe}");
        }
        // And the file really holds that string, as the client's own parser will read it.
        let json: serde_json::Value = serde_json::from_str(&machine.read(".cursor/mcp.json")).unwrap();
        assert_eq!(json["mcpServers"]["notchbase"]["command"], exe);
        let toml: toml_edit::DocumentMut = machine.read(".codex/config.toml").parse().unwrap();
        assert_eq!(toml["mcp_servers"]["notchbase"]["command"].as_str(), Some(exe));
        let json: serde_json::Value = serde_json::from_str(&machine.read(".config/opencode/opencode.json")).unwrap();
        assert_eq!(json["mcp"]["notchbase"]["command"][0], exe);
    }
}

#[test]
fn windows_compares_paths_without_case_or_slash_style_and_a_mac_does_not() {
    let entry = |command: &str| {
        format!(
            "{{\"mcpServers\": {{\"notchbase\": {{\"type\": \"stdio\", \"command\": {command:?}, \"args\": [\"mcp\"]}}}}}}"
        )
    };
    let alike = "c:/users/test user/appdata/local/programs/notchbase/NOTCHBASE.EXE";
    let win = Machine::new(Windows);
    win.write(".cursor/mcp.json", &entry(alike));
    assert_eq!(state(&win, "cursor"), State::Added);
    assert_eq!(add_one(&win.env, "cursor", WIN_EXE.as_ref()).unwrap().result, Ok(Change::AlreadyAdded));
    let mac = Machine::new(Mac);
    mac.write(".cursor/mcp.json", &entry("/applications/notchbase.app/contents/macos/notchbase"));
    assert!(matches!(state(&mac, "cursor"), State::OldPath(_)));
    assert!(same_exe(alike, WIN_EXE, Windows) && !same_exe(alike, WIN_EXE, Mac));
}

#[test]
fn what_counts_as_ours() {
    assert!(names_us("/Applications/notchbase.app/Contents/MacOS/notchbase", MAC_EXE));
    assert!(names_us(r"C:\x\Notchbase.EXE", WIN_EXE));
    assert!(names_us("\"C:\\x\\notchbase.exe\"", WIN_EXE));
    assert!(names_us("/x/target/debug/notchbase-dev", "/y/notchbase-dev"));
    assert!(!names_us("/usr/bin/npx", MAC_EXE));
    assert!(!names_us("/x/notchbase-helper", MAC_EXE));
    assert!(!names_us("", MAC_EXE));
}

#[test]
fn the_backup_is_made_once_and_keeps_the_first_original() {
    let machine = Machine::new(Mac);
    let original = "{\n  \"mcpServers\": {}\n}\n";
    machine.write(".cursor/mcp.json", original);
    add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
    assert_eq!(machine.read(".cursor/mcp.json.notchbase-backup"), original);
    // The person edits the file, then the app moves: the update must not overwrite the first backup.
    let edited = machine.read(".cursor/mcp.json").replace("\"mcpServers\"", "\"theme\": \"dark\",\n  \"mcpServers\"");
    machine.write(".cursor/mcp.json", &edited);
    assert_eq!(add_one(&machine.env, "cursor", MOVED_MAC_EXE.as_ref()).unwrap().result, Ok(Change::Updated));
    assert_eq!(machine.read(".cursor/mcp.json.notchbase-backup"), original);
    assert!(machine.read(".cursor/mcp.json").contains("\"theme\": \"dark\""));
    // No temporary file is left behind by any of it.
    assert!(machine.snapshot().keys().all(|path| !path.to_string_lossy().contains("notchbase-tmp")));
}

#[test]
fn settings_the_person_changed_survive_an_update() {
    let machine = Machine::new(Mac);
    machine.make_dir(".config/zed");
    add_one(&machine.env, "zed", MAC_EXE.as_ref()).unwrap();
    let file = ".config/zed/settings.json";
    let tweaked = machine.read(file).replace("\"timeout\": 3600", "\"timeout\": 120, \"env\": { \"A\": \"1\" }");
    machine.write(file, &tweaked);
    assert_eq!(add_one(&machine.env, "zed", MOVED_MAC_EXE.as_ref()).unwrap().result, Ok(Change::Updated));
    let after = machine.read(file);
    assert!(
        after.contains("\"timeout\": 120") && after.contains("\"A\": \"1\"") && after.contains(MOVED_MAC_EXE),
        "{after}"
    );
    // A tweak alone doesn't count as out of date: it's still ours and still the same path.
    assert_eq!(add_one(&machine.env, "zed", MOVED_MAC_EXE.as_ref()).unwrap().result, Ok(Change::AlreadyAdded));
}

#[test]
fn an_entry_with_the_right_path_but_other_arguments_is_fixed() {
    let machine = Machine::new(Mac);
    machine.write(".cursor/mcp.json", &format!("{{\"mcpServers\": {{\"notchbase\": {{\"command\": \"{MAC_EXE}\", \"args\": [\"hook\", \"claude\"], \"env\": {{\"A\": \"1\"}}}}}}}}"));
    assert!(matches!(state(&machine, "cursor"), State::OldPath(_)));
    assert_eq!(add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Updated));
    let after = machine.read(".cursor/mcp.json");
    assert!(
        after.contains("\"args\": [\"mcp\"]")
            && after.contains("\"type\": \"stdio\"")
            && after.contains("\"A\": \"1\""),
        "{after}"
    );
    assert_eq!(state(&machine, "cursor"), State::Added);
}

#[cfg(unix)]
#[test]
fn a_symlinked_config_is_followed_and_permissions_are_kept() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let machine = Machine::new(Mac);
    machine.make_dir(".cursor");
    machine.write("dotfiles/mcp.json", "{}\n");
    fs::set_permissions(machine.path("dotfiles/mcp.json"), fs::Permissions::from_mode(0o600)).unwrap();
    symlink(machine.path("dotfiles/mcp.json"), machine.path(".cursor/mcp.json")).unwrap();
    assert_eq!(add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Added));
    assert!(fs::symlink_metadata(machine.path(".cursor/mcp.json")).unwrap().file_type().is_symlink());
    assert!(machine.read("dotfiles/mcp.json").contains("notchbase"));
    let mode = fs::metadata(machine.path("dotfiles/mcp.json")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(machine.exists("dotfiles/mcp.json.notchbase-backup"));
}

#[test]
fn the_env_built_for_tests_never_points_outside_its_folder() {
    for platform in [Mac, Windows] {
        let machine = Machine::new(platform);
        let root = machine.dir.path();
        let env = &machine.env;
        let paths = [&env.home, &env.app_data, &env.local_app_data];
        assert!(paths.iter().all(|path| path.starts_with(root)));
        assert!(env.applications.iter().chain(&env.path_dirs).all(|path| path.starts_with(root)));
        assert!(env.overrides.is_empty());
        // And it refuses to run anything.
        assert!(env.runner.run("/bin/echo".as_ref(), &["hi".to_string()]).is_err());
    }
}

#[test]
fn a_file_that_already_had_an_empty_servers_key_comes_back_exactly() {
    for original in [
        "{\n  \"mcpServers\": {}\n}\n",
        "{\"mcpServers\": {}}",
        "{\n  // my servers\n  \"mcpServers\": {\n    // none yet\n  }\n}\n",
        "{\n  \"mcpServers\": {\n  },\n  \"theme\": \"dark\"\n}\n",
    ] {
        let machine = Machine::new(Mac);
        machine.write(".cursor/mcp.json", original);
        add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
        assert_eq!(remove_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap().result, Ok(Change::Removed));
        assert_eq!(machine.read(".cursor/mcp.json"), original);
        assert_eq!(machine.snapshot().len(), 1, "{original:?}: a backup was left");
    }
    // Also after the app moved, since the entry then holds the old path.
    let machine = Machine::new(Mac);
    machine.write(".cursor/mcp.json", "{\n  \"mcpServers\": {}\n}\n");
    add_one(&machine.env, "cursor", MOVED_MAC_EXE.as_ref()).unwrap();
    remove_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
    assert_eq!(machine.read(".cursor/mcp.json"), "{\n  \"mcpServers\": {}\n}\n");
    // A TOML file with an empty `[mcp_servers]` table.
    let machine = Machine::new(Mac);
    machine.write(".codex/config.toml", "model = \"x\"\n\n[mcp_servers]\n");
    add_one(&machine.env, "codex", MAC_EXE.as_ref()).unwrap();
    remove_one(&machine.env, "codex", MAC_EXE.as_ref()).unwrap();
    assert_eq!(machine.read(".codex/config.toml"), "model = \"x\"\n\n[mcp_servers]\n");
}

#[test]
fn a_file_the_person_edited_after_adding_is_still_cleaned_by_the_splice() {
    let machine = Machine::new(Mac);
    machine.write(".cursor/mcp.json", "{\n  \"mcpServers\": {}\n}\n");
    add_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
    let edited =
        machine.read(".cursor/mcp.json").replace("{\n  \"mcpServers\"", "{\n  \"theme\": \"dark\",\n  \"mcpServers\"");
    machine.write(".cursor/mcp.json", &edited);
    remove_one(&machine.env, "cursor", MAC_EXE.as_ref()).unwrap();
    let after = machine.read(".cursor/mcp.json");
    assert!(after.contains("\"theme\": \"dark\"") && !after.contains("notchbase"), "{after}");
}
