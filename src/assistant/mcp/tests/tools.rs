//! `notch_notify`, `notch_progress` and `notch_done`: what reaches the app, and what the model is told.

use serde_json::json;

use super::*;
use crate::assistant::mcp::proto::{Status, Tone};
use crate::assistant::mcp::{limits::Rate, proto::MAX_TITLE};

fn only_request(session: &Session) -> Request {
    let seen = session.stub.requests();
    assert_eq!(seen.len(), 1, "{seen:?}");
    seen[0].clone()
}

#[test]
fn notify_reaches_the_app_with_who_sent_it() {
    let mut session = connected(Script::Accept, "cursor-vscode");
    let reply = session.call(
        1,
        "notch_notify",
        json!({ "title": "Build finished", "body": "12 tests passed", "tone": "success" }),
    );
    assert!(!is_error(&reply), "{reply}");
    assert!(text_of(&reply).contains("notch"));
    assert_eq!(
        only_request(&session),
        Request::Notify {
            client: "cursor-vscode".into(),
            title: "Build finished".into(),
            body: "12 tests passed".into(),
            tone: Tone::Success
        }
    );
    session.finish();
}

#[test]
fn notify_defaults_to_info_and_needs_only_a_title() {
    let mut session = connected(Script::Accept, "c");
    assert!(!is_error(&session.call(1, "notch_notify", json!({ "title": "Hi" }))));
    let Request::Notify { body, tone, .. } = only_request(&session) else { panic!() };
    assert_eq!((body.as_str(), tone), ("", Tone::Info));
    session.finish();
}

#[test]
fn every_tone_maps() {
    let mut session = connected(Script::Accept, "c");
    for (id, (name, tone)) in [
        ("info", Tone::Info),
        ("success", Tone::Success),
        ("warning", Tone::Warning),
        ("error", Tone::Error),
        ("WARNING", Tone::Warning),
    ]
    .into_iter()
    .enumerate()
    {
        session.call(id as i64, "notch_notify", json!({ "title": "t", "tone": name }));
        let Some(Request::Notify { tone: sent, .. }) = session.stub.requests().last().cloned() else { panic!() };
        assert_eq!(sent, tone, "{name}");
    }
    session.finish();
}

#[test]
fn text_is_made_plain_and_cut_to_length() {
    let mut session = connected(Script::Accept, "c");
    let long = "x".repeat(500);
    session.call(
        1,
        "notch_notify",
        json!({ "title": format!("Hello\n\u{202E}world\u{7}{long}"), "body": format!("a\r\n\r\n\r\nb\u{0}c{long}") }),
    );
    let Request::Notify { title, body, .. } = only_request(&session) else { panic!() };
    assert!(title.starts_with("Hello world"), "{title:?}");
    assert!(!title.contains('\u{202E}') && !title.contains('\n') && !title.contains('\u{7}'));
    assert_eq!(title.chars().count(), MAX_TITLE);
    assert!(body.starts_with("a\n\nb c"), "{body:?}");
    assert!(body.chars().count() <= 240 && !body.contains('\r') && !body.contains('\u{0}'));
    // Markdown and markup are only text: nothing is interpreted or removed.
    session.call(2, "notch_notify", json!({ "title": "**bold** <b>x</b> [a](http://x)" }));
    let Some(Request::Notify { title, .. }) = session.stub.requests().last().cloned() else { panic!() };
    assert_eq!(title, "**bold** <b>x</b> [a](http://x)");
    session.finish();
}

#[test]
fn bad_arguments_come_back_as_tool_errors_the_model_can_read() {
    let mut session = connected(Script::Accept, "c");
    let cases = [
        (json!({}), "title is required"),
        (json!({ "title": 5 }), "title must be a string"),
        (json!({ "title": "  \n " }), "title must not be empty"),
        (json!({ "title": "t", "tone": "loud" }), "tone must be one of"),
        (json!({ "title": "t", "tone": 3 }), "tone must be a string"),
        (json!({ "title": "t", "body": 3 }), "body must be a string"),
    ];
    for (id, (arguments, expect)) in cases.into_iter().enumerate() {
        let reply = session.call(id as i64, "notch_notify", arguments);
        assert!(is_error(&reply), "{reply}");
        assert!(text_of(&reply).contains(expect), "{}", text_of(&reply));
    }
    assert!(session.stub.requests().is_empty(), "a bad call must not reach the app");
    session.finish();
}

