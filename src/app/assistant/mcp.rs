//! What AI clients ask of the notch through `notchbase mcp`: a notice is one slim strip, a progress is a live activity
//! that is updated in place under its id until its done arrives, and everything a client sends is plain text. This is
//! the state and the nodes, with no window in it, so it can be tested on its own.

use notchbase_sdk::protocol::NoticeNode;

use crate::assistant::{McpEvent, McpTone};
use crate::bridge::{Activity, ToolSlot};
use crate::notch::live::agents::{client_live, client_notice};

/// The slots these use are far above any tool's, next to the other built-in notices.
pub(super) const NOTICE: ToolSlot = ToolSlot(u16::MAX - 20);
const FIRST_LIVE: u16 = u16::MAX - 21;
/// Live activities at once: the notch has room for a few, and a client that starts more loses its stalest.
const MOST_LIVE: usize = 4;
/// A live activity nobody updates for this long is dropped, so a client that crashed leaves nothing behind.
const QUIET_FOR_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Debug, PartialEq)]
struct Live {
    client: String,
    id: String,
    label: String,
    fraction: Option<f64>,
    since_ms: u64,
    heard_ms: u64,
    slot: ToolSlot,
}

/// What an event changed.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Update {
    /// The notice to show now. Of several in one go the last wins, like any other notice.
    pub(super) notice: Option<NoticeNode>,
    /// Whether the live activities are not what they were.
    pub(super) changed: bool,
}

#[derive(Default)]
pub(in crate::app) struct Mcp {
    lives: Vec<Live>,
}

impl Mcp {
    /// Applies what clients asked for. With `live` false ("Progress in the notch" is off) their progress is ignored and
    /// what they had going goes, while notices and dones still show.
    pub(super) fn apply(&mut self, events: Vec<McpEvent>, live: bool, now_ms: u64) -> Update {
        let mut update = Update::default();
        if !live {
            update.changed = self.clear();
        }
        for event in events {
            match event {
                McpEvent::Progress { .. } if !live => {}
                McpEvent::Notice { client, title, body, tone } => {
                    update.notice = Some(client_notice(&client, &title, &body, tone));
                }
                McpEvent::Progress { client, id, label, fraction } => {
                    self.progress(client, id, label, fraction, now_ms);
                    update.changed = true;
                }
                McpEvent::Done { client, id, title, detail, ok } => {
                    update.changed |= self.end(&client, &id);
                    let tone = if ok { McpTone::Success } else { McpTone::Error };
                    update.notice = Some(client_notice(&client, &title, &detail, tone));
                }
            }
        }
        update
    }

    fn progress(&mut self, client: String, id: String, label: String, fraction: Option<f64>, now_ms: u64) {
        if let Some(live) = self.lives.iter_mut().find(|live| live.client == client && live.id == id) {
            (live.label, live.fraction, live.heard_ms) = (label, fraction, now_ms);
            return;
        }
        if self.lives.len() >= MOST_LIVE
            && let Some(stalest) = self.lives.iter().enumerate().min_by_key(|(_, live)| live.heard_ms).map(|(at, _)| at)
        {
            self.lives.remove(stalest);
        }
        let slot = (0..MOST_LIVE as u16)
            .map(|at| ToolSlot(FIRST_LIVE - at))
            .find(|slot| self.lives.iter().all(|live| live.slot != *slot))
            .unwrap_or(ToolSlot(FIRST_LIVE));
        self.lives.push(Live { client, id, label, fraction, since_ms: now_ms, heard_ms: now_ms, slot });
    }

    fn end(&mut self, client: &str, id: &str) -> bool {
        let before = self.lives.len();
        self.lives.retain(|live| !(live.client == client && live.id == id));
        self.lives.len() != before
    }

    /// Drops what has gone quiet. True when something went.
    pub(super) fn expire(&mut self, now_ms: u64) -> bool {
        let before = self.lives.len();
        self.lives.retain(|live| now_ms.saturating_sub(live.heard_ms) < QUIET_FOR_MS);
        self.lives.len() != before
    }

    /// When the next live activity would go quiet, so the app wakes for it and not before.
    pub(super) fn next_expiry(&self) -> Option<u64> {
        self.lives.iter().map(|live| live.heard_ms + QUIET_FOR_MS).min()
    }

