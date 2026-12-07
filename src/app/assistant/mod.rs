//! The agents notchbase watches, all at once: their hooks, the questions they ask in the notch and the answers sent back.

pub(super) mod agents;
pub(super) mod connect;
mod mcp;
mod usage;
mod view;

use crate::assistant::{self, Hooks, Prompt, PromptKind, Provider, Question, Reply};
use crate::bridge::{Action, Ask, Choices};
use crate::config::{AgentConfig, Config};

use super::App;
use super::config::{assistant_of, hooked, watched};
use super::preview::previewing;

const NOT_SAVED: &str = "Couldn't save the setting";
const NOT_CONNECTED: &str = "Couldn't connect questions";
const NOT_LISTENING: &str = "questions in the notch are unavailable: couldn't open a local port";
const TRUST_CODEX: &str = "Open Codex and run /hooks to trust notchbase";
const MCP_PREFIX: &str = "mcp__";

impl App {
    pub(super) fn start_assistant(&mut self) {
        if !self.inbox.running() {
            eprintln!("notchbase: {NOT_LISTENING}");
        }
        self.connect_assistant(&[], &[], false);
    }

    /// Turns one agent on or off, leaving the others as they are.
    pub(super) fn set_agent(&mut self, provider: Provider, on: bool) {
        if watched(self.config.config()).contains(&provider) == on {
            return;
        }
        let was = self.hooked_providers();
        let saved = self.config.update(|config| {
            if on && !config.assistant.enabled {
                // Nothing was on. Turning one agent on mustn't bring back the one chosen before.
                for other in Provider::all() {
                    config.assistant.agents.insert(other.key().to_owned(), AgentConfig { enabled: false });
                }
                config.assistant.enabled = true;
            }
            config.assistant.agents.insert(provider.key().to_owned(), AgentConfig { enabled: on });
        });
        if let Err(err) = saved {
            self.report(NOT_SAVED, err);
        }
        self.tabs = super::tools::tabs(self.config.config(), self.tools.hosts());
        let added = [provider].into_iter().filter(|_| on).collect::<Vec<_>>();
        self.connect_assistant(&was, &added, true);
        self.redraw_notch();
    }

    pub(super) fn set_questions_in_notch(&mut self, on: bool) {
        self.set_hooked(|config| config.assistant.questions_in_notch = on);
    }

    pub(super) fn set_progress_in_notch(&mut self, on: bool) {
        self.set_hooked(|config| config.assistant.progress_in_notch = on);
    }

    fn set_hooked(&mut self, change: impl FnOnce(&mut crate::config::Config)) {
        let was = self.hooked_providers();
        if let Err(err) = self.config.update(change) {
            self.report(NOT_SAVED, err);
        }
        self.connect_assistant(&was, &[], true);
        self.redraw_notch();
    }

    /// The agents whose hooks are in place now.
    pub(super) fn hooked_providers(&self) -> Vec<Provider> {
        hooked(self.config.config()).into_iter().map(|(provider, _)| provider).collect()
    }

    /// The agent whose plan usage the Stats page shows.
    pub(super) fn assistant(&self) -> Option<Provider> {
        assistant_of(self.config.config())
    }

    pub(super) fn answer(&mut self, id: u64, reply: Reply) -> Option<Action> {
        if self.pinned_prompt == Some(id) {
            self.pinned_prompt = None;
        }
        let next = follow_up(&reply, self.inbox.window_of(id));
        self.inbox.reply(id, reply);
        self.sync_prompts();
        next
    }

    pub(super) fn show_prompt(&mut self, id: u64) {
        self.pinned_prompt = Some(id);
        self.show_prompts();
    }

    pub(super) fn sync_prompts(&mut self) {
        self.refresh_prompts(false);
    }

    fn refresh_prompts(&mut self, force: bool) {
        if moved_on(self.inbox.version(), &mut self.prompts_seen, force) {
            self.show_prompts();
        }
    }

    fn show_prompts(&mut self) {
        let prompts = self.inbox.prompts();
        self.pinned_prompt = self.pinned_prompt.filter(|id| prompts.iter().any(|prompt| prompt.id == *id));
        let questions = self.config.config().assistant.questions_in_notch;
        let ask = shown_ask(&prompts, self.pinned_prompt, questions);
        self.update_notch(|notch| notch.show_ask(ask.clone()));
    }

