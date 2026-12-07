use std::time::{Duration, UNIX_EPOCH};

use notchbase_usage::Amount;

use super::*;

/// A Monday afternoon, in a place with no offset from UTC and a 24-hour clock.
fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000)
}

fn wall() -> Wall {
    Wall::fixed(0, true)
}

fn later(secs: u64) -> SystemTime {
    now() + Duration::from_secs(secs)
}

fn window(label: &str, used: f32, resets_in: Option<u64>) -> Window {
    Window { used: Some(used), resets_at: resets_in.map(later), ..Window::new(label) }
}

fn counted(label: &str, used: f64, limit: f64, resets_in: Option<u64>) -> Window {
    Window { amount: Some(Amount { used, limit }), used: None, resets_at: resets_in.map(later), ..Window::new(label) }
}

fn source(id: &'static str, title: &'static str, fragile: bool, state: State, windows: Vec<Window>) -> UsageSource {
    UsageSource { id, title, state, windows, updated_at: Some(now()), fragile }
}

fn ready(id: &'static str, title: &'static str, windows: Vec<Window>) -> UsageSource {
    source(id, title, matches!(id, "gemini" | "copilot"), State::Ready, windows)
}

fn lines(source: &UsageSource) -> Vec<(String, String)> {
    match view(source, now(), wall()).body {
        Body::Lines { lines, .. } => lines.into_iter().map(|line| (line.label, line.caption)).collect(),
        other => panic!("expected limits, got {other:?}"),
    }
}

fn message(source: &UsageSource) -> (String, Option<&'static str>) {
    match view(source, now(), wall()).body {
        Body::Message { text, note } => (text, note),
        other => panic!("expected a message, got {other:?}"),
    }
}

fn bare(id: &'static str, title: &'static str, state: State) -> UsageSource {
    source(id, title, matches!(id, "gemini" | "copilot"), state, Vec::new())
}

#[test]
fn plan_limits_say_what_is_used_and_when_it_resets() {
    let claude = ready(
        "claude",
        "Claude",
        vec![
            Window { minutes: Some(300), ..window(FIVE_HOURS, 0.23, Some(2 * 3600 + 14 * 60)) },
            Window { minutes: Some(10_080), ..window(WEEK, 0.414, Some((3 * 24 + 4) * 3600)) },
        ],
    );
    assert_eq!(
        lines(&claude),
        [
            ("5-hour".to_owned(), "23% used \u{B7} resets in 2h 14m".to_owned()),
            ("Weekly".to_owned(), "41% used \u{B7} resets Thu 17:46".to_owned()),
        ]
    );
    let bare_window = ready("codex", "ChatGPT", vec![window(WEEK, 0.5, None)]);
    assert_eq!(lines(&bare_window), [("Weekly".to_owned(), "50% used".to_owned())]);
    let no_numbers = ready("claude", "Claude", vec![Window::new(WEEK)]);
    assert_eq!(lines(&no_numbers), [("Weekly".to_owned(), String::new())]);
}

#[test]
fn a_plan_window_named_by_its_length() {
    let daily = Window { minutes: Some(1_440), ..window(WEEK, 0.1, None) };
    assert_eq!(lines(&ready("codex", "ChatGPT", vec![daily]))[0].0, "Daily");
    assert_eq!(lines(&ready("codex", "ChatGPT", vec![window(FIVE_HOURS, 0.1, None)]))[0].0, "5-hour");
}

#[test]
fn counted_limits_show_the_counts_and_model_ids_read_as_names() {
    let gemini = ready(
        "gemini",
        "Gemini",
        vec![
            counted("gemini-2.5-flash", 880.0, 1000.0, Some(9 * 3600)),
            counted("gemini-2.5-pro", 150.0, 1000.0, None),
        ],
    );
    assert_eq!(
        lines(&gemini),
        [
            ("2.5 Flash".to_owned(), "880 of 1000 \u{B7} resets in 9h".to_owned()),
            ("2.5 Pro".to_owned(), "150 of 1000".to_owned()),
        ]
    );
    let Body::Lines { lines: drawn, .. } = view(&gemini, now(), wall()).body else { panic!() };
    assert_eq!((drawn[0].share, drawn[1].share), (0.88, 0.15), "the bar follows the counts when no share is given");
    assert_eq!(model_name("gemini-2.5-flash-lite"), "2.5 Flash Lite");
    assert_eq!(model_name("Premium requests"), "Premium requests");
    assert_eq!(model_name("gemini-"), "");
}