    /// Forgets every live activity. True when there were any.
    pub(super) fn clear(&mut self) -> bool {
        !std::mem::take(&mut self.lives).is_empty()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.lives.is_empty()
    }

    pub(super) fn activities(&self) -> Vec<Activity> {
        let mut lives: Vec<&Live> = self.lives.iter().collect();
        lives.sort_by_key(|live| live.since_ms);
        lives
            .into_iter()
            .map(|live| Activity::Tool(live.slot, client_live(&live.label, live.fraction, live.since_ms)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use notchbase_sdk::protocol::{LiveNode, Node, Tone};

    use super::*;

    fn progress(client: &str, id: &str, label: &str, fraction: Option<f64>) -> McpEvent {
        McpEvent::Progress { client: client.into(), id: id.into(), label: label.into(), fraction }
    }

    fn done(client: &str, id: &str, ok: bool) -> McpEvent {
        McpEvent::Done { client: client.into(), id: id.into(), title: "Finished".into(), detail: "d".into(), ok }
    }

    fn words(node: &Node) -> String {
        match node {
            Node::Text(text) => text.text.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn live_of(activity: &Activity) -> (ToolSlot, &LiveNode) {
        match activity {
            Activity::Tool(slot, node) => (*slot, node),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn progress_with_the_same_id_updates_in_place() {
        let mut mcp = Mcp::default();
        let first = mcp.apply(vec![progress("c", "build", "Building", Some(0.25))], true, 1_000);
        assert!(first.changed && first.notice.is_none());
        let before = mcp.activities();
        assert_eq!(before.len(), 1);
        let slot = live_of(&before[0]).0;
        mcp.apply(vec![progress("c", "build", "Linking", Some(0.75))], true, 2_000);
        let after = mcp.activities();
        assert_eq!(after.len(), 1, "still one activity");
        let (same, node) = live_of(&after[0]);
        assert_eq!(same, slot, "the same slot, so the notch updates it instead of adding another");
        assert_eq!(words(&node.trailing), "Linking");
        let Node::Ring { value, .. } = &node.leading else { panic!("a ring") };
        assert!((value - 0.75).abs() < 1e-6);
    }

    #[test]
    fn the_same_id_from_two_clients_is_two_activities() {
        let mut mcp = Mcp::default();
        mcp.apply(vec![progress("one", "x", "A", None), progress("two", "x", "B", None)], true, 1);
        let acts = mcp.activities();
        assert_eq!(acts.len(), 2);
        assert_ne!(live_of(&acts[0]).0, live_of(&acts[1]).0, "each has its own slot");
    }

    #[test]
    fn no_fraction_shows_the_time_it_has_been_going() {
        let mut mcp = Mcp::default();
        mcp.apply(vec![progress("c", "x", "Thinking", None)], true, 5_000);
        let acts = mcp.activities();
        let (_, node) = live_of(&acts[0]);
        let Node::Timer { at, .. } = &node.leading else {
            panic!("a clock, not a made-up percentage: {:?}", node.leading)
        };
        assert_eq!(*at, 5_000);
        mcp.apply(vec![progress("c", "x", "Still thinking", None)], true, 9_000);
        let acts = mcp.activities();
        let Node::Timer { at, .. } = &live_of(&acts[0]).1.leading else { panic!() };
        assert_eq!(*at, 5_000, "the clock counts from the start, not from the last update");
    }

    #[test]
    fn done_ends_the_activity_and_says_how_it_went() {
        let mut mcp = Mcp::default();
        mcp.apply(vec![progress("c", "a", "A", Some(0.5))], true, 1);
        let update = mcp.apply(vec![done("c", "a", true)], true, 2);
        assert!(update.changed && mcp.is_empty());
        let notice = update.notice.unwrap();
        let Node::Text(title) = &notice.leading else { panic!() };
        assert_eq!((title.text.as_str(), title.tone), ("Finished", Tone::Green));
        assert_eq!(words(&notice.trailing), "c", "who it was");
        let failed = mcp.apply(vec![done("c", "gone", false)], true, 3);
        assert!(!failed.changed, "nothing was going under that id");
        let Node::Text(title) = &failed.notice.unwrap().leading else { panic!() };
        assert_eq!(title.tone, Tone::Red);
    }

    #[test]
    fn a_done_for_another_client_leaves_the_activity_alone() {
        let mut mcp = Mcp::default();
        mcp.apply(vec![progress("one", "a", "A", None)], true, 1);
        let update = mcp.apply(vec![done("two", "a", true)], true, 2);
        assert!(!update.changed && !mcp.is_empty());
    }

    #[test]
    fn at_most_four_activities_and_the_stalest_gives_way() {
        let mut mcp = Mcp::default();
        for at in 0..MOST_LIVE {
            mcp.apply(vec![progress("c", &format!("id{at}"), "L", None)], true, 1_000 + at as u64);
        }
        mcp.apply(vec![progress("c", "id0", "L", None)], true, 5_000);
        mcp.apply(vec![progress("c", "new", "L", None)], true, 6_000);
        let acts = mcp.activities();
        assert_eq!(acts.len(), MOST_LIVE);
        let slots: Vec<u16> = acts.iter().map(|act| live_of(act).0.0).collect();
        let mut unique = slots.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), MOST_LIVE, "every activity has a slot of its own: {slots:?}");
        assert!(mcp.lives.iter().all(|live| live.id != "id1"), "id1 had been quiet longest");
        assert!(mcp.lives.iter().any(|live| live.id == "id0"), "an updated one is kept");
    }

    #[test]
    fn the_slots_are_the_notchs_own() {
        let taken = [u16::MAX, u16::MAX - 1, u16::MAX - 2, u16::MAX - 3, u16::MAX - 7, u16::MAX - 9];
        let mine = [NOTICE.0].into_iter().chain((0..MOST_LIVE as u16).map(|at| FIRST_LIVE - at));
        for slot in mine {
            assert!(!taken.contains(&slot), "{slot} is taken");
        }
    }

    #[test]
    fn a_crashed_client_leaves_nothing_behind() {
        let mut mcp = Mcp::default();
        mcp.apply(vec![progress("c", "a", "A", None)], true, 1_000);
        mcp.apply(vec![progress("c", "b", "B", None)], true, 500_000);
        assert_eq!(mcp.next_expiry(), Some(1_000 + QUIET_FOR_MS));
        assert!(!mcp.expire(1_000 + QUIET_FOR_MS - 1));
        assert!(mcp.expire(1_000 + QUIET_FOR_MS), "a went quiet");
        assert_eq!(mcp.activities().len(), 1);
        assert_eq!(mcp.next_expiry(), Some(500_000 + QUIET_FOR_MS));
        assert!(mcp.expire(500_000 + QUIET_FOR_MS) && mcp.is_empty());
        assert_eq!(mcp.next_expiry(), None, "nothing live, nothing to wake for");
    }

    #[test]
    fn with_progress_off_the_notch_shows_notices_but_no_live_activities() {
        let mut mcp = Mcp::default();
        mcp.apply(vec![progress("c", "a", "A", Some(0.5))], true, 1);
        let update = mcp.apply(vec![progress("c", "b", "B", None), done("c", "a", true)], false, 2);
        assert!(mcp.is_empty(), "what was going is dropped, and nothing new starts");
        assert!(update.changed && update.notice.is_some(), "the done is still a notice");
        let quiet = mcp.apply(vec![progress("c", "c", "C", None)], false, 3);
        assert!(!quiet.changed && mcp.is_empty());
    }

    #[test]
    fn switching_off_forgets_everything() {
        let mut mcp = Mcp::default();
        assert!(!mcp.clear());
        mcp.apply(vec![progress("c", "a", "A", None)], true, 1);
        assert!(mcp.clear() && mcp.is_empty());
    }

    #[test]
    fn several_events_at_once_keep_the_last_notice() {
        let mut mcp = Mcp::default();
        let update = mcp.apply(
            vec![
                McpEvent::Notice {
                    client: "c".into(),
                    title: "first".into(),
                    body: String::new(),
                    tone: McpTone::Info,
                },
                progress("c", "a", "A", Some(0.1)),
                McpEvent::Notice { client: "c".into(), title: "last".into(), body: String::new(), tone: McpTone::Info },
            ],
            true,
            1,
        );
        assert_eq!(words(&update.notice.unwrap().leading), "last");
        assert!(update.changed);
    }
}
