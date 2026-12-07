//! The agents' live activity: a mark, a bead for every agent once there are several, and a few words on what they're
//! doing.

use std::time::Duration;

use egui::{Align2, Color32, FontId, Pos2, pos2, vec2};
use notchbase_sdk::element::lower_static;
use notchbase_sdk::prelude::*;
use notchbase_sdk::protocol::{LiveNode, NoticeNode};

use super::beads::{self, Beads};
use crate::assistant::{Finished, McpTone};
use crate::bridge::{AgentLive, Mood};
use crate::ui::agent_mark::{self, DONE, Spin, WAITING, clock};
use crate::ui::canvas::Canvas;
use crate::ui::color::{label, secondary_label};
use crate::ui::font;
use crate::ui::spring::{Spring, SpringConfig, UNIT_PRECISION, smoothstep};

pub(in crate::notch) const MARK: f32 = 15.0;
const BADGE: f32 = 18.0;
const DONE_FOR: Duration = Duration::from_millis(3200);
const NEEDS_YOU: &str = "Needs you";
const ALL_DONE: &str = "Done";
const SAY: SpringConfig = SpringConfig::new(0.28, 1.0);
const RISE: f32 = 7.0;
const OLD_GONE_BY: f32 = 0.55;
const NEW_FROM: f32 = 0.25;
const CLIENT_SHOWN_FOR: Duration = Duration::from_secs(6);
const CLIENT_ERROR_SHOWN_FOR: Duration = Duration::from_secs(10);
/// The most characters on a client's strip. Beside a camera both wings are as wide as the longer text.
const CLIENT_TITLE_CHARS: usize = 26;
const CLIENT_NAME_CHARS: usize = 16;
const CLIENT_BODY_CHARS: usize = 120;
const CLIENT_LABEL_CHARS: usize = 24;
const CLIENT_RING: f32 = 16.0;

