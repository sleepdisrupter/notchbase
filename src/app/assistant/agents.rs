//! The agents' live activity in the closed notch, one bead per agent that runs or just finished, and the notice when a
//! run finishes.

use std::time::{Duration, Instant};

use notchbase_sdk::now_ms;

use crate::app::App;
use crate::assistant::{Finished, Provider, Run};
use crate::bridge::{
    Activity, AgentLive, AgentsView, Bead, BeadState, DONE_FADE_MS, DONE_FOR_MS, Mood, Page, ToolSlot,
};
use crate::notch::Notch;
use crate::notch::live::agents;
use crate::pages::agents::next_label_change;

use super::mcp::{self, Mcp};
use crate::platform;

const SHOW_AFTER: Duration = Duration::from_secs(10);
const AGENTS: ToolSlot = ToolSlot(u16::MAX - 1);
const LATE_MS: u64 = 50;

#[derive(Default)]
pub(in crate::app) struct Agents {
    shown: Option<AgentLive>,
    finished_seen: u64,
    labels_due: Option<u64>,
    /// What AI clients have going on through `notchbase mcp`.
    mcp: Mcp,
}

impl Agents {
    pub(in crate::app) fn live(&self) -> Option<AgentLive> {
        self.shown.clone()
    }
}

impl App {
    pub(in crate::app) fn focus_window(&mut self, pid: u32) {
        if platform::focus_window(pid) {
            self.notches.windows_mut().for_each(|(_, nw)| nw.forget_hover_app());
            self.update_notch(Notch::collapse);
        }
    }

    /// The live activities AI clients started with `notch_progress`, one each, updated in place.
    pub(in crate::app) fn mcp_activities(&self) -> Vec<Activity> {
        self.agents.mcp.activities()
    }

    /// Takes what AI clients asked for since the last frame: a notice goes up, a progress starts or updates its live
    /// activity, a done ends it. Driven by the server's wake, never by a timer, apart from the one for a quiet client.
    fn sync_mcp(&mut self) {
        let now = now_ms();
        let on = super::serves_mcp(self.config.config());
        let events = self.inbox.mcp_events();
        let changed = if on {
            let live = self.shows_progress();
            let update = self.agents.mcp.apply(events, live, now);
            if let Some(notice) = update.notice {
                self.update_notch(|notch| notch.show_notice(mcp::NOTICE, notice.clone()));
            }
            update.changed | self.agents.mcp.expire(now)
        } else {
            self.agents.mcp.clear()
        };
        if changed {
            self.show_activities();
        }
    }

    pub(in crate::app) fn sync_agents(&mut self) {
        self.sync_usage();
        self.sync_mcp();
        self.sync_agents_view();
        let on = self.shows_progress();
        let now = now_ms();
        let settled: Vec<Run> = self
            .inbox
            .runs()
            .into_iter()
            .filter(|run| on && !by_its_activity(run) && worked(run, now) >= SHOW_AFTER)
            .collect();
        let finished = self.inbox.finished();
        for done in fresh(finished.clone(), &mut self.agents.finished_seen) {
            if on && announced(&done) {
                let notice = agents::done(&done);
                self.update_notch(|notch| notch.show_notice(AGENTS, notice.clone()));
            }
        }
        let shown = on.then(|| live(&settled, &finished, now)).flatten();
        if shown == self.agents.shown {
            return;
        }
        self.agents.shown = shown;
        self.show_activities();
    }

    pub(in crate::app) fn agents_wakeup(&self, now: Instant) -> Option<Instant> {
        let quiet = self.agents.mcp.next_expiry().map(|at| now + Duration::from_millis(at.saturating_sub(now_ms())));
        quiet.into_iter().chain(self.progress_wakeup(now)).min()
    }