#[test]
fn an_allowance_that_is_used_up_or_overspent_reads_as_full() {
    let copilot = ready("copilot", "Copilot", vec![counted("Premium requests", 310.0, 300.0, Some(23 * 24 * 3600))]);
    assert_eq!(lines(&copilot), [("Premium requests".to_owned(), "310 of 300 \u{B7} resets in 23d".to_owned())]);
    let Body::Lines { lines: drawn, .. } = view(&copilot, now(), wall()).body else { panic!() };
    assert_eq!(drawn[0].share, 1.0, "never past the end of the bar");
    let spent = ready("claude", "Claude", vec![window(FIVE_HOURS, 1.0, Some(3600))]);
    assert_eq!(lines(&spent)[0].1, "Limit reached \u{B7} resets in 1h");
    let nearly = ready("claude", "Claude", vec![window(FIVE_HOURS, 0.996, None)]);
    assert_eq!(lines(&nearly)[0].1, "Limit reached", "99.6% would round up to a limit not yet reached");
    let almost = ready("claude", "Claude", vec![window(FIVE_HOURS, 0.99, None)]);
    assert_eq!(lines(&almost)[0].1, "99% used");
    let broken = ready("copilot", "Copilot", vec![Window { used: Some(f32::NAN), ..Window::new("Chat") }]);
    let Body::Lines { lines: drawn, .. } = view(&broken, now(), wall()).body else { panic!() };
    assert_eq!((drawn[0].share, drawn[0].caption.as_str()), (0.0, ""), "a number that isn't one is no number");
}

#[test]
fn a_reset_that_has_passed_says_so() {
    let past = Window { resets_at: Some(now() - Duration::from_secs(30)), ..window(WEEK, 0.4, None) };
    assert_eq!(lines(&ready("claude", "Claude", vec![past]))[0].1, "40% used \u{B7} resets now");
}

#[test]
fn no_numbers_say_why_in_plain_words() {
    let said = |id, title, state: State| message(&bare(id, title, state)).0;
    assert_eq!(said("claude", "Claude", State::SignedOut), "Sign in to Claude or Claude Code to see usage");
    assert_eq!(said("codex", "ChatGPT", State::SignedOut), "Use Codex on this computer to see ChatGPT usage");
    assert_eq!(said("gemini", "Gemini", State::SignedOut), "Sign in to the Gemini CLI to see usage");
    assert_eq!(said("copilot", "Copilot", State::SignedOut), "Sign in to GitHub Copilot in your editor to see usage");
    assert_eq!(said("cursor", "Cursor", State::SignedOut), "Sign in to Cursor to see usage");
    assert_eq!(
        said("claude", "Claude", State::Expired),
        "Open the Claude app or run \u{201C}claude\u{201D} to refresh usage"
    );
    assert_eq!(said("gemini", "Gemini", State::Expired), "Open the Gemini CLI to refresh usage");
    assert_eq!(said("copilot", "Copilot", State::Expired), "Sign in to GitHub Copilot again to see usage");
    assert_eq!(said("codex", "ChatGPT", State::Expired), "Sign in to ChatGPT again to see usage");
    assert_eq!(said("claude", "Claude", State::Ready), "No usage limits on this plan");
}

#[test]
fn only_a_fragile_source_explains_that_it_can_break() {
    let down = |id, title, fragile| source(id, title, fragile, State::Error("Can't reach Google".into()), Vec::new());
    let (text, note) = message(&down("gemini", "Gemini", true));
    assert_eq!(text, "Can't reach Google");
    assert!(note.is_some_and(|note| note.contains("unofficial")), "{note:?}");
    assert_eq!(message(&down("claude", "Claude", false)), ("Can't reach Google".to_owned(), None));
    let expired = bare("gemini", "Gemini", State::Expired);
    assert_eq!(message(&expired).1, None, "a login that lapsed isn't the vendor changing anything");
}

