//! A second launch's call to the copy already running, sent on the same port as the hooks.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::endpoint;
use super::mcp::proto::McpCall;
use super::wire::{self, Envelope};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Call {
    pub(super) token: String,
    pub(super) call: Request,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Request {
    Show,
}

/// What the server reads off a line: a hook's event, a call from a second launch, a tool call from `notchbase mcp` or
/// the numbers `notchbase statusline` forwards.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum Inbound {
    Hook(Envelope),
    Call(Call),
    Mcp(McpCall),
    /// Last: each kind has its own required field (`event`, `call`, `mcp`, `statusline`), so a line can only be one of
    /// them.
    Statusline(StatuslineCall),
}

/// What `notchbase statusline` forwards: Claude Code's `rate_limits`, and nothing else of what it was sent.
#[derive(Debug, Serialize, Deserialize)]
pub(in crate::assistant) struct StatuslineCall {
    pub(super) token: String,
    pub(in crate::assistant) statusline: Value,
}

impl Inbound {
    pub(super) fn token(&self) -> &str {
        match self {
            Self::Hook(envelope) => &envelope.token,
            Self::Call(call) => &call.token,
            Self::Mcp(call) => &call.token,
            Self::Statusline(call) => &call.token,
        }
    }
}

pub(super) fn send(dir: &Path, request: Request) -> bool {
    let Some(endpoint) = endpoint::read(dir) else {
        return false;
    };
    let Some(line) = wire::encode(&Call { token: endpoint.token, call: request }) else {
        return false;
    };
    deliver(endpoint.port, &line)
}

/// Hands the status line's numbers to the copy already running. False if none could be reached.
pub(super) fn push_statusline(dir: &Path, statusline: Value) -> bool {
    let Some(endpoint) = endpoint::read(dir) else {
        return false;
    };
    let Some(line) = wire::encode(&StatuslineCall { token: endpoint.token, statusline }) else {
        return false;
    };
    deliver(endpoint.port, &line)
}

fn deliver(port: u16, line: &[u8]) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) else {
        return false;
    };
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_ok()
        && stream.write_all(line).and_then(|()| stream.flush()).is_ok()
}
