//! Running the status line the user had before ours: the same input in, its output out unchanged, its exit status ours.

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::thread;

/// Runs `command` in a shell, feeds it `head` and then the rest of the input, and copies its output to `out`. Returns
/// its exit status, so a status line that fails here fails as it always did, and 1 when it couldn't be started.
pub(super) fn run(command: &str, head: Vec<u8>, rest: impl Read + Send + 'static, out: &mut impl Write) -> i32 {
    let Ok(mut child) = shell(command).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()
    else {
        return 1;
    };
    if let Some(mut stdin) = child.stdin.take() {
        // On its own thread, so a command that never reads its input can't hold us up. It ends with the pipe.
        let mut rest = rest;
        let _ = thread::Builder::new().name("statusline-input".into()).spawn(move || {
            if stdin.write_all(&head).is_ok() {
                let _ = io::copy(&mut rest, &mut stdin);
            }
        });
    }
    if let Some(mut stdout) = child.stdout.take() {
        let _ = io::copy(&mut stdout, out);
    }
    let _ = out.flush();
    child.wait().ok().and_then(|status| status.code()).unwrap_or(1)
}

/// The shell Claude Code itself runs a status line in: sh, and on Windows Git Bash or else PowerShell.
#[cfg(not(windows))]
fn shell(command: &str) -> Command {
    let mut shell = Command::new("/bin/sh");
    shell.arg("-c").arg(command);
    shell
}

#[cfg(windows)]
fn shell(command: &str) -> Command {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut shell = match crate::assistant::install::exe::git_bash() {
        Some(bash) => {
            let mut shell = Command::new(bash);
            shell.arg("-c").arg(command);
            shell
        }
        None => {
            let mut shell = Command::new("powershell");
            shell.args(["-NoProfile", "-NonInteractive", "-Command"]).arg(command);
            shell
        }
    };
    shell.creation_flags(NO_WINDOW);
    shell
}
