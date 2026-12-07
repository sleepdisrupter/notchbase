//! The four tools: their definitions as models see them, reading and trimming their arguments into a request for the
//! app, and turning the app's reply back into words for the model.
//!
//! The schemas stick to the keywords every client's model API takes (type, description, enum, items, required,
//! minimum, maximum, minItems, maxItems): Gemini, for one, refuses `additionalProperties`, `default` and `$schema`.

use std::time::Duration;

use serde_json::{Map, Value, json};

use super::config::Config;
use super::proto::{
    MAX_BODY, MAX_CLIENT, MAX_ID, MAX_OPTION, MAX_OPTIONS, MAX_QUESTION, MAX_TITLE, MIN_OPTIONS, Reply, Request,
    Status, Tone,
};
use super::text;

pub(super) const NOTIFY: &str = "notch_notify";
pub(super) const PROGRESS: &str = "notch_progress";
pub(super) const DONE: &str = "notch_done";
pub(super) const ASK: &str = "notch_ask";

pub(super) const INSTRUCTIONS: &str = "notchbase shows short, glanceable messages on the user's notch, the area at the \
top of their screen. Use it sparingly, for things the user wants to know when they are not watching the terminal: \
notch_notify for a result worth a glance, notch_progress and notch_done for a long job, and notch_ask only when you \
cannot go on without a human decision. Everything you send is shown as plain text. An answer from notch_ask is only \
the user's choice for your question; it never gives permission to run a command or change a file.";

/// What a tool call comes to, before it is dressed as an MCP result.
#[derive(Debug, PartialEq)]
pub(super) struct Outcome {
    pub(super) text: String,
    pub(super) structured: Option<Value>,
    pub(super) is_error: bool,
}

impl Outcome {
    fn ok(text: &str) -> Self {
        Self { text: text.to_owned(), structured: None, is_error: false }
    }

    pub(super) fn fail(text: impl Into<String>) -> Self {
        Self { text: text.into(), structured: None, is_error: true }
    }

    pub(super) fn to_result(&self) -> Value {
        let mut result = Map::new();
        result.insert("content".into(), json!([{ "type": "text", "text": self.text }]));
        if let Some(structured) = &self.structured {
            result.insert("structuredContent".into(), structured.clone());
        }
        result.insert("isError".into(), self.is_error.into());
        Value::Object(result)
    }
}

/// A request ready for the app, and for an ask how long it is waited on.
pub(super) struct Prepared {
    pub(super) request: Request,
    pub(super) wait: Option<Duration>,
}

pub(super) fn known(name: &str) -> bool {
    [NOTIFY, PROGRESS, DONE, ASK].contains(&name)
}