    /// Brings the board and every agent's hooks in line with the settings: hooks for each agent that's on, and none
    /// left behind for one that isn't. `was` are the agents hooked before, `added` the ones just switched on, whose
    /// problems are always shown, and `announce` says whether to speak up about the others.
    pub(super) fn connect_assistant(&mut self, was: &[Provider], added: &[Provider], announce: bool) {
        let hooked = hooked(self.config.config());
        for provider in Provider::all() {
            self.inbox.set_enabled(provider, hooked.iter().any(|(on, _)| *on == provider));
        }
        // AI clients that reach the notch through `notchbase mcp` follow the assistant's master switch, whichever agents
        // are on, and their questions only while questions may go in the notch.
        let config = self.config.config();
        self.inbox.set_enabled(Provider::Mcp, serves_mcp(config));
        self.inbox.allow_mcp_questions(config.assistant.questions_in_notch);
        if manages_hooks() {
            for provider in was.iter().filter(|provider| !hooked.iter().any(|(on, _)| on == *provider)) {
                if let Err(err) = assistant::uninstall(*provider) {
                    eprintln!("notchbase: couldn't remove {} hooks: {err}", provider.app());
                }
            }
            for (provider, hooks) in hooked {
                self.install_hooks(provider, hooks, announce, added.contains(&provider));
            }
            self.sync_statusline();
        }
        self.refresh_prompts(true);
    }

    /// Claude Code's status line carries Claude's exact plan usage: ours is in place while Claude is on, with theirs
    /// chained after it, and out again, theirs restored, when it isn't.
    fn sync_statusline(&self) {
        let on = watched(self.config.config()).contains(&Provider::Claude);
        let done = if on { assistant::install_statusline() } else { assistant::uninstall_statusline() };
        if let Err(err) = done {
            eprintln!("notchbase: couldn't set up Claude Code's status line: {err}");
        }
    }

    fn install_hooks(&mut self, provider: Provider, hooks: Hooks, announce: bool, added: bool) {
        let fresh = !assistant::installed(provider, hooks);
        // An agent that isn't installed here is only worth a word when it was just switched on.
        let speak = added || (announce && assistant::detected(provider));
        match assistant::install(provider, hooks) {
            Ok(()) if fresh && speak && provider == Provider::Codex => self.notify(TRUST_CODEX),
            Ok(()) => {}
            Err(err) if speak => self.report(NOT_CONNECTED, err),
            Err(err) => eprintln!("notchbase: {NOT_CONNECTED}: {err}"),
        }
    }
}

/// Whether AI clients of `notchbase mcp` are served: while the assistant is on, with or without an agent switched on.
pub(super) fn serves_mcp(config: &Config) -> bool {
    config.assistant.enabled
}

/// Whether live activities show in the closed notch, for the agents and for the AI clients alike.
pub(super) fn shows_progress(config: &Config) -> bool {
    config.assistant.enabled && config.assistant.progress_in_notch
}

fn manages_hooks() -> bool {
    !previewing()
}

fn follow_up(reply: &Reply, window: Option<u32>) -> Option<Action> {
    window.filter(|_| *reply == Reply::InApp).map(Action::FocusWindow)
}

fn moved_on(version: u64, seen: &mut u64, force: bool) -> bool {
    let moved = force || version != *seen;
    *seen = version;
    moved
}

fn shown_ask(prompts: &[Prompt], pinned: Option<u64>, questions: bool) -> Option<Ask> {
    pinned_ask(prompts, pinned).or_else(|| questions.then(|| next_ask(prompts)).flatten())
}

fn next_ask(prompts: &[Prompt]) -> Option<Ask> {
    let shown = askable(prompts);
    let first = shown.first()?;
    Some(ask_for(first, shown.len() - 1))
}

fn pinned_ask(prompts: &[Prompt], pinned: Option<u64>) -> Option<Ask> {
    let shown = askable(prompts);
    let pinned = shown.iter().find(|prompt| Some(prompt.id) == pinned)?;
    Some(ask_for(pinned, shown.len() - 1))
}

fn askable(prompts: &[Prompt]) -> Vec<&Prompt> {
    prompts.iter().filter(|prompt| !matches!(prompt.kind, PromptKind::Finished { .. })).collect()
}