    fn progress_wakeup(&self, now: Instant) -> Option<Instant> {
        if !self.shows_progress() {
            return None;
        }
        let at = now_ms();
        let (runs, finished) = (self.inbox.runs(), self.inbox.finished());
        let settling = runs
            .iter()
            .filter(|run| !by_its_activity(run))
            .map(|run| worked(run, at))
            .filter(|worked| *worked < SHOW_AFTER)
            .map(|worked| now + (SHOW_AFTER - worked));
        // A done bead starts to fade a moment before it is gone, and the notch has to draw frames from then on.
        let fading = finished
            .iter()
            .filter(|done| done.took >= SHOW_AFTER)
            .flat_map(|done| [done.ended_ms + DONE_FOR_MS - DONE_FADE_MS, done.ended_ms + DONE_FOR_MS])
            .filter_map(|moment| moment.checked_sub(at))
            .filter(|left| *left > 0)
            .map(|left| now + Duration::from_millis(left));
        settling.chain(fading).min()
    }

    pub(in crate::app) fn tick_recent(&mut self) -> bool {
        let shown = self.visible_page() == Some(Page::Agents);
        let (due, next) = label_tick(self.agents.labels_due, shown, &self.panel.agents, now_ms());
        self.agents.labels_due = next;
        due
    }

    pub(in crate::app) fn recent_wakeup(&self, now: Instant) -> Option<Instant> {
        let due = self.agents.labels_due?;
        Some(now + Duration::from_millis(due.saturating_sub(now_ms()) + LATE_MS))
    }

    pub(in crate::app) fn agents_busy(&self) -> bool {
        !self.inbox.runs().is_empty() || !self.agents.mcp.is_empty()
    }

    fn shows_progress(&self) -> bool {
        super::shows_progress(self.config.config())
    }
}

/// What the closed notch shows: a bead for every agent that runs, those that need you first, and for a few seconds
/// one for each that just finished. The mark and the words are the oldest run's and the busiest mood of them all, and
/// once every run is done they say so.
fn live(runs: &[Run], done: &[Finished], now_ms: u64) -> Option<AgentLive> {
    let mut waiting: Vec<&Run> = runs.iter().filter(|run| run.waiting).collect();
    waiting.sort_by_key(|run| (run.waiting_since_ms.unwrap_or(run.since_ms), run.since_ms));
    let mut working: Vec<&Run> = runs.iter().filter(|run| !run.waiting).collect();
    working.sort_by_key(|run| run.since_ms);
    let key = |run: &Run| bead_key(run.provider, &run.session);
    let mut beads: Vec<Bead> = waiting.iter().map(|run| Bead { key: key(run), state: BeadState::Needs }).collect();
    beads.extend(working.iter().map(|run| Bead { key: key(run), state: BeadState::Working }));
    let mut ended: Vec<&Finished> = done
        .iter()
        .filter(|done| done.took >= SHOW_AFTER && now_ms.saturating_sub(done.ended_ms) < DONE_FOR_MS)
        .collect();
    ended.sort_by_key(|done| std::cmp::Reverse((done.ended_ms, done.id)));
    for done in &ended {
        let key = bead_key(done.provider, &done.session);
        if !beads.iter().any(|bead| bead.key == key) {
            beads.push(Bead { key, state: BeadState::Done { ended_ms: done.ended_ms } });
        }
    }
    let (Some(oldest), Some(newest)) =
        (runs.iter().min_by_key(|run| run.since_ms), runs.iter().max_by_key(|run| run.since_ms))
    else {
        let last = ended.first()?;
        return Some(AgentLive { beads, ..AgentLive::new(last.provider, Mood::Done, last.ended_ms, 0) });
    };
    let mood = if runs.iter().any(|run| run.waiting) {
        Mood::Waiting
    } else {
        newest.doing.or_else(|| runs.iter().find_map(|run| run.doing)).map_or(Mood::Thinking, Mood::Doing)
    };
    Some(AgentLive { beads, ..AgentLive::new(oldest.provider, mood, oldest.since_ms, runs.len()) })
}

/// The same agent's bead from working to done: its run and the turn it finished share one key.
fn bead_key(provider: Provider, session: &str) -> String {
    format!("{}:{session}", provider.key())
}

fn label_tick(due: Option<u64>, shown: bool, view: &AgentsView, now_ms: u64) -> (bool, Option<u64>) {
    let passed = shown && due.is_some_and(|due| now_ms >= due);
    let next = shown.then(|| next_label_change(view, now_ms)).flatten();
    (passed, next)
}

