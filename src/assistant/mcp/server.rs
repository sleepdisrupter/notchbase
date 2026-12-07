//! The MCP session: reads requests from stdin, answers on stdout, and runs each tool call on its own thread so the
//! reading goes on while a question waits in the notch. That is how a cancel, a ping or the end of the input is seen
//! at once.
//!
//! Two protocol eras are served. A client that opens with `initialize` gets the older stateful session (2025-11-25 and
//! the three before it). A client that sends `server/discover`, or puts the protocol version in each request's `_meta`,
//! gets the stateless 2026-07-28 revision, with `resultType` on every result.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::config::Config;
use super::limits::Window;
use super::link::{Hold, Link, LinkError};
use super::proto::{MAX_CLIENT, Request};
use super::rpc::{self, Incoming, Line, Out};
use super::{text, tools};

const MODERN: &str = "2026-07-28";
/// Newest first. An `initialize` for any other version is answered with the first.
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";
const UNKNOWN_CLIENT: &str = "An AI client";
const NOT_RUNNING: &str = "notchbase isn't running. Start notchbase, then try again.";
/// The most we wait for tool calls to wind down once the input has ended.
const WIND_DOWN: Duration = Duration::from_secs(2);

/// Runs a session until the input ends, which is the client's way of saying goodbye.
pub(super) fn serve(mut input: impl BufRead, out: impl Write + Send + 'static, link: Arc<dyn Link>, config: Config) {
    let server = Arc::new(Server::new(out, link, config));
    loop {
        match rpc::read_line(&mut input, rpc::MAX_LINE) {
            Line::End => break,
            Line::TooLong => {
                server.say(&rpc::error(&Value::Null, rpc::INVALID_REQUEST, "Message too long", None));
            }
            Line::Text(bytes) => server.handle(rpc::classify(&bytes)),
        }
    }
    server.wind_down();
}

struct Server {
    out: Out,
    link: Arc<dyn Link>,
    config: Config,
    /// The name the client gave in `initialize`.
    client: Mutex<Option<String>>,
    /// Running tool calls by request id, each with the flag that cancels it.
    flights: Mutex<HashMap<String, Arc<AtomicBool>>>,
    windows: Mutex<Windows>,
    open_asks: AtomicUsize,
    running: AtomicUsize,
    closing: AtomicBool,
}

struct Windows {
    notify: Window,
    progress: Window,
    done: Window,
    ask: Window,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Era {
    Modern,
    Legacy,
}

/// Which era a request is in, and who sent it when it says so.
struct Opening {
    era: Era,
    client: Option<String>,
}

impl Server {
    fn new(out: impl Write + Send + 'static, link: Arc<dyn Link>, config: Config) -> Self {
        let windows = Windows {
            notify: Window::new(config.notify),
            progress: Window::new(config.progress),
            done: Window::new(config.done),
            ask: Window::new(config.ask),
        };
        Self {
            out: Out::new(out),
            link,
            config,
            client: Mutex::new(None),
            flights: Mutex::default(),
            windows: Mutex::new(windows),
            open_asks: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            closing: AtomicBool::new(false),
        }
    }

    fn say(&self, message: &Value) {
        if !self.out.send(message) {
            // The client is gone. Stop whatever waits.
            self.cancel_all();
        }
    }

    fn handle(self: &Arc<Self>, incoming: Incoming) {
        match incoming {
            Incoming::Ignore => {}
            Incoming::Invalid { id, code, message } => self.say(&rpc::error(&id, code, message, None)),
            Incoming::Notification { method, params } => self.notification(&method, &params),
            Incoming::Request { id, method, params } => {
                let answered = catch_unwind(AssertUnwindSafe(|| self.request(&id, &method, params)));
                match answered {
                    Ok(Some(reply)) => self.say(&reply),
                    Ok(None) => {}
                    Err(_) => {
                        log("a request failed inside the server");
                        self.say(&rpc::error(&id, rpc::INTERNAL_ERROR, "Internal error", None));
                    }
                }
            }
        }
    }

