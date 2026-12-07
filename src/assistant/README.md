# assistant

Coding agents in the notch, through their hooks: Claude Code and Codex, plus Gemini CLI, Cursor, GitHub Copilot, Qwen Code, Factory Droid, Kiro, Junie and Auggie. An agent runs `notchbase hook <agent>` (`claude`, `codex`, `gemini`, ...), which hands the event to the running app's local server and prints the answer back, when there is one.

- `provider.rs` and `registry.rs` are the list of agents. A `Provider` is a handle on one registry entry: its name, mark, what the notch can answer for it, how long a prompt is held. Everything else asks the registry, so there is no match on the agent anywhere.
- `hook/` is the hook client, one adapter per agent (`hook/<agent>.rs`) that reads its payloads and renders its replies. It always exits cleanly, so a problem here never blocks an agent.
- `install/` adds our hooks to each agent's own config and takes them out again, touching nothing else, one adapter per agent (`install/<agent>.rs`).
- `server.rs` is the local server on 127.0.0.1, and `endpoint.rs` writes `assistant.json` so hooks can find it.
- `wire.rs` is the one-line JSON protocol between the two, and `token.rs` the secret hooks must show.
- `board.rs` keeps the open prompts and runs of every agent, and `prompt.rs` and `runs.rs` describe them.
- `timing.rs` has how long each kind of prompt waits.
- `mcp/` is `notchbase mcp`, the stdio MCP server any AI client can start (`notch_notify`, `notch_progress`, `notch_done`, `notch_ask`). `desk.rs` is the app's side of it: what each tool call does here, with `Provider::Mcp` for the clients, which is a constant outside the registry. See [wiki/MCP.md](../../wiki/MCP.md).
- `connect/` adds `notchbase mcp` to the AI clients' own configs.

To add an agent: write `hook/<name>.rs` and `install/<name>.rs`, add a `Provider::<Name>` constant if the adapter names it, and add one `Entry` to `registry.rs`. Test the adapter with payloads shaped as the agent's own reference documents them, and never print a reply the agent's documentation doesn't spell out.

The app's side, turning prompts into questions in the notch, is in `src/app/assistant`. See [wiki/Assistant.md](../../wiki/Assistant.md).

Run the tests with `cargo test assistant` and `cargo test mcp` (the end-to-end ones in `mcp/tests/app.rs` run the real MCP session against the real server). The tests that run the real binary as a hook are ignored, and need a `cargo build` first.
