# MCP: any AI client can use the notch

`notchbase mcp` is a stdio [MCP](https://modelcontextprotocol.io) server. An AI client starts it as a child process (`<notchbase exe> mcp`, no arguments after it, no environment) and talks JSON-RPC on its stdin and stdout, one message per line. It gives the model four tools that reach the running notchbase over the same loopback channel the [assistant's hooks](Assistant.md) use. The server itself is `src/assistant/mcp` (see its [README](../src/assistant/mcp/README.md)); the app's side is `src/assistant/desk.rs` and `src/app/assistant`.

It is not another agent to switch on. Hooks watch an agent's whole session; MCP only lets a model say or ask something on purpose. The two work together, and a client that has both (Claude Code, Codex, Cursor, ...) shows up once for each.

## The tools

| tool | what it does | waits for you |
|---|---|---|
| `notch_notify` | A notice in the notch: `title`, an optional `body`, and a `tone` (`info`, `success`, `warning`, `error`). | no |
| `notch_progress` | A live activity in the closed notch, updated in place under its `id`: a `label` and an optional `fraction` from 0 to 1. With no fraction it shows how long it has been going. | no |
| `notch_done` | Ends the live activity `id` with a result: a `title`, a `status` (`ok` or `failed`) and an optional `detail`. | no |
| `notch_ask` | A multiple-choice question with 2 to 4 `options` (none means Yes or No). Returns the option you picked. | yes, 25 seconds unless the model asks for more (5 to 300) |

Everything a model sends is plain text. Control characters and text that reorders or hides other text are removed, nothing is parsed as markdown or links, and every field is cut to a length (title 80, body 240, question 280, option 60). On the strip the title is cut to 26 characters, the client's name to 16, a live label to 24 and a body to 120, so a model can't make the notch wide.

## What you see

- **A notice** is one slim strip: the title in its tone on the left wing (pearl for info, jade for success, honey for a warning, garnet for an error) and the client that sent it, in dim grey, on the right. A body, when there is one, goes underneath in the same dim grey. It goes away by itself after 6 seconds (10 for an error). There is never a button on it, and a model can't add one. Several at once show the newest.
- **Progress** is a live activity beside the camera: a ring that fills as the fraction grows (or a clock when there is no end in sight) and the label. The same `id` from the same client updates it in place, so nothing flickers. A client can have up to 16 going and the notch shows the 4 updated most recently. "Progress in the notch" in Settings turns these live activities off (notices and dones still show). One that nobody updates for 10 minutes is dropped, so a client that crashed leaves nothing behind. `notch_done` ends it and shows one notice, jade for `ok`, garnet for `failed`, with the detail underneath. A done with no progress before it is just a notice.
- **A question** opens the same card agents' questions use, with the client's name where the agent and project go ("Claude Desktop") and its options as the buttons. The quiet link under it says **Dismiss**, since a client has no window to answer in. It is multiple choice only: no Allow, Always or Deny ever reaches a client, and an answer is only the option you picked. At most 3 questions are open at once, over every client.
- **On the Agents page and in the closed notch** a client that is working or asking is listed like any other agent, with its own pearl "M" mark (never a Claude or ChatGPT mark) and its name where the project goes. While it works, its live activity is what the closed notch shows (a bead beside it would push the label aside); while it asks, it has a bead that needs you, like an agent waiting. Its run starts with the first `notch_progress` or `notch_ask` and ends when its last activity is done or its last question is answered, so a client that only asks does not sit in the list. A finished one stays in the recent list with the title of its `notch_done`.

## When a question times out, is cancelled or can't be shown

A client gives up on a tool call sooner than a person answers (Copilot after about 30 seconds, Claude Desktop, Cline, Zed and Pi after 60), so `notch_ask` waits 25 seconds by default. Then:

| what happens | the model is told | the notch |
|---|---|---|
| You pick an option | "The user answered: <option>" | the card closes |
| You press Dismiss, or the card is closed some other way | the question was closed without an answer, carry on with the safest choice | the card closes |
| Nobody answers in time | "No answer yet", a plain result and not an error, saying it can carry on or ask again | the question is withdrawn |
| The client cancels the call, closes its input or quits | nothing, since nobody is listening | the question is withdrawn at once |
| notchbase quits | the question was closed without an answer | gone with the app |
| Questions in the notch are off in Settings | an error saying so | nothing shown |
| 3 questions are already open | an error saying so | nothing shown |

While a question waits, a client that asked for progress gets a heartbeat every 5 seconds, which some clients count as activity.

## When it refuses

- **notchbase isn't running**, there is no `assistant.json`, or the app hangs up without a word (a stale token, or a notchbase too old to know these calls): the tool returns an error, "notchbase isn't running". The server fails closed. The token is read on every call and only ever sent to 127.0.0.1.
- **The assistant is switched off.** MCP follows the assistant's master switch alone: while the assistant is on, clients are served, whether or not any agent is on; with it off, every tool returns an error saying notchbase's assistant is switched off, nothing is shown, and anything a client had going is forgotten. Turning one agent off doesn't turn clients off. "Questions in the notch" off refuses only `notch_ask`.
- **Too fast.** A looping model can't flood the notch: notices are limited to 10 a minute, progress to 8 every 2 seconds (the rest are dropped quietly) and questions to 6 a minute. The app checks every limit again on what arrives, since the token is the only thing that vouches for the sender.

## Which clients

Anything that can start a stdio MCP server: Claude Code, Codex, Gemini CLI, Cursor, Windsurf, VS Code (Copilot), Zed, Claude Desktop, OpenCode, Cline and others. `src/assistant/connect` finds the ones installed and adds the server to their config (the **Add notchbase to your AIs** row in Settings › Assistant; searching Settings for "MCP", "Cursor" or "connect" finds it, and the result opens that view with the list unfolded). Two eras of the protocol are served at once: the older stateful one (2025-11-25 back to 2024-11-05, opened with `initialize`) and the stateless 2026-07-28 revision. The name shown in the notch is the `clientInfo.name` the client gives (in `initialize`, or in `_meta` on each request for the newer revision), trimmed and cut to 40 characters; a client that gives none is "An AI client".

## Add notchbase to your AIs (Settings › Assistant)

One row at the top of Settings › Assistant, above the switches, adds the server to every AI client installed on this computer, and takes it out again. Nothing is added by itself, not at install and not at an update: only the button does it.

- **The row.** "Added to 5 of 6" and a pill with the one action that makes sense: **Add to all** while a client is missing it, **Update** when the only gaps are entries that run an old copy of notchbase (the app was moved or updated) or that could still be pre-approved, **Remove** once everything has it. While Add or Update is the main action, **Remove from all** is a quiet line at the end of the unfolded list. Clients that aren't installed aren't listed and nothing is offered for them.
- **Unfold it** for a line per client with a plain status: Added, Not added, Update needed (old path), Can't read its settings (with the reason under it), Name taken by another server (a server called `notchbase` that isn't ours is never touched). Resting the pointer on a line offers that client's own Add, Update or Remove.
- **After a run** the count gives way to one line ("Added to 5 AIs", "Added to 4 AIs, 1 needs a look"), and the list opens by itself when something needs a look. Problems are the engine's own sentences under the client, such as "Cursor's settings file (…/mcp.json) isn't valid JSON (…), so it was left untouched." Clients that need something from you say it too (Claude Desktop: quit and reopen it). If the whole run can't start ("Move notchbase to your Applications folder first, then try again."), that sentence sits under the row.
- **Questions on first use.** notchbase pre-approves its four tools (`notch_notify`, `notch_progress`, `notch_done`, `notch_ask`) wherever the client documents a setting for that, so those clients don't ask before the first call: Claude Code, Codex, Gemini CLI, Qwen Code, Devin, Kiro, Cline, Roo Code, Zed, Crush, Auggie and Kilo Code (the table is in [`src/assistant/connect`](../src/assistant/connect/README.md)). The other clients have no documented setting, so each asks once the first time a `notch_*` tool is used, and the row says "asks the first time" under them. A client you set to ask, such as `trust: false` or an ask or deny rule, says "you set it to ask each time", is left that way and is never changed. A problem with approvals shows under the client and never means the server wasn't added.
- **Remove** takes out only what notchbase wrote: its server entry, and the approvals it recorded, never anything you wrote. A file notchbase made for it is deleted again, and any other file keeps its comments and layout.