#[test]
fn loading_holds_room_for_the_limits_to_come() {
    let loading = |id, title| view(&bare(id, title, State::Loading), now(), wall()).body;
    assert_eq!(loading("claude", "Claude"), Body::Placeholder(2));
    assert_eq!(loading("codex", "ChatGPT"), Body::Placeholder(2));
    assert_eq!(loading("gemini", "Gemini"), Body::Placeholder(1));
    assert_eq!(loading("copilot", "Copilot"), Body::Placeholder(1));
}

#[test]
fn many_limits_show_the_fullest_few_in_their_own_order() {
    let models: Vec<Window> = [0.10, 0.80, 0.05, 0.60, 0.95, 0.30]
        .into_iter()
        .enumerate()
        .map(|(at, used)| window(&format!("gemini-model-{at}"), used, None))
        .collect();
    let many = ready("gemini", "Gemini", models);
    let Body::Lines { lines: drawn, more } = view(&many, now(), wall()).body else { panic!() };
    let names: Vec<_> = drawn.iter().map(|line| line.label.as_str()).collect();
    assert_eq!(names, ["Model 1", "Model 3", "Model 4", "Model 5"]);
    assert_eq!(more, 2);
    assert_eq!(shape(&many), Shape::Lines { shown: MAX_LINES, more: 2 });
    let few = ready("gemini", "Gemini", vec![window("gemini-a", 0.1, None); MAX_LINES]);
    assert_eq!(shape(&few), Shape::Lines { shown: MAX_LINES, more: 0 });
}

#[test]
fn old_numbers_say_how_old() {
    let at = |age: Duration| UsageSource {
        updated_at: Some(now() - age),
        ..ready("claude", "Claude", vec![window(WEEK, 0.1, None)])
    };
    let stale = |source: &UsageSource| view(source, now(), wall()).stale;
    assert_eq!(stale(&at(Duration::from_secs(5))), None, "fresh numbers don't announce their age");
    assert_eq!(stale(&at(USAGE_STALE_AFTER)), None);
    assert_eq!(stale(&at(USAGE_STALE_AFTER + Duration::from_secs(60))), Some("Updated 21m ago".to_owned()));
    assert_eq!(stale(&at(Duration::from_secs(3 * 3600 + 5))), Some("Updated 3h ago".to_owned()));
    let unread = UsageSource { updated_at: None, ..at(Duration::ZERO) };
    assert_eq!(stale(&unread), None, "no reading, nothing to be old");
    let future = UsageSource { updated_at: Some(later(600)), ..at(Duration::ZERO) };
    assert_eq!(stale(&future), None, "a clock that stepped back isn't a stale reading");
}

#[test]
fn the_shape_is_what_the_view_draws() {
    let cases = [
        bare("claude", "Claude", State::Loading),
        bare("gemini", "Gemini", State::SignedOut),
        bare("gemini", "Gemini", State::Expired),
        bare("copilot", "Copilot", State::Error("x".into())),
        bare("claude", "Claude", State::Error("x".into())),
        bare("claude", "Claude", State::Ready),
        ready("claude", "Claude", vec![window(FIVE_HOURS, 0.2, None), window(WEEK, 0.2, None)]),
        ready("gemini", "Gemini", (0..7).map(|at| window(&format!("gemini-{at}"), 0.1, None)).collect()),
    ];
    for source in cases {
        let expected = match view(&source, now(), wall()).body {
            Body::Placeholder(rows) => Shape::Placeholder(rows),
            Body::Lines { lines, more } => Shape::Lines { shown: lines.len(), more },
            Body::Message { note, .. } => Shape::Message { note: note.is_some() },
        };
        assert_eq!(shape(&source), expected, "{source:?}");
    }
}
