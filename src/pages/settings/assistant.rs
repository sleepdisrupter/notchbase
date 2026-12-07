//! The Assistant view: a switch for every agent notchbase can watch, and whether their questions and progress show in
//! the notch.

use egui::{Id, Rect};

use super::rows::{Row, Toggle, toggled};
use super::search::Said;
use crate::assistant::{Approvals, Provider};
use crate::bridge::{Action, AgentSwitch, PanelData};
use crate::pages::PageCtx;

mod connect;

pub(super) use connect::{Section, TITLE as CONNECT_TITLE};

const OFF: &str = "Off";
const QUESTIONS: &str = "Questions in the notch";
const PROGRESS: &str = "Progress in the notch";
const NOT_FOUND: &str = "Not found on this computer";
const NONE_ON: &str = "Turn on an agent to use this";
const AGENT_WORDS: &str = "assistant ai agent coding hooks watch";
const SEVERAL: usize = 3;
const CONNECT_DETAIL: &str = "Add it to every AI on this computer";
const CONNECT_WORDS: &str =
    "mcp server connect install setup ai apps clients cursor claude codex gemini windsurf zed vscode";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AssistantRow {
    Agent(Provider),
    Questions,
    Progress,
}

/// "Add notchbase to your AIs" as the search reads it. Its row in the Assistant view is a section of its own; a result
/// opens that view.
pub(super) fn connect_said() -> Said {
    Said { title: CONNECT_TITLE.to_owned(), detail: CONNECT_DETAIL.to_owned(), words: CONNECT_WORDS }
}

/// A switch for each agent, then the two that apply to all of them.
pub(super) fn rows() -> Vec<AssistantRow> {
    let agents = Provider::all().map(AssistantRow::Agent);
    agents.chain([AssistantRow::Questions, AssistantRow::Progress]).collect()
}

impl AssistantRow {
    pub(super) fn said(self, data: &PanelData) -> Said {
        let any = data.assistants.iter().any(|agent| agent.on);
        let (title, detail, words) = match self {
            AssistantRow::Agent(provider) => (provider.app(), agent_detail(&switch(data, provider)), AGENT_WORDS),
            AssistantRow::Questions => {
                (QUESTIONS, questions_detail(data.assistants).to_owned(), "prompts permission answer")
            }
            AssistantRow::Progress => (PROGRESS, progress_detail(any).to_owned(), "working done live"),
        };
        Said { title: title.to_owned(), detail, words }
    }

    pub(super) fn paint(self, ctx: &mut PageCtx<'_>, rect: Rect, data: &PanelData, live: bool) -> Option<Action> {
        let any = data.assistants.iter().any(|agent| agent.on);
        match self {
            AssistantRow::Agent(provider) => {
                let agent = switch(data, provider);
                let detail = agent_detail(&agent);
                let row = Row { rect, title: provider.app(), detail: &detail };
                let toggle =
                    Toggle { id: Id::new(("notchbase.settings.agent", provider.key())), on: agent.on, enabled: live };
                toggled(ctx, &row, &toggle).then_some(Action::SetAgent(provider, !agent.on))
            }
            AssistantRow::Questions => {
                let row = Row { rect, title: QUESTIONS, detail: questions_detail(data.assistants) };
                let on = data.questions_in_notch && any;
                let toggle = Toggle { id: Id::new("notchbase.settings.questions"), on, enabled: live && any };
                toggled(ctx, &row, &toggle).then_some(Action::SetQuestionsInNotch(!data.questions_in_notch))
            }
            AssistantRow::Progress => {
                let row = Row { rect, title: PROGRESS, detail: progress_detail(any) };
                let on = data.progress_in_notch && any;
                let toggle = Toggle { id: Id::new("notchbase.settings.progress"), on, enabled: live && any };
                toggled(ctx, &row, &toggle).then_some(Action::SetProgressInNotch(!data.progress_in_notch))
            }
        }
    }
}

/// The tile's line: the agents that are on, and what of them shows when not everything does.
pub(super) fn summary(agents: &[AgentSwitch], questions: bool, progress: bool) -> String {
    let on: Vec<&str> = agents.iter().filter(|agent| agent.on).map(|agent| agent.provider.title()).collect();
    if on.is_empty() {
        return OFF.to_owned();
    }
    let names = if on.len() >= SEVERAL { format!("{} agents", on.len()) } else { on.join(" \u{b7} ") };
    let shows = match (questions, progress) {
        (true, true) => return names,
        (true, false) => "questions only",
        (false, true) => "progress only",
        (false, false) => "usage only",
    };
    format!("{names} \u{b7} {shows}")
}

