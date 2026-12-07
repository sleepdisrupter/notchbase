# connect

Adds the notchbase MCP server (`<notchbase exe> mcp`, over stdio) to every AI client on this computer, and takes it out again. Settings › Assistant calls it for the "Add notchbase to your AIs" row: `src/app/assistant/connect.rs` runs it on a worker thread and `src/pages/settings/assistant/connect.rs` draws it (see [wiki/MCP.md](../../../wiki/MCP.md#add-notchbase-to-your-ais-settings--assistant)).

## API (`mod.rs`)

- `Env::current()` reads the machine once. Tests use `Env::in_home(platform, temp_home)`, which never looks at the real home folder and refuses to run programs.
- `scan(&env, exe)` gives each client a `State`: `NotInstalled`, `NotAdded`, `Added`, `OldPath(path)`, `Unreadable(why)` or `NameTaken`, and an `Approvals` (below). It reads files and changes nothing. `tally` counts them for "Added to 5 of 6", and for how many of those can be and are pre-approved.
- `add_all`, `remove_all`, `add_one`, `remove_one` give one `Outcome` per client: `result` is `Ok(Added | Updated | AlreadyAdded | Removed | NotThere | NotInstalled)` or an `Err` in plain words, and `approvals` is `Ok(Unsupported | Skipped | Added | AlreadyThere | Removed | NotThere)` or an `Err` in plain words. A problem with approvals never undoes `result`.
- `exe` is `own_exe()`, the same rule the hook installer uses. It must be a full path, and not one that disappears (App Translocation, a mounted disk image).
- Calls block on files, and Claude Code's on a command, so call them off the UI thread.

## How it edits

- Only the `notchbase` entry changes. Comments, other servers and the layout stay byte for byte. JSON and JSONC are cut into by `jsonc.rs`; TOML (Codex) goes through `toml_edit`.
- Every edit is re-read and checked: our entry is right, and nothing else in the file changed. A file that fails the check is not written.
- A file that doesn't parse, or that a strict client couldn't read (comments in Claude Desktop's), is left untouched and the reason is returned.
- The first write keeps `<file>.notchbase-backup`. Saves go through a temporary file that is renamed into place, follow symlinks and keep permissions.
- A second add changes nothing. An entry with an old path or other arguments is fixed in place; settings the person added (a timeout, `env`) stay.
- Remove takes out only our entry, and any object it leaves empty. A file we made for it is deleted. The backup goes when the file is back to what it saved.
- An entry named `notchbase` that isn't ours (another command) is never changed or removed.
- Nothing runs through a shell. Paths are written as JSON or TOML strings, so spaces, quotes and backslashes are escaped by the format.
- Timeouts: where a client has a documented tool timeout key, an hour is written the first time (a question to the person can wait).

## Pre-approving notchbase's tools (`approve.rs`)

Adding also tells the client to use `notch_notify`, `notch_progress`, `notch_done` and `notch_ask` without asking first, wherever the client's own docs give a per-tool or per-server allow. The four tools only show something in the notch or ask the person a question; they can't run anything. `Approvals` says where each client stands: `Unsupported` (no documented setting, so it asks the first time), `Missing`, `Partial`, `InPlace`, `Blocked` (the person set it the other way) or `Unreadable(why)`.

| Client | What is written | Where | Docs |
|---|---|---|---|
| Claude Code | `mcp__notchbase__<tool>` ×4 in `permissions.allow` | `~/.claude/settings.json` (`$CLAUDE_CONFIG_DIR`), not the servers file | code.claude.com/docs/en/permissions |
| Devin | the same four rules in `permissions.allow` | `config.json` beside `mcp_config.json` | docs.devin.ai/cli/reference/permissions.md |
| Codex | `[mcp_servers.notchbase.tools.<tool>] approval_mode = "approve"` ×4 | our entry | developers.openai.com/codex/mcp |
| Gemini CLI, Qwen Code | `"trust": true` | our entry | the clients' `mcp-server.md` / `mcp.md` |
| Kiro, Cline | `"autoApprove": [<4 tools>]` | our entry | kiro.dev/docs/mcp, cline's `mcp/schemas.ts` |
| Roo Code | `"alwaysAllow": [<4 tools>]` | our entry | docs.roocode.com/features/mcp |
| Zed (0.224+) | `agent.tool_permissions.tools["mcp:notchbase:<tool>"] = {"default": "allow"}` ×4 | same file | zed.dev/docs/ai/tool-permissions |
| Crush | `mcp_notchbase_<tool>` ×4 in `permissions.allowed_tools` | `crush.json` (the JSON form the docs call deprecated) | crush.charm.land/configuration/permissions |
| Auggie | `{"toolName": "<tool>_notchbase", "permission": {"type": "allow"}}` ×4 in `toolPermissions` | same file | docs.augmentcode.com/cli/permissions.md |
| Kilo Code | `"notchbase_<tool>": "allow"` ×4 in `permission` | same file | kilo.ai/docs/automate/mcp/using-in-kilo-code |

No documented setting, so these keep asking before the first call: Cursor, Windsurf, Windsurf Next, VS Code, Copilot CLI (its `--allow-tool` is per session; saved approvals are per folder and written by the CLI), Claude Desktop, OpenCode (its `permission` key is the V1 shape and V2 changed it, so no safe write), Amp (`amp.mcpPermissions` allows a server to run, not its calls), Droid, Continue, LM Studio, Junie, Pi (never asks), Warp, Void.

Rules:

- Only our four tool names are written, never a wildcard and never the server-wide form.
- **Already covered:** a hand-written server-wide allow counts as in place and nothing is added (`mcp__notchbase`, `mcp__notchbase__*` for Claude Code, `mcp__notchbase__*` for Devin, `notchbase_*` for Kilo, `"*"` in Kiro's list, Codex's `default_tools_approval_mode = "approve"`).
- **Opted out:** `trust: false`, a Codex mode other than `approve`, a Zed or Kilo setting for one of our tools other than allow, or a `deny` or `ask` rule for them in Claude Code or Devin. Nothing is written for that client, and `Approvals::Blocked` and an `Err` in `Outcome.approvals` say why.
- **Inside our entry** (Codex, Gemini, Qwen, Kiro, Cline, Roo) the approvals are part of the entry: `add` writes both in one edit, so a remove still gives the file back byte for byte, and they go with the entry. A list the person started (`autoApprove: ["mine"]`) keeps their names and gains only what's missing.
- **Beside our entry** (Claude Code, Devin, Zed, Crush, Auggie, Kilo) the lists and maps are shared with the person's own settings, so every item written is recorded in `<file>.notchbase-approvals` (`{"added": [...], "made": bool}`), saved before the file is, and put back if the save fails. Remove takes out exactly the recorded items that are still there as we wrote them, then the record. An item the person wrote, even an identical line they added first, is never recorded and never removed. Without a record (deleted, or the person approved by hand before notchbase) nothing is removed. A record that can't be read is an error and changes nothing.
- A file that holds only what we put there, and was made by that write (`made`), is deleted when it is empty again. A person's file is saved, never restored from a backup, since it may have changed since (Claude Code rewrites `settings.json` itself, and the hook installer edits it too).
- An approvals file that doesn't parse, or has the wrong kind of value where we'd write, is left untouched and the reason comes back in `Outcome.approvals`; the server is still added.
- Array edits are cut in like object edits: the person's other items, comments, commas and layout stay, and each edit is re-read and checked against the same edit applied to the parsed file before it is saved.

## Clients (`clients.rs`)

Each path is from the client's own docs or source (research in `.claude/work/agent-hub/clients.md`). Installed means its folder, app or command exists; a folder is never made for a client that isn't. Mac / Windows:

| Client | File | Key |
|---|---|---|
| Claude Code | `~/.claude.json` (`$CLAUDE_CONFIG_DIR`), through `claude mcp add-json --scope user` | `mcpServers` |
| Codex | `~/.codex/config.toml` (`$CODEX_HOME`) | `[mcp_servers.notchbase]` |
| Gemini CLI | `~/.gemini/settings.json` | `mcpServers` |
| Qwen Code | `~/.qwen/settings.json` | `mcpServers` |
| Cursor | `~/.cursor/mcp.json` | `mcpServers` |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` | `mcpServers` |
| Windsurf Next | `~/.codeium/windsurf-next/mcp_config.json` | `mcpServers` |
| Devin | `~/.config/devin/mcp_config.json`; `%APPDATA%\devin\` on Windows | `mcpServers` |
| VS Code | `…/Code/User/mcp.json` | `servers` |
| Copilot CLI | `~/.copilot/mcp-config.json` (`$COPILOT_HOME`) | `mcpServers` |
| Zed | `~/.config/zed/settings.json`; `%APPDATA%\Zed\` | `context_servers` |
| Claude Desktop | `…/Claude/claude_desktop_config.json`; the Store build's `%LOCALAPPDATA%\Packages\Claude_*\LocalCache\Roaming\Claude\` wins when it exists | `mcpServers` |
| OpenCode | `~/.config/opencode/opencode.json(c)` | `mcp`, command array |
| Amp | `~/.config/amp/settings.json(c)` | `amp.mcpServers` |
| Droid | `~/.factory/mcp.json` | `mcpServers` |
| Kiro | `~/.kiro/settings/mcp.json` (`$KIRO_HOME`) | `mcpServers` |
| Cline | `~/.cline/data/settings/cline_mcp_settings.json` | `mcpServers` |
| Roo Code | VS Code `globalStorage/rooveterinaryinc.roo-cline/settings/mcp_settings.json` (derived from its source) | `mcpServers` |
| Continue | `~/.continue/mcpServers/notchbase.json` (a file of ours) | `mcpServers` |
| LM Studio | `~/.lmstudio/mcp.json`, or `~/.cache/lm-studio/mcp.json` where that is the one there | `mcpServers` |
| Junie | `~/.junie/mcp/mcp.json` | `mcpServers` |
| Crush | `~/.config/crush/crush.json` | `mcp` |
| Auggie | `~/.augment/settings.json` | `mcpServers` |
| Pi | `~/.pi/agent/mcp.json` | `mcpServers` |
| Warp | `~/.warp/.mcp.json` | `mcpServers` |
| Kilo Code | `~/.config/kilo/kilo.json(c)` | `mcp`, command array |
| Void | `~/.void-editor/mcp.json` | `mcpServers` |

Left out: Goose (its YAML is rewritten by Goose and there is no YAML parser here to prove an edit safe), Visual Studio, Xcode, Trae, Cody and JetBrains AI Assistant (no sourced install check, or no file; its settings page has an "Import from Claude" button that reads Claude Desktop's file), Warp's other sources (it reads Claude's and Codex's files by itself).

Tests (`tests/`): the editor, a golden file per format in `golden/` (rewrite with `UPDATE_GOLDEN=1` and read the diff), approvals per client (`approvals.rs`: golden per format, idempotence, mixed ownership, broken files, every array layout), every client on both operating systems, detection, and Claude Code with a stand-in command. Run `cargo test assistant::connect`. Nothing reads the real home folder.