Looking and writing touch files, and Claude Code's goes through its own `claude mcp add-json` command, so both run on a worker thread (`app/assistant/connect.rs`), one job at a time, and the row shows a spinner in its pill while one runs. Settings looks once when Settings › Assistant opens and again after each run, never on a timer. The page itself (`pages/settings/assistant/connect.rs`) only draws a `ConnectView` and sends `Action::Connect`; it never reads the computer. The words are in `connect/words.rs`.

## How it fits together

```
an AI client
   |  starts:  notchbase mcp          (JSON-RPC on stdin/stdout)
   v
mcp server  (a notchbase process; never claims the instance lock, prints only JSON-RPC)
   |  one line over TCP to 127.0.0.1:<port>:  {"token": ..., "mcp": {"type": "notify"|"progress"|"done"|"ask", ...}}
   v
the app's server  (src/assistant/server.rs)  ->  Shared::mcp  ->  desk.rs
   |  notify / progress / done: queued as an McpEvent, the app is woken, one reply line "accepted"
   |  ask: a held question prompt on the board (Provider::Mcp, PromptKind::Questions), the connection stays open
   v
the app  (src/app/assistant: mcp.rs, agents.rs)  ->  notices, live activities, the question card
```

- `Provider::Mcp` is a constant beside the registry's agents, not an entry in it: there is no hook adapter, no installer entry, no Settings switch, no config key, and `Provider::all()` never lists it. Reading `"mcp"` from a config or the wire fails, so an MCP prompt can't be written to disk and read back as something else.
- A question is a `PromptKind::Questions` with one question and `answerable: true`, never a `Permission`, so the board only accepts an option index for it. An `Allow`, `Always`, `Deny` or an out-of-range pick answers nothing and closes the question.
- The server holds an ask the way it holds a hook: the connection thread waits on the board, and `hung_up` (a non-blocking peek) takes the question out of the notch when the client goes away. After a hang-up nothing is written.
- Events to the app are queued, at most 64, never polled: the server wakes the app, and the app drains them on its next frame. Progress for one activity replaces the one still waiting; a full queue drops progress first and a done last.
- The run on the Agents page is the board's: `notch_progress` is a heartbeat ("Working"), `notch_ask` a wait, `notch_done` a finished turn.

## Tests

`cargo test -p notchbase settings::assistant::connect` and `app::assistant::connect` test the Settings row (the words for every state, the count, the pill that follows what is missing, the unfolding, and the worker with a temporary home folder, never the real one), and `assistant::connect` the installer itself. `cargo test mcp` runs the server's own tests and `src/assistant/mcp/tests/app.rs`, which starts the real app server in a temp data folder and drives it with the real MCP session over loopback: notices, progress in place, done, a question answered, closed, timed out, cancelled and hung up on, the app not running, the assistant and the questions switched off, the limit of three questions, the quit, modern and legacy clients, and the raw wire (wrong token, garbled and oversized lines, out-of-range requests). The pure side of the app is tested in `src/app/assistant/mcp.rs` (live activities, slots, expiry) and `src/notch/live/agents.rs` (the strip's words, tones and lengths). `cargo test -p notchbase clients_snapshots -- --include-ignored` writes pictures of the card, the notices and the live activities, in both styles, to `target/snapshots`.

Not verified here: a real client against a real notchbase, and anything on Windows.
