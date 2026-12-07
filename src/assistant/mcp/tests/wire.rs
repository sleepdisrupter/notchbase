//! The messages between `notchbase mcp` and the app, as they appear on the line.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::assistant::mcp::proto::{self, Desk, McpCall, Reply, Request, Status, Tone};

#[test]
fn requests_look_like_this_on_the_line() {
    let call = McpCall {
        token: "t".into(),
        mcp: Request::Notify { client: "c".into(), title: "T".into(), body: "B".into(), tone: Tone::Warning },
    };
    assert_eq!(
        serde_json::to_value(&call).unwrap(),
        json!({ "token": "t", "mcp": { "type": "notify", "client": "c", "title": "T", "body": "B", "tone": "warning" } })
    );
    let progress = Request::Progress { client: "c".into(), id: "i".into(), label: "L".into(), fraction: None };
    assert_eq!(
        serde_json::to_value(&progress).unwrap(),
        json!({ "type": "progress", "client": "c", "id": "i", "label": "L", "fraction": null })
    );
    let done = Request::Done {
        client: "c".into(),
        id: "i".into(),
        title: "T".into(),
        detail: String::new(),
        status: Status::Failed,
    };
    assert_eq!(
        serde_json::to_value(&done).unwrap(),
        json!({ "type": "done", "client": "c", "id": "i", "title": "T", "detail": "", "status": "failed" })
    );
    let ask = Request::Ask {
        client: "c".into(),
        question: "Q?".into(),
        options: vec!["Yes".into(), "No".into()],
        wait_ms: 25000,
    };
    assert_eq!(
        serde_json::to_value(&ask).unwrap(),
        json!({ "type": "ask", "client": "c", "question": "Q?", "options": ["Yes", "No"], "wait_ms": 25000 })
    );
}

#[test]
fn requests_round_trip_and_old_senders_may_leave_things_out() {
    let ask =
        Request::Ask { client: "c".into(), question: "Q?".into(), options: vec!["a".into(), "b".into()], wait_ms: 5 };
    let line = serde_json::to_string(&McpCall { token: "t".into(), mcp: ask.clone() }).unwrap();
    assert_eq!(serde_json::from_str::<McpCall>(&line).unwrap().mcp, ask);
    let bare: Request = serde_json::from_value(json!({ "type": "notify", "client": "c", "title": "T" })).unwrap();
    assert_eq!(bare, Request::Notify { client: "c".into(), title: "T".into(), body: String::new(), tone: Tone::Info });
    assert!(serde_json::from_value::<Request>(json!({ "type": "launch_missiles" })).is_err());
}

#[test]
fn replies_look_like_this_on_the_line() {
    for (reply, expect) in [
        (Reply::Accepted, json!({ "status": "accepted" })),
        (Reply::Answered { index: 2 }, json!({ "status": "answered", "index": 2 })),
        (Reply::Dismissed, json!({ "status": "dismissed" })),
        (Reply::TimedOut, json!({ "status": "timed_out" })),
        (Reply::Refused { reason: "off".into() }, json!({ "status": "refused", "reason": "off" })),
    ] {
        assert_eq!(serde_json::to_value(&reply).unwrap(), expect);
        assert_eq!(serde_json::from_value::<Reply>(expect).unwrap(), reply);
    }
}

fn notify(title: &str) -> Request {
    Request::Notify { client: "c".into(), title: title.into(), body: String::new(), tone: Tone::Info }
}

fn ask(options: &[&str], wait_ms: u64) -> Request {
    Request::Ask {
        client: "c".into(),
        question: "Q?".into(),
        options: options.iter().map(|o| (*o).into()).collect(),
        wait_ms,
    }
}

