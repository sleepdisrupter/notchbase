use std::io::Cursor;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{forward, sanitize};
use crate::assistant::provider::Provider;
use crate::assistant::tests::{TempDir, eventually, running};
use crate::assistant::timing;

/// What Claude Code sends, with everything that must never leave this machine in it.
fn session() -> Value {
    json!({
        "session_id": "s-1", "cwd": "/Users/me/secret-project", "transcript_path": "/Users/me/.claude/t.jsonl",
        "model": { "id": "claude-x", "display_name": "X" },
        "workspace": { "current_dir": "/Users/me/secret-project", "project_dir": "/Users/me/secret-project" },
        "cost": { "total_cost_usd": 1.5 },
        "rate_limits": {
            "five_hour": { "used_percentage": 23.5, "resets_at": 1_738_425_600u64, "note": "/Users/me/x" },
            "seven_day": { "used_percentage": 41.2, "resets_at": 1_738_857_600u64 },
            "spend_limit": { "used_percentage": 3.0, "used_usd": 2.0 }
        }
    })
}

fn run(input: &[u8], dir: Option<&std::path::Path>) -> (i32, Vec<u8>) {
    let mut out = Vec::new();
    let code = forward::run(Cursor::new(input.to_vec()), &mut out, dir);
    (code, out)
}

#[test]
fn only_the_rate_limits_survive() {
    let kept = sanitize(&session()).unwrap();
    assert_eq!(
        kept,
        json!({ "rate_limits": {
            "five_hour": { "used_percentage": 23.5, "resets_at": 1_738_425_600u64 },
            "seven_day": { "used_percentage": 41.2, "resets_at": 1_738_857_600u64 },
        } })
    );
    let text = kept.to_string();
    for private in ["secret-project", "transcript", "session", "/Users", "cost", "spend"] {
        assert!(!text.contains(private), "{private}");
    }
    assert_eq!(sanitize(&json!({ "cwd": "/x" })), None);
    assert_eq!(sanitize(&json!({ "rate_limits": { "five_hour": { "used_percentage": "lots" } } })), None);
    assert_eq!(sanitize(&json!({ "rate_limits": "x" })), None);
}

#[test]
fn the_app_gets_the_numbers_and_nothing_else() {
    let app = running(timing::hold);
    let (code, out) = run(session().to_string().as_bytes(), Some(app.dir.root()));
    assert_eq!((code, out.as_slice()), (0, &b""[..]), "no chained command: nothing printed, nothing failed");
    let pushed = eventually("the status line", || app.assistant.statusline());
    assert_eq!(pushed, sanitize(&session()).unwrap());
    assert!(app.assistant.statusline().is_none(), "taken once");
    assert!(app.wakes.load(std::sync::atomic::Ordering::SeqCst) >= 1);
}

#[test]
fn a_push_is_refused_when_claude_is_off_or_the_token_is_wrong() {
    let app = running(timing::hold);
    app.assistant.set_enabled(Provider::Claude, false);
    run(session().to_string().as_bytes(), Some(app.dir.root()));
    std::thread::sleep(Duration::from_millis(150));
    assert!(app.assistant.statusline().is_none());
    app.assistant.set_enabled(Provider::Claude, true);
    let wrong =
        crate::assistant::call::StatuslineCall { token: "nope".into(), statusline: sanitize(&session()).unwrap() };
    let endpoint = crate::assistant::endpoint::read(app.dir.root()).unwrap();
    let line = crate::assistant::wire::encode(&wrong).unwrap();
    use std::io::Write;
    let mut stream = std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, endpoint.port)).unwrap();
    stream.write_all(&line).unwrap();
    drop(stream);
    std::thread::sleep(Duration::from_millis(150));
    assert!(app.assistant.statusline().is_none());
}

#[test]
fn garbage_and_empty_input_never_fail_the_status_line() {
    let app = running(timing::hold);
    for input in [&b""[..], b"not json at all", b"{\"rate_limits\":", b"[1,2,3]", b"\xff\xfe\x00"] {
        assert_eq!(run(input, Some(app.dir.root())), (0, Vec::new()));
    }
    let huge = vec![b'x'; 3 * 1024 * 1024];
    assert_eq!(run(&huge, Some(app.dir.root())), (0, Vec::new()));
    std::thread::sleep(Duration::from_millis(150));
    assert!(app.assistant.statusline().is_none(), "nothing usable was sent");
    assert_eq!(run(b"{}", None), (0, Vec::new()));
}

#[test]
fn with_the_app_away_it_is_over_in_a_blink() {
    let dir = TempDir::new();
    let started = Instant::now();
    assert_eq!(run(session().to_string().as_bytes(), Some(dir.root())), (0, Vec::new()));
    assert!(started.elapsed() < Duration::from_millis(250), "{:?}", started.elapsed());
}

#[cfg(unix)]
mod chained {
    use super::super::saved::{self, Saved};
    use super::*;

    fn chain(dir: &TempDir, command: &str) {
        saved::store(dir.root(), &Saved::of(&json!({ "type": "command", "command": command, "padding": 2 }))).unwrap();
    }

    #[test]
    fn their_status_line_gets_the_same_input_and_prints_as_before_with_the_app_away() {
        let dir = TempDir::new();
        chain(&dir, "cat; printf ' <- seen'");
        let input = session().to_string();
        let started = Instant::now();
        let (code, out) = run(input.as_bytes(), Some(dir.root()));
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{input} <- seen"),
            "the whole input, and its output unchanged"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn garbage_input_still_reaches_their_status_line() {
        let dir = TempDir::new();
        chain(&dir, "cat");
        assert_eq!(run(b"\xff not json", Some(dir.root())), (0, b"\xff not json".to_vec()));
        let big = vec![b'y'; 3 * 1024 * 1024];
        chain(&dir, "wc -c | tr -d ' \\n'");
        assert_eq!(
            run(&big, Some(dir.root())),
            (0, b"3145728".to_vec()),
            "more than is read into memory passes on whole"
        );
    }

    #[test]
    fn their_exit_status_is_kept_and_a_broken_command_never_hangs() {
        let dir = TempDir::new();
        chain(&dir, "printf partial; exit 3");
        assert_eq!(run(b"{}", Some(dir.root())), (3, b"partial".to_vec()));
        chain(&dir, "definitely-not-a-command-xyz 2>/dev/null");
        assert_eq!(run(b"{}", Some(dir.root())).0, 127);
        chain(&dir, "true");
        assert_eq!(run(b"{}", Some(dir.root())), (0, Vec::new()), "a command that never reads its input is fine");
    }

    #[test]
    fn the_app_and_their_status_line_both_get_it() {
        let app = running(timing::hold);
        chain(&app.dir, "printf theirs");
        assert_eq!(run(session().to_string().as_bytes(), Some(app.dir.root())), (0, b"theirs".to_vec()));
        assert_eq!(eventually("the numbers", || app.assistant.statusline()), sanitize(&session()).unwrap());
    }

    #[test]
    fn it_never_chains_itself() {
        let dir = TempDir::new();
        chain(&dir, "'/opt/notchbase/notchbase' statusline");
        assert_eq!(saved::chained(dir.root()), None);
        assert_eq!(run(b"{}", Some(dir.root())), (0, Vec::new()));
    }
}
