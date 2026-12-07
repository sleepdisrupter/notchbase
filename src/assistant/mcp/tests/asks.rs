//! `notch_ask`: answered, dismissed, refused, timed out, cancelled and cut off, plus the options and waits it takes.

use std::sync::atomic::Ordering;

use serde_json::json;

use super::*;
use crate::assistant::mcp::proto::{MAX_OPTION, MAX_QUESTION};

fn only_ask(session: &Session) -> (String, Vec<String>, u64) {
    let seen = session.stub.requests();
    assert_eq!(seen.len(), 1, "{seen:?}");
    match &seen[0] {
        Request::Ask { question, options, wait_ms, .. } => (question.clone(), options.clone(), *wait_ms),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_answer_comes_back_as_the_option_chosen() {
    let mut session = connected(Script::Answer(1), "gemini-cli-mcp-client");
    let reply =
        session.call(1, "notch_ask", json!({ "question": "Which branch?", "options": ["main", "release", "dev"] }));
    assert!(!is_error(&reply), "{reply}");
    assert_eq!(text_of(&reply), "The user answered: release");
    assert_eq!(reply["result"]["structuredContent"], json!({ "answered": true, "answer": "release", "index": 1 }));
    let (question, options, _) = only_ask(&session);
    assert_eq!((question.as_str(), options), ("Which branch?", vec!["main".into(), "release".into(), "dev".into()]));
    let Request::Ask { client, .. } = &session.stub.requests()[0] else { panic!() };
    assert_eq!(client, "gemini-cli-mcp-client");
    session.finish();
}

#[test]
fn without_options_it_is_yes_or_no() {
    for (pick, word) in [(0, "Yes"), (1, "No")] {
        let mut session = connected(Script::Answer(pick), "c");
        let reply = session.call(1, "notch_ask", json!({ "question": "Deploy?" }));
        assert_eq!(text_of(&reply), format!("The user answered: {word}"));
        assert_eq!(only_ask(&session).1, ["Yes", "No"]);
        session.finish();
    }
    let mut session = connected(Script::Answer(0), "c");
    session.call(1, "notch_ask", json!({ "question": "Deploy?", "options": [] }));
    assert_eq!(only_ask(&session).1, ["Yes", "No"]);
    session.finish();
}

#[test]
fn options_and_question_are_cleaned_and_checked() {
    let mut session = connected(Script::Answer(0), "c");
    session.call(
        1,
        "notch_ask",
        json!({ "question": format!("Q\n\u{202E}{}", "q".repeat(400)), "options": ["  A\nB  ", "o".repeat(100)] }),
    );
    let (question, options, _) = only_ask(&session);
    assert_eq!(question.chars().count(), MAX_QUESTION);
    assert!(question.starts_with("Q q") && !question.contains('\u{202E}'));
    assert_eq!(options[0], "A B");
    assert_eq!(options[1].chars().count(), MAX_OPTION);
    session.finish();

    let mut session = connected(Script::Answer(0), "c");
    for (id, (arguments, expect)) in [
        (json!({ "question": "q", "options": ["only"] }), "2 to 4"),
        (json!({ "question": "q", "options": ["a", "b", "c", "d", "e"] }), "2 to 4"),
        (json!({ "question": "q", "options": ["a", "A"] }), "must differ"),
        (json!({ "question": "q", "options": ["a", " "] }), "empty"),
        (json!({ "question": "q", "options": ["a", 3] }), "must be a string"),
        (json!({ "question": "q", "options": "yes,no" }), "list of strings"),
        (json!({ "options": ["a", "b"] }), "question is required"),
        (json!({ "question": " " }), "must not be empty"),
        (json!({ "question": "q", "wait_seconds": "soon" }), "wait_seconds must be a number"),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = session.call(id as i64, "notch_ask", arguments);
        assert!(is_error(&reply), "{reply}");
        assert!(text_of(&reply).contains(expect), "wanted {expect}: {}", text_of(&reply));
    }
    assert!(session.stub.requests().is_empty(), "a bad ask must not reach the app");
    session.finish();
}

#[test]
fn it_waits_a_short_time_unless_told_otherwise() {
    let stub = Stub::new(Script::Answer(0));
    let mut session = Session::with(Arc::clone(&stub), Config::standard());
    session.call(1, "notch_ask", json!({ "question": "q" }));
    session.call(2, "notch_ask", json!({ "question": "q", "wait_seconds": 60 }));
    session.call(3, "notch_ask", json!({ "question": "q", "wait_seconds": 99999 }));
    session.call(4, "notch_ask", json!({ "question": "q", "wait_seconds": 1 }));
    session.call(5, "notch_ask", json!({ "question": "q", "wait_seconds": -5 }));
    session.call(6, "notch_ask", json!({ "question": "q", "wait_seconds": 12.5 }));
    let waits: Vec<u64> = stub
        .requests()
        .iter()
        .map(|request| match request {
            Request::Ask { wait_ms, .. } => *wait_ms,
            other => panic!("{other:?}"),
        })
        .collect();
    // 25 s by default, less than the 30 s Copilot allows; capped at 5 minutes; never below 5 s.
    assert_eq!(waits, [25_000, 60_000, 300_000, 5_000, 5_000, 12_500]);
    session.finish();
}

#[test]
fn the_tool_text_tells_the_model_about_the_wait() {
    let mut session = Session::with(Stub::new(Script::Accept), Config::standard());
    let reply = session.ask(1, "tools/list", json!({}));
    let ask = &reply["result"]["tools"][3];
    assert!(ask["description"].as_str().unwrap().contains("25 seconds"));
    assert!(ask["description"].as_str().unwrap().contains("never permission"));
    assert!(ask["inputSchema"]["properties"]["wait_seconds"]["description"].as_str().unwrap().contains("30 to 60"));
    assert_eq!(ask["inputSchema"]["properties"]["wait_seconds"]["maximum"], 300);
    assert_eq!(ask["inputSchema"]["properties"]["wait_seconds"]["minimum"], 5);
    session.finish();
}

#[test]
fn no_answer_in_time_is_a_clear_result_not_an_error() {
    let mut session = connected(Script::Hold, "c");
    let started = Instant::now();
    let reply = session.call(1, "notch_ask", json!({ "question": "Ship it?" }));
    assert!(started.elapsed() >= Duration::from_millis(250), "returned after {:?}", started.elapsed());
    assert!(!is_error(&reply), "{reply}");
    assert!(text_of(&reply).starts_with("No answer yet"), "{}", text_of(&reply));
    assert!(text_of(&reply).contains("ask again") || text_of(&reply).contains("notch_ask again"));
    assert_eq!(reply["result"]["structuredContent"]["answered"], false);
    assert_eq!(reply["result"]["structuredContent"]["reason"], "no_answer_yet");
    assert!(!session.stub.cancelled.load(Ordering::SeqCst), "running out of time isn't a cancel");
    session.finish();
}

#[test]
fn the_app_reporting_a_timeout_reads_the_same() {
    let mut session = connected(Script::TimedOut, "c");
    let reply = session.call(1, "notch_ask", json!({ "question": "q" }));
    assert!(text_of(&reply).starts_with("No answer yet") && !is_error(&reply));
    session.finish();
}

#[test]
fn closing_the_question_is_not_an_answer() {
    let mut session = connected(Script::Dismiss, "c");
    let reply = session.call(1, "notch_ask", json!({ "question": "q" }));
    assert!(!is_error(&reply));
    assert!(text_of(&reply).contains("without answering"));
    assert_eq!(reply["result"]["structuredContent"], json!({ "answered": false, "reason": "dismissed" }));
    session.finish();
}

#[test]
fn an_answer_outside_the_options_is_dropped() {
    let mut session = connected(Script::Answer(7), "c");
    let reply = session.call(1, "notch_ask", json!({ "question": "q" }));
    assert!(is_error(&reply), "{reply}");
    assert!(reply["result"].get("structuredContent").is_none());
    session.finish();
}

#[test]
fn a_refused_question_says_why() {
    let mut session = connected(Script::Refuse("another question is already open"), "c");
    let reply = session.call(1, "notch_ask", json!({ "question": "q" }));
    assert!(is_error(&reply));
    assert!(text_of(&reply).contains("another question is already open"));
    session.finish();
}

#[test]
fn cancelling_withdraws_the_question_and_sends_no_answer() {
    let mut session = connected(Script::Hold, "c");
    session.send(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q", "wait_seconds": 2 } } }));
    session.stub.wait_for(1);
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 5, "reason": "User requested cancellation" } }));
    // The reading goes on: a ping is answered, and nothing for 5 comes first.
    let pong = session.ask(6, "ping", json!({}));
    assert_eq!(pong["id"], 6);
    let until = Instant::now() + PATIENCE;
    while !session.stub.cancelled.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the exchange was never told to stop");
        thread::sleep(Duration::from_millis(5));
    }
    session.quiet();
    let messages = session.finish();
    assert!(messages.iter().all(|message| message["id"] != json!(5)), "answered a cancelled request: {messages:?}");
}

