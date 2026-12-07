//! Live activities: what shows in the closed notch while something is going on.

use notchbase_sdk::protocol::LiveNode;

use crate::assistant::Provider;

use super::ToolSlot;

#[derive(Clone, Debug, PartialEq)]
pub enum Activity {
    Tool(ToolSlot, LiveNode),
    Agent(AgentLive),
    Video(VideoLive),
    Lock(bool),
}

impl Activity {
    /// Something the user is doing right now, like dictation: it goes ahead of everything else.
    pub fn urgent(&self) -> bool {
        matches!(self, Activity::Tool(_, live) if live.urgent)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoLive {
    pub id: u64,
    pub site: crate::webvideo::Site,
    pub audio: bool,
    pub stage: VideoStage,
    pub share: f32,
    pub title: String,
    pub detail: String,
    pub cover: Option<std::sync::Arc<egui::ColorImage>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoStage {
    Preparing,
    Finding,
    Downloading,
    Joining,
    Saved,
    Failed,
}

/// How long a bead stays jade after its agent finished, the last of it fading out.
pub const DONE_FOR_MS: u64 = 5_000;
pub const DONE_FADE_MS: u64 = 1_500;

#[derive(Clone, Debug, PartialEq)]
pub struct AgentLive {
    /// The agent whose mark shows and whose words are on the right.
    pub provider: Provider,
    pub mood: Mood,
    pub since_ms: u64,
    /// How many are running.
    pub count: usize,
    /// One per agent that runs or just finished: the ones that need you first, then the working, then the done.
    pub beads: Vec<Bead>,
}

impl AgentLive {
    pub fn new(provider: Provider, mood: Mood, since_ms: u64, count: usize) -> Self {
        Self { provider, mood, since_ms, count, beads: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bead {
    /// Tells the same agent's bead from one frame to the next.
    pub key: String,
    pub state: BeadState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeadState {
    Working,
    Needs,
    Done { ended_ms: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Thinking,
    Doing(&'static str),
    Waiting,
    /// Everything that was running has finished.
    Done,
}
