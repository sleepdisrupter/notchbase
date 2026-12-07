//! The way to the running app. `Link` is what the server needs from it; `Tcp` is the real thing, a client of the
//! same loopback server the hooks talk to: it reads assistant.json for the port and token on every call, so an app
//! that restarted in between is found, sends one line and waits for the reply line.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::proto::{MAX_REPLY, McpCall, Reply, Request};
use crate::assistant::endpoint;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// How often a waiting exchange looks at the cancel flag and the clock.
const POLL: Duration = Duration::from_millis(100);

/// How long one exchange may take, and how to abandon it.
pub(super) struct Hold {
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) until: Instant,
}

impl Hold {
    pub(super) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LinkError {
    /// No assistant.json, nothing listening, or the app hung up without a word (a stale token, or an app that
    /// doesn't know these calls).
    NotRunning,
    /// The app was there and then it wasn't, or said something unreadable.
    Lost(String),
    /// The call was cancelled while waiting.
    Cancelled,
}

pub(super) trait Link: Send + Sync + 'static {
    /// Sends one request and waits for the reply, calling `idle` about every tenth of a second while it waits. A held
    /// request that reaches `hold.until` comes back as `Reply::TimedOut`, and the app is let go.
    fn exchange(&self, request: &Request, hold: &Hold, idle: &mut dyn FnMut()) -> Result<Reply, LinkError>;
}

/// The app on this machine, found through the data folder.
pub(super) struct Tcp {
    dir: Option<PathBuf>,
}

impl Tcp {
    pub(super) fn new(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }
}

impl Link for Tcp {
    fn exchange(&self, request: &Request, hold: &Hold, idle: &mut dyn FnMut()) -> Result<Reply, LinkError> {
        let endpoint = self.dir.as_deref().and_then(endpoint::read).ok_or(LinkError::NotRunning)?;
        let mut line = serde_json::to_vec(&McpCall { token: endpoint.token, mcp: request.clone() })
            .map_err(|error| LinkError::Lost(error.to_string()))?;
        line.push(b'\n');
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
        let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).map_err(|_| LinkError::NotRunning)?;
        let sent = stream
            .set_write_timeout(Some(WRITE_TIMEOUT))
            .and_then(|()| stream.set_read_timeout(Some(POLL)))
            .and_then(|()| stream.write_all(&line))
            .and_then(|()| stream.flush());
        if sent.is_err() {
            return Err(LinkError::NotRunning);
        }
        let reply = wait_for_reply(&mut stream, request, hold, idle);
        // Whatever happened, let go: a hung-up connection takes a held question out of the notch.
        let _ = stream.shutdown(Shutdown::Both);
        reply
    }
}

fn wait_for_reply(
    stream: &mut TcpStream,
    request: &Request,
    hold: &Hold,
    idle: &mut dyn FnMut(),
) -> Result<Reply, LinkError> {
    let mut reply = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        if hold.cancelled() {
            return Err(LinkError::Cancelled);
        }
        if Instant::now() >= hold.until {
            return if request.holds() { Ok(Reply::TimedOut) } else { Err(LinkError::Lost("it didn't answer".into())) };
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(LinkError::NotRunning),
            Ok(read) => {
                reply.extend_from_slice(&chunk[..read]);
                if let Some(end) = reply.iter().position(|byte| *byte == b'\n') {
                    return serde_json::from_slice(&reply[..end])
                        .map_err(|_| LinkError::Lost("it sent a reply we can't read".into()));
                }
                if reply.len() > MAX_REPLY {
                    return Err(LinkError::Lost("it sent too long a reply".into()));
                }
            }
            Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                idle();
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(LinkError::Lost(error.to_string())),
        }
    }
}
