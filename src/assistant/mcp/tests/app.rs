//! The whole path: the real `notchbase mcp` session over pipes, through the real loopback link, into the real app server
//! in this process (in a temp data folder). What the model sees, what the app is told and what the notch would show.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::thread::JoinHandle;

use serde_json::{Value, json};

use super::*;
use crate::assistant::endpoint;
use crate::assistant::mcp::link::Tcp;
use crate::assistant::prompt::{Prompt, PromptKind, Reply as Pick};
use crate::assistant::provider::Provider;
use crate::assistant::tests::{Running, eventually, running};
use crate::assistant::{McpEvent, McpTone, timing};

const CLIENT: &str = "e2e-client";

/// An app, and a client session connected to it as `name`.
fn linked(name: &str) -> (Running, Session) {
    let app = running(timing::hold);
    let link = Arc::new(Tcp::new(Some(app.dir.root().to_owned())));
    let mut session = Session::over(link, Stub::new(Script::Accept), quick());
    let hello = session.ask(
        0,
        "initialize",
        json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": name, "version": "1" } }),
    );
    assert!(hello.get("result").is_some(), "{hello}");
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    (app, session)
}

fn events(app: &Running, count: usize) -> Vec<McpEvent> {
    let mut seen = Vec::new();
    eventually("the events", || {
        seen.extend(app.assistant.mcp_events());
        (seen.len() >= count).then_some(())
    });
    seen
}

fn mcp_prompt(app: &Running) -> Option<Prompt> {
    let prompts = app.assistant.prompts();
    (prompts.len() == 1 && prompts[0].provider == Provider::Mcp).then(|| prompts[0].clone())
}

/// A tool call that waits in a thread, since a question holds until it is answered.
fn calling(mut session: Session, tool: &'static str, arguments: Value) -> JoinHandle<(Session, Value)> {
    thread::spawn(move || {
        let reply = session.call(1, tool, arguments);
        (session, reply)
    })
}

fn nothing_open(app: &Running) {
    eventually("the prompt to leave", || app.assistant.prompts().is_empty().then_some(()));
    eventually("the run to leave", || app.assistant.runs().is_empty().then_some(()));
}

#[test]
fn a_notice_reaches_the_app_with_the_clients_name() {
    let (app, mut session) = linked(CLIENT);
    let reply =
        session.call(1, "notch_notify", json!({ "title": "Build passed", "body": "All 212 tests", "tone": "success" }));
    assert_eq!(text_of(&reply), "Shown in the notch.");
    let notice = McpEvent::Notice {
        client: CLIENT.into(),
        title: "Build passed".into(),
        body: "All 212 tests".into(),
        tone: McpTone::Success,
    };
    assert_eq!(events(&app, 1), [notice]);
    assert!(app.wakes.load(Ordering::SeqCst) >= 1, "the app is woken, never polled");
    assert!(app.assistant.runs().is_empty(), "a notice is not work: no run, no bead");
    assert!(app.assistant.prompts().is_empty());
    session.finish();
}

#[test]
fn progress_updates_one_activity_and_done_finishes_it() {
    let (app, mut session) = linked(CLIENT);
    for fraction in [0.25, 0.5] {
        let reply =
            session.call(1, "notch_progress", json!({ "id": "build", "label": "Building", "fraction": fraction }));
        assert_eq!(text_of(&reply), "Updated in the notch.");
        let progress = McpEvent::Progress {
            client: CLIENT.into(),
            id: "build".into(),
            label: "Building".into(),
            fraction: Some(fraction),
        };
        assert_eq!(events(&app, 1), [progress], "the same id each time: the app updates it in place");
    }
    let runs = app.assistant.runs();
    assert_eq!(runs.len(), 1, "the client works, so it has one run like any other agent");
    assert_eq!(
        (runs[0].provider, runs[0].session.as_str(), runs[0].project.as_str()),
        (Provider::Mcp, "mcp:e2e-client", CLIENT)
    );
    assert!(!runs[0].waiting);

    let reply =
        session.call(2, "notch_done", json!({ "id": "build", "title": "Build finished", "detail": "2 warnings" }));
    assert_eq!(text_of(&reply), "Shown in the notch.");
    let done = McpEvent::Done {
        client: CLIENT.into(),
        id: "build".into(),
        title: "Build finished".into(),
        detail: "2 warnings".into(),
        ok: true,
    };
    assert_eq!(events(&app, 1), [done]);
    assert!(app.assistant.runs().is_empty(), "done ends the run");
    let finished = app.assistant.finished();
    assert_eq!(finished.len(), 1);
    assert_eq!((finished[0].provider, finished[0].message.as_str()), (Provider::Mcp, "Build finished"));
    session.finish();
}