    fn notification(&self, method: &str, params: &Value) {
        if method != "notifications/cancelled" {
            // initialized, roots changes and anything unknown need nothing from us.
            return;
        }
        let Some(id) = params.get("requestId").filter(|id| id.is_string() || id.is_number()) else {
            return;
        };
        if let Some(cancel) = lock(&self.flights).get(&key(id)) {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    /// The answer to a request, or None when a tool call will answer later from its own thread.
    fn request(self: &Arc<Self>, id: &Value, method: &str, params: Value) -> Option<Value> {
        if method == "initialize" {
            return Some(self.initialize(id, &params));
        }
        let opening = match opening(&params) {
            Ok(opening) => opening,
            Err(error) => return Some(rpc::error(id, error.0, error.1, error.2)),
        };
        Some(match method {
            "ping" => rpc::result(id, json!({})),
            "server/discover" => rpc::result(id, self.discover(&opening)),
            "tools/list" => rpc::result(id, self.list(&opening)),
            "tools/call" => return self.call(id, &params, &opening),
            _ => rpc::error(id, rpc::METHOD_NOT_FOUND, "Method not found", None),
        })
    }

    fn initialize(&self, id: &Value, params: &Value) -> Value {
        let Some(asked) = params.get("protocolVersion").and_then(Value::as_str) else {
            return rpc::error(id, rpc::INVALID_PARAMS, "initialize needs a protocolVersion", None);
        };
        // The client's own version when we speak it, else our newest.
        let version = LEGACY.iter().find(|known| **known == asked).unwrap_or(&LEGACY[0]);
        if let Some(name) = client_name(params.get("clientInfo")) {
            *lock(&self.client) = Some(name);
        }
        log(&format!("{} connected ({version})", self.client_label(None)));
        rpc::result(
            id,
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": server_info(),
                "instructions": tools::INSTRUCTIONS
            }),
        )
    }

    fn discover(&self, opening: &Opening) -> Value {
        let mut result = json!({
            "supportedVersions": [MODERN],
            "capabilities": { "tools": {} },
            "instructions": tools::INSTRUCTIONS,
            "ttlMs": 3_600_000,
            "cacheScope": "public"
        });
        modern(&mut result, true);
        if let Some(name) = &opening.client {
            log(&format!("{name} connected ({MODERN})"));
        }
        result
    }

    fn list(&self, opening: &Opening) -> Value {
        let mut result = json!({ "tools": tools::definitions(&self.config) });
        if opening.era == Era::Modern {
            result["ttlMs"] = json!(3_600_000);
            result["cacheScope"] = json!("public");
            modern(&mut result, true);
        }
        result
    }

    fn client_label(&self, from_request: Option<&str>) -> String {
        from_request
            .map(str::to_owned)
            .or_else(|| lock(&self.client).clone())
            .unwrap_or_else(|| UNKNOWN_CLIENT.to_owned())
    }