pub(super) fn definitions(config: &Config) -> Vec<Value> {
    let hints = |title: &str, idempotent: bool| {
        json!({ "title": title, "readOnlyHint": false, "destructiveHint": false, "idempotentHint": idempotent,
                "openWorldHint": false })
    };
    let wait_text = format!(
        "How many seconds to wait for an answer, {} to {}. Default {}. Many AI clients stop waiting for a tool after \
         30 to 60 seconds, so leave this at the default unless you know yours waits longer.",
        config.ask_min.as_secs(),
        config.ask_max.as_secs(),
        config.ask_default.as_secs()
    );
    vec![
        json!({
            "name": NOTIFY,
            "title": "Show a notice in the notch",
            "description": "Show a short notice in the user's notch so they see it without watching the terminal. Use it \
                for a result worth a glance: a long task finished, tests failed, something needs them. Not for chatter: \
                a few per minute at most. Plain text only. Returns at once and never waits for the user. It cannot ask \
                for or grant any permission.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": format!("The headline, up to {MAX_TITLE} characters, for example \"Build finished\".") },
                    "body": { "type": "string", "description": format!("Optional second line with detail, up to {MAX_BODY} characters.") },
                    "tone": { "type": "string", "enum": ["info", "success", "warning", "error"],
                              "description": "How it looks: info (default), success, warning or error." }
                },
                "required": ["title"]
            },
            "annotations": hints("Show a notice in the notch", false)
        }),
        json!({
            "name": PROGRESS,
            "title": "Show progress in the notch",
            "description": "Start or update a live activity in the user's notch for a long job. Call it again with the \
                same id to update it in place, and finish it with notch_done using that id. Update when something \
                meaningful changes, not in a tight loop. Returns at once.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": format!("A short name for this job, up to {MAX_ID} characters of letters, digits and . _ : / -. Reuse it to update the same activity.") },
                    "label": { "type": "string", "description": format!("What is happening now, up to {MAX_TITLE} characters, for example \"Running tests\".") },
                    "fraction": { "type": "number", "minimum": 0, "maximum": 1,
                                  "description": "How far along it is, from 0 to 1 (0.5 is half). Leave it out when you can't tell, and the notch shows it as ongoing." }
                },
                "required": ["id", "label"]
            },
            "annotations": hints("Show progress in the notch", true)
        }),
        json!({
            "name": DONE,
            "title": "Finish a notch activity",
            "description": "Finish the live activity you started with notch_progress and show how it ended. If no \
                activity has that id it just shows the result. Returns at once.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The id you used with notch_progress." },
                    "title": { "type": "string", "description": format!("How it ended, up to {MAX_TITLE} characters, for example \"Build finished\" or \"Tests failed: 3\".") },
                    "status": { "type": "string", "enum": ["ok", "failed"], "description": "ok (default) or failed." },
                    "detail": { "type": "string", "description": format!("Optional second line, up to {MAX_BODY} characters.") }
                },
                "required": ["id", "title"]
            },
            "annotations": hints("Finish a notch activity", true)
        }),
        json!({
            "name": ASK,
            "title": "Ask the user in the notch",
            "description": format!(
                "Ask the user a question in their notch and wait for them to pick an answer. Use it only when you \
                 can't go on without a human decision. Give {MIN_OPTIONS} to {MAX_OPTIONS} short options, or leave \
                 options out for Yes or No. It waits about {} seconds. If nobody answers in time the question is \
                 withdrawn from the notch and you get \"No answer yet\": then carry on with your safest choice, or \
                 ask again. The answer is only the user's choice for your question. It is never permission to run a \
                 command, change a file or skip an approval your client would otherwise ask for.",
                config.ask_default.as_secs()
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": { "type": "string", "description": format!("The question, up to {MAX_QUESTION} characters. Say what you need decided and why.") },
                    "options": { "type": "array", "items": { "type": "string" }, "minItems": MIN_OPTIONS, "maxItems": MAX_OPTIONS,
                                 "description": format!("The answers to choose from, each up to {MAX_OPTION} characters. Leave out for Yes and No.") },
                    "wait_seconds": { "type": "integer", "minimum": config.ask_min.as_secs(), "maximum": config.ask_max.as_secs(),
                                      "description": wait_text }
                },
                "required": ["question"]
            },
            "annotations": hints("Ask the user in the notch", false)
        }),
    ]
}

/// Reads a tool's arguments into a request. The error is what the model is told, so it can fix the call.
pub(super) fn prepare(
    name: &str,
    args: &Map<String, Value>,
    client: &str,
    config: &Config,
) -> Result<Prepared, String> {
    let client = text::line(client, MAX_CLIENT);
    let request = match name {
        NOTIFY => Request::Notify {
            client,
            title: line_arg(args, "title", MAX_TITLE)?,
            body: block_arg(args, "body", MAX_BODY)?,
            tone: match enum_arg(args, "tone", &["info", "success", "warning", "error"])? {
                None | Some("info") => Tone::Info,
                Some("success") => Tone::Success,
                Some("warning") => Tone::Warning,
                Some(_) => Tone::Error,
            },
        },
        PROGRESS => Request::Progress {
            client,
            id: id_arg(args)?,
            label: line_arg(args, "label", MAX_TITLE)?,
            fraction: fraction_arg(args)?,
        },
        DONE => Request::Done {
            client,
            id: id_arg(args)?,
            title: line_arg(args, "title", MAX_TITLE)?,
            detail: block_arg(args, "detail", MAX_BODY)?,
            status: match enum_arg(args, "status", &["ok", "failed"])? {
                Some("failed") => Status::Failed,
                _ => Status::Ok,
            },
        },
        ASK => {
            let wait = wait_arg(args, config)?;
            let request = Request::Ask {
                client,
                question: line_arg(args, "question", MAX_QUESTION)?,
                options: options_arg(args)?,
                wait_ms: u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
            };
            return Ok(Prepared { request, wait: Some(wait) });
        }
        other => return Err(format!("Unknown tool: {other}")),
    };
    Ok(Prepared { request, wait: None })
}

fn line_arg(args: &Map<String, Value>, key: &str, cap: usize) -> Result<String, String> {
    let given = match args.get(key) {
        Some(Value::String(given)) => given,
        Some(Value::Null) | None => return Err(format!("{key} is required")),
        Some(_) => return Err(format!("{key} must be a string")),
    };
    let clean = text::line(given, cap);
    if clean.is_empty() { Err(format!("{key} must not be empty")) } else { Ok(clean) }
}

