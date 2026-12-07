//! The app's side of `notchbase mcp`: what an AI client's tool calls do here. A notice, progress or done goes onto a
//! small queue the app drains (the server thread never touches the UI), a client with work in progress gets a run on
//! the board like any other agent, and an ask is a held question prompt whose answer can only be one of its options.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use super::mcp::proto::{self, Desk, Reply, Status, Tone};
use super::prompt::{Offer, PromptKind, Question};
use super::provider::Provider;
use super::server::{POLL, Shared};
use super::wire::{Answer, Event, Signal};
use crate::poll::lock;

/// Events waiting for the app. A full queue drops the oldest progress first, and a done only when nothing else is left.
const QUEUE: usize = 64;
/// Questions open at once, over every client.
const MAX_OPEN_ASKS: usize = 3;
/// Live activities one client may have, and clients that may.
const MAX_IDS: usize = 16;
const MAX_CLIENTS: usize = 32;
/// A progress nobody updates for this long is forgotten, so a client that crashed leaves nothing behind.
const FORGET_AFTER: Duration = Duration::from_secs(10 * 60);
const OFF: &str = "notchbase's assistant is switched off in Settings";
const BUSY: &str = "too many questions are open in the notch";
const NO_QUESTIONS: &str = "questions in the notch are switched off in Settings";
const WORKING: &str = "progress";

/// How a notice looks: pearl, jade, honey or garnet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpTone {
    Info,
    Success,
    Warning,
    Error,
}

/// What an AI client asked the notch to show. `client` is the name it gave when it connected.
#[derive(Clone, Debug, PartialEq)]
pub enum McpEvent {
    Notice {
        client: String,
        title: String,
        body: String,
        tone: McpTone,
    },
    /// A live activity, updated in place under `id`. No fraction means no known end.
    Progress {
        client: String,
        id: String,
        label: String,
        fraction: Option<f64>,
    },
    /// Ends the live activity `id`, if there is one, with a result.
    Done {
        client: String,
        id: String,
        title: String,
        detail: String,
        ok: bool,
    },
}

impl McpEvent {
    fn key(&self) -> Option<(&str, &str)> {
        match self {
            Self::Progress { client, id, .. } | Self::Done { client, id, .. } => Some((client, id)),
            Self::Notice { .. } => None,
        }
    }
}

impl From<Tone> for McpTone {
    fn from(tone: Tone) -> Self {
        match tone {
            Tone::Info => Self::Info,
            Tone::Success => Self::Success,
            Tone::Warning => Self::Warning,
            Tone::Error => Self::Error,
        }
    }
}

#[derive(Default)]
struct Client {
    /// The live activities it has open, each with when it was last heard.
    ids: HashMap<String, Instant>,
    asks: usize,
}

impl Client {
    fn idle(&self) -> bool {
        self.ids.is_empty() && self.asks == 0
    }
}

#[derive(Default)]
struct State {
    events: VecDeque<McpEvent>,
    clients: HashMap<String, Client>,
    /// The last time stamp handed out, so two events never share one and a run that ended can start again.
    last_ms: u64,
    next_key: u64,
}

#[derive(Default)]
pub(super) struct Hub {
    state: Mutex<State>,
    /// Set while the questions-in-the-notch setting is off: a question nobody would see is refused, not left to time out.
    questions_off: AtomicBool,
}

impl Hub {
    pub(super) fn drain(&self) -> Vec<McpEvent> {
        lock(&self.state).events.drain(..).collect()
    }

    pub(super) fn allow_questions(&self, allowed: bool) {
        self.questions_off.store(!allowed, Ordering::SeqCst);
    }

    pub(super) fn clear(&self) {
        *lock(&self.state) = State::default();
    }

    fn stamp(&self) -> u64 {
        let mut state = lock(&self.state);
        state.last_ms = notchbase_sdk::now_ms().max(state.last_ms + 1);
        state.last_ms
    }

    fn key(&self) -> u64 {
        let mut state = lock(&self.state);
        state.next_key += 1;
        state.next_key
    }