    fn call(self: &Arc<Self>, id: &Value, params: &Value, opening: &Opening) -> Option<Value> {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Some(rpc::error(id, rpc::INVALID_PARAMS, "tools/call needs a tool name", None));
        };
        if !tools::known(name) {
            return Some(rpc::error(id, rpc::INVALID_PARAMS, &format!("Unknown tool: {}", text::line(name, 64)), None));
        }
        let args = match params.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(args)) => args.clone(),
            Some(_) => return Some(rpc::error(id, rpc::INVALID_PARAMS, "arguments must be an object", None)),
        };
        let progress =
            params.pointer("/_meta/progressToken").filter(|token| token.is_string() || token.is_number()).cloned();
        let era = opening.era;
        let client = self.client_label(opening.client.as_deref());
        if self.running.load(Ordering::SeqCst) >= self.config.workers {
            return Some(self.finish(
                id,
                &tools::Outcome::fail("Too many tool calls at once. Try again shortly."),
                era,
            ));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flight_key = key(id);
        {
            // Checked before inserting, so a repeated id can't replace the flag that cancels the running call.
            let mut flights = lock(&self.flights);
            if flights.contains_key(&flight_key) {
                return Some(rpc::error(id, rpc::INVALID_REQUEST, "Request id is already in use", None));
            }
            flights.insert(flight_key.clone(), Arc::clone(&cancel));
        }
        self.running.fetch_add(1, Ordering::SeqCst);
        let flight = Flight { server: Arc::clone(self), key: flight_key };
        let (reply_id, name) = (id.clone(), name.to_owned());
        let spawned = thread::Builder::new().name("mcp-call".into()).spawn(move || {
            let server = Arc::clone(&flight.server);
            let call = Call { name: &name, args: &args, client: &client, cancel: &cancel, progress };
            let outcome = catch_unwind(AssertUnwindSafe(|| server.run(&call)))
                .unwrap_or_else(|_| tools::Outcome::fail("notchbase hit an internal error."));
            // A cancelled request gets no reply, and neither does a client that has gone.
            if !cancel.load(Ordering::SeqCst) && !server.closing.load(Ordering::SeqCst) {
                server.say(&server.finish(&reply_id, &outcome, era));
            }
            drop(flight);
        });
        // On failure the closure, and the flight in it, is dropped, which clears the registration.
        spawned.err().map(|_| rpc::error(id, rpc::INTERNAL_ERROR, "Couldn't start the tool call", None))
    }

    fn finish(&self, id: &Value, outcome: &tools::Outcome, era: Era) -> Value {
        let mut result = outcome.to_result();
        if era == Era::Modern {
            modern(&mut result, false);
        }
        rpc::result(id, result)
    }

    /// Runs one tool call to its outcome. Never panics out of here: the caller catches it anyway.
    fn run(&self, call: &Call) -> tools::Outcome {
        let prepared = match tools::prepare(call.name, call.args, call.client, &self.config) {
            Ok(prepared) => prepared,
            Err(message) => return tools::Outcome::fail(message),
        };
        let request = &prepared.request;
        if let Some(outcome) = self.limited(request) {
            return outcome;
        }
        let _seat = if request.holds() {
            match AskSeat::take(self) {
                Some(seat) => Some(seat),
                None => {
                    return tools::Outcome::fail(format!(
                        "{} questions are already waiting in the notch. Wait for those to be answered or to run out \
                         first.",
                        self.config.open_asks
                    ));
                }
            }
        } else {
            None
        };
        let started = Instant::now();
        let hold = Hold {
            cancel: Arc::clone(call.cancel),
            until: started + prepared.wait.map_or(self.config.accept_within, |wait| wait + self.config.ask_grace),
        };
        let mut beat = Beat::new(self, call, started, prepared.wait);
        match self.link.exchange(request, &hold, &mut || beat.tick()) {
            Ok(reply) => tools::outcome(request, &reply, prepared.wait),
            Err(LinkError::NotRunning) => tools::Outcome::fail(NOT_RUNNING),
            Err(LinkError::Lost(why)) => {
                tools::Outcome::fail(format!("Lost contact with notchbase ({why}). It may have just quit; try again."))
            }
            // Nobody reads this: a cancelled call is not answered.
            Err(LinkError::Cancelled) => tools::Outcome::fail("Cancelled."),
        }
    }

    /// The outcome to give instead of calling the app when this kind of call is coming too fast.
    fn limited(&self, request: &Request) -> Option<tools::Outcome> {
        let mut windows = lock(&self.windows);
        let (taken, what) = match request {
            Request::Notify { .. } => (windows.notify.take(Instant::now()), "notices"),
            Request::Progress { .. } => (windows.progress.take(Instant::now()), "progress updates"),
            Request::Done { .. } => (windows.done.take(Instant::now()), "done messages"),
            Request::Ask { .. } => (windows.ask.take(Instant::now()), "questions"),
        };
        let wait = taken.err()?;
        Some(match request {
            // The newest progress is the one that counts, so a dropped one is not a failure.
            Request::Progress { .. } => tools::Outcome {
                text: "Skipped: progress is updating too often. What the notch shows stays as it is.".to_owned(),
                structured: None,
                is_error: false,
            },
            _ => tools::Outcome::fail(format!(
                "Too many {what} too fast. Try again in {} seconds, and send fewer.",
                wait.as_secs() + 1
            )),
        })
    }

    fn cancel_all(&self) {
        for cancel in lock(&self.flights).values() {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    /// The input ended: cancel whatever waits, and give it a moment to let go of its connection.
    fn wind_down(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.cancel_all();
        let until = Instant::now() + WIND_DOWN;
        while self.running.load(Ordering::SeqCst) > 0 && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// One tool call as it comes in.
struct Call<'a> {
    name: &'a str,
    args: &'a Map<String, Value>,
    client: &'a str,
    cancel: &'a Arc<AtomicBool>,
    progress: Option<Value>,
}

/// A tool call in flight. Dropping it, even by a panic, takes it off the books.
struct Flight {
    server: Arc<Server>,
    key: String,
}

impl Drop for Flight {
    fn drop(&mut self) {
        lock(&self.server.flights).remove(&self.key);
        self.server.running.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A place among the questions waiting in the notch.
struct AskSeat<'a>(&'a Server);

impl<'a> AskSeat<'a> {
    fn take(server: &'a Server) -> Option<Self> {
        let taken = server.open_asks.fetch_add(1, Ordering::SeqCst);
        let seat = Self(server);
        (taken < server.config.open_asks).then_some(seat)
    }
}

impl Drop for AskSeat<'_> {
    fn drop(&mut self) {
        self.0.open_asks.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Progress notifications while an ask waits, for clients that sent a progress token. Some clients start their timeout
/// over on each one.
struct Beat<'a> {
    server: &'a Server,
    token: Option<Value>,
    cancel: &'a AtomicBool,
    started: Instant,
    last: Instant,
    wait: Duration,
    sent: f64,
}

impl<'a> Beat<'a> {
    fn new(server: &'a Server, call: &'a Call<'_>, started: Instant, wait: Option<Duration>) -> Self {
        let token = wait.and(call.progress.clone());
        Self { server, token, cancel: call.cancel, started, last: started, wait: wait.unwrap_or_default(), sent: 0.0 }
    }

    fn tick(&mut self) {
        let Some(token) = &self.token else {
            return;
        };
        let now = Instant::now();
        if now.duration_since(self.last) < self.server.config.beat_every || self.cancel.load(Ordering::SeqCst) {
            return;
        }
        self.last = now;
        let elapsed = now.duration_since(self.started);
        // The spec wants each value larger than the last.
        let progress = (elapsed.as_secs_f64() * 10.0).round() / 10.0;
        self.sent = if progress > self.sent { progress } else { self.sent + 0.1 };
        let left = self.wait.saturating_sub(elapsed).as_secs();
        self.server.say(&rpc::notification(
            "notifications/progress",
            json!({
                "progressToken": token,
                "progress": self.sent,
                "total": self.wait.as_secs_f64(),
                "message": format!("Waiting for an answer in the notch ({left}s left)")
            }),
        ));
    }
}

/// What a modern result carries on top: its type, and who answered.
fn modern(result: &mut Value, with_server: bool) {
    result["resultType"] = json!("complete");
    if with_server {
        result["_meta"] = json!({ META_SERVER: server_info() });
    }
}

fn server_info() -> Value {
    json!({ "name": "notchbase", "title": "notchbase", "version": env!("CARGO_PKG_VERSION") })
}

type Rejection = (i64, &'static str, Option<Value>);

/// Which era the request belongs to. A version we don't know is rejected the modern way, with what we do serve.
fn opening(params: &Value) -> Result<Opening, Rejection> {
    let meta = params.get("_meta");
    let client = client_name(meta.and_then(|meta| meta.get(META_CLIENT)));
    let Some(version) = meta.and_then(|meta| meta.get(META_VERSION)) else {
        return Ok(Opening { era: Era::Legacy, client });
    };
    let Some(version) = version.as_str() else {
        return Err((rpc::INVALID_PARAMS, "The protocol version must be a string", None));
    };
    if version == MODERN {
        Ok(Opening { era: Era::Modern, client })
    } else if LEGACY.contains(&version) {
        // A client that names an older version per request is served as that older version.
        Ok(Opening { era: Era::Legacy, client })
    } else {
        let supported: Vec<&str> = std::iter::once(MODERN).chain(LEGACY).collect();
        Err((
            rpc::UNSUPPORTED_VERSION,
            "Unsupported protocol version",
            Some(json!({ "supported": supported, "requested": text::line(version, 32) })),
        ))
    }
}

fn client_name(info: Option<&Value>) -> Option<String> {
    let name = text::line(info?.get("name")?.as_str()?, MAX_CLIENT);
    (!name.is_empty()).then_some(name)
}

/// Request ids are compared by their JSON, so `1` and `"1"` stay different.
fn key(id: &Value) -> String {
    id.to_string()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Diagnostics go to stderr, never to stdout, which is the protocol's.
pub(super) fn log(message: &str) {
    let _ = writeln!(std::io::stderr(), "notchbase mcp: {message}");
}
