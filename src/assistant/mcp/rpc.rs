//! JSON-RPC 2.0 over lines: reading and sorting incoming messages, building replies, and the one place anything is
//! written to stdout. Only complete JSON-RPC messages ever go out, one per line.

use std::io::{BufRead, Read, Write};
use std::sync::Mutex;

use serde_json::{Map, Value, json};

pub(super) const PARSE_ERROR: i64 = -32700;
pub(super) const INVALID_REQUEST: i64 = -32600;
pub(super) const METHOD_NOT_FOUND: i64 = -32601;
pub(super) const INVALID_PARAMS: i64 = -32602;
pub(super) const INTERNAL_ERROR: i64 = -32603;
/// MCP 2026-07-28: the request names a protocol version the server doesn't serve.
pub(super) const UNSUPPORTED_VERSION: i64 = -32022;

/// A line longer than this is refused, so one bad client can't make us buffer without end.
pub(super) const MAX_LINE: usize = 1024 * 1024;

pub(super) enum Line {
    Text(Vec<u8>),
    TooLong,
    End,
}

/// Reads one line of at most `cap` bytes. A longer one is skipped to its end and comes back as `TooLong`.
pub(super) fn read_line(input: &mut impl BufRead, cap: usize) -> Line {
    let mut line = Vec::new();
    match input.by_ref().take(cap as u64 + 1).read_until(b'\n', &mut line) {
        Ok(0) | Err(_) => return Line::End,
        Ok(_) => {}
    }
    if line.last() == Some(&b'\n') {
        return Line::Text(line);
    }
    if line.len() <= cap {
        // The input ended in the middle of a line. Take what there is.
        return Line::Text(line);
    }
    // Too long: drop the rest of it.
    loop {
        let (done, used) = match input.fill_buf() {
            Ok([]) | Err(_) => return Line::TooLong,
            Ok(buffer) => match buffer.iter().position(|byte| *byte == b'\n') {
                Some(at) => (true, at + 1),
                None => (false, buffer.len()),
            },
        };
        input.consume(used);
        if done {
            return Line::TooLong;
        }
    }
}

pub(super) enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// A response to something we never asked, or nothing to act on.
    Ignore,
    /// Not a JSON-RPC message: answer with an error, with `id` when it had a usable one.
    Invalid {
        id: Value,
        code: i64,
        message: &'static str,
    },
}

pub(super) fn classify(line: &[u8]) -> Incoming {
    let text = String::from_utf8_lossy(line);
    let trimmed = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
    if trimmed.is_empty() {
        return Incoming::Ignore;
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
        return Incoming::Invalid { id: Value::Null, code: PARSE_ERROR, message: "Parse error" };
    };
    let Value::Object(mut message) = value else {
        let message = if value.is_array() { "Batches are not supported" } else { "Invalid request" };
        return Incoming::Invalid { id: Value::Null, code: INVALID_REQUEST, message };
    };
    let id = message.remove("id");
    let valid_id = matches!(id, Some(Value::String(_) | Value::Number(_)));
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Incoming::Invalid {
            id: if valid_id { id.unwrap_or_default() } else { Value::Null },
            code: INVALID_REQUEST,
            message: "Invalid request: jsonrpc must be \"2.0\"",
        };
    }
    let Some(method) = message.get("method").and_then(Value::as_str).map(str::to_owned) else {
        // A response from the client to a request we never sent.
        return if message.contains_key("result") || message.contains_key("error") {
            Incoming::Ignore
        } else {
            Incoming::Invalid { id: Value::Null, code: INVALID_REQUEST, message: "Invalid request: no method" }
        };
    };
    let params = message.remove("params").unwrap_or(Value::Null);
    match id {
        None => Incoming::Notification { method, params },
        Some(id) if valid_id => Incoming::Request { id, method, params },
        Some(_) => Incoming::Invalid {
            id: Value::Null,
            code: INVALID_REQUEST,
            message: "Invalid request: id must be a string or a number",
        },
    }
}

