//! What the app should do about plan usage, queued by the server for the app to take: which agents just did something
//! that moved their usage, and the latest numbers Claude Code's status line pushed. The server's threads never touch
//! the usage readers, so they never wait on one.

use std::sync::Mutex;

use serde_json::Value;

use super::provider::Provider;
use super::wire::{Event, Signal};
use crate::poll::lock;

#[derive(Default)]
pub(super) struct Usage {
    asks: Mutex<Vec<Provider>>,
    line: Mutex<Option<Value>>,
}

impl Usage {
    /// Notes that an agent's turn ended or one of its tools finished, which is when its plan usage has moved. True when
    /// that is news: the agent is not queued yet.
    pub(super) fn note(&self, event: &Event) -> bool {
        if !matches!(event.signal, Signal::TurnEnded { .. } | Signal::ToolDone { .. }) || !reads_usage(event.provider) {
            return false;
        }
        let mut asks = lock(&self.asks);
        let new = !asks.contains(&event.provider);
        if new {
            asks.push(event.provider);
        }
        new
    }

    /// Keeps the status line's numbers. A newer push replaces one the app didn't take yet.
    pub(super) fn push_line(&self, line: Value) {
        *lock(&self.line) = Some(line);
    }

    /// The agents that did something since the last call.
    pub(super) fn asks(&self) -> Vec<Provider> {
        std::mem::take(&mut *lock(&self.asks))
    }

    pub(super) fn take_line(&self) -> Option<Value> {
        lock(&self.line).take()
    }
}

/// Whether notchbase can read this agent's plan usage. Every other agent, and the AI clients of `notchbase mcp`, have
/// no numbers to refresh.
pub(super) fn reads_usage(provider: Provider) -> bool {
    notchbase_usage::known(provider.key())
        .is_some_and(|known| matches!(known.support, notchbase_usage::Support::Live { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(provider: Provider) -> Event {
        Event {
            provider,
            session: "s".into(),
            agent: None,
            agent_type: None,
            cwd: "/r".into(),
            started_ms: 1,
            window: None,
            signal: Signal::TurnEnded { message: String::new() },
        }
    }

    #[test]
    fn only_agents_with_usage_to_read_are_queued_once() {
        let usage = Usage::default();
        for provider in [Provider::Cursor, Provider::Qwen, Provider::Mcp, Provider::Kiro] {
            assert!(!usage.note(&ended(provider)), "{provider:?}");
        }
        assert!(usage.note(&ended(Provider::Claude)));
        assert!(!usage.note(&ended(Provider::Claude)), "already asked");
        assert_eq!(usage.asks(), [Provider::Claude]);
        assert!(usage.asks().is_empty());
        let mut idle = ended(Provider::Codex);
        idle.signal = Signal::Idle;
        assert!(!usage.note(&idle), "only a turn end or a finished tool moves usage");
    }
}
