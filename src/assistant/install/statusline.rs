//! Claude Code's status line: `statusLine` in settings.json runs `notchbase statusline`, which feeds the Stats page
//! Claude's exact plan usage. A status line the user already had is not lost: it is kept in notchbase's own data folder
//! (never in ~/.claude), `notchbase statusline` runs it after ours and prints what it prints, and uninstalling puts the
//! whole value back as it was. A status line the user sets after ours is theirs, and is never touched.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::{edit, exe};
use crate::assistant::statusline::argument;
use crate::assistant::statusline::saved::{self, Saved};

const KEY: &str = "statusLine";

/// Puts our status line command in the settings file, and keeps the user's own in `store`. `command` is the line to run
/// ours. Doing it again changes nothing, and a command of ours from another place is moved to this one.
pub(super) fn install_in(settings: &Path, store: &Path, command: &str) -> Result<(), String> {
    edit(settings, |root| adopt(root, store, command))
}

/// Takes our status line out and puts the user's back, if there is a command of ours in the settings. One the user
/// changed to their own since is left as it is.
pub(super) fn uninstall_in(settings: &Path, store: &Path) -> Result<(), String> {
    if settings.exists() {
        edit(settings, |root| restore(root, store))?;
    }
    saved::forget(store);
    Ok(())
}

/// Whether the settings run exactly the status line install would write.
#[cfg(test)]
pub(super) fn installed_in(settings: &Path, command: &str) -> bool {
    super::json_file::load(settings).is_ok_and(|doc| doc.root.get(KEY).and_then(command_of) == Some(command))
}

fn adopt(root: &mut Map<String, Value>, store: &Path, command: &str) -> Result<(), String> {
    let theirs = match root.get(KEY) {
        None | Some(Value::Null) => {
            let had = root.contains_key(KEY);
            saved::store(store, &if had { Saved::of(&Value::Null) } else { Saved::nothing() })?;
            root.insert(KEY.to_owned(), json!({ "type": "command", "command": command }));
            return Ok(());
        }
        Some(theirs) => theirs.clone(),
    };
    let Some(running) = command_of(&theirs) else {
        // Not a command we could run after ours, so it stays what it is.
        return Ok(());
    };
    if !ours(running) {
        if saved::load(store).is_some() {
            // We installed before, so this is a status line they set since. It is theirs, and stays as it is.
            return Ok(());
        }
        saved::store(store, &Saved::of(&theirs))?;
    } else if running == command {
        return Ok(());
    }
    // Their padding and every other field stay, so the line looks as it did.
    let mut line = theirs.as_object().cloned().unwrap_or_default();
    line.insert("type".to_owned(), json!("command"));
    line.insert("command".to_owned(), json!(command));
    root.insert(KEY.to_owned(), Value::Object(line));
    Ok(())
}

fn restore(root: &mut Map<String, Value>, store: &Path) -> Result<(), String> {
    if !root.get(KEY).and_then(command_of).is_some_and(ours) {
        return Ok(());
    }
    match saved::load(store) {
        Some(Saved { had: true, previous }) => {
            root.insert(KEY.to_owned(), previous);
        }
        // They had none, or we no longer know what they had: no line is better than one that prints nothing.
        _ => {
            root.shift_remove(KEY);
        }
    }
    Ok(())
}

/// The command of a status line that runs one, as text. A line of any other kind, or without a command, has none.
fn command_of(line: &Value) -> Option<&str> {
    let line = line.as_object()?;
    let command = line.get("command")?.as_str()?;
    let command_type = line.get("type").is_none_or(|kind| kind == "command");
    (command_type && !command.trim().is_empty()).then_some(command)
}