#[test]
fn a_run_lasts_until_the_last_of_its_activities_is_done() {
    let (app, mut session) = linked(CLIENT);
    session.call(1, "notch_progress", json!({ "id": "a", "label": "One" }));
    session.call(2, "notch_progress", json!({ "id": "b", "label": "Two" }));
    events(&app, 2);
    session.call(3, "notch_done", json!({ "id": "a", "title": "One done" }));
    assert_eq!(app.assistant.runs().len(), 1, "b is still going");
    assert!(app.assistant.finished().is_empty());
    session.call(4, "notch_done", json!({ "id": "b", "title": "Two done", "status": "failed" }));
    assert!(app.assistant.runs().is_empty());
    let failed = events(&app, 2).into_iter().filter_map(|event| match event {
        McpEvent::Done { id, ok, .. } => Some((id, ok)),
        _ => None,
    });
    assert_eq!(failed.collect::<Vec<_>>(), [("a".to_owned(), true), ("b".to_owned(), false)]);
    session.finish();
}

#[test]
fn a_done_with_nothing_in_progress_is_only_a_notice() {
    let (app, mut session) = linked(CLIENT);
    session.call(1, "notch_done", json!({ "id": "x", "title": "Finished" }));
    assert!(matches!(events(&app, 1)[0], McpEvent::Done { .. }));
    assert!(app.assistant.runs().is_empty() && app.assistant.finished().is_empty());
    session.finish();
}

#[test]
fn a_question_is_answered_in_the_notch_and_the_option_comes_back() {
    let (app, session) = linked("Claude Desktop");
    let call = calling(
        session,
        "notch_ask",
        json!({ "question": "Which branch?", "options": ["main", "release", "dev"], "wait_seconds": 30 }),
    );
    let prompt = eventually("the question", || mcp_prompt(&app));
    assert_eq!(prompt.project, "Claude Desktop", "the notch can say who is asking");
    let PromptKind::Questions { questions, answerable } = &prompt.kind else { panic!("{:?}", prompt.kind) };
    assert!(answerable);
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].text, "Which branch?");
    let labels: Vec<&str> = questions[0].offers.iter().map(|offer| offer.label.as_str()).collect();
    assert_eq!(labels, ["main", "release", "dev"]);
    assert!(!questions[0].multi);
    let runs = app.assistant.runs();
    assert!(runs.len() == 1 && runs[0].waiting && runs[0].provider == Provider::Mcp, "it needs you: {runs:?}");

    app.assistant.reply(prompt.id, Pick::Answers(vec![vec![1]]));
    let (session, reply) = call.join().unwrap();
    assert_eq!(text_of(&reply), "The user answered: release");
    assert_eq!(reply["result"]["structuredContent"], json!({ "answered": true, "answer": "release", "index": 1 }));
    nothing_open(&app);
    assert!(app.assistant.finished().is_empty(), "a question alone is no finished run");
    session.finish();
}

#[test]
fn an_allow_or_deny_is_never_an_answer() {
    for reply in
        [Pick::Allow, Pick::AllowAlways, Pick::Deny, Pick::Answers(vec![vec![0, 1]]), Pick::Answers(vec![vec![9]])]
    {
        let (app, session) = linked(CLIENT);
        let call = calling(session, "notch_ask", json!({ "question": "Delete everything?", "wait_seconds": 30 }));
        let prompt = eventually("the question", || mcp_prompt(&app));
        app.assistant.reply(prompt.id, reply.clone());
        let (session, answer) = call.join().unwrap();
        assert!(text_of(&answer).contains("without answering"), "{reply:?} -> {}", text_of(&answer));
        assert_eq!(answer["result"]["structuredContent"]["answered"], false);
        nothing_open(&app);
        session.finish();
    }
}

