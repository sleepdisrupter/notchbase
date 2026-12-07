//! Every client we can add notchbase to: its name, how to tell it's installed, which file holds its servers, and what
//! our entry looks like there. Each path comes from the client's own docs or source; the research is in
//! `.claude/work/agent-hub/clients.md`. Where it's inferred rather than documented, the line says so.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::approve::{Approve, List, Members, Spot};
use super::env::{Env, Platform};
use super::format::{Extra, Format, Json, LONG_MILLIS, LONG_SECONDS, NAME, Shape};

/// A client, as the Settings page lists it.
pub struct Client {
    pub id: &'static str,
    /// The brand name, as the person knows it.
    pub name: &'static str,
    /// Something worth knowing after adding, in a sentence.
    pub note: Option<&'static str>,
    pub(super) format: Format,
    /// How its own settings let our tools skip the confirmation, where its docs say how.
    pub(super) approve: Approve,
    /// Where its config is, when the client is installed.
    pub(super) find: fn(&Env) -> Option<Place>,
    /// Claude Code is added through its own command, as its docs advise, because it rewrites its config itself.
    pub(super) via_cli: bool,
}

/// The file to edit, and for Claude Code the command that does it.
pub(super) struct Place {
    pub(super) file: PathBuf,
    pub(super) cli: Option<PathBuf>,
    /// The file that holds the client's approvals when that isn't `file`. Claude Code keeps servers in
    /// `~/.claude.json` and permissions in `~/.claude/settings.json`.
    pub(super) approvals: Option<PathBuf>,
}

impl Place {
    fn file(file: PathBuf) -> Place {
        Place { file, cli: None, approvals: None }
    }

    /// The file approvals go in.
    pub(super) fn approvals_file(&self) -> &Path {
        self.approvals.as_deref().unwrap_or(&self.file)
    }
}

const fn json(container: &'static str, shape: Shape, extras: &'static [Extra], strict: bool) -> Format {
    Format::Json(Json { container, shape, extras, strict })
}

const SERVERS: &str = "mcpServers";
const PLAIN: Shape = Shape::Plain { kind: None };
const STDIO: Shape = Shape::Plain { kind: Some("stdio") };
const MILLIS: Extra = Extra::Timeout("timeout", LONG_MILLIS);
const SECONDS: Extra = Extra::Timeout("timeout", LONG_SECONDS);

const fn client(id: &'static str, name: &'static str, format: Format, find: fn(&Env) -> Option<Place>) -> Client {
    Client { id, name, note: None, format, approve: Approve::No, find, via_cli: false }
}

// What each client documents for letting a server's tools skip the confirmation. Each is only a per-tool or per-server
// allow, never a wildcard past our server.

/// Claude Code: `permissions.allow` in the user's `settings.json`, entries `mcp__<server>__<tool>`; a trailing `*`
/// after the server is the server-wide form. https://code.claude.com/docs/en/permissions
const CLAUDE: Approve = Approve::Spot(Spot::List(List {
    path: &["permissions", "allow"],
    item: claude_item,
    covers: &["mcp__notchbase", "mcp__notchbase__*"],
    vetoes: &["deny", "ask"],
}));

fn claude_item(tool: &str) -> Value {
    json!(format!("mcp__{NAME}__{tool}"))
}

/// Devin CLI: the same `permissions.allow` rules, in `config.json`. https://docs.devin.ai/cli/reference/permissions.md
const DEVIN: Approve = Approve::Spot(Spot::List(List {
    path: &["permissions", "allow"],
    item: claude_item,
    covers: &["mcp__notchbase__*"],
    vetoes: &["deny", "ask"],
}));

/// Crush: `permissions.allowed_tools`, MCP tools as `mcp_<server>_<tool>`. https://crush.charm.land/configuration/permissions
const CRUSH: Approve = Approve::Spot(Spot::List(List {
    path: &["permissions", "allowed_tools"],
    item: crush_item,
    covers: &[],
    vetoes: &[],
}));

fn crush_item(tool: &str) -> Value {
    json!(format!("mcp_{NAME}_{tool}"))
}