    fn push(&self, event: McpEvent) {
        let mut state = lock(&self.state);
        let events = &mut state.events;
        // Progress for an activity replaces the one still waiting for it, unless a done came in between.
        if matches!(event, McpEvent::Progress { .. }) {
            let newest = events.iter_mut().rev().find(|waiting| waiting.key() == event.key());
            if let Some(waiting @ McpEvent::Progress { .. }) = newest {
                *waiting = event;
                return;
            }
        }
        if events.len() >= QUEUE {
            let drop = events.iter().position(|waiting| matches!(waiting, McpEvent::Progress { .. })).unwrap_or(0);
            events.remove(drop);
        }
        events.push_back(event);
    }

    /// Notes that `client` is working on `id`. False when it has too many, so nothing is tracked or shown for it.
    fn working(&self, client: &str, id: &str, now: Instant) -> bool {
        let mut state = lock(&self.state);
        state.clients.retain(|_, known| {
            known.ids.retain(|_, heard| now.duration_since(*heard) < FORGET_AFTER);
            !known.idle()
        });
        if !state.clients.contains_key(client) && state.clients.len() >= MAX_CLIENTS {
            return false;
        }
        let known = state.clients.entry(client.to_owned()).or_default();
        if !known.ids.contains_key(id) && known.ids.len() >= MAX_IDS {
            return false;
        }
        known.ids.insert(id.to_owned(), now);
        true
    }

    /// Ends `id`. Returns whether it was open, and whether the client now has nothing left going on.
    fn finished(&self, client: &str, id: &str) -> (bool, bool) {
        let mut state = lock(&self.state);
        let Some(known) = state.clients.get_mut(client) else {
            return (false, false);
        };
        let was = known.ids.remove(id).is_some();
        let idle = known.idle();
        if idle {
            state.clients.remove(client);
        }
        (was, idle)
    }

    fn asking(&self, client: &str) -> bool {
        let mut state = lock(&self.state);
        if !state.clients.contains_key(client) && state.clients.len() >= MAX_CLIENTS {
            return false;
        }
        state.clients.entry(client.to_owned()).or_default().asks += 1;
        true
    }

    /// Ends one ask. True when the client has nothing else going on.
    fn asked(&self, client: &str) -> bool {
        let mut state = lock(&self.state);
        let Some(known) = state.clients.get_mut(client) else {
            return true;
        };
        known.asks = known.asks.saturating_sub(1);
        let idle = known.idle();
        if idle {
            state.clients.remove(client);
        }
        idle
    }
}

/// The desk for one connection: it answers a single request from the app's server.
pub(super) struct AppDesk<'a> {
    shared: &'a Shared,
    hung_up: Cell<bool>,
}

impl<'a> AppDesk<'a> {
    pub(super) fn new(shared: &'a Shared) -> Self {
        Self { shared, hung_up: Cell::new(false) }
    }

    /// Whether the client went away while its question was open, so no reply should be written.
    pub(super) fn hung_up(&self) -> bool {
        self.hung_up.get()
    }

    pub(super) fn off() -> Reply {
        Reply::Refused { reason: OFF.to_owned() }
    }

    fn event(&self, client: &str, started_ms: u64, signal: Signal) -> Event {
        Event {
            provider: Provider::Mcp,
            session: session(client),
            agent: None,
            agent_type: None,
            // The board names a run after the last part of its folder, and a client's name is what to show here.
            cwd: client.replace(['/', '\\'], "-"),
            started_ms,
            window: None,
            signal,
        }
    }

    fn tell(&self, client: &str, signal: Signal) {
        let event = self.event(client, self.shared.hub.stamp(), signal);
        self.shared.change(|board| board.apply(event, Instant::now()));
    }

    fn queued(&self, event: McpEvent) {
        self.shared.hub.push(event);
        self.shared.woke();
    }
}

