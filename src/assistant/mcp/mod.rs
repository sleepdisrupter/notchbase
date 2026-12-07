//! `notchbase mcp`: a stdio MCP server that lets any AI client use the notch. The client starts it, speaks JSON-RPC on
//! its stdin and stdout, and four tools reach the running app over the same loopback channel the hooks use. See
//! [README.md](README.md).

mod config;
mod limits;
mod link;
pub(super) mod proto;
mod rpc;
mod server;
mod text;
mod tools;

#[cfg(test)]
mod tests;

use std::ffi::OsStr;
use std::io::IsTerminal;
use std::sync::Arc;

use config::Config;
use link::Tcp;

const MCP: &str = "mcp";

pub(super) fn is_launch(first: Option<&OsStr>) -> bool {
    first.is_some_and(|first| first == MCP)
}

/// Runs the server when the first argument is `mcp`, until the client closes our stdin. None means this is another kind
/// of launch. Nothing but protocol messages goes to stdout.
pub(super) fn run_from_args() -> Option<i32> {
    if !is_launch(std::env::args_os().nth(1).as_deref()) {
        return None;
    }
    if std::io::stdin().is_terminal() {
        server::log("this speaks MCP on stdin and stdout, so an AI client should start it. Add it to its MCP servers.");
    }
    let link = Arc::new(Tcp::new(crate::platform::data_dir()));
    server::serve(std::io::stdin().lock(), std::io::stdout(), link, Config::standard());
    Some(0)
}