pub(super) fn result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub(super) fn error(id: &Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = Map::new();
    error.insert("code".into(), code.into());
    error.insert("message".into(), message.into());
    if let Some(data) = data {
        error.insert("data".into(), data);
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

pub(super) fn notification(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

/// Everything we say goes through here: one compact line per message under one lock, flushed at once.
pub(super) struct Out {
    sink: Mutex<Box<dyn Write + Send>>,
}

impl Out {
    pub(super) fn new(sink: impl Write + Send + 'static) -> Self {
        Self { sink: Mutex::new(Box::new(sink)) }
    }

    /// False once the other end is gone.
    pub(super) fn send(&self, message: &Value) -> bool {
        // serde_json writes compactly and escapes line breaks inside strings, so this is one line.
        let Ok(mut line) = serde_json::to_vec(message) else {
            return false;
        };
        line.push(b'\n');
        let mut sink = self.sink.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        sink.write_all(&line).and_then(|()| sink.flush()).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn lines(input: &[u8], cap: usize) -> Vec<String> {
        let mut input = Cursor::new(input.to_vec());
        let mut seen = Vec::new();
        loop {
            match read_line(&mut input, cap) {
                Line::Text(text) => seen.push(String::from_utf8_lossy(&text).into_owned()),
                Line::TooLong => seen.push("<too long>".into()),
                Line::End => return seen,
            }
        }
    }

    #[test]
    fn lines_split_and_long_ones_are_skipped() {
        assert_eq!(lines(b"a\nbb\n", 8), ["a\n", "bb\n"]);
        assert_eq!(lines(b"a\nbbbbbbbbbbbb\nc\n", 4), ["a\n", "<too long>", "c\n"]);
        assert_eq!(lines(b"tail", 8), ["tail"]);
        assert_eq!(lines(b"bbbbbbbbbbbb", 4), ["<too long>"]);
        assert_eq!(lines(b"", 4), Vec::<String>::new());
    }

    #[test]
    fn sorts_requests_notifications_and_junk() {
        assert!(matches!(
            classify(br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
            Incoming::Request { id, method, .. } if id == json!(1) && method == "ping"
        ));
        assert!(matches!(
            classify(br#"{"jsonrpc":"2.0","id":"a","method":"x","params":{"k":1}}"#),
            Incoming::Request { id, params, .. } if id == json!("a") && params == json!({"k":1})
        ));
        assert!(matches!(
            classify(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Incoming::Notification { method, .. } if method == "notifications/initialized"
        ));
        assert!(matches!(classify(br#"{"jsonrpc":"2.0","id":1,"result":{}}"#), Incoming::Ignore));
        assert!(matches!(classify(b"   \r\n"), Incoming::Ignore));
        assert!(matches!(classify(b"{nope"), Incoming::Invalid { code: PARSE_ERROR, .. }));
        assert!(matches!(classify(b"[]"), Incoming::Invalid { code: INVALID_REQUEST, .. }));
        assert!(matches!(classify(b"42"), Incoming::Invalid { code: INVALID_REQUEST, .. }));
        assert!(
            matches!(classify(br#"{"jsonrpc":"1.0","id":3,"method":"x"}"#), Incoming::Invalid { code: INVALID_REQUEST, id, .. } if id == json!(3))
        );
        assert!(matches!(classify(br#"{"id":3,"method":"x"}"#), Incoming::Invalid { code: INVALID_REQUEST, .. }));
        assert!(matches!(classify(br#"{"jsonrpc":"2.0","id":3}"#), Incoming::Invalid { code: INVALID_REQUEST, .. }));
        assert!(matches!(
            classify(br#"{"jsonrpc":"2.0","id":null,"method":"x"}"#),
            Incoming::Invalid { id: Value::Null, .. }
        ));
        assert!(matches!(classify(br#"{"jsonrpc":"2.0","id":{},"method":"x"}"#), Incoming::Invalid { .. }));
        assert!(matches!(classify(&[0xff, 0xfe, b'\n']), Incoming::Invalid { code: PARSE_ERROR, .. }));
    }

    #[test]
    fn replies_are_one_compact_line() {
        let out = Out::new(Vec::new());
        assert!(out.send(&result(&json!(1), json!({ "text": "a\nb" }))));
        let line = serde_json::to_string(&error(&json!("x"), METHOD_NOT_FOUND, "nope", Some(json!({"k": 1})))).unwrap();
        assert!(!line.contains('\n'));
        assert!(line.contains(r#""code":-32601"#));
    }
}
