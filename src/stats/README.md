# stats

The numbers on the Stats page: hardware gauges, temperatures and throttling, the apps and storage behind them, and every agent's plan usage. Every source works off the main thread, and `Stats::sync` copies what's new into the snapshot the page draws.

- `sampler.rs` is the `notchbase-stats` thread, and `hardware/` reads the CPU, GPU, memory and disk.
- `heat/` is the `notchbase-heat` thread: CPU and GPU temperatures and how throttled the computer is, every 2 seconds, for the last two minutes.
- `apps/` is per-app CPU and memory (macOS and Windows; `rules.rs` holds the Windows rules, which are tested everywhere), and `disk/` measures where the disk's space goes, with its own roots for each system.
- Plan usage is read by `crates/usage` (which the dock shares) and is event-driven: a reader sleeps until the Stats page opens (`set_usage_visible`, which prefetches), an agent's turn ends (`usage_activity`), Claude Code's status line pushes (`claude_statusline`) or the refresh button is pressed. Claude's comes from the status line's `rate_limits` when it is installed, else the desktop app's cache, else the usage endpoint (at most once a minute). ChatGPT's comes from the rollout logs the Codex CLI writes, followed by file notifications while the page is open or a Codex turn just ran. Gemini's and Copilot's come from their account services (`gemini/`, `copilot/` in the crate; both marked fragile, run only while the agent is switched on, at most once a minute). `Snapshot::sources` holds one `UsageSource` per switched-on agent, the shape the page lists. Which agents have no source, and why, is `notchbase_usage::KNOWN`.
- `history/` is a local log of plan usage for the week view. It never leaves the computer.

The page is in `src/pages/stats`. See [wiki/Stats.md](../../wiki/Stats.md).

Run the tests with `cargo test stats::`. The hardware tests read the real machine without checking particular values.