/// Augment: a `toolPermissions` rule per tool, named `<tool>_<server>`, with `permission: {type: allow}`.
/// https://docs.augmentcode.com/cli/permissions.md
const AUGMENT: Approve =
    Approve::Spot(Spot::List(List { path: &["toolPermissions"], item: augment_item, covers: &[], vetoes: &[] }));

fn augment_item(tool: &str) -> Value {
    json!({ "toolName": format!("{tool}_{NAME}"), "permission": { "type": "allow" } })
}

/// Zed (0.224 and later): `agent.tool_permissions.tools["mcp:<server>:<tool>"] = {"default": "allow"}`; MCP tools only
/// take the per-tool form. https://zed.dev/docs/ai/tool-permissions
const ZED: Approve = Approve::Spot(Spot::Members(Members {
    path: &["agent", "tool_permissions", "tools"],
    key: zed_key,
    value: zed_value,
    covers: &[],
}));

fn zed_key(tool: &str) -> String {
    format!("mcp:{NAME}:{tool}")
}

fn zed_value() -> Value {
    json!({ "default": "allow" })
}

/// Kilo Code: `permission` in `kilo.jsonc`, MCP tools as `<server>_<tool>` (and `<server>_*`) set to `allow`.
/// https://kilo.ai/docs/automate/mcp/using-in-kilo-code
const KILO: Approve = Approve::Spot(Spot::Members(Members {
    path: &["permission"],
    key: kilo_key,
    value: kilo_value,
    covers: &["notchbase_*"],
}));

fn kilo_key(tool: &str) -> String {
    format!("{NAME}_{tool}")
}

fn kilo_value() -> Value {
    json!("allow")
}

/// The clients, in the order a person would look for them.
pub static CLIENTS: &[Client] = &[
    Client {
        via_cli: true,
        approve: CLAUDE,
        ..client("claude-code", "Claude Code", json(SERVERS, STDIO, &[], false), claude_code)
    },
    Client { approve: Approve::Table, ..client("codex", "Codex", Format::Toml, codex) },
    Client {
        approve: Approve::Trust,
        ..client("gemini-cli", "Gemini CLI", json(SERVERS, PLAIN, &[MILLIS], false), gemini)
    },
    client("cursor", "Cursor", json(SERVERS, STDIO, &[], false), cursor),
    client("windsurf", "Windsurf", json(SERVERS, PLAIN, &[], false), windsurf),
    client("windsurf-next", "Windsurf Next", json(SERVERS, PLAIN, &[], false), windsurf_next),
    Client { approve: DEVIN, ..client("devin", "Devin", json(SERVERS, PLAIN, &[], false), devin) },
    client("vscode", "VS Code", json("servers", STDIO, &[], false), vscode),
    client("copilot-cli", "Copilot CLI", json(SERVERS, STDIO, &[MILLIS, Extra::Tools], false), copilot_cli),
    Client { approve: ZED, ..client("zed", "Zed", json("context_servers", PLAIN, &[SECONDS], false), zed) },
    Client {
        note: Some("Quit and reopen Claude Desktop to finish. It stops waiting for a tool after about a minute."),
        ..client("claude-desktop", "Claude Desktop", json(SERVERS, PLAIN, &[], true), claude_desktop)
    },
    Client {
        approve: Approve::Trust,
        ..client("qwen-code", "Qwen Code", json(SERVERS, PLAIN, &[MILLIS], false), qwen)
    },
    client("opencode", "OpenCode", json("mcp", Shape::Array, &[Extra::Enabled, MILLIS], false), opencode),
    client("amp", "Amp", json("amp.mcpServers", PLAIN, &[], false), amp),
    client("droid", "Droid", json(SERVERS, STDIO, &[MILLIS], false), droid),
    Client { approve: Approve::Names("autoApprove"), ..client("kiro", "Kiro", json(SERVERS, PLAIN, &[], false), kiro) },
    Client {
        approve: Approve::Names("autoApprove"),
        ..client("cline", "Cline", json(SERVERS, PLAIN, &[SECONDS], false), cline)
    },
    Client {
        approve: Approve::Names("alwaysAllow"),
        ..client("roo-code", "Roo Code", json(SERVERS, PLAIN, &[SECONDS], true), roo)
    },
    client("continue", "Continue", json(SERVERS, PLAIN, &[], false), continue_dev),
    client("lm-studio", "LM Studio", json(SERVERS, PLAIN, &[], false), lm_studio),
    client("junie", "Junie", json(SERVERS, PLAIN, &[MILLIS], false), junie),
    Client { approve: CRUSH, ..client("crush", "Crush", json("mcp", STDIO, &[], false), crush) },
    Client { approve: AUGMENT, ..client("auggie", "Auggie", json(SERVERS, STDIO, &[], false), auggie) },
    client("pi", "Pi", json(SERVERS, PLAIN, &[SECONDS], false), pi),
    client("warp", "Warp", json(SERVERS, PLAIN, &[], false), warp),
    Client {
        approve: KILO,
        ..client("kilo-code", "Kilo Code", json("mcp", Shape::Array, &[Extra::Enabled], false), kilo)
    },
    client("void", "Void", json(SERVERS, PLAIN, &[], false), void),
];