#[test]
fn a_cancel_matches_the_id_exactly() {
    let mut session = connected(Script::AnswerAfter(Duration::from_millis(400), 0), "c");
    session.send(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q" } } }));
    session.stub.wait_for(1);
    // The string "5" is another request, and 6 is none.
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": "5" } }));
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 6 } }));
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": {} }));
    session
        .send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": { "x": 1 } } }));
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled" }));
    let reply = session.read();
    assert_eq!(reply["id"], 5);
    assert_eq!(text_of(&reply), "The user answered: Yes");
    assert!(!session.stub.cancelled.load(Ordering::SeqCst));
    session.finish();
}

#[test]
fn a_cancel_that_comes_too_late_changes_nothing() {
    let mut session = connected(Script::Answer(0), "c");
    let reply = session.call(5, "notch_ask", json!({ "question": "q" }));
    assert!(!is_error(&reply));
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 5 } }));
    session.quiet();
    assert_eq!(session.ask(6, "ping", json!({}))["id"], 6);
    session.finish();
}

#[test]
fn the_end_of_the_input_withdraws_a_waiting_question_promptly() {
    let stub = Stub::new(Script::Hold);
    let session = Session::with(
        Arc::clone(&stub),
        Config { ask_default: Duration::from_secs(30), ask_max: Duration::from_secs(60), ..quick() },
    );
    session.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q" } } }));
    stub.wait_for(1);
    let started = Instant::now();
    let messages = session.finish();
    assert!(started.elapsed() < Duration::from_secs(1), "took {:?} to stop", started.elapsed());
    assert!(stub.cancelled.load(Ordering::SeqCst));
    assert!(messages.is_empty(), "{messages:?}");
}

