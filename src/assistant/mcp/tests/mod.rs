//! End-to-end tests: a JSON-RPC session over in-memory pipes against a stub for the app. Every session is checked on
//! the way out for the one rule that matters most: stdout carries JSON-RPC messages and nothing else.

mod app;
mod asks;
mod protocol;
mod robust;
mod tcp;
mod tools;
mod wire;

use std::io::{self, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::config::Config;
use super::link::{Hold, Link, LinkError};
use super::proto::{Reply, Request};
use super::server;

const PATIENCE: Duration = Duration::from_secs(5);

/// A Config with every wait shortened, so timeouts can be seen in tests.
pub(super) fn quick() -> Config {
    Config {
        ask_default: Duration::from_millis(300),
        ask_min: Duration::from_millis(10),
        ask_max: Duration::from_secs(2),
        ask_grace: Duration::from_millis(100),
        beat_every: Duration::from_millis(30),
        accept_within: Duration::from_millis(500),
        ..Config::standard()
    }
}

/// What the stub app does with a request.
#[derive(Clone, Debug)]
pub(super) enum Script {
    Accept,
    Answer(usize),
    AnswerAfter(Duration, usize),
    /// Holds until cancelled or out of time, like the real app holds a question.
    Hold,
    Dismiss,
    TimedOut,
    Refuse(&'static str),
    Down,
    Lost,
}

pub(super) struct Stub {
    script: Mutex<Script>,
    pub(super) seen: Mutex<Vec<Request>>,
    pub(super) cancelled: AtomicBool,
}

impl Stub {
    pub(super) fn new(script: Script) -> Arc<Self> {
        Arc::new(Self { script: Mutex::new(script), seen: Mutex::default(), cancelled: AtomicBool::new(false) })
    }

    pub(super) fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }

    /// Waits until the stub has seen `count` requests.
    pub(super) fn wait_for(&self, count: usize) {
        let until = Instant::now() + PATIENCE;
        while self.seen.lock().unwrap().len() < count {
            assert!(Instant::now() < until, "the stub never saw {count} requests");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait(&self, hold: &Hold, idle: &mut dyn FnMut(), within: Option<Duration>) -> Option<LinkError> {
        let start = Instant::now();
        loop {
            if hold.cancelled() {
                self.cancelled.store(true, Ordering::SeqCst);
                return Some(LinkError::Cancelled);
            }
            if within.is_some_and(|within| start.elapsed() >= within) {
                return None;
            }
            if within.is_none() && Instant::now() >= hold.until {
                return None;
            }
            idle();
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Link for Stub {
    fn exchange(&self, request: &Request, hold: &Hold, idle: &mut dyn FnMut()) -> Result<Reply, LinkError> {
        self.seen.lock().unwrap().push(request.clone());
        let script = self.script.lock().unwrap().clone();
        match script {
            Script::Accept => Ok(Reply::Accepted),
            Script::Answer(index) => Ok(Reply::Answered { index }),
            Script::AnswerAfter(after, index) => match self.wait(hold, idle, Some(after)) {
                Some(error) => Err(error),
                None => Ok(Reply::Answered { index }),
            },
            Script::Hold => match self.wait(hold, idle, None) {
                Some(error) => Err(error),
                None => Ok(Reply::TimedOut),
            },
            Script::Dismiss => Ok(Reply::Dismissed),
            Script::TimedOut => Ok(Reply::TimedOut),
            Script::Refuse(reason) => Ok(Reply::Refused { reason: reason.to_owned() }),
            Script::Down => Err(LinkError::NotRunning),
            Script::Lost => Err(LinkError::Lost("the connection dropped".into())),
        }
    }
}

struct PipeReader {
    rx: Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    at: usize,
}

impl Read for PipeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.chunk.len() {
            match self.rx.recv() {
                Ok(chunk) => (self.chunk, self.at) = (chunk, 0),
                Err(_) => return Ok(0),
            }
        }
        let count = buf.len().min(self.chunk.len() - self.at);
        buf[..count].copy_from_slice(&self.chunk[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
}

struct PipeWriter(Sender<Vec<u8>>);

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.send(buf.to_vec()).map(|()| buf.len()).map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A client on the other end of the pipes.
pub(super) struct Session {
    to_server: Option<Sender<Vec<u8>>>,
    from_server: Receiver<Vec<u8>>,
    pending: Vec<u8>,
    raw: Vec<u8>,
    finished: Receiver<()>,
    pub(super) stub: Arc<Stub>,
}

impl Session {
    pub(super) fn start(script: Script) -> Self {
        Self::with(Stub::new(script), quick())
    }

    pub(super) fn with(stub: Arc<Stub>, config: Config) -> Self {
        Self::over(Arc::clone(&stub) as Arc<dyn Link>, stub, config)
    }

    pub(super) fn over(link: Arc<dyn Link>, stub: Arc<Stub>, config: Config) -> Self {
        let (to_server, input) = mpsc::channel();
        let (output, from_server) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        thread::spawn(move || {
            let input = BufReader::new(PipeReader { rx: input, chunk: Vec::new(), at: 0 });
            server::serve(input, PipeWriter(output), link, config);
            let _ = done.send(());
        });
        Self { to_server: Some(to_server), from_server, pending: Vec::new(), raw: Vec::new(), finished, stub }
    }

    pub(super) fn send(&self, message: &Value) {
        let mut line = serde_json::to_vec(message).unwrap();
        line.push(b'\n');
        self.send_raw(&line);
    }

    pub(super) fn send_raw(&self, bytes: &[u8]) {
        self.to_server.as_ref().expect("stdin is closed").send(bytes.to_vec()).expect("the server stopped reading");
    }

    /// The next message from the server.
    pub(super) fn read(&mut self) -> Value {
        self.read_within(PATIENCE).expect("the server said nothing")
    }

    pub(super) fn read_within(&mut self, within: Duration) -> Option<Value> {
        let until = Instant::now() + within;
        loop {
            if let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=end).collect();
                return Some(serde_json::from_slice(&line).expect("a line that isn't JSON on stdout"));
            }
            match self.from_server.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(chunk) => {
                    self.raw.extend_from_slice(&chunk);
                    self.pending.extend_from_slice(&chunk);
                }
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Asserts the server stays quiet for a moment.
    pub(super) fn quiet(&mut self) {
        if let Some(message) = self.read_within(Duration::from_millis(150)) {
            panic!("the server spoke unasked: {message}");
        }
    }

    /// Sends a request and returns its reply, skipping progress notifications.
    pub(super) fn ask(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self.read();
            if message.get("id") == Some(&json!(id)) {
                return message;
            }
            assert_eq!(message["method"], "notifications/progress", "unexpected message {message}");
        }
    }

    pub(super) fn call(&mut self, id: i64, tool: &str, arguments: Value) -> Value {
        self.ask(id, "tools/call", json!({ "name": tool, "arguments": arguments }))
    }

    /// Closes stdin, waits for the server to stop and returns every message it wrote, after checking each is JSON-RPC.
    pub(super) fn finish(mut self) -> Vec<Value> {
        self.to_server = None;
        self.finished.recv_timeout(PATIENCE).expect("the server didn't stop when its input ended");
        while let Ok(chunk) = self.from_server.try_recv() {
            self.raw.extend_from_slice(&chunk);
        }
        only_jsonrpc(&self.raw)
    }
}

/// Every line must be one JSON-RPC 2.0 message of a kind a server may send: a result, an error, or a notification.
/// Never a request, and never anything else.
pub(super) fn only_jsonrpc(raw: &[u8]) -> Vec<Value> {
    assert!(raw.is_empty() || raw.ends_with(b"\n"), "stdout ends in the middle of a line");
    raw.split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| {
            let text = std::str::from_utf8(line).expect("stdout isn't UTF-8");
            let message: Value = serde_json::from_str(text).unwrap_or_else(|_| panic!("not JSON on stdout: {text}"));
            let object = message.as_object().unwrap_or_else(|| panic!("not an object on stdout: {text}"));
            assert_eq!(object.get("jsonrpc"), Some(&json!("2.0")), "no jsonrpc 2.0 in: {text}");
            let reply = object.contains_key("result") != object.contains_key("error");
            match (object.contains_key("id"), object.contains_key("method")) {
                (true, false) => assert!(reply, "an id with neither a result nor an error: {text}"),
                (false, true) => assert!(!reply, "a notification with a result: {text}"),
                _ => panic!("not a response or a notification: {text}"),
            }
            message
        })
        .collect()
}

pub(super) fn is_error(reply: &Value) -> bool {
    reply["result"]["isError"] == json!(true)
}

pub(super) fn text_of(reply: &Value) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned()
}

/// The `_meta` a 2026-07-28 client puts on every request.
pub(super) fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "modern-client", "version": "1.0" },
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

/// A legacy session that has said hello as `name`.
pub(super) fn connected(script: Script, name: &str) -> Session {
    let mut session = Session::start(script);
    let hello = session.ask(
        0,
        "initialize",
        json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": name, "version": "1" } }),
    );
    assert!(hello.get("result").is_some(), "{hello}");
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    session
}

#[test]
fn the_output_check_catches_anything_but_jsonrpc() {
    assert_eq!(only_jsonrpc(b"").len(), 0);
    assert_eq!(only_jsonrpc(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n").len(), 1);
    assert_eq!(only_jsonrpc(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n").len(), 1);
    for bad in [
        &b"hello\n"[..],
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}",
        b"{\"id\":1,\"result\":{}}\n",
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"roots/list\"}\n",
        b"{\"jsonrpc\":\"2.0\",\"id\":1}\n",
        b"[]\n",
    ] {
        assert!(std::panic::catch_unwind(|| only_jsonrpc(bad)).is_err(), "accepted {:?}", String::from_utf8_lossy(bad));
    }
}