fn dir(path: &Path) -> bool {
    path.is_dir()
}

/// The file that already names us if there is one, else the first that exists, else the last candidate.
fn pick(candidates: &[PathBuf]) -> PathBuf {
    let names_us = |file: &&PathBuf| fs::read_to_string(file).is_ok_and(|text| text.contains(NAME));
    candidates
        .iter()
        .find(names_us)
        .or_else(|| candidates.iter().find(|file| file.is_file()))
        .or(candidates.last())
        .cloned()
        .unwrap_or_default()
}

// Claude Code: https://code.claude.com/docs (MCP, "Installing MCP servers"). `~/.claude.json`, or
// `$CLAUDE_CONFIG_DIR/.claude.json`. The user-scope `mcpServers` key is widely seen but not printed in the docs.
fn claude_code(env: &Env) -> Option<Place> {
    let (folder, file) = match env.var("CLAUDE_CONFIG_DIR") {
        Some(root) => (root.to_path_buf(), root.join(".claude.json")),
        None => (env.home.join(".claude"), env.home.join(".claude.json")),
    };
    let cli = env.binary("claude");
    let settings = folder.join("settings.json");
    (dir(&folder) || file.is_file() || cli.is_some()).then_some(Place { file, cli, approvals: Some(settings) })
}

// Codex: `config.toml` in `$CODEX_HOME`, else `~/.codex` (developers.openai.com/codex/mcp).
fn codex(env: &Env) -> Option<Place> {
    let folder = env.var("CODEX_HOME").map_or_else(|| env.home.join(".codex"), PathBuf::from);
    (dir(&folder) || env.binary("codex").is_some()).then(|| Place::file(folder.join("config.toml")))
}

// Gemini CLI: `~/.gemini/settings.json`. The folder alone doesn't prove it, since Antigravity has one too.
fn gemini(env: &Env) -> Option<Place> {
    let file = env.home.join(".gemini").join("settings.json");
    (file.is_file() || env.binary("gemini").is_some()).then(|| Place::file(file))
}

fn qwen(env: &Env) -> Option<Place> {
    let folder = env.home.join(".qwen");
    (dir(&folder) || env.binary("qwen").is_some()).then(|| Place::file(folder.join("settings.json")))
}

// Cursor: `~/.cursor/mcp.json`. The Windows path follows the same `~` rule; the installer's folder is inferred.
fn cursor(env: &Env) -> Option<Place> {
    let folder = env.home.join(".cursor");
    (dir(&folder) || env.has_app("Cursor") || env.has_program("cursor", "Cursor.exe"))
        .then(|| Place::file(folder.join("mcp.json")))
}

// Windsurf, now Devin Desktop: the editor's discovery file is `~/.codeium/windsurf/mcp_config.json`.
fn windsurf(env: &Env) -> Option<Place> {
    let folder = env.home.join(".codeium").join("windsurf");
    // On Windows `%APPDATA%\Devin` is the same folder as the Devin command line tool's, so it proves nothing there.
    let devin_data = env.platform == Platform::Mac && dir(&env.app_support("Devin"));
    let app = env.has_app("Windsurf") || env.has_app("Devin") || dir(&env.app_support("Windsurf")) || devin_data;
    (dir(&folder) || app).then(|| Place::file(folder.join("mcp_config.json")))
}