type Words = (String, FontId, Color32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Say {
    Clock,
    Verb(&'static str),
    NeedsYou,
    Done,
}

impl Say {
    fn of(mood: Mood) -> Self {
        match mood {
            Mood::Thinking => Say::Clock,
            Mood::Doing(verb) => Say::Verb(verb),
            Mood::Waiting => Say::NeedsYou,
            Mood::Done => Say::Done,
        }
    }
}

pub(in crate::notch) struct Said {
    say: Option<Say>,
    shown: Option<Words>,
    before: Option<Words>,
    change: Spring,
}

impl Default for Said {
    fn default() -> Self {
        Self { say: None, shown: None, before: None, change: Spring::new(1.0, SAY, UNIT_PRECISION) }
    }
}

impl Said {
    pub(in crate::notch) fn follow(&mut self, mood: Mood, dt: f32) {
        let say = Say::of(mood);
        if self.say.is_some_and(|said| said != say) {
            self.before = self.shown.clone();
            self.change.snap_to(0.0);
            self.change.animate_to(1.0, SAY);
        }
        self.say = Some(say);
        self.change.step(dt);
        if self.change.is_settled() {
            self.before = None;
        }
    }

    pub(in crate::notch) fn is_settled(&self) -> bool {
        self.change.is_settled()
    }
}

pub(super) fn leading_width(canvas: &Canvas, agent: &AgentLive) -> f32 {
    beads::width(canvas, agent, MARK)
}

pub(in crate::notch) fn trailing_width(canvas: &Canvas, agent: &AgentLive, now_ms: u64) -> f32 {
    let (text, font, _) = trailing(agent, now_ms);
    canvas.text_width(text, font)
}

pub(in crate::notch) fn paint_leading(
    canvas: &mut Canvas,
    agent: &AgentLive,
    left_center: Pos2,
    (spin, beads): (&Spin, &Beads),
    now_ms: u64,
) {
    let center = pos2(left_center.x + MARK * 0.5, left_center.y);
    mark(canvas, agent, center, MARK, spin);
    beads.paint(canvas, left_center, MARK, now_ms);
}

pub(in crate::notch) fn paint_trailing(canvas: &mut Canvas, agent: &AgentLive, right_center: Pos2, now_ms: u64) {
    let (text, font, tint) = trailing(agent, now_ms);
    canvas.text(right_center, Align2::RIGHT_CENTER, text, font, tint);
}

pub(super) fn paint_trailing_said(
    canvas: &mut Canvas,
    agent: &AgentLive,
    right_center: Pos2,
    now_ms: u64,
    said: &mut Said,
) {
    let words = trailing(agent, now_ms);
    let changed = said.change.value.clamp(0.0, 1.0);
    if let Some((text, font, tint)) = said.before.clone().filter(|_| changed < 1.0) {
        let at = right_center - vec2(0.0, RISE * changed);
        let fading = 1.0 - smoothstep(0.0, OLD_GONE_BY, changed);
        canvas.text(at, Align2::RIGHT_CENTER, text, font, tint.gamma_multiply(fading));
    }
    let (text, font, tint) = words.clone();
    let at = right_center + vec2(0.0, RISE * (1.0 - changed));
    let shown = if said.before.is_some() { smoothstep(NEW_FROM, 1.0, changed) } else { 1.0 };
    canvas.text(at, Align2::RIGHT_CENTER, text, font, tint.gamma_multiply(shown));
    said.shown = Some(words);
}

pub(in crate::notch) fn mark(canvas: &mut Canvas, agent: &AgentLive, center: Pos2, size: f32, spin: &Spin) {
    agent_mark::mark(canvas, agent.provider, agent.mood, center, size, spin);
}

pub(in crate::notch) fn moves(agent: &AgentLive, now_ms: u64) -> bool {
    agent_mark::moves(agent.mood) || beads::fading(agent, now_ms)
}

fn trailing(agent: &AgentLive, now_ms: u64) -> (String, FontId, Color32) {
    match agent.mood {
        Mood::Thinking => (clock(now_ms.saturating_sub(agent.since_ms)), font::value(), secondary_label()),
        Mood::Doing(verb) => (verb.to_owned(), font::headline(), label()),
        Mood::Waiting => (NEEDS_YOU.to_owned(), font::headline(), WAITING),
        Mood::Done => (ALL_DONE.to_owned(), font::headline(), DONE),
    }
}

pub fn done(finished: &Finished) -> NoticeNode {
    let words = format!("{} done", finished.project);
    Notice::new(badge(Icon::Checkmark, Tone::Green, BADGE), text(words).callout()).pop().duration(DONE_FOR).into_node()
}

fn client_tone(tone: McpTone) -> Tone {
    match tone {
        McpTone::Info => Tone::Primary,
        McpTone::Success => Tone::Green,
        McpTone::Warning => Tone::Orange,
        McpTone::Error => Tone::Red,
    }
}

/// What an AI client sent through `notchbase mcp`, as one slim strip: the title in its tone on the left wing and who
/// sent it, dim, on the right. A body, when there is one, goes underneath in the same dim grey. All of it is plain
/// text, cut to length, and there is never a button.
pub fn client_notice(client: &str, title: &str, body: &str, how: McpTone) -> NoticeNode {
    let strip = Notice::new(
        text(clip(title, CLIENT_TITLE_CHARS)).callout().tone(client_tone(how)),
        text(clip(client, CLIENT_NAME_CHARS)).callout().tone(Tone::Secondary),
    );
    let strip = match flat(body) {
        words if words.is_empty() => strip,
        words => strip.below(text(clip(&words, CLIENT_BODY_CHARS)).subheadline().tone(Tone::Secondary).wrap()),
    };
    let shown = if how == McpTone::Error { CLIENT_ERROR_SHOWN_FOR } else { CLIENT_SHOWN_FOR };
    strip.pop().duration(shown).into_node()
}

/// An AI client's live activity: a ring that fills when the end is known, and the time it has been going when it
/// isn't, then what it is doing.
pub fn client_live(label: &str, fraction: Option<f64>, since_ms: u64) -> LiveNode {
    let leading = match fraction {
        Some(fraction) => lower_static(ring(fraction as f32).size(CLIENT_RING).tone(Tone::White)),
        None => lower_static(timer(since_ms).tone(Tone::Secondary)),
    };
    let trailing = lower_static(text(clip(label, CLIENT_LABEL_CHARS)).callout());
    LiveNode { leading, trailing, controls: None, urgent: false }
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// At most `most` characters, with an ellipsis where it was cut.
fn clip(text: &str, most: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let kept: String = text.chars().take(most.saturating_sub(1)).collect();
    format!("{}\u{2026}", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::Provider;
    use crate::bridge::Activity;

    fn agent(mood: Mood, count: usize) -> AgentLive {
        AgentLive::new(Provider::Claude, mood, 1_000, count)
    }

    #[test]
    fn thinking_times_doing_says() {
        assert_eq!(trailing(&agent(Mood::Thinking, 1), 193_000).0, "3:12");
        assert_eq!(trailing(&agent(Mood::Thinking, 1), 3_700_000).0, "1:01:39");
        assert_eq!(trailing(&agent(Mood::Doing("Editing"), 1), 5_000).0, "Editing");
        let (words, _, tint) = trailing(&agent(Mood::Waiting, 1), 5_000);
        assert_eq!((words.as_str(), tint), (NEEDS_YOU, WAITING));
    }

    #[test]
    fn moods_move_the_mark_or_not() {
        assert!(moves(&agent(Mood::Doing("Running"), 1), 0));
        assert!(!moves(&agent(Mood::Waiting, 1), 0));
        assert!(!moves(&agent(Mood::Done, 1), 0), "a done mark stands still in jade");
        assert_eq!(trailing(&agent(Mood::Done, 0), 0).0, ALL_DONE);
    }

    fn words(node: &notchbase_sdk::protocol::Node) -> String {
        match node {
            notchbase_sdk::protocol::Node::Text(text) => text.text.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_clients_notice_is_a_slim_strip_in_its_tone() {
        use notchbase_sdk::protocol::Node;
        for (how, tone_is) in [
            (McpTone::Info, Tone::Primary),
            (McpTone::Success, Tone::Green),
            (McpTone::Warning, Tone::Orange),
            (McpTone::Error, Tone::Red),
        ] {
            let notice = client_notice("Cursor", "Heads up", "", how);
            let Node::Text(title) = &notice.leading else { panic!() };
            let Node::Text(client) = &notice.trailing else { panic!() };
            assert_eq!((title.text.as_str(), title.tone), ("Heads up", tone_is));
            assert_eq!((client.text.as_str(), client.tone), ("Cursor", Tone::Secondary), "dim grey, whatever the tone");
            assert!(notice.below.is_none() && notice.controls.is_none(), "no body, no button: one strip");
            assert!(!notice.sticky() && !notice.shake && !notice.alarm && !notice.banner);
        }
        let shown = |how| client_notice("c", "t", "", how).duration_ms;
        assert_eq!(shown(McpTone::Info), CLIENT_SHOWN_FOR.as_millis() as u64);
        assert!(shown(McpTone::Error) > shown(McpTone::Info));
    }

    #[test]
    fn a_body_goes_underneath_as_one_dim_wrapped_line() {
        use notchbase_sdk::protocol::Node;
        let notice = client_notice("c", "t", "first line\n\n  second   line", McpTone::Info);
        let Some(Node::Text(body)) = &notice.below else { panic!("a body") };
        assert_eq!((body.text.as_str(), body.tone, body.wrap), ("first line second line", Tone::Secondary, true));
        assert!(notice.controls.is_none(), "never a button the model could have made");
    }

    #[test]
    fn what_a_model_sends_is_plain_text_cut_to_length() {
        let long = "w".repeat(400);
        let notice = client_notice(&long, &long, &long, McpTone::Info);
        assert_eq!(words(&notice.leading).chars().count(), CLIENT_TITLE_CHARS);
        assert_eq!(words(&notice.trailing).chars().count(), CLIENT_NAME_CHARS);
        assert_eq!(words(notice.below.as_ref().unwrap()).chars().count(), CLIENT_BODY_CHARS);
        assert!(words(&notice.leading).ends_with('\u{2026}'));
        // Markup is just characters: nothing here ever parses it.
        let markup = client_notice("<b>c</b>", "**bold** [x](http://evil)", "`code`", McpTone::Info);
        assert_eq!(words(&markup.leading), "**bold** [x](http://evil)");
        assert_eq!(words(&markup.trailing), "<b>c</b>");
    }

    #[test]
    fn clip_cuts_on_characters_not_bytes() {
        assert_eq!(clip("  short  ", 10), "short");
        assert_eq!(clip("h\u{e9}llo w\u{f6}rld, \u{fc}nicode", 8), "h\u{e9}llo w\u{2026}");
        assert_eq!(
            clip("\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{30c6}\u{30ad}\u{30b9}\u{30c8}", 5),
            "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{2026}"
        );
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(clip("abcd", 3), "ab\u{2026}");
    }

    #[test]
    fn a_live_activity_is_a_ring_or_a_clock_and_its_label() {
        use notchbase_sdk::protocol::Node;
        let known = client_live("Building the release bundle for everyone", Some(0.4), 1_000);
        let Node::Ring { value, .. } = known.leading else { panic!("a ring") };
        assert!((value - 0.4).abs() < 1e-6);
        assert_eq!(words(&known.trailing).chars().count(), CLIENT_LABEL_CHARS, "cut to what fits a wing");
        let open_ended = client_live("Thinking", None, 5_000);
        assert!(matches!(open_ended.leading, Node::Timer { at: 5_000, .. }), "a clock, never an invented percentage");
        assert!(known.controls.is_none() && !known.urgent, "no buttons, and it never jumps the queue");
    }

    #[test]
    #[ignore = "writes PNGs of AI clients' questions, notices and live activities to target/snapshots; run it by name"]
    fn clients_snapshots() {
        use egui::vec2;

        use crate::assistant::{Offer, Provider, Question};
        use crate::bridge::{Ask, Bead, BeadState, Choices, ToolSlot};
        use crate::notch::Notch;
        use crate::notch::tests::fixtures::{Rig, shortcuts};
        use crate::platform::Style;

        let dir = crate::ui::snapshot::folder();
        let question = |options: &[&str]| {
            let offers = options.iter().map(|label| Offer { label: (*label).into(), detail: String::new() }).collect();
            let text = "Deploy build 212 to production now?".to_owned();
            let questions = vec![Question { header: String::new(), text: text.clone(), offers, multi: false }];
            Ask {
                id: 1,
                provider: Provider::Mcp,
                context: "Claude Desktop".into(),
                title: text,
                detail: None,
                choices: Choices::Questions(questions),
                waiting: 0,
            }
        };
        let live = |label: &str, fraction| {
            vec![Activity::Tool(ToolSlot(u16::MAX - 21), client_live(label, fraction, now_ms()))]
        };
        let notice = |client: &str, title: &str, body: &str, how| {
            (ToolSlot(u16::MAX - 20), client_notice(client, title, body, how))
        };
        let long = "A very long title that a model might send us";
        let names = [
            "ask",
            "ask-four",
            "notice",
            "notice-body",
            "notice-long",
            "notice-warning",
            "progress",
            "progress-open",
            "progress-long",
            "progress-with-bead",
            "progress-with-two",
        ];
        for (style, tag) in [(Style::Notch, "notch"), (Style::Island, "island")] {
            for name in names {
                let rig = Rig::new();
                let mut n = Notch::with_preview(style, Some(vec2(185.0, 32.0)), None);
                match name {
                    "ask" => n.show_ask(Some(question(&["Deploy", "Not yet"]))),
                    "ask-four" => n.show_ask(Some(question(&["Staging", "Production", "Both", "Neither"]))),
                    "notice" => {
                        let (slot, node) = notice("Cursor", "Tests passed", "", McpTone::Success);
                        n.show_notice(slot, node);
                    }
                    "notice-body" => {
                        let body = "212 passed, 0 failed, 3 skipped. The release build is ready to ship.";
                        let (slot, node) = notice("Codex", "Build ready", body, McpTone::Info);
                        n.show_notice(slot, node);
                    }
                    "notice-long" => {
                        let (slot, node) = notice(&"c".repeat(60), long, &"x".repeat(400), McpTone::Error);
                        n.show_notice(slot, node);
                    }
                    "notice-warning" => {
                        let (slot, node) = notice("Zed", "Low on disk space", "", McpTone::Warning);
                        n.show_notice(slot, node);
                    }
                    "progress-with-bead" | "progress-with-two" => {
                        let mut agent = AgentLive::new(Provider::Mcp, Mood::Doing("Working"), now_ms(), 1);
                        agent.beads = vec![Bead { key: "mcp:mcp:Cursor".into(), state: BeadState::Working }];
                        let mut all = vec![Activity::Agent(agent)];
                        all.extend(live("Building the app", Some(0.42)));
                        if name.ends_with("two") {
                            all.push(Activity::Tool(
                                ToolSlot(u16::MAX - 22),
                                client_live("Running the tests", None, now_ms()),
                            ));
                        }
                        assert!(n.set_activities(all));
                    }
                    "progress" => assert!(n.set_activities(live("Building the app", Some(0.42)))),
                    "progress-open" => assert!(n.set_activities(live("Reading the codebase", None))),
                    _ => assert!(n.set_activities(live(&"w".repeat(80), Some(0.9)))),
                }
                let shot = rig.shoot(&mut n, &shortcuts(None), 40);
                shot.save(dir.join(format!("client-{name}-{tag}.png"))).expect("a written snapshot");
            }
        }
    }
}
