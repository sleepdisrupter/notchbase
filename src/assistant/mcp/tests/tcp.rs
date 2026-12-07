//! The real link: a loopback client of the app's server, against a stand-in app on a real socket, and a whole session
//! through it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;

use super::*;
use crate::assistant::endpoint::{self, Endpoint};
use crate::assistant::mcp::link::Tcp;
use crate::assistant::mcp::proto::Tone;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A data folder of our own, gone when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "notchbase-mcp-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An app that reads one line per connection and does `act` with it. Returns the folder it published into.
fn app(token: &str, act: impl Fn(String, TcpStream) + Send + Sync + 'static) -> (Folder, thread::JoinHandle<()>) {
    let folder = Folder::new();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    endpoint::publish(folder.path(), &Endpoint { port, token: token.to_owned() }).unwrap();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        act(line, stream);
    });
    (folder, handle)
}

fn hold(within: Duration) -> Hold {
    Hold { cancel: Arc::new(AtomicBool::new(false)), until: Instant::now() + within }
}

fn notice() -> Request {
    Request::Notify { client: "c".into(), title: "T".into(), body: String::new(), tone: Tone::Info }
}

fn question() -> Request {
    Request::Ask { client: "c".into(), question: "Q?".into(), options: vec!["a".into(), "b".into()], wait_ms: 1000 }
}

#[test]
fn a_notice_goes_out_with_the_token_and_the_reply_comes_back() {
    let (folder, app) = app("sekrit", |line, mut stream| {
        let sent: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(sent["token"], "sekrit");
        assert_eq!(sent["mcp"]["type"], "notify");
        assert_eq!(sent["mcp"]["client"], "c");
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        stream.write_all(b"{\"status\":\"accepted\"}\n").unwrap();
    });
    let link = Tcp::new(Some(folder.path().to_owned()));
    assert_eq!(link.exchange(&notice(), &hold(Duration::from_secs(5)), &mut || {}), Ok(Reply::Accepted));
    app.join().unwrap();
}

#[test]
fn an_ask_waits_for_the_answer() {
    let (folder, app) = app("t", |_, mut stream| {
        thread::sleep(Duration::from_millis(250));
        stream.write_all(b"{\"status\":\"answered\",\"index\":1}\n").unwrap();
    });
    let link = Tcp::new(Some(folder.path().to_owned()));
    let mut idles = 0;
    let reply = link.exchange(&question(), &hold(Duration::from_secs(5)), &mut || idles += 1);
    assert_eq!(reply, Ok(Reply::Answered { index: 1 }));
    assert!(idles >= 2, "the wait should have called idle, did {idles} times");
    app.join().unwrap();
}