fn switch(data: &PanelData, provider: Provider) -> AgentSwitch {
    data.assistants.iter().find(|agent| agent.provider == provider).copied().unwrap_or(AgentSwitch {
        provider,
        on: false,
        found: false,
    })
}

/// What the switch's agent is: found here or not, what the notch can do for it, and for one that has to trust our
/// hooks first, how.
fn agent_detail(agent: &AgentSwitch) -> String {
    if !agent.found {
        return NOT_FOUND.to_owned();
    }
    if let Some(trust) = agent.provider.def().trust.filter(|_| agent.on) {
        return format!("Found \u{b7} {trust}");
    }
    match agent.provider.approvals() {
        Approvals::Questions => "Found \u{b7} progress, prompts and questions",
        Approvals::Permissions => "Found \u{b7} progress and permission prompts",
        Approvals::Progress => "Found \u{b7} progress only",
    }
    .to_owned()
}

/// Prompts can be answered here only for the agents that allow it, so say so when none of those are on.
fn questions_detail(agents: &[AgentSwitch]) -> &'static str {
    let on = agents.iter().filter(|agent| agent.on);
    if on.clone().next().is_none() {
        return NONE_ON;
    }
    if on.clone().all(|agent| agent.provider.approvals() == Approvals::Progress) {
        return "None of the agents on can be answered from here";
    }
    "Answer the agents' prompts and questions here"
}

fn progress_detail(any: bool) -> &'static str {
    if any { "Shows while the agents work, and when they're done" } else { NONE_ON }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(provider: Provider, on: bool, found: bool) -> AgentSwitch {
        AgentSwitch { provider, on, found }
    }

    #[test]
    fn tile_says_what_shows() {
        let claude = [agent(Provider::Claude, true, true), agent(Provider::Codex, false, true)];
        assert_eq!(summary(&claude, true, true), "Claude");
        let both = [agent(Provider::Claude, true, true), agent(Provider::Codex, true, true)];
        assert_eq!(summary(&both, true, false), "Claude \u{b7} ChatGPT \u{b7} questions only");
        assert_eq!(summary(&both, false, true), "Claude \u{b7} ChatGPT \u{b7} progress only");
        assert_eq!(summary(&claude, false, false), "Claude \u{b7} usage only");
        assert_eq!(summary(&[agent(Provider::Claude, false, true)], true, true), "Off");
        let many = [
            agent(Provider::Claude, true, true),
            agent(Provider::Codex, true, true),
            agent(Provider::Claude, true, true),
        ];
        assert_eq!(summary(&many, true, true), "3 agents");
    }

    #[test]
    fn every_agent_gets_a_row_before_the_shared_two() {
        let all = rows();
        assert_eq!(all.len(), Provider::all().count() + 2);
        assert_eq!(all[0], AssistantRow::Agent(Provider::Claude));
        assert_eq!(&all[all.len() - 2..], [AssistantRow::Questions, AssistantRow::Progress]);
    }

    #[test]
    fn detail_says_found_and_what_it_can_do() {
        assert_eq!(agent_detail(&agent(Provider::Claude, true, false)), NOT_FOUND);
        assert!(agent_detail(&agent(Provider::Claude, false, true)).contains("questions"));
        assert!(!agent_detail(&agent(Provider::Codex, false, true)).contains("questions"));
        assert_eq!(agent_detail(&agent(Provider::Gemini, false, true)), "Found \u{b7} progress only");
    }

    #[test]
    fn codex_says_how_to_trust_it_once_on() {
        assert!(agent_detail(&agent(Provider::Codex, true, true)).contains("/hooks"));
        assert!(
            !agent_detail(&agent(Provider::Codex, false, true)).contains("/hooks"),
            "nothing to trust while it's off"
        );
        assert!(!agent_detail(&agent(Provider::Claude, true, true)).contains("/hooks"));
    }

    #[test]
    fn questions_row_knows_who_can_be_answered() {
        assert_eq!(questions_detail(&[agent(Provider::Claude, false, true)]), NONE_ON);
        let progress_only = [agent(Provider::Gemini, true, true), agent(Provider::Cursor, true, true)];
        assert!(questions_detail(&progress_only).starts_with("None of the agents"));
        let mixed = [agent(Provider::Gemini, true, true), agent(Provider::Qwen, true, true)];
        assert!(questions_detail(&mixed).starts_with("Answer"));
    }
}