pub(super) fn title_of(prompt: &Prompt) -> String {
    ask_for(prompt, 0).title
}

fn ask_for(prompt: &Prompt, waiting: usize) -> Ask {
    let context = match &prompt.agent {
        Some(agent) => format!("{} \u{b7} {agent}", prompt.project),
        None => prompt.project.clone(),
    };
    let (title, detail, choices) = match &prompt.kind {
        PromptKind::Permission { tool, detail, always } => {
            let detail = Some(detail.clone()).filter(|d| !d.is_empty());
            (permission_title(tool), detail, Choices::Permission { always: *always })
        }
        PromptKind::Questions { questions, answerable: true } => {
            (first_text(questions), None, Choices::Questions(questions.clone()))
        }
        PromptKind::Questions { questions, answerable: false } => {
            let labels: Vec<&str> = questions
                .iter()
                .take(1)
                .flat_map(|question| &question.offers)
                .map(|offer| offer.label.as_str())
                .collect();
            (first_text(questions), (!labels.is_empty()).then(|| labels.join(" \u{b7} ")), Choices::Elsewhere)
        }
        PromptKind::Attention { message } | PromptKind::Finished { message } => {
            (message.clone(), None, Choices::Elsewhere)
        }
    };
    Ask { id: prompt.id, provider: prompt.provider, context, title, detail, choices, waiting }
}

fn first_text(questions: &[Question]) -> String {
    questions.first().map(|question| question.text.clone()).unwrap_or_default()
}

fn permission_title(tool: &str) -> String {
    let title = match tool {
        "Bash" | "shell" | "exec_command" | "local_shell" => "Run this command?",
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "apply_patch" => "Change this file?",
        "Read" => "Read this file?",
        "WebFetch" => "Open this page?",
        "WebSearch" => "Search the web?",
        tool => return format!("Allow {}?", readable_tool(tool)),
    };
    title.to_owned()
}

