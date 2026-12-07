//! Bad input never panics, never goes unanswered where an answer is due, and never leaks onto stdout.

use serde_json::json;

use super::*;
use crate::assistant::mcp::rpc::MAX_LINE;

#[test]
fn garbage_lines_get_json_rpc_errors_and_the_session_carries_on() {
    let mut session = Session::start(Script::Accept);
    let cases: [(&[u8], i64); 9] = [
        (b"this is not json\n", -32700),
        (b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\n", -32700),
        (b"[]\n", -32600),
        (b"[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}]\n", -32600),
        (b"42\n", -32600),
        (b"\"ping\"\n", -32600),
        (b"{\"jsonrpc\":\"2.0\"}\n", -32600),
        (b"{\"id\":1,\"method\":\"ping\"}\n", -32600),
        (b"\xff\xfe\xfd\n", -32700),
    ];
    for (line, code) in cases {
        session.send_raw(line);
        let reply = session.read();
        assert_eq!(reply["error"]["code"], code, "for {:?}: {reply}", String::from_utf8_lossy(line));
        assert!(reply["error"]["message"].is_string());
        assert!(reply["id"].is_null() || reply["id"] == 1, "{reply}");
    }
    // Blank lines, CRLF line ends and a byte order mark are fine.
    session.send_raw(b"\n\r\n   \n");
    session.send_raw(b"\xef\xbb\xbf{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"ping\"}\r\n");
    assert_eq!(session.read()["id"], 5);
    assert_eq!(session.ask(6, "ping", json!({}))["result"], json!({}));
    session.finish();
}

#[test]
fn an_id_that_isnt_a_string_or_number_is_an_invalid_request() {
    let mut session = Session::start(Script::Accept);
    for id in [json!(null), json!({}), json!([1]), json!(true)] {
        session.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }));
        let reply = session.read();
        assert_eq!(reply["error"]["code"], -32600, "{reply}");
        assert!(reply["id"].is_null());
    }
    session.finish();
}

#[test]
fn an_oversized_line_is_refused_and_skipped() {
    let mut session = Session::start(Script::Accept);
    let mut huge = vec![b'x'; MAX_LINE + 10];
    huge.push(b'\n');
    session.send_raw(&huge);
    let reply = session.read();
    assert_eq!(reply["error"]["code"], -32600);
    assert!(reply["error"]["message"].as_str().unwrap().contains("too long"));
    assert_eq!(session.ask(1, "ping", json!({}))["result"], json!({}));
    // A line that is just under the cap is still read (and is junk).
    let mut big = vec![b'y'; MAX_LINE - 10];
    big.push(b'\n');
    session.send_raw(&big);
    assert_eq!(session.read()["error"]["code"], -32700);
    session.finish();
}

#[test]
fn a_line_with_no_end_is_read_when_the_input_closes() {
    let session = Session::start(Script::Accept);
    session.send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}");
    let messages = session.finish();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert_eq!(messages[0]["result"], json!({}));
}

#[test]
fn deeply_nested_or_huge_arguments_are_handled() {
    let mut session = connected(Script::Accept, "c");
    let mut deep = json!(1);
    for _ in 0..100 {
        deep = json!([deep]);
    }
    let reply = session.call(1, "notch_notify", json!({ "title": "t", "body": deep }));
    assert!(is_error(&reply));
    let reply = session.call(2, "notch_notify", json!({ "title": "t".repeat(500_000), "unknown": { "a": 1 } }));
    assert!(!is_error(&reply), "extra keys are ignored and long text is cut: {reply}");
    let Some(Request::Notify { title, .. }) = session.stub.requests().last().cloned() else { panic!() };
    assert_eq!(title.chars().count(), 80);
    session.finish();
}

#[test]
fn a_request_that_panics_inside_the_server_is_an_internal_error() {
    struct Boom;
    impl Link for Boom {
        fn exchange(&self, _: &Request, _: &Hold, _: &mut dyn FnMut()) -> Result<Reply, LinkError> {
            panic!("boom");
        }
    }
    let mut session = Session::over(Arc::new(Boom), Stub::new(Script::Accept), quick());
    let reply = session.call(1, "notch_notify", json!({ "title": "t" }));
    assert!(is_error(&reply), "{reply}");
    assert_eq!(session.ask(2, "ping", json!({}))["result"], json!({}));
    // The seat and the registration were given back.
    let reply = session.call(3, "notch_notify", json!({ "title": "t" }));
    assert!(is_error(&reply));
    session.finish();
}

#[test]
fn stdout_carries_json_rpc_and_nothing_else_across_a_whole_session() {
    let mut session = Session::start(Script::Answer(1));
    // Both eras, every tool, errors, a cancel and junk, in one go.
    session.send_raw(b"junk\n");
    assert_eq!(session.read()["error"]["code"], -32700);
    session.ask(1, "initialize", json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": "x" } }));
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    session.ask(2, "tools/list", json!({}));
    session.ask(3, "server/discover", json!({ "_meta": modern_meta() }));
    session.call(4, "notch_notify", json!({ "title": "a" }));
    session.call(5, "notch_progress", json!({ "id": "a", "label": "l", "fraction": 0.1 }));
    session.call(6, "notch_done", json!({ "id": "a", "title": "t" }));
    session.call(7, "notch_ask", json!({ "question": "q", "options": ["a", "b"] }));
    session.call(8, "notch_ask", json!({ "question": "q", "options": ["a"] }));
    session.ask(9, "nope", json!({}));
    session.call(10, "nope", json!({}));
    session.send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":11,\"method\":\n");
    session.read();
    let messages = session.finish();
    assert!(messages.len() >= 11, "{}", messages.len());
    assert!(messages.iter().all(|message| message["jsonrpc"] == "2.0"));
}

#[test]
fn text_with_line_breaks_stays_on_one_line_of_stdout() {
    let mut session = connected(Script::Dismiss, "c");
    session.call(1, "notch_notify", json!({ "title": "a\nb\r\nc", "body": "x\ny" }));
    // The question text goes to the app, and what it gets back goes out escaped.
    let reply = session.call(2, "notch_ask", json!({ "question": "line one\nline two", "options": ["a\nb", "c"] }));
    assert!(!is_error(&reply));
    let messages = session.finish();
    assert_eq!(messages.len(), 3);
}