#[test]
fn the_app_side_check_enforces_every_limit() {
    assert!(notify("ok").check().is_ok());
    for bad in [
        notify(""),
        notify("   "),
        notify(&"x".repeat(81)),
        notify("a\nb"),
        Request::Notify { client: "c".into(), title: "t".into(), body: "x".repeat(241), tone: Tone::Info },
        Request::Notify { client: "c".into(), title: "t".into(), body: "a\u{0}".into(), tone: Tone::Info },
        Request::Notify { client: "".into(), title: "t".into(), body: String::new(), tone: Tone::Info },
        Request::Notify { client: "c".repeat(41), title: "t".into(), body: String::new(), tone: Tone::Info },
        Request::Progress { client: "c".into(), id: "has space".into(), label: "l".into(), fraction: None },
        Request::Progress { client: "c".into(), id: "".into(), label: "l".into(), fraction: None },
        Request::Progress { client: "c".into(), id: "a".into(), label: "l".into(), fraction: Some(1.5) },
        Request::Progress { client: "c".into(), id: "a".into(), label: "l".into(), fraction: Some(f64::NAN) },
        Request::Done {
            client: "c".into(),
            id: "a".repeat(65),
            title: "t".into(),
            detail: String::new(),
            status: Status::Ok,
        },
        ask(&["only"], 1000),
        ask(&["a", "b", "c", "d", "e"], 1000),
        ask(&["a", "A"], 1000),
        ask(&["a", ""], 1000),
        ask(&["a", &"x".repeat(61)], 1000),
        ask(&["a", "b"], 0),
        ask(&["a", "b"], 301_000),
    ] {
        assert!(bad.check().is_err(), "accepted {bad:?}");
    }
    for good in [ask(&["a", "b"], 1000), ask(&["a", "b", "c", "d"], 300_000), notify(&"x".repeat(80))] {
        assert!(good.check().is_ok(), "{good:?}");
    }
    assert!(ask(&["a", "b"], 1).holds() && !notify("t").holds());
}

#[derive(Default)]
struct TestDesk {
    log: std::cell::RefCell<Vec<String>>,
}

impl Desk for TestDesk {
    fn notify(&self, client: &str, title: &str, _: &str, _: Tone) {
        self.log.borrow_mut().push(format!("notify {client} {title}"));
    }

    fn progress(&self, _: &str, id: &str, _: &str, fraction: Option<f64>) {
        self.log.borrow_mut().push(format!("progress {id} {fraction:?}"));
    }

    fn done(&self, _: &str, id: &str, _: &str, _: &str, status: Status) {
        self.log.borrow_mut().push(format!("done {id} {status:?}"));
    }

    fn ask(&self, _: &str, question: &str, options: &[String], deadline: Instant, gone: &dyn Fn() -> bool) -> Reply {
        self.log.borrow_mut().push(format!("ask {question} {}", options.len()));
        assert!(deadline > Instant::now() && deadline < Instant::now() + Duration::from_secs(301));
        if gone() { Reply::Dismissed } else { Reply::Answered { index: 1 } }
    }
}

#[test]
fn serve_checks_then_hands_to_the_desk() {
    let desk = TestDesk::default();
    let never = || false;
    assert_eq!(proto::serve(&desk, &notify("hi"), &never), Reply::Accepted);
    assert_eq!(
        proto::serve(
            &desk,
            &Request::Progress { client: "c".into(), id: "p".into(), label: "l".into(), fraction: Some(0.5) },
            &never
        ),
        Reply::Accepted
    );
    assert_eq!(
        proto::serve(
            &desk,
            &Request::Done {
                client: "c".into(),
                id: "p".into(),
                title: "t".into(),
                detail: String::new(),
                status: Status::Ok
            },
            &never
        ),
        Reply::Accepted
    );
    assert_eq!(proto::serve(&desk, &ask(&["a", "b"], 1000), &never), Reply::Answered { index: 1 });
    assert_eq!(proto::serve(&desk, &ask(&["a", "b"], 1000), &|| true), Reply::Dismissed);
    assert!(matches!(proto::serve(&desk, &notify(""), &never), Reply::Refused { .. }));
    assert_eq!(
        desk.log.borrow().as_slice(),
        ["notify c hi", "progress p Some(0.5)", "done p Ok", "ask Q? 2", "ask Q? 2"]
    );
}