#[test]
fn progress_notifications_keep_a_waiting_call_alive_when_the_client_asks_for_them() {
    let mut session = connected(Script::AnswerAfter(Duration::from_millis(250), 0), "c");
    session.send(&json!({
        "jsonrpc": "2.0", "id": 9, "method": "tools/call",
        "params": { "name": "notch_ask", "arguments": { "question": "q" }, "_meta": { "progressToken": "tok-1" } }
    }));
    let mut beats = Vec::new();
    let reply = loop {
        let message = session.read();
        if message["method"] == "notifications/progress" {
            beats.push(message);
        } else {
            break message;
        }
    };
    assert_eq!(reply["id"], 9);
    assert!(beats.len() >= 3, "only {} progress notifications in 250 ms", beats.len());
    let mut last = -1.0;
    for beat in &beats {
        assert_eq!(beat["params"]["progressToken"], "tok-1");
        let progress = beat["params"]["progress"].as_f64().unwrap();
        assert!(progress > last, "progress must go up: {last} then {progress}");
        last = progress;
        assert!(beat["params"]["message"].as_str().unwrap().contains("notch"));
        assert_eq!(beat["params"]["total"], 0.3);
    }
    // Nothing after the result.
    session.quiet();
    session.finish();
}

#[test]
fn a_numeric_progress_token_is_echoed_as_a_number() {
    let mut session = connected(Script::AnswerAfter(Duration::from_millis(120), 0), "c");
    session.send(&json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q" }, "_meta": { "progressToken": 42 } } }));
    let first = session.read();
    assert_eq!(first["method"], "notifications/progress");
    assert_eq!(first["params"]["progressToken"], 42);
    session.finish();
}

#[test]
fn no_token_no_progress() {
    let mut session = connected(Script::AnswerAfter(Duration::from_millis(200), 0), "c");
    session.send(&json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q" } } }));
    assert_eq!(session.read()["id"], 9, "the first thing said must be the answer");
    // A token on something that doesn't wait gets no progress either.
    session.send(&json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": { "name": "notch_notify", "arguments": { "title": "t" }, "_meta": { "progressToken": "x" } } }));
    assert_eq!(session.read()["id"], 10);
    // Nor a bad token.
    session.send(&json!({ "jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q" }, "_meta": { "progressToken": { "a": 1 } } } }));
    assert_eq!(session.read()["id"], 11);
    session.finish();
}

#[test]
fn no_progress_is_sent_after_a_cancel() {
    let mut session = connected(Script::Hold, "c");
    session.send(&json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q", "wait_seconds": 2 }, "_meta": { "progressToken": "t" } } }));
    let first = session.read();
    assert_eq!(first["method"], "notifications/progress");
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 9 } }));
    let until = Instant::now() + PATIENCE;
    while !session.stub.cancelled.load(Ordering::SeqCst) {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    // Anything already on its way is drained, then silence.
    thread::sleep(Duration::from_millis(100));
    while session.read_within(Duration::from_millis(100)).is_some() {}
    session.quiet();
    session.finish();
}

