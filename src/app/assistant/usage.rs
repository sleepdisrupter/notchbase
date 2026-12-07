//! What the agents' activity does to the plan usage on the Stats page: a finished turn or tool reads that agent's usage
//! again, and Claude Code's status line pushes Claude's exact numbers. Both come from the assistant's server through its
//! wake, never from a timer, and neither waits on a reader: a read is a request to the reader's own thread.

use serde_json::Value;

use crate::assistant::Provider;
use crate::stats::Stats;

use super::super::App;

impl App {
    /// Hands the stats what the assistant saw since the last frame.
    pub(in crate::app) fn sync_usage(&mut self) {
        let (asks, line) = (self.inbox.usage_asks(), self.inbox.statusline());
        feed(&mut self.panel.stats, &asks, line.as_ref());
    }
}

fn feed(stats: &mut Stats, asks: &[Provider], line: Option<&Value>) {
    for provider in asks {
        stats.usage_activity(*provider);
    }
    if let Some(line) = line {
        stats.claude_statusline(line);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::SystemTime;

    use serde_json::json;

    use super::*;

    fn stats() -> Stats {
        Stats::new(Arc::new(|| {}), false)
    }

    fn five_hours(used: f64) -> Value {
        let in_an_hour = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() + 3600;
        json!({"rate_limits": {"five_hour": {"used_percentage": used, "resets_at": in_an_hour}}})
    }

    #[test]
    fn the_status_line_updates_claudes_row() {
        let mut stats = stats();
        stats.set_usage_providers(&[Provider::Claude]);
        feed(&mut stats, &[], Some(&five_hours(40.0)));
        stats.sync();
        let source = stats.snapshot().source(Provider::Claude).expect("Claude's row");
        assert_eq!(source.windows[0].used, Some(0.4));
    }

    #[test]
    fn a_status_line_nobody_asked_for_changes_nothing() {
        let mut stats = stats();
        stats.set_usage_providers(&[Provider::Codex]);
        feed(&mut stats, &[], Some(&five_hours(40.0)));
        stats.sync();
        assert!(stats.snapshot().source(Provider::Claude).is_none(), "Claude is off, so it has no row to move");
    }

    #[test]
    fn a_turn_end_asks_for_a_read_only_from_agents_that_are_on() {
        let mut stats = stats();
        stats.set_usage_providers(&[Provider::Codex]);
        // Agents that are off, agents with no usage to read and the MCP clients are all harmless.
        feed(&mut stats, &[Provider::Claude, Provider::Gemini, Provider::Cursor, Provider::Mcp], None);
        stats.sync();
        assert!(!stats.snapshot().sources_refreshing);
    }
}