fn ours(command: &str) -> bool {
    exe::line_is_ours(command, argument())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::assistant::tests::TempDir;

    const OURS: &str = "'/Applications/notchbase.app/Contents/MacOS/notchbase' statusline";
    const MOVED: &str = "'/Users/me/Downloads/notchbase' statusline";
    const THEIRS: &str = "~/.claude/line.sh";

    fn settings(dir: &TempDir, value: &Value) -> std::path::PathBuf {
        let file = dir.path("settings.json");
        fs::write(&file, serde_json::to_string_pretty(value).unwrap()).unwrap();
        file
    }

    fn read(file: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
    }

    fn line(command: &str) -> Value {
        json!({ "type": "command", "command": command, "padding": 2, "refreshInterval": 5 })
    }

    #[test]
    fn with_none_ours_goes_in_and_uninstalling_leaves_none() {
        let (dir, store) = (TempDir::new(), TempDir::new());
        let file = settings(&dir, &json!({ "model": "opus" }));
        install_in(&file, store.root(), OURS).unwrap();
        assert_eq!(read(&file)["statusLine"], json!({ "type": "command", "command": OURS }));
        assert_eq!(read(&file)["model"], "opus");
        assert_eq!(saved::chained(store.root()), None, "nothing to run after ours");
        uninstall_in(&file, store.root()).unwrap();
        assert_eq!(read(&file), json!({ "model": "opus" }));
        assert!(saved::load(store.root()).is_none());
    }

    #[test]
    fn theirs_is_kept_in_our_folder_and_restored_whole() {
        let (dir, store) = (TempDir::new(), TempDir::new());
        let before = json!({ "model": "opus", "statusLine": line(THEIRS), "hooks": {} });
        let file = settings(&dir, &before);
        install_in(&file, store.root(), OURS).unwrap();
        let now = read(&file);
        assert_eq!(
            now["statusLine"],
            json!({ "type": "command", "command": OURS, "padding": 2, "refreshInterval": 5 })
        );
        assert_eq!(saved::chained(store.root()).as_deref(), Some(THEIRS));
        assert_eq!(saved::load(store.root()).unwrap().previous, line(THEIRS));
        assert!(!fs::read_to_string(&file).unwrap().contains("line.sh"), "never in ~/.claude");
        uninstall_in(&file, store.root()).unwrap();
        assert_eq!(read(&file), before, "back as it was, padding and all, in the same place");
        assert!(saved::load(store.root()).is_none());
    }

    #[test]
    fn installing_twice_changes_nothing_and_never_chains_itself() {
        let (dir, store) = (TempDir::new(), TempDir::new());
        let file = settings(&dir, &json!({ "statusLine": line(THEIRS) }));
        install_in(&file, store.root(), OURS).unwrap();
        let once = fs::read_to_string(&file).unwrap();
        install_in(&file, store.root(), OURS).unwrap();
        install_in(&file, store.root(), OURS).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), once);
        assert_eq!(saved::chained(store.root()).as_deref(), Some(THEIRS), "still theirs, never ours");
        assert!(installed_in(&file, OURS));
        uninstall_in(&file, store.root()).unwrap();
        assert_eq!(read(&file), json!({ "statusLine": line(THEIRS) }));
    }

    #[test]
    fn an_older_install_from_another_place_is_moved_here_and_theirs_is_kept() {
        let (dir, store) = (TempDir::new(), TempDir::new());
        let file = settings(&dir, &json!({ "statusLine": line(THEIRS) }));
        install_in(&file, store.root(), MOVED).unwrap();
        install_in(&file, store.root(), OURS).unwrap();
        assert_eq!(read(&file)["statusLine"]["command"], OURS);
        assert_eq!(saved::chained(store.root()).as_deref(), Some(THEIRS));
    }

    #[test]
    fn one_they_set_after_ours_is_left_alone_by_install_and_uninstall() {
        let (dir, store) = (TempDir::new(), TempDir::new());
        let file = settings(&dir, &json!({}));
        install_in(&file, store.root(), OURS).unwrap();
        let mut edited = read(&file);
        edited["statusLine"] = line("my-new-line --fancy");
        fs::write(&file, serde_json::to_string_pretty(&edited).unwrap()).unwrap();
        install_in(&file, store.root(), OURS).unwrap();
        assert_eq!(read(&file)["statusLine"], line("my-new-line --fancy"), "no overwrite");
        assert_eq!(saved::chained(store.root()), None, "and no silent chaining either");
        uninstall_in(&file, store.root()).unwrap();
        assert_eq!(read(&file), edited, "uninstall doesn't touch what isn't ours");
    }

    #[test]
    fn a_status_line_that_isnt_a_command_is_never_touched() {
        let (dir, store) = (TempDir::new(), TempDir::new());
        let odd = json!({ "statusLine": { "type": "static", "text": "hi" } });
        let file = settings(&dir, &odd);
        install_in(&file, store.root(), OURS).unwrap();
        assert_eq!(read(&file), odd);
        assert!(saved::load(store.root()).is_none());
    }

    #[test]
    fn a_missing_or_broken_settings_file_is_refused_or_left_alone() {
        let (dir, store) = (TempDir::new(), TempDir::new());
        let file = dir.path("settings.json");
        uninstall_in(&file, store.root()).unwrap();
        fs::write(&file, "{ not json").unwrap();
        assert!(install_in(&file, store.root(), OURS).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[test]
    fn the_command_is_quoted_for_the_shell_that_runs_it() {
        assert_eq!(
            exe::statusline_command("/Users/me/My App/notchbase", false, false),
            "'/Users/me/My App/notchbase' statusline"
        );
        assert_eq!(
            exe::statusline_command(r"C:\Users\me\notchbase.exe", true, false),
            "C:/Users/me/notchbase.exe statusline"
        );
        assert_eq!(
            exe::statusline_command(r"C:\Program Files\n\notchbase.exe", true, true),
            "\"C:/Program Files/n/notchbase.exe\" statusline"
        );
        assert_eq!(
            exe::statusline_command(r"C:\Program Files\n\notchbase.exe", true, false),
            "& 'C:/Program Files/n/notchbase.exe' statusline"
        );
        for command in [
            exe::statusline_command("/a b/notchbase", false, false),
            exe::statusline_command(r"C:\x y\notchbase.exe", true, true),
            exe::statusline_command(r"C:\x y\notchbase.exe", true, false),
            exe::statusline_command(r"C:\xy\notchbase.exe", true, false),
        ] {
            assert!(ours(&command), "{command}");
        }
        assert!(!ours("~/.claude/line.sh") && !ours("notchbase-notes statusline"));
    }
}