#[test]
fn answering_elsewhere_closes_the_question() {
    let (app, session) = linked(CLIENT);
    let call = calling(session, "notch_ask", json!({ "question": "Ok?", "wait_seconds": 30 }));
    let prompt = eventually("the question", || mcp_prompt(&app));
    app.assistant.reply(prompt.id, Pick::InApp);
    let (session, answer) = call.join().unwrap();
    assert_eq!(answer["result"]["structuredContent"]["reason"], "dismissed");
    nothing_open(&app);
    session.finish();
}

#[test]
fn nobody_answering_withdraws_the_question() {
    let (app, mut session) = linked(CLIENT);
    let started = Instant::now();
    // quick() waits 300 ms when the model doesn't say.
    let reply = session.call(1, "notch_ask", json!({ "question": "Still there?" }));
    assert!(started.elapsed() >= Duration::from_millis(250), "{:?}", started.elapsed());
    assert!(!is_error(&reply), "{reply}");
    assert_eq!(reply["result"]["structuredContent"]["reason"], "no_answer_yet");
    nothing_open(&app);
    session.finish();
}

#[test]
fn cancelling_the_call_takes_the_question_out_of_the_notch() {
    let (app, mut session) = linked(CLIENT);
    session.send(&json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q", "wait_seconds": 30 } } }));
    eventually("the question", || mcp_prompt(&app));
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 5 } }));
    nothing_open(&app);
    session.quiet();
    let messages = session.finish();
    assert!(messages.iter().all(|message| message["id"] != json!(5)), "answered a cancelled request: {messages:?}");
}

#[test]
fn a_client_that_hangs_up_takes_its_question_with_it() {
    let (app, session) = linked(CLIENT);
    session.send(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "notch_ask", "arguments": { "question": "q", "wait_seconds": 30 } } }));
    eventually("the question", || mcp_prompt(&app));
    // The client closes its end: the session winds down and lets go of the held connection.
    session.finish();
    nothing_open(&app);
}

#[test]
fn with_no_app_running_a_call_is_an_error_the_model_can_read() {
    let (app, mut session) = linked(CLIENT);
    assert!(!is_error(&session.call(1, "notch_notify", json!({ "title": "t" }))));
    drop(app);
    for (tool, arguments) in [
        ("notch_notify", json!({ "title": "t" })),
        ("notch_progress", json!({ "id": "a", "label": "l" })),
        ("notch_done", json!({ "id": "a", "title": "t" })),
        ("notch_ask", json!({ "question": "q" })),
    ] {
        let reply = session.call(2, tool, arguments);
        assert!(is_error(&reply) && text_of(&reply).contains("notchbase isn't running"), "{tool}: {reply}");
    }
    session.finish();
}

#[test]
fn switched_off_in_settings_every_call_is_refused() {
    let (app, mut session) = linked(CLIENT);
    app.assistant.set_enabled(Provider::Mcp, false);
    for (tool, arguments) in [
        ("notch_notify", json!({ "title": "t" })),
        ("notch_progress", json!({ "id": "a", "label": "l" })),
        ("notch_done", json!({ "id": "a", "title": "t" })),
        ("notch_ask", json!({ "question": "q" })),
    ] {
        let reply = session.call(1, tool, arguments);
        assert!(is_error(&reply) && text_of(&reply).contains("switched off in Settings"), "{tool}: {reply}");
    }
    assert!(app.assistant.mcp_events().is_empty(), "nothing was shown");
    assert!(app.assistant.prompts().is_empty() && app.assistant.runs().is_empty());

    app.assistant.set_enabled(Provider::Mcp, true);
    assert!(!is_error(&session.call(2, "notch_notify", json!({ "title": "back" }))));
    assert_eq!(events(&app, 1).len(), 1);
    session.finish();
}