#[test]
fn the_reading_goes_on_while_a_question_waits() {
    let mut session = connected(Script::Hold, "c");
    session.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q", "wait_seconds": 2 } } }));
    session.stub.wait_for(1);
    // Others are answered at once, in the meantime.
    assert_eq!(session.ask(2, "ping", json!({}))["id"], 2);
    assert_eq!(session.ask(3, "tools/list", json!({}))["id"], 3);
    session.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "notch_notify", "arguments": { "title": "t" } } }));
    let duplicate = session.read();
    assert_eq!(duplicate["error"]["code"], -32600, "an id in use must be refused: {duplicate}");
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1 } }));
    // The repeated id must not have taken over the running call's cancel flag: the cancel still reaches it.
    let until = Instant::now() + PATIENCE;
    while !session.stub.cancelled.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the cancel never reached the running question");
        thread::sleep(Duration::from_millis(5));
    }
    let started = Instant::now();
    session.finish();
    assert!(started.elapsed() < Duration::from_secs(1), "stopping took {:?}", started.elapsed());
}

#[test]
fn only_a_few_questions_can_wait_at_once() {
    let stub = Stub::new(Script::Hold);
    let mut session =
        Session::with(Arc::clone(&stub), Config { open_asks: 2, ask_default: Duration::from_secs(2), ..quick() });
    for id in 1..=2 {
        session.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": format!("q{id}") } } }));
    }
    stub.wait_for(2);
    let third = session.call(3, "notch_ask", json!({ "question": "q3" }));
    assert!(is_error(&third));
    assert!(text_of(&third).contains("2 questions are already waiting"), "{}", text_of(&third));
    assert_eq!(stub.requests().len(), 2);
    for id in 1..=2 {
        session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }));
    }
    // The seats free up again.
    let until = Instant::now() + PATIENCE;
    loop {
        let reply = session.call(4, "notch_ask", json!({ "question": "q4", "wait_seconds": 0.05 }));
        if !is_error(&reply) {
            break;
        }
        assert!(Instant::now() < until, "the seats never freed up");
        thread::sleep(Duration::from_millis(20));
    }
    session.finish();
}

#[test]
fn questions_are_rate_limited() {
    let config =
        Config { ask: crate::assistant::mcp::limits::Rate { max: 1, per: Duration::from_secs(60) }, ..quick() };
    let mut session = Session::with(Stub::new(Script::Answer(0)), config);
    assert!(!is_error(&session.call(1, "notch_ask", json!({ "question": "q" }))));
    let second = session.call(2, "notch_ask", json!({ "question": "q" }));
    assert!(is_error(&second));
    assert!(text_of(&second).contains("Too many questions"));
    session.finish();
}

#[test]
fn many_calls_at_once_are_capped() {
    let stub = Stub::new(Script::Hold);
    let mut session = Session::with(
        Arc::clone(&stub),
        Config { workers: 2, open_asks: 9, ask_default: Duration::from_secs(2), ..quick() },
    );
    for id in 1..=2 {
        session.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q" } } }));
    }
    stub.wait_for(2);
    let reply = session.call(3, "notch_notify", json!({ "title": "t" }));
    assert!(is_error(&reply) && text_of(&reply).contains("Too many tool calls"));
    for id in 1..=2 {
        session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }));
    }
    session.finish();
}
