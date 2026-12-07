//! Coding assistants at work, and the questions they ask.

use crate::assistant::{Finished, Provider, Question, Run};

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: u64,
    pub provider: Provider,
    pub context: String,
    pub title: String,
    pub detail: Option<String>,
    pub choices: Choices,
    pub waiting: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Choices {
    Permission { always: bool },
    Questions(Vec<Question>),
    Elsewhere,
}

/// One agent's row in Settings: whether it's on, and whether it's installed on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentSwitch {
    pub provider: Provider,
    pub on: bool,
    pub found: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentsView {
    pub running: Vec<RunRow>,
    pub recent: Vec<Finished>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunRow {
    pub run: Run,
    pub prompt: Option<(u64, String)>,
}