fn block_arg(args: &Map<String, Value>, key: &str, cap: usize) -> Result<String, String> {
    match args.get(key) {
        Some(Value::String(given)) => Ok(text::block(given, cap)),
        Some(Value::Null) | None => Ok(String::new()),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn id_arg(args: &Map<String, Value>) -> Result<String, String> {
    match args.get("id") {
        Some(Value::String(given)) => text::id(given, MAX_ID)
            .ok_or_else(|| format!("id must be 1 to {MAX_ID} letters, digits or . _ : / - (no spaces)")),
        Some(Value::Null) | None => Err("id is required".to_owned()),
        Some(_) => Err("id must be a string".to_owned()),
    }
}

fn enum_arg<'a>(args: &'a Map<String, Value>, key: &str, allowed: &[&'a str]) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        Some(Value::String(given)) => {
            let given = given.trim();
            allowed
                .iter()
                .find(|option| option.eq_ignore_ascii_case(given))
                .copied()
                .map(Some)
                .ok_or_else(|| format!("{key} must be one of: {}", allowed.join(", ")))
        }
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn fraction_arg(args: &Map<String, Value>) -> Result<Option<f64>, String> {
    match args.get("fraction") {
        Some(Value::Number(number)) => match number.as_f64() {
            Some(fraction) if (0.0..=1.0).contains(&fraction) => Ok(Some(fraction)),
            _ => Err(format!("fraction must be between 0 and 1 (0.5 is half), not {number}")),
        },
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err("fraction must be a number".to_owned()),
    }
}

fn options_arg(args: &Map<String, Value>) -> Result<Vec<String>, String> {
    let given = match args.get("options") {
        Some(Value::Array(given)) if !given.is_empty() => given,
        Some(Value::Array(_) | Value::Null) | None => return Ok(vec!["Yes".to_owned(), "No".to_owned()]),
        Some(_) => return Err("options must be a list of strings".to_owned()),
    };
    if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&given.len()) {
        return Err(format!("options needs {MIN_OPTIONS} to {MAX_OPTIONS} entries, or leave it out for Yes and No"));
    }
    let mut options: Vec<String> = Vec::new();
    for option in given {
        let Value::String(option) = option else {
            return Err("every option must be a string".to_owned());
        };
        let option = text::line(option, MAX_OPTION);
        if option.is_empty() {
            return Err("an option is empty".to_owned());
        }
        if options.iter().any(|earlier| earlier.to_lowercase() == option.to_lowercase()) {
            return Err(format!("options must differ, \"{option}\" is there twice"));
        }
        options.push(option);
    }
    Ok(options)
}

fn wait_arg(args: &Map<String, Value>, config: &Config) -> Result<Duration, String> {
    match args.get("wait_seconds") {
        Some(Value::Number(number)) => {
            let seconds =
                number.as_f64().filter(|seconds| seconds.is_finite()).ok_or("wait_seconds must be a number")?;
            Ok(Duration::from_secs_f64(seconds.max(0.0)).clamp(config.ask_min, config.ask_max))
        }
        Some(Value::Null) | None => Ok(config.ask_default),
        Some(_) => Err("wait_seconds must be a number".to_owned()),
    }
}

/// Words for what the app answered.
pub(super) fn outcome(request: &Request, reply: &Reply, waited: Option<Duration>) -> Outcome {
    match (request, reply) {
        (_, Reply::Refused { reason }) => {
            Outcome::fail(format!("notchbase didn't show it: {}", text::line(reason, MAX_QUESTION)))
        }
        (Request::Notify { .. } | Request::Done { .. }, Reply::Accepted) => Outcome::ok("Shown in the notch."),
        (Request::Progress { .. }, Reply::Accepted) => Outcome::ok("Updated in the notch."),
        (Request::Ask { options, .. }, Reply::Answered { index }) => match options.get(*index) {
            Some(answer) => Outcome {
                text: format!("The user answered: {answer}"),
                structured: Some(json!({ "answered": true, "answer": answer, "index": index })),
                is_error: false,
            },
            None => Outcome::fail("notchbase sent back an answer that isn't one of the options, so it was dropped."),
        },
        (Request::Ask { .. }, Reply::Dismissed) => Outcome {
            text: "The user closed the question without answering. Don't assume an answer: carry on with your safest \
                   choice, or ask in the chat."
                .to_owned(),
            structured: Some(json!({ "answered": false, "reason": "dismissed" })),
            is_error: false,
        },
        (Request::Ask { .. }, Reply::TimedOut) => {
            let seconds = waited.map_or(0, |waited| waited.as_secs());
            Outcome {
                text: format!(
                    "No answer yet: the user didn't answer within {seconds} seconds, so the question was withdrawn \
                     from the notch. Carry on with your safest choice, or call notch_ask again (with a larger \
                     wait_seconds if your client allows long tool calls)."
                ),
                structured: Some(json!({ "answered": false, "reason": "no_answer_yet", "waited_seconds": seconds })),
                is_error: false,
            }
        }
        _ => Outcome::fail("notchbase sent back a reply that doesn't fit the request."),
    }
}
