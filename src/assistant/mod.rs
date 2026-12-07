//! Claude Code and Codex in the notch, through their hooks. The assistant runs `notchbase hook ...`, which hands the
//! event to this app's local server and prints the answer back.

mod board;
mod call;
pub mod connect;
mod desk;
mod endpoint;
mod hook;
mod install;
mod mcp;
mod prompt;
mod provider;
mod registry;
mod runs;
mod server;
mod statusline;
mod timing;
mod token;
mod usage;
mod wire;

#[cfg(test)]
mod tests;

use std::path::Path;

use crate::poll::Wake;

use board::Board;
use server::{HoldFor, Server};

pub use desk::{McpEvent, McpTone};
pub use install::{Hooks, detected, install, install_statusline, installed, uninstall, uninstall_statusline};
pub use prompt::{Offer, Prompt, PromptKind, Question, Reply};
pub use provider::{Approvals, Brand, Provider};
pub use runs::{Finished, Run};

/// Runs as a hook when the first argument is `hook`. None means this is an ordinary launch.
pub fn run_hook_from_args() -> Option<i32> {
    hook::run_from_args()
}

/// Runs `notchbase mcp`, the stdio MCP server any AI client can start, when that is what this process is for.
pub fn run_mcp_from_args() -> Option<i32> {
    mcp::run_from_args()
}

pub fn is_mcp_launch(first: Option<&std::ffi::OsStr>) -> bool {
    mcp::is_launch(first)
}

/// Runs `notchbase statusline`, Claude Code's status-line command, when that is what this process is for. None means
/// this is another kind of launch.
pub fn run_statusline_from_args() -> Option<i32> {
    statusline::run_from_args()
}

pub fn is_statusline_launch(first: Option<&std::ffi::OsStr>) -> bool {
    statusline::is_launch(first)
}

pub fn is_hook_launch(first: Option<&std::ffi::OsStr>) -> bool {
    hook::is_launch(first)
}

/// Tells the copy already running to show itself. False if none could be reached.
pub fn show_running() -> bool {
    crate::platform::data_dir().is_some_and(|dir| call::send(&dir, call::Request::Show))
}

pub struct Assistant {
    server: Option<Server>,
}

impl Assistant {
    /// Starts the local server. If it can't start, hooks find no one listening and leave the asking to the assistant.
    pub fn start(wake: Wake) -> Self {
        match crate::platform::data_dir() {
            Some(dir) => Self::start_in(&dir, wake, timing::hold),
            None => Self { server: None },
        }
    }

    fn start_in(dir: &Path, wake: Wake, hold_for: HoldFor) -> Self {
        Self { server: Server::start(dir, wake, hold_for) }
    }

    pub fn running(&self) -> bool {
        self.server.is_some()
    }

    pub fn version(&self) -> u64 {
        self.server.as_ref().map_or(0, |server| server.read(Board::version))
    }

    pub fn shows(&self) -> u64 {
        self.server.as_ref().map_or(0, Server::shows)
    }

    pub fn prompts(&self) -> Vec<Prompt> {
        self.server.as_ref().map(|server| server.read(Board::prompts)).unwrap_or_default()
    }

    /// What AI clients asked the notch to show through `notchbase mcp`, since the last call.
    pub fn mcp_events(&self) -> Vec<McpEvent> {
        self.server.as_ref().map(Server::mcp_events).unwrap_or_default()
    }

    /// The agents whose turn ended or whose tool finished since the last call: their plan usage has moved. Only those
    /// that have a usage to read are named.
    pub fn usage_asks(&self) -> Vec<Provider> {
        self.server.as_ref().map(Server::usage_asks).unwrap_or_default()
    }

    /// Claude's plan usage as Claude Code's status line last pushed it, if it did since the last call.
    pub fn statusline(&self) -> Option<serde_json::Value> {
        self.server.as_ref().and_then(Server::statusline)
    }

    pub fn runs(&self) -> Vec<Run> {
        self.server.as_ref().map(|server| server.read(Board::runs)).unwrap_or_default()
    }

    pub fn finished(&self) -> Vec<Finished> {
        self.server.as_ref().map(|server| server.read(Board::finished)).unwrap_or_default()
    }

    pub fn window_of(&self, id: u64) -> Option<u32> {
        self.server.as_ref().and_then(|server| server.read(|board| board.window_of(id)))
    }

    pub fn reply(&self, id: u64, reply: Reply) {
        if let Some(server) = &self.server {
            server.change(|board| board.reply(id, reply, notchbase_sdk::now_ms()));
        }
    }

    /// Whether a question from an AI client may go in the notch, which follows the questions-in-the-notch setting.
    pub fn allow_mcp_questions(&self, allowed: bool) {
        if let Some(server) = &self.server {
            server.allow_mcp_questions(allowed);
        }
    }

    /// Turns one agent on or off. `Provider::Mcp` stands for every AI client that reaches the notch through `notchbase
    /// mcp`: off, they are refused, their questions leave the notch and what they had going on is forgotten.
    pub fn set_enabled(&self, provider: Provider, enabled: bool) {
        if let Some(server) = &self.server {
            server.change(|board| board.set_enabled(provider, enabled));
            if provider == Provider::Mcp && !enabled {
                server.forget_mcp();
            }
        }
    }
}

impl Drop for Assistant {
    fn drop(&mut self) {
        if let Some(server) = &self.server {
            // Releases every held prompt, so waiting hooks fall back to the assistant's own prompt.
            server.stop();
        }
    }
}