fn windsurf_next(env: &Env) -> Option<Place> {
    let folder = env.home.join(".codeium").join("windsurf-next");
    dir(&folder).then(|| Place::file(folder.join("mcp_config.json")))
}

// Devin (CLI, and the Local agent in Devin Desktop): `~/.config/devin/mcp_config.json`, `%APPDATA%\devin\` on Windows.
fn devin(env: &Env) -> Option<Place> {
    let folder = match env.platform {
        Platform::Mac => env.xdg_config().join("devin"),
        Platform::Windows => env.app_data.join("devin"),
    };
    (dir(&folder) || env.binary("devin").is_some()).then(|| Place {
        file: folder.join("mcp_config.json"),
        cli: None,
        approvals: Some(folder.join("config.json")),
    })
}

// VS Code: the profile's `mcp.json`, key `servers`. The path is the user folder the docs name for settings.json.
fn vscode(env: &Env) -> Option<Place> {
    let user = env.vscode_user();
    (dir(&user) || env.has_app("Visual Studio Code") || env.has_program("Microsoft VS Code", "Code.exe"))
        .then(|| Place::file(user.join("mcp.json")))
}

// Copilot CLI, and the Copilot agent in VS Code: `~/.copilot/mcp-config.json`, or `$COPILOT_HOME`.
fn copilot_cli(env: &Env) -> Option<Place> {
    let folder = env.var("COPILOT_HOME").map_or_else(|| env.home.join(".copilot"), PathBuf::from);
    (dir(&folder) || env.binary("copilot").is_some()).then(|| Place::file(folder.join("mcp-config.json")))
}

// Zed: `~/.config/zed/settings.json`, `%APPDATA%\Zed\settings.json` on Windows.
fn zed(env: &Env) -> Option<Place> {
    let folder = match env.platform {
        Platform::Mac => env.xdg_config().join("zed"),
        Platform::Windows => env.app_data.join("Zed"),
    };
    (dir(&folder) || env.has_app("Zed") || env.has_program("Zed", "Zed.exe"))
        .then(|| Place::file(folder.join("settings.json")))
}

// Claude Desktop: `claude_desktop_config.json` in its data folder. The Microsoft Store build can't see `%APPDATA%`:
// it reads a copy under `%LOCALAPPDATA%\Packages\Claude_<hash>\LocalCache\Roaming\Claude`, so that one wins when it exists.
fn claude_desktop(env: &Env) -> Option<Place> {
    let file = "claude_desktop_config.json";
    let windows = env.platform == Platform::Windows;
    if let Some(package) = store_package(env).filter(|_| windows) {
        return Some(Place::file(package.join("LocalCache").join("Roaming").join("Claude").join(file)));
    }
    let folder = env.app_support("Claude");
    let installed =
        dir(&folder) || env.has_app("Claude") || (windows && dir(&env.local_app_data.join("AnthropicClaude")));
    installed.then(|| Place::file(folder.join(file)))
}

/// `%LOCALAPPDATA%\Packages\Claude_<hash>`, the folder the Store build keeps its data in.
fn store_package(env: &Env) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(env.local_app_data.join("Packages"))
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("Claude_") && entry.path().is_dir())
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found.into_iter().next()
}

// OpenCode: `~/.config/opencode/opencode.json` or `.jsonc` (opencode.ai/docs/config), `$XDG_CONFIG_HOME` first.
fn opencode(env: &Env) -> Option<Place> {
    let folder = env.xdg_config().join("opencode");
    (dir(&folder) || env.binary("opencode").is_some())
        .then(|| Place::file(pick(&[folder.join("opencode.jsonc"), folder.join("opencode.json")])))
}

// Amp: `~/.config/amp/settings.json` or `.jsonc`, the servers under the flat key `amp.mcpServers`.
fn amp(env: &Env) -> Option<Place> {
    let folder = env.xdg_config().join("amp");
    (dir(&folder) || env.binary("amp").is_some())
        .then(|| Place::file(pick(&[folder.join("settings.jsonc"), folder.join("settings.json")])))
}