impl Desk for AppDesk<'_> {
    fn notify(&self, client: &str, title: &str, body: &str, tone: Tone) {
        self.queued(McpEvent::Notice {
            client: client.trim().to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            tone: tone.into(),
        });
    }

    fn progress(&self, client: &str, id: &str, label: &str, fraction: Option<f64>) {
        let client = client.trim();
        if !self.shared.hub.working(client, id, Instant::now()) {
            return;
        }
        // The client has a run on the board while it works, so it shows with the other agents.
        self.tell(client, Signal::ToolStarted { tool: WORKING.to_owned() });
        self.queued(McpEvent::Progress {
            client: client.to_owned(),
            id: id.to_owned(),
            label: label.to_owned(),
            fraction,
        });
    }

    fn done(&self, client: &str, id: &str, title: &str, detail: &str, status: Status) {
        let client = client.trim();
        let (was, idle) = self.shared.hub.finished(client, id);
        if was && idle {
            self.tell(client, Signal::TurnEnded { message: title.to_owned() });
        }
        self.queued(McpEvent::Done {
            client: client.to_owned(),
            id: id.to_owned(),
            title: title.to_owned(),
            detail: detail.to_owned(),
            ok: status == Status::Ok,
        });
    }

    fn ask(
        &self,
        client: &str,
        question: &str,
        options: &[String],
        deadline: Instant,
        gone: &dyn Fn() -> bool,
    ) -> Reply {
        let client = client.trim();
        if self.shared.hub.questions_off.load(Ordering::SeqCst) {
            return Reply::Refused { reason: NO_QUESTIONS.to_owned() };
        }
        let offers = options.iter().map(|label| Offer { label: label.clone(), detail: String::new() }).collect();
        // The client is named in the prompt's source line, so the question carries no header of its own.
        let questions = vec![Question { header: String::new(), text: question.to_owned(), offers, multi: false }];
        let prompt = PromptKind::Questions { questions, answerable: true };
        let signal = Signal::Ask { key: self.shared.hub.key(), prompt };
        let event = self.event(client, self.shared.hub.stamp(), signal);
        let held = self.shared.change(|board| {
            if !board.enabled(Provider::Mcp) {
                return Err(Self::off());
            }
            if board.holding(Provider::Mcp) >= MAX_OPEN_ASKS {
                return Err(Reply::Refused { reason: BUSY.to_owned() });
            }
            board.apply(event, Instant::now()).ok_or_else(Self::off)
        });
        let held = match held {
            Ok(held) => held,
            Err(refused) => return refused,
        };
        if !self.shared.hub.asking(client) {
            self.shared.change(|board| board.forget(held.id));
            return Reply::Refused { reason: BUSY.to_owned() };
        }
        let reply = loop {
            match held.answers.recv_timeout(POLL) {
                Ok(Answer::Answers { picks }) => break Some(answered(&picks)),
                // Anything else, an allow or a deny included, is no answer: an option is the only thing that counts.
                Ok(_) | Err(RecvTimeoutError::Disconnected) => break Some(Reply::Dismissed),
                Err(RecvTimeoutError::Timeout) if self.shared.stopping() => break Some(Reply::Dismissed),
                Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => break Some(Reply::TimedOut),
                Err(RecvTimeoutError::Timeout) if gone() => break None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        self.shared.change(|board| board.forget(held.id));
        if self.shared.hub.asked(client) {
            // Nothing is going on for this client any more, so its run leaves the board and the beads.
            self.tell(client, Signal::Idle);
        }
        reply.unwrap_or_else(|| {
            self.hung_up.set(true);
            Reply::Dismissed
        })
    }
}

fn session(client: &str) -> String {
    format!("mcp:{}", client.trim())
}

fn answered(picks: &[Vec<usize>]) -> Reply {
    match picks {
        [pick] => match pick.as_slice() {
            [index] => Reply::Answered { index: *index },
            _ => Reply::Dismissed,
        },
        _ => Reply::Dismissed,
    }
}

/// What a request does, for callers that only have the request: the desk is built per connection by the server.
pub(super) fn serve(shared: &Shared, request: &proto::Request, gone: &dyn Fn() -> bool) -> (Reply, bool) {
    let desk = AppDesk::new(shared);
    let reply = proto::serve(&desk, request, gone);
    (reply, desk.hung_up())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(n: usize) -> McpEvent {
        McpEvent::Notice { client: "c".into(), title: format!("n{n}"), body: String::new(), tone: McpTone::Info }
    }

    fn progress(id: &str, fraction: f64) -> McpEvent {
        McpEvent::Progress { client: "c".into(), id: id.into(), label: "l".into(), fraction: Some(fraction) }
    }

    fn done(id: &str) -> McpEvent {
        McpEvent::Done { client: "c".into(), id: id.into(), title: "t".into(), detail: String::new(), ok: true }
    }

    #[test]
    fn progress_for_one_activity_replaces_the_waiting_one() {
        let hub = Hub::default();
        hub.push(progress("a", 0.1));
        hub.push(progress("b", 0.5));
        hub.push(progress("a", 0.9));
        assert_eq!(hub.drain(), [progress("a", 0.9), progress("b", 0.5)]);
        assert!(hub.drain().is_empty(), "draining empties the queue");
    }

    #[test]
    fn a_done_is_never_folded_into_progress() {
        let hub = Hub::default();
        hub.push(progress("a", 0.1));
        hub.push(done("a"));
        hub.push(progress("a", 0.2));
        assert_eq!(hub.drain(), [progress("a", 0.1), done("a"), progress("a", 0.2)]);
    }

    #[test]
    fn a_full_queue_drops_progress_before_anything_else() {
        let hub = Hub::default();
        hub.push(done("first"));
        hub.push(progress("p", 0.5));
        for n in 0..QUEUE - 2 {
            hub.push(notice(n));
        }
        hub.push(notice(1000));
        let events = hub.drain();
        assert_eq!(events.len(), QUEUE);
        assert!(!events.contains(&progress("p", 0.5)), "the progress went, nothing else");
        assert_eq!(events[0], done("first"));
        assert_eq!(events.last(), Some(&notice(1000)));
    }

    #[test]
    fn with_no_progress_left_the_oldest_goes() {
        let hub = Hub::default();
        for n in 0..QUEUE + 3 {
            hub.push(notice(n));
        }
        let events = hub.drain();
        assert_eq!((events.len(), events.first()), (QUEUE, Some(&notice(3))));
    }

    #[test]
    fn a_client_is_idle_once_its_work_and_questions_are_over() {
        let hub = Hub::default();
        let now = Instant::now();
        assert!(hub.working("c", "a", now) && hub.working("c", "b", now));
        assert_eq!(hub.finished("c", "a"), (true, false), "b is still going");
        assert!(hub.asking("c"));
        assert_eq!(hub.finished("c", "b"), (true, false), "a question is still open");
        assert!(hub.asked("c"));
        assert_eq!(hub.finished("c", "b"), (false, false), "nothing is left to end");
        assert!(hub.asking("c") && hub.asked("c"), "an ask alone leaves it idle again");
        assert_eq!(hub.finished("c", "never"), (false, false));
    }

    #[test]
    fn what_nobody_updates_is_forgotten() {
        let hub = Hub::default();
        let start = Instant::now();
        assert!(hub.working("crashed", "a", start));
        assert!(hub.working("other", "x", start + FORGET_AFTER));
        assert_eq!(hub.finished("crashed", "a"), (false, false), "forgotten after ten silent minutes");
    }

    #[test]
    fn a_client_has_at_most_so_many_activities() {
        let hub = Hub::default();
        let now = Instant::now();
        for n in 0..MAX_IDS {
            assert!(hub.working("c", &format!("id{n}"), now));
        }
        assert!(!hub.working("c", "one-too-many", now));
        assert!(hub.working("c", "id0", now), "one it has already can always be updated");
        for n in 0..MAX_CLIENTS - 1 {
            assert!(hub.working(&format!("client{n}"), "a", now));
        }
        assert!(!hub.working("one-client-too-many", "a", now));
    }

    #[test]
    fn stamps_only_go_up() {
        let hub = Hub::default();
        let stamps: Vec<u64> = (0..50).map(|_| hub.stamp()).collect();
        assert!(stamps.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn only_one_pick_of_one_question_answers() {
        assert_eq!(answered(&[vec![2]]), Reply::Answered { index: 2 });
        assert_eq!(answered(&[vec![0, 1]]), Reply::Dismissed);
        assert_eq!(answered(&[]), Reply::Dismissed);
        assert_eq!(answered(&[vec![0], vec![1]]), Reply::Dismissed);
    }
}
