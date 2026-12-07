# Assistant: your coding agents in the notch

notchbase watches every agent you turn on at once: Claude Code, Codex (ChatGPT's coding agent), Gemini CLI, Cursor, GitHub Copilot, Qwen Code, Factory Droid, Kiro, Junie and Auggie. When one needs you, for example to approve a command, answer a question or look at a finished plan, notchbase can show it in the notch and, for the agents that allow it, let you answer from there, without switching to the terminal. While they work, a bead per running agent shows it in the closed notch, and a short notice says when a turn is done. `src/assistant` implements this with the agents' **hooks**: small commands an agent runs at points in its lifecycle. notchbase installs itself as those hooks.

Settings › Assistant also has **Add notchbase to your AIs**, which adds the [MCP server](MCP.md#add-notchbase-to-your-ais-settings--assistant) to every AI client installed here.

Turn the agents you use on in [Settings › Assistant](Pages.md#assistant-pagessettingsassistantrs), one switch each (it says whether the agent was found on this computer), and turn on "Questions in the notch", "Progress in the notch" or both for all of them. They are stored in `config.json` as `assistant.enabled`, `assistant.agents.<key>.enabled` (one entry per agent: `claude`, `codex`, `gemini`, `cursor`, `copilot`, `qwen`, `droid`, `kiro`), `assistant.questions_in_notch` and `assistant.progress_in_notch` (see [Configuration](Configuration.md)). `assistant.provider` (`claude` or `chatgpt`) is still there: it picks whose plan usage the [Stats](Stats.md) page shows, and in a config without `assistant.agents` it is the one agent that is watched, which is how every config from before several agents behaves.

## The pieces

```
an agent (Claude Code, Codex, Gemini CLI, ...)
   |  runs a hook:  notchbase hook claude   (payload on stdin)
   v
hook client  (the notchbase executable, short-lived)
   |  reads <data dir>/assistant.json  ->  port + token
   |  one JSON line over TCP to 127.0.0.1:<port>
   v
server  (inside the running app)
   |  applies the event to the prompt board
   |  holds the connection open if it needs an answer
   v
app  ->  notch Ask mode  ->  user clicks Allow / Deny / an option
   |
   v
server writes the answer line  ->  hook client prints the hook decision  ->  assistant continues
```

| File | Role |
| --- | --- |
| `assistant/hook/mod.rs` | the hook client entry point (`notchbase hook ...`) |
| `assistant/provider.rs`, `assistant/registry.rs` | the list of agents: name, mark, what the notch can answer, hold time; one `Entry` each, with its hook adapter and install adapter |
| `assistant/hook/<agent>.rs` | one adapter per agent: reads its hook payloads into events and renders its replies |
| `assistant/hook/describe.rs`, `hook/fingerprint.rs` | human summaries of tool calls, and stable keys for them |
| `assistant/hook/client.rs`, `hook/render.rs` | talk to the server, and print the decision the assistant expects |
| `assistant/hook/window` | find the terminal, IDE or app window the assistant runs in |
| `assistant/wire.rs` | the line protocol shared by client and server |
| `assistant/call.rs` | calls from a second notchbase launch to the running one (`show`) |
| `assistant/endpoint.rs`, `assistant/token.rs` | publishing the port and a secret token |
| `assistant/server.rs`, `assistant/board.rs` | the local server and the board of open prompts |
| `assistant/runs.rs` | which turns are running, which are waiting on you, and which just finished |
| `assistant/prompt.rs`, `assistant/timing.rs` | prompt types, and how long things are held and kept |
| `assistant/install/<agent>.rs` | one adapter per agent: where its config lives and what our hooks look like there; `install/hooks.rs` is the shared engine |
| `app/assistant/mod.rs`, `app/config.rs` | turning board prompts into the notch's `Ask` and replies into answers; connecting hooks when the configuration changes |
| `app/assistant/agents.rs`, `notch/live/agents.rs` | the progress live activity and the "done" notice |
| `app/assistant/view.rs`, `pages/agents` | the Agents page: every live run, what it waits on, and the recent finished turns |

## The hook client

`main` checks for hook mode before anything else starts (see [Architecture](Architecture.md#one-binary-two-modes)). `assistant::run_hook_from_args` returns `None` unless the first argument is `hook`. In hook mode:

- Panics are silenced and caught, and the process **always exits with code 0** and prints either nothing or a valid decision. A problem in notchbase must never break or block the user's assistant.
- The agent comes from the second argument, its registry key (`claude`, `codex`, `gemini`, `cursor`, `copilot`, `qwen`, `droid`, `kiro`, `junie`, `auggie`); an unknown key prints nothing. The payload is read from stdin as JSON (up to 64 MB).
- `assistant.json` is read from the data directory. **If notchbase is not running**, the file is missing or the connection is refused within 250 ms, the client prints nothing and the assistant falls back to its own prompt.
- The payload becomes a `Plan`: an `Event` (provider, session id, agent id and type if a subagent is involved, working directory, start time, the window it runs in, and a `Signal`) plus a `Render` that knows how to print an answer for this hook.
- The client sends one line `{ "token": ..., "event": ... }`. For signals that do not need an answer it exits immediately. For an `Ask` it waits for the answer line and prints the decision.

### Finding the assistant's window (`hook/window`)

The hook runs as a child of the assistant, which was started by a shell, which was started by a terminal, an IDE or the Claude app. Once notchbase is known to be running, the client walks up its own ancestors, at most 12, and stops at the first one that owns a window you could bring to the front; that process id goes in the event's `window`, or nothing when none is found. The walk itself (`window::nearest`) is the same everywhere; each platform says who a process's parent is and whether it has a window:

| | Parent | Has a window |
| --- | --- | --- |
| Windows (`window/windows.rs`) | one `CreateToolhelp32Snapshot` of every process; the walk stops at the shell (Explorer, the owner of `GetShellWindow`) | `EnumWindows` finds a visible, unowned top-level window without `WS_EX_TOOLWINDOW` whose `GetWindowThreadProcessId` is that process (`platform::windowed_processes`) |
| macOS (`window/macos.rs`) | `proc_pidinfo` with `PROC_PIDT_SHORTBSDINFO`; the walk stops at `launchd` | `NSRunningApplication(processIdentifier:)` has the regular activation policy |

So a run started in Windows Terminal, a classic console (whose window counts as the shell's), VS Code (its main process) or the Claude app points at that window. Like everything in the hook, a failure here just leaves `window` empty.

Codex also supports a legacy `notify` program that receives a JSON argument instead of stdin; `notchbase hook codex '<json>'` handles its `agent-turn-complete` notification as a turn ending.

### Which hooks mean what

**Claude Code** (`hook/claude.rs`):

| Hook event | Signal |
| --- | --- |
| `PermissionRequest` | `Ask` with a permission prompt (offering **Always allow** when the payload carries `permission_suggestions`), or the questions of `AskUserQuestion`, or an attention prompt "Plan ready for review" for `ExitPlanMode` |
| `PreToolUse` | `ToolStarted` with the tool's name, so progress can say what Claude is doing |
| `PostToolUse`, `PostToolUseFailure` | `ToolDone` for that tool call |
| `UserPromptSubmit` | `TurnStarted` |
| `Stop` | `TurnEnded` with the last assistant message |
| `Notification` | `Attention` for permission prompts, elicitation dialogs, "agent needs input" and stale quota auto-resume notices; `Idle` for `idle_prompt`, which Claude sends once it has sat waiting for input |
| `SessionEnd` | `SessionEnded` |

**Codex** (`hook/codex.rs`):

| Hook event | Signal |
| --- | --- |
| `PermissionRequest` | `Ask` with a permission prompt |
| `PreToolUse` for `request_user_input` | `Note` with the question (Codex asks these itself; notchbase shows them but does not answer) |
| `PostToolUse` | `ToolDone` |
| `UserPromptSubmit` | `TurnStarted` |
| `Stop` | `TurnEnded` |
| `SessionEnd` | `SessionEnded` |

**What the notch can do for each agent.** The registry records it (`Approvals`), and Settings › Assistant says it under each agent's switch:

| Agent | Key | Prompts answered in the notch | What its hooks give notchbase |
| --- | --- | --- | --- |
| Claude Code | `claude` | permissions, "always allow", and `AskUserQuestion` questions | everything above |
| Codex | `codex` | permissions (its own questions are shown, not answered) | everything above |
| Qwen Code | `qwen` | permissions | `PermissionRequest`, in Claude Code's format; progress; "needs you" |
| Kiro | `kiro` | permissions | `PermissionRequest` (CLI 3.4 or newer, IDE 1.4.236 or newer); progress |
| Gemini CLI | `gemini` | none: a hook can deny a tool but never approve one | progress, and "needs you" when a tool asks permission |
| Cursor | `cursor` | none: its permission hooks block on a reply that doesn't match their schema, and nothing documents that an allow skips Cursor's own prompt | progress |
| GitHub Copilot | `copilot` | none: its `PermissionRequest` fires before Copilot's rules and auto-allow, so it fires for calls Copilot would never ask about | progress, and "needs you" when it does ask |
| Factory Droid | `droid` | none: its `PreToolUse` fires for every tool call, even ones it runs without asking | progress, and "needs you" |
| Junie | `junie` | none: on its `PermissionRequest` a hook that exits 0 approves, so no hook is registered for it | progress |
| Auggie | `auggie` | none: a hook there can only deny a tool | progress |

Only Claude Code lets a hook answer a multiple-choice question. For the others a question is shown and answered in the agent.

**Qwen Code** (`hook/qwen.rs`) and **Factory Droid** (`hook/droid.rs`) send Claude Code's payloads, so they share Claude's reading (`claude::standard`): `PreToolUse` is `ToolStarted`, `PostToolUse` is `ToolDone`, `UserPromptSubmit` is `TurnStarted`, `Stop` is `TurnEnded`, `Notification` is `Attention` or `Idle`, `SessionEnd` is `SessionEnded`. Qwen's `PermissionRequest` is an `Ask`, except for its own `ask_user_question` tool, which a hook can't answer and so shows as `Attention`. Droid has no `PermissionRequest`.

**Gemini CLI** (`hook/gemini.rs`): `BeforeAgent` is `TurnStarted`, `BeforeTool` is `ToolStarted`, `AfterTool` is `ToolDone`, `AfterAgent` is `TurnEnded` with `prompt_response`, `Notification` of type `ToolPermission` is `Attention`, `SessionEnd` is `SessionEnded`.

**Cursor** (`hook/cursor.rs`): `beforeSubmitPrompt` is `TurnStarted`, `postToolUse` is `ToolDone`, `stop` is `TurnEnded` (or `Idle` when its status is `aborted`), `sessionEnd` is `SessionEnded`. A conversation is named by `conversation_id` and the project is the first of `workspace_roots`. Nothing is ever printed.

**GitHub Copilot** (`hook/copilot.rs`, registered by PascalCase event names): `UserPromptSubmit`, `PostToolUse`, `Stop`, `SessionEnd`, and `Notification` (`permission_prompt` and `elicitation_dialog` are `Attention`, `agent_idle` is `Idle`).

**Junie** (`hook/junie.rs`) sends Claude Code's payloads and shares Claude's reading. Only `UserPromptSubmit`, `PostToolUse`, `Stop` and `SessionEnd` are registered, never `PermissionRequest` or `PreToolUse`.

**Auggie** (`hook/auggie.rs`): `PromptSubmit` is `TurnStarted`, `PostToolUse` is `ToolDone`, `Stop` is `TurnEnded`, `SessionEnd` is `SessionEnded`. A conversation is named by `conversation_id` and the project is the first of `workspace_roots`. Nothing is ever printed.

**Kiro** (`hook/kiro.rs`): `PermissionRequest` is an `Ask`; `PostToolUse`, `UserPromptSubmit`, `Stop` and `SessionEnd` as above. It has no `PreToolUse` here, since a hook that exits 0 there reads as an allow.

### Events from other agents' imports (`claude::foreign`)

Cursor, Devin and Factory Droid import Claude Code's hooks from `~/.claude/settings.json`, so notchbase's Claude hooks run inside them too, with their own payloads. The Claude adapter recognises those (`cursor_version` or `conversation_id` from Cursor, a `prompt_id` with no `transcript_path` from Devin, one of Droid's `permission_mode` values) and ignores them: they are not Claude sessions, and the agent's own adapter reads them when it is on, so nothing is counted twice and nothing is held for a reply format Claude's hook wouldn't speak. Devin Desktop and Grok have no adapter of their own yet; what Grok sends isn't documented, so it isn't recognised.

### Describing a tool call (`hook/describe.rs`)

A permission prompt needs a title and a one-glance detail. The tool name is kept, with MCP tools shown as `server/tool`. The detail is the first meaningful field of the tool input (`command`, `file_path`, `notebook_path`, `url`, `query`, `pattern`, `path`, `prompt`, `description`); for `apply_patch` it lists the files the patch touches; otherwise it is the compact JSON of the input. Details are clipped to 600 characters, question text to 400, options to 120 (at most 8), and markdown markers are stripped from messages. A message (the last assistant message of a finished turn, or a notification's text) keeps its line breaks: whitespace is collapsed within each line, empty lines are dropped, and the remaining lines are joined with a single newline before the 400 character clip, so the Agents page can show its first line as a summary.

`AskUserQuestion` asks one to four questions. Each becomes a `Question` with its short `header`, its text, its options (a label and a description each, at most 8) and whether it is multi-select. The prompt is **answerable** in the notch when every question has text and options and none were dropped; otherwise, and for Codex's `request_user_input` (which notchbase can't answer), it is shown with the first question's options listed and a button to answer in the assistant.

### Fingerprints (`hook/fingerprint.rs`)

Every tool call gets a 64-bit FNV-1a key computed from the tool name and a canonical (sorted-key) JSON of its most identifying input field. The `PermissionRequest` and the later `PostToolUse` for the same call produce the same key. That is how the board knows a prompt was **answered somewhere else**: if you approve in the terminal, the tool runs, its `PostToolUse` arrives as `ToolDone`, and the matching prompt disappears from the notch and its held hook is released.

### Printing the decision (`hook/render.rs`)

Only permission requests print anything. Claude Code, Codex and Qwen Code read the same `PermissionRequest` format; Kiro's is the same without `hookEventName`:

- **Allow**: `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}`
- **Deny**: behaviour `deny` with the message "The user denied this request from notchbase." (for Claude also `"interrupt": true`, which stops the turn).
- **Always** (Claude permissions with suggestions): behaviour `allow` with `updatedPermissions` set to the `permission_suggestions` Claude sent, the same as choosing "Yes, and don't ask again" in Claude. Without suggestions, or for Codex, it is a plain allow.
- **Answers** (Claude questions): behaviour `allow` with `updatedInput` equal to the original input plus an `answers` map from each question's text to the chosen option's label; the labels of a multi-select question are joined with ", ". Every question must be answered, or nothing is printed.
- **Release** (answer elsewhere, timeout, notchbase quitting): no output, so the assistant shows its own prompt as if notchbase were not there.

## The wire protocol (`wire.rs`)

Newline-delimited JSON over TCP on the loopback interface.

- Request: one line, `Envelope { token, event }`, at most 256 KB. The event's `window` (a process id) is left out when unknown, and an event without it, from an older hook, reads as unknown.
- Call: one line, `{"token":"...","call":{"type":"show"}}`, sent by a second launch of notchbase that found this one already running (see [Architecture](Architecture.md#one-running-copy-per-data-directory)). The server counts it and wakes the app, which shows "notchbase is already running" in the notch. Nothing is answered. The server reads a line as an event when it has `event` and as a call when it has `call` (`call::Inbound`), so hooks are unchanged.
- Answer (only for `Ask`): one line, `{"answer":"allow"}`, `{"answer":"always"}`, `{"answer":"deny"}`, `{"answer":"answers","picks":[[1],[0,2]]}` (the chosen option indexes of each question) or `{"answer":"release"}`, at most 1 KB.

`Signal` is tagged by `type`: `ask`, `note`, `attention`, `tool_started`, `tool_done`, `turn_started`, `turn_ended`, `idle`, `session_ended`. Prompt kinds are tagged by `kind`: `permission`, `questions`, `attention`, `finished`.

## The server (`server.rs`, `endpoint.rs`, `token.rs`)

`Assistant::start` (called when the app starts) creates the server:

1. Generate a **32-byte random token**, hex encoded: from `/dev/urandom` on macOS, from two `CoCreateGuid` calls on Windows.
2. Bind a TCP listener on `127.0.0.1` with an OS-assigned port.
3. **Publish** `{ "port": ..., "token": ... }` to `assistant.json` in the data directory: written to a temporary file (mode `0600` on Unix) and renamed into place.
4. Start `assistant-accept`, which spawns one `assistant-hook` thread per connection (at most 64 at a time), and `assistant-sweep`, which expires prompts and stale runs once a second and every 5 seconds ends runs whose window process has exited.

Each connection gets 3 second read and write timeouts for its request line. The token is compared in constant time; a wrong token is dropped silently. Only processes that can read the user's data directory can talk to the server.

On quit, `Assistant` is dropped: every held prompt is released (so waiting hooks print nothing and the assistants fall back to their own prompts), the accept loop is unblocked, and `assistant.json` is removed if it still holds this instance's token.

If the port cannot be opened, the app logs that questions in the notch are unavailable and carries on.

## The board (`board.rs`, `prompt.rs`, `timing.rs`)

The board is the list of prompts the notch can show. A `Prompt` has an id, the provider, the project (the working directory's name), an optional agent type, a `PromptKind` and a timestamp:

- `Permission { tool, detail, always }`
- `Questions { questions, answerable }`
- `Attention { message }`
- `Finished { message }`

How each signal changes the board:

| Signal | Effect |
| --- | --- |
| `Ask` | add a prompt and **hold** the connection until it is answered, released or times out |
| `Note` | add a prompt that expires after 30 minutes |
| `Attention` | add an attention prompt that expires after 15 minutes, replacing older attention and finished prompts from the same session; ignored if that session already has a held prompt |
| `ToolDone` | remove and release the prompt with the same fingerprint from the same agent |
| `TurnStarted` | remove that agent's older prompts (the user moved on) |
| `TurnEnded` | remove that agent's older prompts and add a `Finished` prompt that expires after 10 minutes |
| `Idle` | nothing on the board; it only ends the session's run (see [Progress](#progress)) |
| `SessionEnded` | remove every older prompt of that session |

How long a held prompt waits before it is released (`timing.rs`):

| Provider | Hold |
| --- | --- |
| Claude, main session | 4 hours |
| Claude, inside a subagent | 25 seconds |
| Codex, Qwen Code, Kiro | 5 minutes |

The hooks are installed with a timeout of the hold plus one minute, and the client waits a little longer than the longest hold, so notchbase always answers (or releases) before the assistant gives up on the hook.

The board holds every agent's prompts and runs together, keyed by agent and session, and prompts queue oldest first. Turning an agent off retires all its prompts and ignores its events until it is turned back on, and leaves the others as they are. Every change bumps the board's version and wakes the app.

## From the board to the notch

In `app/assistant/mod.rs`, on each wake-up the app compares the board version with the last one it saw. If it changed, or the assistant settings that decide the hooks just changed (so turning "Questions in the notch" off takes an open question down at once), it picks the first prompt that is not `Finished` (finished turns are kept on the board but never pop the notch) and builds a `bridge::Ask`:

- **context**: the project, plus " · agent type" for subagents;
- **title**: for permissions, a question matching the tool: "Run this command?" for shell tools (`Bash`, `shell`, `exec_command`, `local_shell`), "Change this file?" for edit tools (`Edit`, `MultiEdit`, `Write`, `NotebookEdit`, `apply_patch`), "Read this file?", "Open this page?", "Search the web?", or "Allow <tool>?" with MCP names made readable ("Allow github create issue?"); for questions and attention, the text itself;
- **detail**: the command or path for permissions, or the options joined with " · " for questions that must be answered elsewhere;
- **choices**: `Permission { always }`, `Questions(questions)` for answerable questions, or `Elsewhere`;
- **waiting**: how many more prompts are queued.

Every notch receives it through `show_ask` and switches to Ask mode (see [Notch](Notch.md#ask-prompts)). The buttons return `Action::Answer(id, reply)` with `Allow`, `AllowAlways`, `Deny`, `Answers(picks)` or `InApp` ("Answer in Claude", "Answer in ChatGPT", and so on). `InApp` releases the prompt so the assistant asks it in its own window, and when the prompt's run knows its window (`Assistant::window_of`, which looks up the live run for the prompt's provider and session on the board), the app follows it with `Action::FocusWindow` so that terminal, IDE or app comes to the front, the same way the Open pill on the Agents page does. The server maps the reply to an answer for that prompt's kind: `AllowAlways` on a permission without suggestions is a plain allow, answers must pick exactly one option of each single-choice question and at least one of each multi-choice one (`prompt::fits`), and anything else becomes a release.

With "Questions in the notch" off, prompts still reach the board (so a waiting run can say so) but never open the notch on their own. Clicking a waiting run on the [Agents page](Pages.md#agents-pagesagents) pins its prompt (`Action::ShowPrompt`): the app shows that prompt in Ask mode ahead of the queue, whatever the setting, until it is answered or leaves the board.

## Progress

A **run** is one turn of one session: it starts when you send a prompt (`TurnStarted`) and ends when the assistant stops (`TurnEnded`). `assistant/runs.rs` keeps them on the board beside the prompts:

| Signal | Effect on the run |
| --- | --- |
| `TurnStarted` | starts a run for the session, or restarts it from the new turn |
| `ToolStarted` | the session is doing something: the tool's name becomes a verb (`runs::verb`: Running, Editing, Reading, Searching, Browsing, Delegating, Planning, Using tools, or Working) |
| `ToolDone` | the session is thinking again: starts a run if none is known (notchbase started mid-turn) and clears "waiting" and the verb |
| `Ask`, `Note`, `Attention` | the session is waiting on you |
| an answer from the notch | clears "waiting" once the session has no other open prompt (except "Answer in <agent>", which leaves it to the agent) |
| **Deny** on a Claude permission | ends the run quietly, like `Idle`: Claude is told to interrupt the turn and sends no `Stop`. Codex keeps its run |
| a prompt leaving the board any other way | when a prompt is released because it timed out, its hook hung up, the turn or session moved on, it expired or a `ToolDone` settled it, and the session has no other prompt left that isn't a finished turn, "waiting" clears |
| `TurnEnded` | ends the run and records it as **finished**, with how long it took, when it ended and the assistant's last message (the last eight are kept, and each for at most three hours) |
| `Idle`, `SessionEnded` | ends the run quietly. Claude skips its `Stop` hook when you interrupt a turn, and `idle_prompt` then ends the run instead |
| its window's process exiting | ends the run quietly, like `SessionEnded`, and takes the session's prompts with it (see below) |

A run also keeps the process id of the window it runs in (`Run.window`): the latest one any of its hooks reported, so a later hook that couldn't find one never erases it.

A session whose terminal is closed mid-turn never sends `SessionEnded`. So every 5 seconds the server's sweep thread asks `Board::expire_gone` to end each live run whose window process no longer exists, checked with `platform::process_alive` (Windows: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` and `GetExitCodeProcess` still `STILL_ACTIVE`, where access denied counts as alive; macOS: `kill(pid, 0)` succeeds or fails with `EPERM`). The run ends quietly with no finished turn, its session counts as ended from that moment so a late hook can't bring it back, and its prompts are released. `Runs` takes the check as a closure, so it never calls the platform itself. A run without a known window still waits out the 15 minutes.

Hook processes carry the time they started (`started_ms`), and a session remembers when its last run ended, so a background hook that lands late (a `PostToolUse` racing the `Stop`) never brings a finished turn back. A run nobody hears from for 15 minutes is dropped (a long Bash call can be silent for up to 10), a finished turn leaves the recent list three hours after it ended, and turning the provider off drops its runs.

The app (`app/assistant/agents.rs`) turns runs into the notch:

- **Working**: a run that has lasted **10 seconds** shows as an `Activity::Agent`, so quick answers never flicker the notch. The closed notch shows **one bead per running agent** on its left (`notch/live/beads.rs`): **pearl** while it works, **honey** while it needs you, **jade** for a few seconds after it finishes, fading out. Up to four beads are drawn, then a count; a lone agent shows its own mark instead of a bead. The shape stays solid black and the beads settle in with the shared motion helpers. The agent's own mark is the Claude spark in Claude's orange, the ChatGPT knot, or for every other agent a pearl initial in a turning ring, and the right side says what the agent most in need is doing: **thinking** beside the time since the turn began, **doing** beside a verb such as "Editing". See [Notch](Notch.md#the-live-activity).
- **Needs you**: while a run waits on you its bead turns honey, and the right side says "Needs you". With "Questions in the notch" on, the prompt itself opens the notch anyway.
- **Alongside other things**: the assistant is one of up to three activities; with music playing or a recording going it becomes a liquid ear beside them. See [Notch](Notch.md#several-activities-notchlivesidesrs).
- **Clicking it**: clicking the live activity, or the assistant's ear, opens the [Agents page](Pages.md#agents-pagesagents). While a run waits, the Agents tab carries a yellow dot, and each run whose window is known has an **Open** pill that brings that terminal, IDE or app to the front (`Action::FocusWindow`, see [Pages](Pages.md#agents-pagesagents)).
- **Done**: when a run that lasted at least 10 seconds finishes, its bead turns jade for five seconds, and a small notice with a green checkmark says "<project> done" for about three seconds.

A video download takes the notch before the assistant's live activity, the assistant's before a tool's (a recording, a timer), and all of them come before the updater's. Updates also wait until no run is going, because installing restarts notchbase and would drop the hooks' connections.

## Installing the hooks (`assistant/install`)

For every agent that is turned on, while questions or progress in the notch are on, the app installs notchbase's hooks (at start-up, and whenever the settings change, whether from the Settings page or by editing `config.json` while notchbase runs); all of them at once. Turning one agent off removes only its hooks. With only progress on (`Hooks::Progress`), the answering hooks (`PermissionRequest`, and Codex's `PreToolUse` for questions) are left out, so notchbase never holds up an agent; an agent whose hooks never answer has none anyway. The board only accepts events from the agents that are on. Hooks are never touched while a [preview](Previews.md) is running.

| | Claude Code | Codex |
| --- | --- | --- |
| Config file | `settings.json` in `CLAUDE_CONFIG_DIR` or `~/.claude` | `hooks.json` in `CODEX_HOME` or `~/.codex` |
| Command | the executable path, with args `["hook", "claude"]` | a shell command: the quoted executable path followed by `hook codex` |
| Blocking hook | `PermissionRequest` for every tool, with a timeout of the hold plus a minute | `PermissionRequest` for every tool, timeout of the hold plus a minute, status message "Waiting for notchbase" |
| Other hooks | `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `UserPromptSubmit`, `Stop` and `Notification` run asynchronously; `SessionEnd` runs quickly in the foreground | `PreToolUse` for `request_user_input` (10 s timeout); `PostToolUse`, `UserPromptSubmit` and `Stop` asynchronously; `SessionEnd` in the foreground |

Where the other agents' hooks go, and how our handlers look there (every command runs `notchbase hook <key>`):

| Agent | File | Layout | Notes |
| --- | --- | --- | --- |
| Gemini CLI | `settings.json` in `~/.gemini` (`GEMINI_CLI_HOME` stands in for the home folder) | `hooks.<Event>` groups with a `matcher` for tool events | timeouts are in milliseconds; on Windows the command is `& 'exe' hook gemini` since hooks run in PowerShell; "found" needs `settings.json`, since Antigravity uses `~/.gemini` too |
| Cursor | `hooks.json` in `~/.cursor` | `{"version": 1, "hooks": {"<event>": [{command, timeout}]}}`, a flat list per event | events `beforeSubmitPrompt`, `postToolUse`, `stop`, `sessionEnd` only; on Windows PowerShell |
| GitHub Copilot | `notchbase.json` in `~/.copilot/hooks` (`COPILOT_HOME`) | a file of our own, same flat layout with `bash` or `powershell` for the command and `timeoutSec` | removed again when nothing else is in it |
| Qwen Code | `settings.json` in `~/.qwen` (`QWEN_HOME`) | Claude's layout, the executable run directly with args `["hook", "qwen"]` | timeouts in seconds, kept under 1000 since Qwen reads larger values as milliseconds |
| Factory Droid | `settings.json` in `~/.factory` | Claude's layout, a shell command, `onFailure: "continue"` | not `hooks.json`, which could take over from hooks already in `settings.json` |
| Junie | `config.json` in `~/.junie` | Claude's layout, a shell command | timeouts in seconds; no `PermissionRequest` or `PreToolUse` hook |
| Auggie | `settings.json` in `~/.augment` | Claude's layout, a shell command | timeouts in milliseconds; events `PromptSubmit`, `PostToolUse`, `Stop`, `SessionEnd` |
| Kiro | `notchbase.json` in `~/.kiro/hooks` (`KIRO_HOME`) | `{"version": "v1", "hooks": [{name, trigger, action: {type, command}, timeout}]}` | removed again when nothing else is in it |

The installer is careful with the user's files (`install/json_file.rs`, `install/hooks.rs`):

- It only installs if the assistant's config directory already exists; otherwise it reports that the assistant is not set up on this computer yet.
- It refuses to edit a file that is larger than 16 MB, not valid JSON, or not a JSON object, and says so, leaving the file untouched. A UTF-8 byte order mark is tolerated.
- It first **strips** any existing notchbase handlers (recognised by the executable name, `notchbase` or the current executable's stem, plus the hook arguments), removing groups and events that become empty, then appends the new groups. Other hooks are never touched. Running it twice changes nothing, and `installed()` checks exactly that.
- Before the first change it keeps a one-time backup, `<file>.notchbase.bak`.
- It writes to a temporary sibling file and renames it into place (retrying briefly if the file is locked), keeps the file's permissions on Unix, preserves a trailing newline, and writes through symlinks to the real file.

After installing hooks for Codex for the first time, or again after notchbase moved (the command names the executable, so Codex sees a changed hook), the notch says "Open Codex and run /hooks to trust notchbase", because Codex asks the user to trust new hooks. Settings › Assistant says the same under Codex's switch while it is on. None of the other agents asks for user-level hooks.

Settings files that carry comments (Gemini CLI, Qwen Code and Droid accept them) are refused like any file that isn't strict JSON, so the hooks of that agent report the problem and the file is left alone.

## AI clients through MCP (`mcp/`, `desk.rs`)

Hooks watch an agent's whole session. An AI client can also reach the notch on purpose through `notchbase mcp`, a stdio MCP server with four tools (`notch_notify`, `notch_progress`, `notch_done`, `notch_ask`). See [MCP](MCP.md) for the tools, what shows in the notch and how a question times out.

Its calls arrive on the same loopback port as a third kind of line, `{"token": ..., "mcp": {...}}` (`call.rs`, `Inbound::Mcp`), and `Shared::mcp` in `server.rs` hands them to `desk.rs`:

- A notice, progress or done is queued as an `McpEvent` (at most 64, progress replaced in place, a done never dropped for progress) for `Assistant::mcp_events()`, the app is woken and one reply line `accepted` goes back. The server thread never touches the UI.
- A question is a held prompt on the board for `Provider::Mcp`, a constant beside the registry's agents and not one of them: no hook, no installer entry, no Settings switch, no config key, not in `Provider::all()`. It is always `PromptKind::Questions` with `answerable: true`, so only an option index can answer it. An `Allow`, `Always`, `Deny`, an out-of-range pick or "answer elsewhere" closes it with no answer. It waits until you answer, until its deadline (`wait_ms`, at most 300 seconds), until the board closes it, or until the client hangs up (then it leaves the notch and nothing is written back). At most 3 are open at once.
- A client with work going has a run on the board like an agent: `notch_progress` is a heartbeat, `notch_ask` a wait. The run ends with the client's last activity (`notch_done` ends it as a finished turn, an answered question as an idle one), so the Agents page lists it with a pearl "M" mark and its name where the project goes. In the closed notch a working client is its live activity and a waiting one gets a bead.
- It follows the assistant switches: `connect_assistant` (in `src/app/assistant`) turns `Provider::Mcp` on with the master switch `assistant.enabled` alone, `Assistant::allow_mcp_questions` follows "Questions in the notch", and "Progress in the notch" decides whether their live activities show. Off, a call is refused with an error the model can read, and what clients had going is forgotten.

The app's side is `src/app/assistant/mcp.rs`: the state of the live activities (one slot each, up to 4, updated in place by client and id, dropped after 10 quiet minutes, one wake-up for the next expiry), and `src/notch/live/agents.rs` builds the notice strip and the live node. The card shows a client's name in place of "agent · project", and its link says "Dismiss".

## Things to keep in mind

- The hook client and the app must agree on the data directory. If you run the app with `NOTCHBASE_DATA_DIR` set, the hooks the assistant runs must see the same variable, or they will not find `assistant.json` and will silently fall back to the assistant's own prompts.
- Hooks point at the executable that installed them. Moving or rebuilding notchbase at another path means reinstalling (toggle the setting off and on); stale handlers are recognised by name and replaced.
- Nothing here needs network access. All traffic stays on `127.0.0.1`.

## Tests

`assistant/tests` covers the board (every signal, holds, sweeping, muting), runs (starting, waiting, finishing, late hooks, going stale, remembering their window, the window a prompt belongs to, ending when that window's process is gone), the wire format (including events from older hooks without a window), the `show` call (`tests/call.rs`: it reaches the app and wakes it, a wrong token is ignored, nothing listening means nothing is sent), and full flows through a real server and client in temporary directories; `tests/child.rs` has ignored tests that run the built `notchbase` binary as a hook process (see [Building and Testing](Building-and-Testing.md#ignored-tests)). `hook/window` tests the ancestor walk (nearest owner, the 12-step limit, loops) and has an ignored test that prints the window owner of the shell running it. `hook/tests.rs` checks payload mapping, descriptions, fingerprints and rendered decisions for Claude Code and Codex, `hook/other_agents.rs` does the same for the other agents on payloads shaped as each reference documents them (and checks that Claude's reading leaves Cursor's, Devin's and Droid's imported events alone), and `install/tests.rs` checks installing, reinstalling, uninstalling, backups, refusals and command recognition on both Windows-style and Unix-style commands, for every agent.


## Plan usage

A finished turn or tool of Claude, Codex, Gemini or Copilot makes the Stats page read that agent's plan usage again (`src/app/assistant/usage.rs`; the readers coalesce to one request a minute). `notchbase statusline`, Claude Code's status-line command that forwards Claude's `rate_limits` and chains the user's own status line, takes the place of the user's own `statusLine` while Claude is on, and only when they already have one: someone without a status line is never given one, since a line that prints nothing may still take a row in Claude Code (their own one is kept in notchbase's data folder, run after ours and restored when Claude is switched off; one they set after ours is left alone).