// Factory Droid: `~/.factory/mcp.json`. The Windows path follows from where its settings.json lives.
fn droid(env: &Env) -> Option<Place> {
    let folder = env.home.join(".factory");
    (dir(&folder) || env.binary("droid").is_some()).then(|| Place::file(folder.join("mcp.json")))
}

// Kiro: `~/.kiro/settings/mcp.json`, or under `$KIRO_HOME`. The IDE and the CLI read the same file.
fn kiro(env: &Env) -> Option<Place> {
    let folder = env.var("KIRO_HOME").map_or_else(|| env.home.join(".kiro"), PathBuf::from);
    (dir(&folder) || env.binary("kiro-cli").is_some() || env.has_program("Kiro", "Kiro.exe"))
        .then(|| Place::file(folder.join("settings").join("mcp.json")))
}

// Cline: `~/.cline/data/settings/cline_mcp_settings.json`, shared by the VS Code extension and the CLI.
fn cline(env: &Env) -> Option<Place> {
    let folder = env.home.join(".cline");
    (dir(&folder) || env.binary("cline").is_some())
        .then(|| Place::file(folder.join("data").join("settings").join("cline_mcp_settings.json")))
}

// Roo Code: `mcp_settings.json` in the extension's storage folder under VS Code. Derived from its source, not its docs.
fn roo(env: &Env) -> Option<Place> {
    let storage = env.vscode_user().join("globalStorage").join("rooveterinaryinc.roo-cline");
    dir(&storage).then(|| Place::file(storage.join("settings").join("mcp_settings.json")))
}

// Continue: any file in `~/.continue/mcpServers/` is read, so ours is a file of its own.
fn continue_dev(env: &Env) -> Option<Place> {
    let folder = env.home.join(".continue");
    dir(&folder).then(|| Place::file(folder.join("mcpServers").join("notchbase.json")))
}

// LM Studio: `~/.lmstudio/mcp.json`. One report has a copy in `~/.cache/lm-studio` instead, so use whichever is there.
fn lm_studio(env: &Env) -> Option<Place> {
    let main = env.home.join(".lmstudio");
    let cache = env.home.join(".cache").join("lm-studio");
    if dir(&main) {
        return Some(Place::file(main.join("mcp.json")));
    }
    if cache.join("mcp.json").is_file() {
        return Some(Place::file(cache.join("mcp.json")));
    }
    (dir(&cache) || env.has_app("LM Studio")).then(|| Place::file(main.join("mcp.json")))
}

fn junie(env: &Env) -> Option<Place> {
    let folder = env.home.join(".junie");
    (dir(&folder) || env.binary("junie").is_some()).then(|| Place::file(folder.join("mcp").join("mcp.json")))
}

// Crush: `crush.json` in `~/.config/crush`, the servers under `mcp`.
fn crush(env: &Env) -> Option<Place> {
    let folder = env.xdg_config().join("crush");
    (dir(&folder) || env.binary("crush").is_some()).then(|| Place::file(folder.join("crush.json")))
}

fn auggie(env: &Env) -> Option<Place> {
    let folder = env.home.join(".augment");
    (dir(&folder) || env.binary("auggie").is_some()).then(|| Place::file(folder.join("settings.json")))
}

fn pi(env: &Env) -> Option<Place> {
    let folder = env.home.join(".pi").join("agent");
    dir(&folder).then(|| Place::file(folder.join("mcp.json")))
}

fn warp(env: &Env) -> Option<Place> {
    let folder = env.home.join(".warp");
    (dir(&folder) || env.has_app("Warp")).then(|| Place::file(folder.join(".mcp.json")))
}

// Kilo Code: `~/.config/kilo/kilo.json` or `.jsonc`.
fn kilo(env: &Env) -> Option<Place> {
    let folder = env.xdg_config().join("kilo");
    (dir(&folder) || env.binary("kilo").is_some())
        .then(|| Place::file(pick(&[folder.join("kilo.jsonc"), folder.join("kilo.json")])))
}

fn void(env: &Env) -> Option<Place> {
    let folder = env.home.join(".void-editor");
    dir(&folder).then(|| Place::file(folder.join("mcp.json")))
}