fn worked(run: &Run, now_ms: u64) -> Duration {
    Duration::from_millis(now_ms.saturating_sub(run.since_ms))
}

/// An AI client that is working shows as its live activity, ring and label, which a bead beside it would push to the
/// side. One that needs you still gets its bead, since a question is what the bead is for.
fn by_its_activity(run: &Run) -> bool {
    run.provider == Provider::Mcp && !run.waiting
}

/// Whether a finished run gets the "done" notice: the long ones, except an AI client's, whose own done says it.
fn announced(done: &Finished) -> bool {
    done.took >= SHOW_AFTER && done.provider != Provider::Mcp
}

fn fresh(finished: Vec<Finished>, seen: &mut u64) -> Vec<Finished> {
    let after = *seen;
    *seen = finished.iter().map(|done| done.id).max().unwrap_or(after).max(after);
    finished.into_iter().filter(|done| done.id > after).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::Provider;

    fn finished(id: u64) -> Finished {
        Finished {
            id,
            provider: Provider::Claude,
            session: "s".into(),
            project: "p".into(),
            message: String::new(),
            took: Duration::from_secs(30),
            ended_ms: 0,
        }
    }

    #[test]
    fn finished_run_announced_once() {
        let mut seen = 0;
        assert_eq!(fresh(vec![finished(1), finished(2)], &mut seen).len(), 2);
        assert!(fresh(vec![finished(1), finished(2)], &mut seen).is_empty());
        let later = fresh(vec![finished(2), finished(3)], &mut seen);
        assert_eq!((later.len(), later[0].id, seen), (1, 3, 3));
    }

    #[test]
    fn a_clients_done_is_said_once() {
        let long = Duration::from_secs(60);
        let by = |provider, took| Finished { provider, took, ..finished(1) };
        assert!(announced(&by(Provider::Claude, long)));
        assert!(!announced(&by(Provider::Claude, Duration::from_secs(3))), "a quick answer says nothing");
        assert!(!announced(&by(Provider::Mcp, long)), "the client's own notch_done already did");
    }

    #[test]
    fn a_working_client_is_its_activity_and_a_waiting_one_is_a_bead() {
        let mut client = run(1_000, false, None);
        (client.provider, client.session) = (Provider::Mcp, "mcp:Cursor".into());
        assert!(by_its_activity(&client), "its ring and label are the closed notch's main thing");
        client.waiting = true;
        assert!(!by_its_activity(&client), "a question that needs you gets a bead");
        assert!(!by_its_activity(&run(1_000, false, None)), "an agent's run is a bead as ever");
    }

    #[test]
    fn a_client_gets_a_bead_with_its_own_key() {
        let mut client = run(1_000, true, None);
        (client.provider, client.session) = (Provider::Mcp, "mcp:Cursor".into());
        let agents = live(&[client], &[], 10_000).unwrap();
        assert_eq!(
            agents.beads.iter().map(|bead| (bead.key.as_str(), bead.state)).collect::<Vec<_>>(),
            [("mcp:mcp:Cursor", BeadState::Needs)]
        );
        assert_eq!(agents.provider, Provider::Mcp, "its pearl initial, never another agent's mark");
    }

    fn run(since_ms: u64, waiting: bool, doing: Option<&'static str>) -> Run {
        Run {
            provider: Provider::Codex,
            session: "s".into(),
            project: "p".into(),
            since_ms,
            waiting,
            waiting_since_ms: waiting.then_some(since_ms),
            doing,
            window: None,
        }
    }

    #[test]
    fn open_page_wakes_for_ago_label() {
        let minute = 60_000;
        let view = AgentsView { running: Vec::new(), recent: vec![Finished { ended_ms: minute, ..finished(1) }] };
        let now = 5 * minute + 20_000;
        let (passed, due) = label_tick(None, true, &view, now);
        assert_eq!((passed, due), (false, Some(6 * minute)));
        assert_eq!(label_tick(due, true, &view, now + 1_000), (false, due));
        assert_eq!(label_tick(due, true, &view, 6 * minute), (true, Some(7 * minute)));
        assert_eq!(label_tick(due, false, &view, 6 * minute), (false, None), "a hidden page never wakes");
        let empty = AgentsView { running: Vec::new(), recent: Vec::new() };
        assert_eq!(label_tick(None, true, &empty, now), (false, None), "nothing recent, nothing to tick");
    }

    #[test]
    fn run_counts_from_turn_start() {
        let run = run(1_000, false, None);
        assert_eq!(worked(&run, 13_000), Duration::from_secs(12));
        assert_eq!(worked(&run, 500), Duration::ZERO);
    }

    fn session(mut run: Run, session: &str) -> Run {
        run.session = session.into();
        run
    }

    #[test]
    fn runs_share_one_mood() {
        assert_eq!(live(&[], &[], 0), None);
        let thinking = live(&[run(5, false, None)], &[], 0).unwrap();
        assert_eq!((thinking.mood, thinking.count), (Mood::Thinking, 1));
        let doing = live(&[run(9, false, None), run(3, false, Some("Editing"))], &[], 0).unwrap();
        assert_eq!((doing.mood, doing.since_ms, doing.count), (Mood::Doing("Editing"), 3, 2));
        let waiting = live(&[run(9, true, None), run(3, false, Some("Editing"))], &[], 0).unwrap();
        assert_eq!(waiting.mood, Mood::Waiting);
    }

    #[test]
    fn one_bead_per_agent_the_ones_that_need_you_first() {
        let runs = [
            session(run(1_000, false, None), "thinks"),
            session(run(2_000, true, None), "late"),
            session(run(3_000, true, None), "later"),
            session(run(500, false, Some("Editing")), "edits"),
        ];
        let agents = live(&runs, &[], 10_000).unwrap();
        let shown: Vec<(&str, BeadState)> = agents.beads.iter().map(|bead| (bead.key.as_str(), bead.state)).collect();
        assert_eq!(
            shown,
            [
                ("codex:late", BeadState::Needs),
                ("codex:later", BeadState::Needs),
                ("codex:edits", BeadState::Working),
                ("codex:thinks", BeadState::Working),
            ],
            "the longest wait leads, then the working ones, oldest turn first"
        );
        assert_eq!(agents.count, 4);
    }

    #[test]
    fn a_finished_run_turns_its_bead_jade_for_a_few_seconds() {
        let done = |id, session: &str, ended_ms| Finished { session: session.into(), ended_ms, ..finished(id) };
        let runs = [session(run(1_000, false, None), "still")];
        let ended = [done(1, "gone", 20_000), done(2, "old", 1_000)];
        let agents = live(&runs, &ended, 21_000).unwrap();
        let shown: Vec<(&str, BeadState)> = agents.beads.iter().map(|bead| (bead.key.as_str(), bead.state)).collect();
        assert_eq!(shown, [("codex:still", BeadState::Working), ("claude:gone", BeadState::Done { ended_ms: 20_000 })]);
        assert_eq!(agents.mood, Mood::Thinking, "the words stay with what still runs");

        // The same session starting again takes its bead back from the done one.
        let again = [session(run(20_500, false, None), "gone")];
        let key = |agent: &AgentLive| agent.beads.iter().map(|bead| bead.key.clone()).collect::<Vec<_>>();
        let same = [Finished { provider: Provider::Codex, ..done(1, "gone", 20_000) }];
        assert_eq!(key(&live(&again, &same, 21_000).unwrap()), ["codex:gone"]);

        // Once the last run is done, the notch says so, and lets go after the bead has had its time.
        let only = live(&[], &ended, 21_000).unwrap();
        assert_eq!((only.mood, only.count, only.provider), (Mood::Done, 0, Provider::Claude));
        assert_eq!(only.beads.len(), 1);
        assert_eq!(live(&[], &ended, 20_000 + DONE_FOR_MS), None);
        assert_eq!(
            live(&runs, &[Finished { took: Duration::from_secs(3), ..done(3, "quick", 20_900) }], 21_000)
                .unwrap()
                .beads
                .len(),
            1,
            "a quick answer never flickers the notch"
        );
    }
}
