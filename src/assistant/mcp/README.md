# assistant/mcp

`notchbase mcp`: a stdio [MCP](https://modelcontextprotocol.io) server, so any AI client that speaks MCP (Cursor, Gemini CLI, Codex, Claude Code, Zed, VS Code, OpenCode, ...) can use the notch. The client starts it as a child process and talks JSON-RPC 2.0 on its stdin and stdout, one message per line. The tools reach the running app over the same loopback channel the hooks use (`assistant.json` for the port and token, one JSON line each way).

## Tools

| tool | does | waits |
|---|---|---|
| `notch_notify` | a notice: `title`, optional `body`, `tone` (info, success, warning, error) | no |
| `notch_progress` | a live activity updated in place under an `id`: `label`, optional `fraction` 0 to 1 (none is indeterminate) | no |
| `notch_done` | ends the activity `id`: `title`, `status` ok or failed, optional `detail` | no |
| `notch_ask` | a question with 2 to 4 `options` (none is Yes or No); returns the one picked | yes, 25 s by default |

All text is plain text: control characters, line breaks (in one-line fields) and characters that reorder or hide text are removed, and everything is cut to a length (title 80, body 240, question 280, option 60). An answer is only the user's choice for the question. It never grants a permission, and the tool text says so to the model.

## `notch_ask` and client timeouts

Clients give up on a tool call sooner than a person answers: Copilot after 30 seconds, Claude Desktop, Cline, Zed and Pi after 60, Kiro after 120, and Claude Code moves calls over 2 minutes to the background. So `notch_ask` waits 25 seconds by default (`wait_seconds` raises it to 300). When time runs out the question leaves the notch and the model gets a plain, non-error result, "No answer yet", saying it can carry on or ask again. While it waits, a client that sent a `progressToken` gets a `notifications/progress` every 5 seconds, which some clients count as activity. A `notifications/cancelled`, or the client closing stdin, takes the question out of the notch at once: the connection to the app is dropped, which the app's server sees as the hook going away.

## Protocol

Two eras are served at once:

- **Legacy** (2025-11-25, 2025-06-18, 2025-03-26, 2024-11-05): `initialize` answers the client's version if known, else 2025-11-25.
- **Stateless 2026-07-28**: no handshake. `server/discover` and every request carry `_meta["io.modelcontextprotocol/protocolVersion"]`; results carry `resultType: "complete"`; `tools/list` carries `ttlMs` and `cacheScope`. An unknown version in `_meta` gets error -32022 with the versions served.

Also `ping`, `tools/list`, `tools/call` and `notifications/cancelled`; unknown methods get -32601, unknown notifications are ignored, junk lines get -32700 or -32600. Each tool call runs on its own thread, so reading goes on while a question waits. stdout carries JSON-RPC and nothing else (one `Out` lock writes every line); diagnostics go to stderr.

## Failing closed

No `assistant.json`, a refused connection, or the app hanging up without a word (a stale token, or an app that doesn't know these calls) all come back as a tool result with `isError` and "notchbase isn't running". The token is read from `assistant.json` on every call and only ever sent to 127.0.0.1. Calls are rate limited per kind, and at most 3 questions wait at once.

## Files

- `mod.rs` starts the server on real stdin and stdout (`is_launch`, `run_from_args`).
- `server.rs` is the session: eras, dispatch, the call threads, cancel, progress, the limits.
- `rpc.rs` reads and sorts lines, builds replies, and owns the one writer.
- `tools.rs` has the four tool definitions, reading their arguments, and the words of each result.
- `link.rs` is `Link`, the way to the app, and `Tcp`, the real one. Tests use a stub.
- `proto.rs` is what the app and this server say to each other, and `Desk`, the app's side. `../desk.rs` implements it and `../server.rs` calls it from `Inbound::Mcp`. See [wiki/MCP.md](../../../wiki/MCP.md).
- `text.rs`, `limits.rs`, `config.rs` are plain text, rate windows and the tunable waits.

## Windows

The release exe is a GUI-subsystem program (`windows_subsystem = "windows"` in `main.rs`). A stdio server still works as one, for three reasons:

- A client that starts a child with pipes (Node's `child_process`, Python's `subprocess`, Rust's `Command`) calls `CreateProcess` with `STARTF_USESTDHANDLES` and the pipe handles in `hStdInput`, `hStdOutput` and `hStdError`. Those become the process's standard handles whatever its subsystem is ([STARTUPINFO](https://learn.microsoft.com/windows/win32/api/processthreadsapi/ns-processthreadsapi-startupinfoa): "If dwFlags specifies STARTF_USESTDHANDLES, this member is the standard input handle for the process"). Only without the flag does a process fall back to a console's buffers, and a GUI process has no console.
- Rust's `std::io::stdin` and `stdout` read `GetStdHandle` on each use and, for a handle that is not a console, read and write the bytes as they are (`library/std/src/sys/stdio/windows.rs`: `get_handle`, `is_console`). If there is no standard handle at all, std reports `ERROR_INVALID_HANDLE`, which it treats as empty input and discarded output, so a client that starts the exe without handles ends the session at once rather than hanging.
- `notchbase hook` already depends on exactly this, printing its decision to a pipe from the same exe.

So nothing like `AttachConsole` is needed (it would only be for showing output in a console). A console-subsystem build would be worse: a GUI client such as Cursor or Claude Desktop starting it would flash a console window each time.

Not run on Windows here. Unverified: the full session against a real Windows client, and the 100 ms socket read timeout in `link.rs` on Windows (it reports `TimedOut` where Unix reports `WouldBlock`; both are handled, and the stream stays usable after one).

Run the tests with `cargo test mcp`. `tests/app.rs` runs the real session over loopback against the real app server in this process.