#[test]
fn cancelling_hangs_up_so_the_app_can_drop_the_question() {
    let (folder, app) = app("t", |_, mut stream| {
        // The held connection: wait for the other end to go, as the real server's hung_up check does.
        let mut byte = [0u8; 1];
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(stream.read(&mut byte).unwrap(), 0, "the client should hang up");
    });
    let link = Tcp::new(Some(folder.path().to_owned()));
    let hold = hold(Duration::from_secs(30));
    let cancel = Arc::clone(&hold.cancel);
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        cancel.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    assert_eq!(link.exchange(&question(), &hold, &mut || {}), Err(LinkError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(2));
    canceller.join().unwrap();
    app.join().unwrap();
}

#[test]
fn an_ask_that_runs_out_of_time_times_out_and_hangs_up() {
    let (folder, app) = app("t", |_, mut stream| {
        let mut byte = [0u8; 1];
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(stream.read(&mut byte).unwrap(), 0);
    });
    let link = Tcp::new(Some(folder.path().to_owned()));
    assert_eq!(link.exchange(&question(), &hold(Duration::from_millis(300)), &mut || {}), Ok(Reply::TimedOut));
    app.join().unwrap();
}

#[test]
fn a_notice_the_app_never_answers_is_lost_not_timed_out() {
    let (folder, app) = app("t", |_, stream| {
        thread::sleep(Duration::from_millis(500));
        drop(stream);
    });
    let link = Tcp::new(Some(folder.path().to_owned()));
    let reply = link.exchange(&notice(), &hold(Duration::from_millis(200)), &mut || {});
    assert!(matches!(reply, Err(LinkError::Lost(_))), "{reply:?}");
    app.join().unwrap();
}

#[test]
fn no_endpoint_file_means_not_running() {
    let folder = Folder::new();
    let link = Tcp::new(Some(folder.path().to_owned()));
    assert_eq!(link.exchange(&notice(), &hold(Duration::from_secs(1)), &mut || {}), Err(LinkError::NotRunning));
    assert_eq!(
        Tcp::new(None).exchange(&notice(), &hold(Duration::from_secs(1)), &mut || {}),
        Err(LinkError::NotRunning)
    );
    assert_eq!(
        Tcp::new(Some(folder.path().join("missing"))).exchange(&notice(), &hold(Duration::from_secs(1)), &mut || {}),
        Err(LinkError::NotRunning)
    );
}

#[test]
fn a_left_over_endpoint_with_nothing_listening_means_not_running() {
    let folder = Folder::new();
    let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    endpoint::publish(folder.path(), &Endpoint { port, token: "t".into() }).unwrap();
    let link = Tcp::new(Some(folder.path().to_owned()));
    assert_eq!(link.exchange(&notice(), &hold(Duration::from_secs(1)), &mut || {}), Err(LinkError::NotRunning));
    // A corrupt or oversized file reads as no endpoint.
    std::fs::write(folder.path().join("assistant.json"), "not json").unwrap();
    assert_eq!(link.exchange(&notice(), &hold(Duration::from_secs(1)), &mut || {}), Err(LinkError::NotRunning));
    std::fs::write(folder.path().join("assistant.json"), vec![b' '; 10_000]).unwrap();
    assert_eq!(link.exchange(&notice(), &hold(Duration::from_secs(1)), &mut || {}), Err(LinkError::NotRunning));
}

#[test]
fn an_app_that_hangs_up_without_a_word_reads_as_not_running() {
    // This is what a wrong token, or an app that doesn't know these calls, looks like: the server drops the line.
    let (folder, app) = app("t", |_, stream| {
        let _ = stream.shutdown(Shutdown::Both);
    });
    let link = Tcp::new(Some(folder.path().to_owned()));
    assert_eq!(link.exchange(&question(), &hold(Duration::from_secs(5)), &mut || {}), Err(LinkError::NotRunning));
    app.join().unwrap();
}

#[test]
fn unreadable_or_endless_replies_are_lost_contact() {
    for reply in [&b"not json\n"[..], &b"{\"status\":\"mystery\"}\n"[..]] {
        let reply: Vec<u8> = reply.to_vec();
        let (folder, app) = app("t", move |_, mut stream| {
            stream.write_all(&reply).unwrap();
            thread::sleep(Duration::from_millis(100));
        });
        let link = Tcp::new(Some(folder.path().to_owned()));
        let got = link.exchange(&notice(), &hold(Duration::from_secs(5)), &mut || {});
        assert!(matches!(got, Err(LinkError::Lost(_))), "{got:?}");
        app.join().unwrap();
    }
    let (folder, app) = app("t", |_, mut stream| {
        let _ = stream.write_all(&vec![b'a'; 10_000]);
        thread::sleep(Duration::from_millis(100));
    });
    let link = Tcp::new(Some(folder.path().to_owned()));
    let got = link.exchange(&notice(), &hold(Duration::from_secs(5)), &mut || {});
    assert!(matches!(got, Err(LinkError::Lost(_))), "{got:?}");
    app.join().unwrap();
}

#[test]
fn the_endpoint_is_read_again_on_every_call() {
    // An app that restarted on a new port is found.
    let folder = Folder::new();
    let link = Tcp::new(Some(folder.path().to_owned()));
    for round in 0..2 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = format!("token-{round}");
        let _ = std::fs::remove_file(folder.path().join("assistant.json"));
        endpoint::publish(folder.path(), &Endpoint { port, token: token.clone() }).unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            assert!(line.contains(&token), "{line}");
            stream.write_all(b"{\"status\":\"accepted\"}\n").unwrap();
        });
        assert_eq!(link.exchange(&notice(), &hold(Duration::from_secs(5)), &mut || {}), Ok(Reply::Accepted));
        handle.join().unwrap();
    }
}

#[test]
fn a_whole_session_through_the_real_link_to_a_stand_in_app() {
    let (folder, app) = app("tok", |line, mut stream| {
        let sent: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(sent["token"], "tok");
        assert_eq!(sent["mcp"]["type"], "ask");
        assert_eq!(sent["mcp"]["client"], "e2e-client");
        assert_eq!(sent["mcp"]["options"], json!(["red", "blue"]));
        thread::sleep(Duration::from_millis(120));
        stream.write_all(b"{\"status\":\"answered\",\"index\":1}\n").unwrap();
    });
    let link = Arc::new(Tcp::new(Some(folder.path().to_owned())));
    let mut session = Session::over(link, Stub::new(Script::Accept), quick());
    session.ask(0, "initialize", json!({ "protocolVersion": "2025-11-25", "clientInfo": { "name": "e2e-client" } }));
    let reply = session.call(1, "notch_ask", json!({ "question": "Colour?", "options": ["red", "blue"] }));
    assert_eq!(text_of(&reply), "The user answered: blue");
    app.join().unwrap();
    // The stand-in is gone now: the next call finds nothing listening.
    let reply = session.call(2, "notch_notify", json!({ "title": "t" }));
    assert!(is_error(&reply) && text_of(&reply).contains("notchbase isn't running"), "{reply}");
    session.finish();
}

#[test]
fn a_whole_session_with_no_app_at_all() {
    let folder = Folder::new();
    let link = Arc::new(Tcp::new(Some(folder.path().to_owned())));
    let mut session = Session::over(link, Stub::new(Script::Accept), quick());
    for (tool, arguments) in [
        ("notch_notify", json!({ "title": "t" })),
        ("notch_progress", json!({ "id": "a", "label": "l" })),
        ("notch_done", json!({ "id": "a", "title": "t" })),
        ("notch_ask", json!({ "question": "q" })),
    ] {
        let started = Instant::now();
        let reply = session.call(1, tool, arguments);
        assert!(is_error(&reply) && text_of(&reply).contains("notchbase isn't running"), "{tool}: {reply}");
        assert!(started.elapsed() < Duration::from_secs(2), "{tool} hung for {:?}", started.elapsed());
    }
    session.finish();
}