fn readable_tool(tool: &str) -> String {
    tool.strip_prefix(MCP_PREFIX).map_or_else(|| tool.to_owned(), |rest| rest.replace("__", " ").replace('_', " "))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::assistant::Offer;

    fn prompt(id: u64, kind: PromptKind) -> Prompt {
        Prompt {
            id,
            provider: Provider::Claude,
            session: "s".into(),
            project: "notchbase".into(),
            agent: None,
            kind,
            at: Instant::now(),
        }
    }

    fn question(options: &[&str], answerable: bool) -> PromptKind {
        let offers = options.iter().map(|label| Offer { label: (*label).into(), detail: String::new() }).collect();
        let question = Question { header: String::new(), text: "Ship it?".into(), offers, multi: false };
        PromptKind::Questions { questions: vec![question], answerable }
    }

    #[test]
    fn permissions_get_allow_or_deny() {
        let bash = PromptKind::Permission { tool: "Bash".into(), detail: "cargo test".into(), always: true };
        let ask = next_ask(&[prompt(1, bash)]).unwrap();
        assert_eq!((ask.title.as_str(), ask.detail.as_deref()), ("Run this command?", Some("cargo test")));
        assert_eq!(ask.choices, Choices::Permission { always: true });
        let mcp =
            PromptKind::Permission { tool: "mcp__github__create_issue".into(), detail: String::new(), always: false };
        let ask = next_ask(&[prompt(2, mcp)]).unwrap();
        assert_eq!((ask.title.as_str(), ask.detail), ("Allow github create issue?", None));
    }

    #[test]
    fn questions_answered_in_notch() {
        let four = next_ask(&[prompt(1, question(&["A", "B", "C", "D"], true))]).unwrap();
        let Choices::Questions(questions) = &four.choices else { panic!("questions") };
        assert_eq!((four.title.as_str(), questions[0].offers.len()), ("Ship it?", 4));
        let codex = next_ask(&[prompt(1, question(&["A", "B", "C"], false))]).unwrap();
        assert_eq!((codex.choices, codex.detail.as_deref()), (Choices::Elsewhere, Some("A \u{b7} B \u{b7} C")));
    }

    #[test]
    fn a_client_question_names_the_client_and_only_offers_its_options() {
        let mut asked = prompt(1, question(&["Deploy", "Not yet"], true));
        (asked.provider, asked.project, asked.session) =
            (Provider::Mcp, "Claude Desktop".into(), "mcp:Claude Desktop".into());
        let ask = next_ask(&[asked]).unwrap();
        assert_eq!(
            (ask.provider, ask.context.as_str(), ask.title.as_str()),
            (Provider::Mcp, "Claude Desktop", "Ship it?")
        );
        let Choices::Questions(questions) = &ask.choices else { panic!("an answerable question, never a permission") };
        assert_eq!(questions[0].offers.len(), 2);
        assert_eq!(assistant::Provider::Mcp.approvals(), assistant::Approvals::Questions);
    }

    #[test]
    fn finished_turns_dont_pop() {
        let done = prompt(1, PromptKind::Finished { message: "Done".into() });
        assert_eq!(next_ask(std::slice::from_ref(&done)), None);
        let waiting = prompt(2, PromptKind::Attention { message: "Claude needs input".into() });
        let later = prompt(3, question(&["Yes", "No"], true));
        let ask = next_ask(&[done, waiting, later]).unwrap();
        assert_eq!((ask.id, ask.waiting), (2, 1));
    }

    #[test]
    fn pinned_prompt_jumps_queue() {
        let first = prompt(1, PromptKind::Attention { message: "Claude needs input".into() });
        let second = prompt(2, question(&["Yes", "No"], true));
        let finished = prompt(3, PromptKind::Finished { message: "Done".into() });
        let prompts = [first, second, finished];
        let ask = pinned_ask(&prompts, Some(2)).unwrap();
        assert_eq!((ask.id, ask.title.as_str(), ask.waiting), (2, "Ship it?", 1));
        assert_eq!(pinned_ask(&prompts, Some(3)), None, "a finished turn is never asked");
        assert_eq!(pinned_ask(&prompts, Some(9)), None);
        assert_eq!(pinned_ask(&prompts, None), None);
        assert_eq!(title_of(&prompts[0]), "Claude needs input");
    }

    #[test]
    fn ai_clients_follow_the_master_switch_alone() {
        let mut config = Config::default();
        config.assistant.agents.insert("claude".into(), AgentConfig { enabled: false });
        assert!(watched(&config).is_empty());
        assert!(serves_mcp(&config), "no agent on, and the clients are still served");
        config.assistant.enabled = false;
        assert!(!serves_mcp(&config));
        config.assistant.enabled = true;
        config.assistant.agents.insert("claude".into(), AgentConfig { enabled: true });
        config.assistant.questions_in_notch = false;
        assert!(serves_mcp(&config), "questions off refuses only their questions, not the clients");
    }

    #[test]
    fn progress_in_the_notch_decides_live_activities_for_everyone() {
        let mut config = Config::default();
        assert!(shows_progress(&config));
        config.assistant.agents.insert("claude".into(), AgentConfig { enabled: false });
        assert!(shows_progress(&config), "an AI client's progress needs no agent on");
        config.assistant.progress_in_notch = false;
        assert!(!shows_progress(&config));
        config.assistant.progress_in_notch = true;
        config.assistant.enabled = false;
        assert!(!shows_progress(&config));
    }

    #[test]
    fn setting_change_resyncs() {
        let mut seen = 4;
        assert!(!moved_on(4, &mut seen, false));
        assert!(moved_on(4, &mut seen, true), "turning questions off must take the open ask down");
        assert!(moved_on(5, &mut seen, false));
        assert_eq!(seen, 5);
        assert!(!moved_on(5, &mut seen, false));
    }

    #[test]
    fn answer_brings_window_forward() {
        assert_eq!(follow_up(&Reply::InApp, Some(42)), Some(Action::FocusWindow(42)));
        assert_eq!(follow_up(&Reply::InApp, None), None, "no known window, nothing more to do");
        assert_eq!(follow_up(&Reply::Allow, Some(42)), None, "answered in the notch, the window stays put");
        assert_eq!(follow_up(&Reply::Answers(vec![vec![0]]), Some(42)), None);
    }

    #[test]
    fn questions_off_shows_pinned_only() {
        let prompts = [prompt(1, question(&["Yes", "No"], true))];
        assert_eq!(shown_ask(&prompts, None, true).map(|ask| ask.id), Some(1));
        assert_eq!(shown_ask(&prompts, None, false), None);
        assert_eq!(shown_ask(&prompts, Some(1), false).map(|ask| ask.id), Some(1));
    }
}