#[test]
fn switching_off_closes_a_question_that_is_open() {
    let (app, session) = linked(CLIENT);
    let call = calling(session, "notch_ask", json!({ "question": "q", "wait_seconds": 30 }));
    eventually("the question", || mcp_prompt(&app));
    app.assistant.set_enabled(Provider::Mcp, false);
    let (session, answer) = call.join().unwrap();
    assert_eq!(answer["result"]["structuredContent"]["reason"], "dismissed");
    nothing_open(&app);
    session.finish();
}

#[test]
fn with_questions_switched_off_a_question_is_refused_not_left_to_time_out() {
    let (app, mut session) = linked(CLIENT);
    app.assistant.allow_mcp_questions(false);
    let started = Instant::now();
    let reply = session.call(1, "notch_ask", json!({ "question": "q", "wait_seconds": 30 }));
    assert!(is_error(&reply) && text_of(&reply).contains("questions in the notch are switched off"), "{reply}");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(app.assistant.prompts().is_empty() && app.assistant.runs().is_empty());
    assert!(!is_error(&session.call(2, "notch_notify", json!({ "title": "still fine" }))), "notices are not questions");
    app.assistant.allow_mcp_questions(true);
    let call = calling(session, "notch_ask", json!({ "question": "q", "wait_seconds": 30 }));
    let prompt = eventually("the question", || mcp_prompt(&app));
    app.assistant.reply(prompt.id, Pick::Answers(vec![vec![0]]));
    let (session, answer) = call.join().unwrap();
    assert_eq!(answer["result"]["structuredContent"]["answered"], true);
    session.finish();
}

#[test]
fn another_agent_being_off_does_not_switch_clients_off() {
    let (app, mut session) = linked(CLIENT);
    app.assistant.set_enabled(Provider::Claude, false);
    assert!(!is_error(&session.call(1, "notch_notify", json!({ "title": "t" }))));
    session.finish();
}

#[test]
fn a_modern_client_is_named_too() {
    let (app, _) = linked("legacy");
    let link = Arc::new(Tcp::new(Some(app.dir.root().to_owned())));
    let mut session = Session::over(link, Stub::new(Script::Accept), quick());
    let reply = session.ask(
        1,
        "tools/call",
        json!({ "name": "notch_notify", "arguments": { "title": "Hello" }, "_meta": modern_meta() }),
    );
    assert!(!is_error(&reply), "{reply}");
    let seen = events(&app, 1);
    let [McpEvent::Notice { client, .. }] = seen.as_slice() else { panic!("one notice") };
    assert_eq!(client, "modern-client");
    session.finish();
}

#[test]
fn a_client_with_no_name_is_still_somebody() {
    let app = running(timing::hold);
    let link = Arc::new(Tcp::new(Some(app.dir.root().to_owned())));
    let mut session = Session::over(link, Stub::new(Script::Accept), quick());
    session.call(1, "notch_notify", json!({ "title": "Anonymous" }));
    let seen = events(&app, 1);
    let [McpEvent::Notice { client, .. }] = seen.as_slice() else { panic!("one notice") };
    assert!(!client.trim().is_empty());
    session.finish();
}

#[test]
fn the_notch_shows_at_most_three_questions_at_a_time() {
    let app = running(timing::hold);
    let mut calls = Vec::new();
    for at in 0..3 {
        let link = Arc::new(Tcp::new(Some(app.dir.root().to_owned())));
        // Each client has its own cap of three too, so these are three clients.
        let mut session = Session::over(link, Stub::new(Script::Accept), quick());
        session.ask(
            0,
            "initialize",
            json!({ "protocolVersion": "2025-11-25", "clientInfo": { "name": format!("client{at}") } }),
        );
        calls.push(calling(session, "notch_ask", json!({ "question": format!("q{at}"), "wait_seconds": 30 })));
    }
    eventually("three questions", || (app.assistant.prompts().len() == 3).then_some(()));
    let link = Arc::new(Tcp::new(Some(app.dir.root().to_owned())));
    let mut fourth = Session::over(link, Stub::new(Script::Accept), quick());
    let reply = fourth.call(1, "notch_ask", json!({ "question": "one too many" }));
    assert!(is_error(&reply) && text_of(&reply).contains("too many questions"), "{reply}");
    assert_eq!(app.assistant.prompts().len(), 3);
    for prompt in app.assistant.prompts() {
        app.assistant.reply(prompt.id, Pick::Answers(vec![vec![0]]));
    }
    for call in calls {
        let (session, answer) = call.join().unwrap();
        assert_eq!(answer["result"]["structuredContent"]["answered"], true);
        session.finish();
    }
    fourth.finish();
}

