//! What `notchbase mcp` and the running app say to each other, on the same loopback port the hooks use: one JSON line
//! each way, `{"token": ..., "mcp": {...}}` out and one reply line back. Notices, progress and done are answered at
//! once; an ask is held until it is answered, dismissed or out of time, or until the connection hangs up.
//!
//! The limits here are checked on both ends: `mcp` trims what a model sends, and the app calls [`Request::check`] on
//! whatever arrives, since the token is the only thing that vouches for the sender.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub(in crate::assistant) const MAX_CLIENT: usize = 40;
pub(in crate::assistant) const MAX_TITLE: usize = 80;
pub(in crate::assistant) const MAX_BODY: usize = 240;
pub(in crate::assistant) const MAX_ID: usize = 64;
pub(in crate::assistant) const MAX_QUESTION: usize = 280;
pub(in crate::assistant) const MAX_OPTION: usize = 60;
pub(in crate::assistant) const MIN_OPTIONS: usize = 2;
pub(in crate::assistant) const MAX_OPTIONS: usize = 4;
pub(in crate::assistant) const MAX_WAIT: Duration = Duration::from_secs(300);
/// Longest reply line the MCP side reads from the app.
pub(in crate::assistant) const MAX_REPLY: usize = 4096;

#[derive(Debug, Serialize, Deserialize)]
pub(in crate::assistant) struct McpCall {
    pub(in crate::assistant) token: String,
    pub(in crate::assistant) mcp: Request,
}

/// How a notice looks: pearl, jade, honey or garnet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::assistant) enum Tone {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::assistant) enum Status {
    #[default]
    Ok,
    Failed,
}

/// One tool call from an AI client. `client` is the name it gave when it connected, so the notch can say who is asking.
/// Every text is plain text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(in crate::assistant) enum Request {
    Notify {
        client: String,
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        tone: Tone,
    },
    /// A live activity updated in place under `id`. No fraction means indeterminate.
    Progress { client: String, id: String, label: String, fraction: Option<f64> },
    /// Ends the live activity `id` with a result.
    Done {
        client: String,
        id: String,
        title: String,
        #[serde(default)]
        detail: String,
        #[serde(default)]
        status: Status,
    },
    /// A question with 2 to 4 options, answered by picking one. `wait_ms` is how long the client waits for it.
    Ask { client: String, question: String, options: Vec<String>, wait_ms: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(in crate::assistant) enum Reply {
    /// A notice, progress or done was taken.
    Accepted,
    /// The user picked option `index`.
    Answered { index: usize },
    /// The user closed the question without answering.
    Dismissed,
    /// Nobody answered in time.
    TimedOut,
    /// The app won't show it, with a short reason for the model.
    Refused { reason: String },
}

impl Request {
    /// Whether the app may hold the connection for this request.
    pub(in crate::assistant) fn holds(&self) -> bool {
        matches!(self, Self::Ask { .. })
    }

    /// Checks every limit above. The app calls this before showing anything.
    pub(in crate::assistant) fn check(&self) -> Result<(), String> {
        match self {
            Self::Notify { client, title, body, .. } => {
                client_ok(client)?;
                line_ok(title, MAX_TITLE, "title")?;
                block_ok(body, MAX_BODY, "body")
            }
            Self::Progress { client, id, label, fraction } => {
                client_ok(client)?;
                id_ok(id)?;
                line_ok(label, MAX_TITLE, "label")?;
                match fraction {
                    Some(fraction) if !(fraction.is_finite() && (0.0..=1.0).contains(fraction)) => {
                        Err("fraction must be between 0 and 1".to_owned())
                    }
                    _ => Ok(()),
                }
            }
            Self::Done { client, id, title, detail, .. } => {
                client_ok(client)?;
                id_ok(id)?;
                line_ok(title, MAX_TITLE, "title")?;
                block_ok(detail, MAX_BODY, "detail")
            }
            Self::Ask { client, question, options, wait_ms } => {
                client_ok(client)?;
                line_ok(question, MAX_QUESTION, "question")?;
                if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&options.len()) {
                    return Err("an ask needs 2 to 4 options".to_owned());
                }
                for (at, option) in options.iter().enumerate() {
                    line_ok(option, MAX_OPTION, "option")?;
                    if options[..at].iter().any(|earlier| earlier.eq_ignore_ascii_case(option)) {
                        return Err("options must differ".to_owned());
                    }
                }
                if *wait_ms == 0 || Duration::from_millis(*wait_ms) > MAX_WAIT {
                    return Err("wait is out of range".to_owned());
                }
                Ok(())
            }
        }
    }
}

fn client_ok(client: &str) -> Result<(), String> {
    line_ok(client, MAX_CLIENT, "client")
}

fn id_ok(id: &str) -> Result<(), String> {
    let fine = !id.is_empty()
        && id.chars().count() <= MAX_ID
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '-'));
    if fine { Ok(()) } else { Err("id must be 1 to 64 letters, digits or . _ : / -".to_owned()) }
}

fn line_ok(text: &str, cap: usize, what: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        Err(format!("{what} is empty"))
    } else if text.chars().count() > cap || text.chars().any(char::is_control) {
        Err(format!("{what} is longer than {cap} characters or has control characters"))
    } else {
        Ok(())
    }
}

fn block_ok(text: &str, cap: usize, what: &str) -> Result<(), String> {
    if text.chars().count() > cap || text.chars().any(|c| c.is_control() && c != '\n') {
        Err(format!("{what} is longer than {cap} characters or has control characters"))
    } else {
        Ok(())
    }
}

/// The app's side of the channel, for whoever wires it into the server: show a notice, update or end a live activity,
/// or put a question in the notch. Nothing an answer says may ever act as a permission.
pub(in crate::assistant) trait Desk {
    fn notify(&self, client: &str, title: &str, body: &str, tone: Tone);
    fn progress(&self, client: &str, id: &str, label: &str, fraction: Option<f64>);
    fn done(&self, client: &str, id: &str, title: &str, detail: &str, status: Status);
    /// Shows the question and blocks until it is answered, dismissed or `deadline` passes. `gone` says whether the
    /// connection hung up, and then the question must leave the notch.
    fn ask(
        &self,
        client: &str,
        question: &str,
        options: &[String],
        deadline: Instant,
        gone: &dyn Fn() -> bool,
    ) -> Reply;
}

/// Checks a request and hands it to the desk. `gone` is the server's `hung_up` on the held connection.
pub(in crate::assistant) fn serve(desk: &dyn Desk, request: &Request, gone: &dyn Fn() -> bool) -> Reply {
    if let Err(reason) = request.check() {
        return Reply::Refused { reason };
    }
    match request {
        Request::Notify { client, title, body, tone } => desk.notify(client, title, body, *tone),
        Request::Progress { client, id, label, fraction } => desk.progress(client, id, label, *fraction),
        Request::Done { client, id, title, detail, status } => desk.done(client, id, title, detail, *status),
        Request::Ask { client, question, options, wait_ms } => {
            let deadline = Instant::now() + Duration::from_millis(*wait_ms);
            return desk.ask(client, question, options, deadline, gone);
        }
    }
    Reply::Accepted
}