#[test]
fn unknown_tools_and_bad_params_are_protocol_errors() {
    let mut session = connected(Script::Accept, "c");
    assert_eq!(session.ask(1, "tools/call", json!({ "name": "rm_rf" }))["error"]["code"], -32602);
    assert_eq!(session.ask(2, "tools/call", json!({}))["error"]["code"], -32602);
    assert_eq!(session.ask(3, "tools/call", json!({ "name": 4 }))["error"]["code"], -32602);
    assert_eq!(
        session.ask(4, "tools/call", json!({ "name": "notch_notify", "arguments": [1] }))["error"]["code"],
        -32602
    );
    assert_eq!(session.ask(5, "tools/call", json!(null))["error"]["code"], -32602);
    assert!(session.stub.requests().is_empty());
    // Missing arguments are the same as none.
    let reply = session.ask(6, "tools/call", json!({ "name": "notch_notify" }));
    assert!(is_error(&reply));
    session.finish();
}

#[test]
fn progress_updates_in_place_by_id() {
    let mut session = connected(Script::Accept, "codex-mcp-client");
    assert!(!is_error(&session.call(
        1,
        "notch_progress",
        json!({ "id": "tests", "label": "Running tests", "fraction": 0.25 })
    )));
    assert!(!is_error(&session.call(
        2,
        "notch_progress",
        json!({ "id": "tests", "label": "Running tests", "fraction": 0.5 })
    )));
    assert!(!is_error(&session.call(3, "notch_progress", json!({ "id": "tests", "label": "Still running" }))));
    let seen = session.stub.requests();
    let fractions: Vec<_> = seen
        .iter()
        .map(|request| match request {
            Request::Progress { client, id, fraction, .. } => {
                assert_eq!((client.as_str(), id.as_str()), ("codex-mcp-client", "tests"));
                *fraction
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(fractions, [Some(0.25), Some(0.5), None]);
    session.finish();
}

#[test]
fn progress_edges() {
    let mut session = connected(Script::Accept, "c");
    for (fraction, ok) in [
        (json!(0), true),
        (json!(1), true),
        (json!(1.0), true),
        (json!(null), true),
        (json!(-0.1), false),
        (json!(50), false),
        (json!("half"), false),
    ] {
        let reply = session.call(1, "notch_progress", json!({ "id": "a", "label": "l", "fraction": fraction }));
        assert_eq!(!is_error(&reply), ok, "fraction {fraction}: {reply}");
    }
    for id in [json!(""), json!("has space"), json!("é"), json!("x".repeat(65)), json!(7), json!(null)] {
        let reply = session.call(2, "notch_progress", json!({ "id": id, "label": "l" }));
        assert!(is_error(&reply), "id {id}: {reply}");
    }
    assert!(is_error(&session.call(3, "notch_progress", json!({ "id": "a" }))));
    session.finish();
}

#[test]
fn done_finishes_with_a_status() {
    let mut session = connected(Script::Accept, "c");
    session.call(
        1,
        "notch_done",
        json!({ "id": "tests", "title": "Tests failed: 3", "status": "failed", "detail": "see the log" }),
    );
    session.call(2, "notch_done", json!({ "id": "build", "title": "Build finished" }));
    let seen = session.stub.requests();
    assert_eq!(
        seen[0],
        Request::Done {
            client: "c".into(),
            id: "tests".into(),
            title: "Tests failed: 3".into(),
            detail: "see the log".into(),
            status: Status::Failed
        }
    );
    assert_eq!(
        seen[1],
        Request::Done {
            client: "c".into(),
            id: "build".into(),
            title: "Build finished".into(),
            detail: String::new(),
            status: Status::Ok
        }
    );
    assert!(is_error(&session.call(3, "notch_done", json!({ "id": "x", "title": "t", "status": "maybe" }))));
    assert!(is_error(&session.call(4, "notch_done", json!({ "title": "t" }))));
    assert!(is_error(&session.call(5, "notch_done", json!({ "id": "x" }))));
    session.finish();
}

#[test]
fn a_client_without_a_name_is_still_named_for_the_notch() {
    let mut session = Session::start(Script::Accept);
    session.call(1, "notch_notify", json!({ "title": "t" }));
    let Request::Notify { client, .. } = only_request(&session) else { panic!() };
    assert_eq!(client, "An AI client");
    session.finish();
}

#[test]
fn the_client_name_is_trimmed_like_any_other_text() {
    let mut session = Session::start(Script::Accept);
    let name = format!("evil\u{202E}\nclient{}", "z".repeat(100));
    session.ask(0, "initialize", json!({ "protocolVersion": "2025-11-25", "clientInfo": { "name": name } }));
    session.call(1, "notch_notify", json!({ "title": "t" }));
    let Request::Notify { client, .. } = only_request(&session) else { panic!() };
    assert!(
        client.starts_with("evil client") && client.chars().count() == 40 && !client.contains('\u{202E}'),
        "{client}"
    );
    session.finish();
}

#[test]
fn the_app_can_refuse_and_the_model_hears_why() {
    for tool_args in [
        ("notch_notify", json!({ "title": "t" })),
        ("notch_progress", json!({ "id": "a", "label": "l" })),
        ("notch_done", json!({ "id": "a", "title": "t" })),
    ] {
        let mut session = connected(Script::Refuse("assistant is switched off in Settings"), "c");
        let reply = session.call(1, tool_args.0, tool_args.1);
        assert!(is_error(&reply), "{reply}");
        assert!(text_of(&reply).contains("switched off in Settings"), "{}", text_of(&reply));
        session.finish();
    }
}

#[test]
fn an_app_reply_that_doesnt_fit_is_an_error_not_a_crash() {
    let mut session = connected(Script::Answer(0), "c");
    assert!(is_error(&session.call(1, "notch_notify", json!({ "title": "t" }))));
    session.finish();
}

#[test]
fn when_the_app_is_not_running_every_tool_says_so() {
    for script in [Script::Down] {
        let mut session = connected(script, "c");
        for (tool, arguments) in [
            ("notch_notify", json!({ "title": "t" })),
            ("notch_progress", json!({ "id": "a", "label": "l" })),
            ("notch_done", json!({ "id": "a", "title": "t" })),
            ("notch_ask", json!({ "question": "ok?" })),
        ] {
            let reply = session.call(1, tool, arguments);
            assert!(is_error(&reply), "{tool}: {reply}");
            assert!(text_of(&reply).contains("notchbase isn't running"), "{tool}: {}", text_of(&reply));
        }
        session.finish();
    }
}

#[test]
fn losing_the_app_midway_is_an_error_too() {
    let mut session = connected(Script::Lost, "c");
    let reply = session.call(1, "notch_notify", json!({ "title": "t" }));
    assert!(is_error(&reply));
    assert!(text_of(&reply).contains("Lost contact with notchbase"));
    session.finish();
}

#[test]
fn notices_are_rate_limited_but_other_kinds_have_their_own_allowance() {
    let config = Config { notify: Rate { max: 2, per: Duration::from_secs(60) }, ..quick() };
    let stub = Stub::new(Script::Accept);
    let mut session = Session::with(Arc::clone(&stub), config);
    assert!(!is_error(&session.call(1, "notch_notify", json!({ "title": "a" }))));
    assert!(!is_error(&session.call(2, "notch_notify", json!({ "title": "b" }))));
    let third = session.call(3, "notch_notify", json!({ "title": "c" }));
    assert!(is_error(&third));
    assert!(text_of(&third).contains("Too many notices"), "{}", text_of(&third));
    assert_eq!(stub.requests().len(), 2);
    assert!(!is_error(&session.call(4, "notch_done", json!({ "id": "a", "title": "d" }))));
    session.finish();
}

#[test]
fn too_fast_progress_is_dropped_quietly() {
    let config = Config { progress: Rate { max: 2, per: Duration::from_secs(60) }, ..quick() };
    let stub = Stub::new(Script::Accept);
    let mut session = Session::with(Arc::clone(&stub), config);
    for id in 1..=2 {
        assert!(!is_error(&session.call(id, "notch_progress", json!({ "id": "a", "label": "l" }))));
    }
    let dropped = session.call(3, "notch_progress", json!({ "id": "a", "label": "l", "fraction": 0.9 }));
    assert!(!is_error(&dropped), "dropping a progress update isn't a failure: {dropped}");
    assert!(text_of(&dropped).starts_with("Skipped"));
    assert_eq!(stub.requests().len(), 2);
    session.finish();
}