// The wire itself, with no MCP session in front: what the app does with each line.

fn connect(app: &Running) -> (TcpStream, String) {
    let endpoint = endpoint::read(app.dir.root()).expect("an endpoint file");
    let stream = TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port))).unwrap();
    (stream, endpoint.token)
}

fn send(stream: &mut TcpStream, token: &str, request: Value) {
    let line = json!({ "token": token, "mcp": request }).to_string() + "\n";
    stream.write_all(line.as_bytes()).unwrap();
}

fn reply_within(stream: &TcpStream, within: Duration) -> Option<Value> {
    stream.set_read_timeout(Some(within)).unwrap();
    let mut line = String::new();
    match BufReader::new(stream).read_line(&mut line) {
        Ok(read) if read > 0 => Some(serde_json::from_str(&line).expect("a reply that isn't JSON")),
        _ => None,
    }
}

fn ask_line(question: &str, wait_ms: u64) -> Value {
    json!({ "type": "ask", "client": "raw", "question": question, "options": ["yes", "no"], "wait_ms": wait_ms })
}

#[test]
fn on_the_wire_a_notice_is_accepted_at_once() {
    let app = running(timing::hold);
    let (mut stream, token) = connect(&app);
    send(&mut stream, &token, json!({ "type": "notify", "client": "raw", "title": "Hello" }));
    assert_eq!(reply_within(&stream, PATIENCE), Some(json!({ "status": "accepted" })));
    assert_eq!(
        events(&app, 1),
        [McpEvent::Notice { client: "raw".into(), title: "Hello".into(), body: String::new(), tone: McpTone::Info }]
    );
}

#[test]
fn on_the_wire_a_wrong_token_gets_nothing() {
    let app = running(timing::hold);
    let (mut stream, _) = connect(&app);
    send(&mut stream, "not-the-token", json!({ "type": "notify", "client": "raw", "title": "Hello" }));
    assert_eq!(reply_within(&stream, Duration::from_millis(500)), None, "the app hangs up without a word");
    let (mut again, _) = connect(&app);
    send(&mut again, "", ask_line("q", 1000));
    assert_eq!(reply_within(&again, Duration::from_millis(500)), None);
    assert!(app.assistant.mcp_events().is_empty() && app.assistant.prompts().is_empty());
}

#[test]
fn on_the_wire_out_of_bounds_requests_are_refused() {
    let app = running(timing::hold);
    let too_long = "x".repeat(500);
    let bad = [
        json!({ "type": "notify", "client": "raw", "title": too_long }),
        json!({ "type": "notify", "client": "raw", "title": "" }),
        json!({ "type": "notify", "client": "raw", "title": "t\u{0}" }),
        json!({ "type": "progress", "client": "raw", "id": "bad id!", "label": "l", "fraction": 0.5 }),
        json!({ "type": "progress", "client": "raw", "id": "a", "label": "l", "fraction": 1.5 }),
        ask_line("q", 0),
        ask_line("q", 301_000),
        json!({ "type": "ask", "client": "raw", "question": "q", "options": ["one"], "wait_ms": 1000 }),
        json!({ "type": "ask", "client": "raw", "question": "q", "options": ["a", "A"], "wait_ms": 1000 }),
    ];
    for request in bad {
        let (mut stream, token) = connect(&app);
        send(&mut stream, &token, request.clone());
        let reply = reply_within(&stream, PATIENCE).unwrap_or_else(|| panic!("no reply to {request}"));
        assert_eq!(reply["status"], "refused", "{request} -> {reply}");
        assert!(reply["reason"].as_str().is_some_and(|reason| !reason.is_empty()));
    }
    assert!(app.assistant.mcp_events().is_empty() && app.assistant.prompts().is_empty());
    assert!(app.assistant.runs().is_empty());
}

