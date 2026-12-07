//! What this run of the executable is for, read from its first argument: an assistant hook, an install, one of
//! the commands, or the app itself. Only the app claims the single-instance lock.

use std::ffi::OsString;

use crate::system::permissions;
use crate::{assistant, installer, platform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    Hook,
    /// `notchbase mcp`: the stdio MCP server an AI client starts. Like a hook, it never takes the instance lock.
    Mcp,
    /// `notchbase statusline`: Claude Code's status-line command, which runs on every update of its status line. It
    /// never takes the instance lock and must be quick.
    Statusline,
    Installer,
    /// A fresh copy printing the permission answers, since macOS keeps some for the life of a process.
    Probe,
    /// No arguments and a pipe for input: a hook runner that dropped the hook's arguments. It exits at once.
    Stray,
    App,
}

impl Launch {
    pub fn current() -> Self {
        Self::of(&std::env::args_os().skip(1).collect::<Vec<_>>(), platform::input_is_piped())
    }

    fn of(args: &[OsString], piped: bool) -> Self {
        let first = args.first().map(OsString::as_os_str);
        if assistant::is_hook_launch(first) {
            Self::Hook
        } else if assistant::is_mcp_launch(first) {
            Self::Mcp
        } else if assistant::is_statusline_launch(first) {
            Self::Statusline
        } else if installer::is_command(first) {
            Self::Installer
        } else if permissions::is_probe(first) {
            Self::Probe
        } else if first.is_none() && piped {
            Self::Stray
        } else {
            Self::App
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(args: &[&str]) -> Launch {
        launch_with(args, false)
    }

    fn launch_with(args: &[&str], piped: bool) -> Launch {
        Launch::of(&args.iter().map(OsString::from).collect::<Vec<_>>(), piped)
    }

    #[test]
    fn hooks_never_touch_the_instance_lock() {
        assert_eq!(launch(&["hook", "claude"]), Launch::Hook);
        assert_eq!(launch(&["hook", "codex", "agent-turn-complete"]), Launch::Hook);
    }

    #[test]
    fn the_mcp_server_never_touches_the_instance_lock() {
        // MCP clients start it with pipes for stdin and stdout.
        assert_eq!(launch_with(&["mcp"], true), Launch::Mcp);
        assert_eq!(launch(&["mcp"]), Launch::Mcp);
    }

    #[test]
    fn the_status_line_never_touches_the_instance_lock() {
        // Claude Code starts it with a pipe for stdin, on every update of its status line.
        assert_eq!(launch_with(&["statusline"], true), Launch::Statusline);
        assert_eq!(launch(&["statusline"]), Launch::Statusline);
        assert_eq!(launch(&["statuslines"]), Launch::App);
    }

    #[test]
    fn installer_runs_skip_the_lock() {
        assert_eq!(launch(&["--install", "--login"]), Launch::Installer);
        assert_eq!(launch(&["--uninstall"]), Launch::Installer);
    }

    #[test]
    fn permission_helper_skips_the_lock() {
        assert_eq!(launch(&["--permission-standings"]), Launch::Probe);
        assert_eq!(launch_with(&["--permission-standings"], true), Launch::Probe);
    }

    #[test]
    fn app_itself_claims_the_lock() {
        assert_eq!(launch(&[]), Launch::App);
        assert_eq!(launch(&["publish"]), Launch::App);
        assert_eq!(launch(&["tool.wasm", "--publish"]), Launch::App);
        assert_eq!(launch(&["--replaces", "42"]), Launch::App);
        assert_eq!(launch(&["--installed", "7"]), Launch::App);
        assert_eq!(launch(&["hooks"]), Launch::App);
    }

    #[test]
    fn piped_bare_launch_is_a_lost_hook() {
        assert_eq!(launch_with(&[], true), Launch::Stray);
        assert_eq!(launch_with(&["hook", "claude"], true), Launch::Hook);
        assert_eq!(launch_with(&["--uninstall"], true), Launch::Installer);
        assert_eq!(launch_with(&["--replaces", "42"], true), Launch::App);
    }
}
