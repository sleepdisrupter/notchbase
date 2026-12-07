//! The notchbase executable as hooks name it, and telling our commands apart from everyone else's.

use std::path::{Path, PathBuf};

const NAME: &str = "notchbase";
const WINDOWS_SUFFIX: &str = ".exe";

pub(super) fn current() -> Result<String, String> {
    let path = std::env::current_exe().map_err(|error| format!("Couldn't find notchbase's own location: {error}"))?;
    path.to_str().map(str::to_owned).ok_or_else(|| format!("{} isn't a path hooks can use", path.display()))
}

/// Whether a command runs notchbase: named notchbase or like this executable, with or without .exe.
pub(in crate::assistant) fn names_us(command: &str) -> bool {
    let command = command.trim().trim_matches(['"', '\'']);
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let stem = strip_windows_suffix(file);
    stem.eq_ignore_ascii_case(NAME) || own_stem().is_some_and(|own| stem.eq_ignore_ascii_case(&own))
}

/// A shell command line for Codex: the path quoted for cmd on Windows and for sh elsewhere.
pub(super) fn shell_command(exe: &str, tail: &str, windows: bool) -> String {
    if windows { format!("\"{exe}\" {tail}") } else { format!("'{}' {tail}", exe.replace('\'', r"'\''")) }
}

/// A command line for PowerShell, which needs `&` to run a quoted path.
pub(super) fn powershell_command(exe: &str, tail: &str) -> String {
    format!("& '{}' {tail}", exe.replace('\'', "''"))
}

/// The shell line an agent runs on this platform: PowerShell where the agent uses it on Windows, sh elsewhere.
pub(super) fn line(exe: &str, tail: &str, windows: bool, powershell: bool) -> String {
    match (windows, powershell) {
        (true, true) => powershell_command(exe, tail),
        (windows, _) => shell_command(exe, tail, windows),
    }
}

/// Whether a shell line is ours: it ends with `tail` and what comes before runs notchbase, however it is quoted.
pub(in crate::assistant) fn line_is_ours(command: &str, tail: &str) -> bool {
    let Some(before) = command.trim_end().strip_suffix(tail) else {
        return false;
    };
    let exe = before.trim_end();
    let exe = exe.strip_prefix('&').map_or(exe, str::trim_start);
    before.ends_with(char::is_whitespace) && names_us(exe)
}

fn own_stem() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Path::new(&exe).file_stem().map(|stem| stem.to_string_lossy().into_owned())
}

fn strip_windows_suffix(file: &str) -> &str {
    let cut = file.len().saturating_sub(WINDOWS_SUFFIX.len());
    match file.get(cut..) {
        Some(suffix) if cut > 0 && suffix.eq_ignore_ascii_case(WINDOWS_SUFFIX) => &file[..cut],
        _ => file,
    }
}

/// The shell line that runs `exe statusline`, which Claude Code hands to one shell: Git Bash on Windows when it is
/// installed and PowerShell when it isn't, and sh elsewhere. A path every shell takes as it is, which on Windows means
/// forward slashes and no spaces, is written bare, so that a Windows line works in whichever shell runs it. Anything
/// else is quoted for the shell that runs it.
pub(super) fn statusline_command(exe: &str, windows: bool, bash: bool) -> String {
    let tail = crate::assistant::statusline::argument();
    if !windows {
        return shell_command(exe, tail, false);
    }
    let slashes = exe.replace('\\', "/");
    let plain = slashes.chars().all(|c| c.is_ascii_alphanumeric() || "/:._-+@~".contains(c));
    if plain {
        return format!("{slashes} {tail}");
    }
    if bash { format!("\"{slashes}\" {tail}") } else { powershell_command(&slashes, tail) }
}

/// The bash that Claude Code runs shell commands in on Windows, if Git for Windows is installed.
pub(in crate::assistant) fn git_bash() -> Option<PathBuf> {
    let chosen = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from).filter(|path| path.is_file());
    chosen.or_else(|| {
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .flat_map(|root| {
                let root = PathBuf::from(root);
                [root.join("Git/bin/bash.exe"), root.join("Programs/Git/bin/bash.exe")]
            })
            .find(|path| path.is_file())
    })
}