#[test]
fn on_the_wire_a_question_times_out_and_leaves_the_notch() {
    let app = running(timing::hold);
    let (mut stream, token) = connect(&app);
    let started = Instant::now();
    send(&mut stream, &token, ask_line("Ready?", 300));
    let prompt = eventually("the question", || mcp_prompt(&app));
    assert_eq!(prompt.project, "raw");
    assert_eq!(reply_within(&stream, PATIENCE), Some(json!({ "status": "timed_out" })));
    assert!(started.elapsed() >= Duration::from_millis(250));
    nothing_open(&app);
}

#[test]
fn on_the_wire_an_answer_is_one_of_the_options() {
    let app = running(timing::hold);
    let (mut stream, token) = connect(&app);
    send(&mut stream, &token, ask_line("Ready?", 30_000));
    let prompt = eventually("the question", || mcp_prompt(&app));
    app.assistant.reply(prompt.id, Pick::Answers(vec![vec![1]]));
    assert_eq!(reply_within(&stream, PATIENCE), Some(json!({ "status": "answered", "index": 1 })));
    nothing_open(&app);
}

#[test]
fn on_the_wire_hanging_up_removes_the_question_and_nothing_is_written() {
    let app = running(timing::hold);
    let (mut stream, token) = connect(&app);
    send(&mut stream, &token, ask_line("Ready?", 30_000));
    eventually("the question", || mcp_prompt(&app));
    stream.shutdown(Shutdown::Both).unwrap();
    drop(stream);
    nothing_open(&app);
}

#[test]
fn on_the_wire_the_app_quitting_dismisses_a_held_question() {
    let app = running(timing::hold);
    let (mut stream, token) = connect(&app);
    send(&mut stream, &token, ask_line("Ready?", 30_000));
    eventually("the question", || mcp_prompt(&app));
    drop(app);
    assert_eq!(reply_within(&stream, PATIENCE), Some(json!({ "status": "dismissed" })));
}

#[test]
fn on_the_wire_a_garbled_or_oversized_line_is_dropped() {
    let app = running(timing::hold);
    for line in
        [b"{\"token\":\"t\",\"mcp\":{\"type\":\"explode\"}}\n".to_vec(), b"not json\n".to_vec(), vec![b' '; 300 * 1024]]
    {
        let (mut stream, _) = connect(&app);
        let _ = stream.write_all(&line);
        let _ = stream.write_all(b"\n");
        assert_eq!(reply_within(&stream, Duration::from_millis(400)), None);
    }
    assert!(app.assistant.mcp_events().is_empty());
}

#[test]
fn hooks_and_calls_still_work_beside_it() {
    let app = running(timing::hold);
    // A `show` call, the first kind of line there was, and a hook's event, which an old hook sends with no window.
    assert!(crate::assistant::call::send(app.dir.root(), crate::assistant::call::Request::Show));
    eventually("the show", || (app.assistant.shows() == 1).then_some(()));
    let (mut stream, token) = connect(&app);
    let hook = format!(
        "{{\"token\":\"{token}\",\"event\":{{\"provider\":\"claude\",\"session\":\"s\",\"agent\":null,\"agent_type\":null,\"cwd\":\"/x/proj\",\"started_ms\":1,\"signal\":{{\"type\":\"turn_started\"}}}}}}\n"
    );
    stream.write_all(hook.as_bytes()).unwrap();
    eventually("the hook's run", || {
        let runs = app.assistant.runs();
        (runs.len() == 1 && runs[0].provider == Provider::Claude).then_some(())
    });
    let mut rest = Vec::new();
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty(), "a hook that doesn't ask is answered with nothing");
    assert!(app.assistant.mcp_events().is_empty());
}
