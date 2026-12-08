# Stats

The Stats page shows four hardware gauges (CPU, GPU, memory, disk), a two-minute temperature graph that shows when the computer throttles, and a plan usage card for every agent that is switched on in Settings and has a usage source: **Claude**, **ChatGPT** (through Codex), **Gemini** and **Copilot**. `src/stats` gathers the numbers without blocking the UI; the page is described in [Pages](Pages.md#stats-pagesstats).

## The `Stats` service (`stats/mod.rs`)

`Stats` owns a hardware sampler and the plan usage readers, and keeps a `Snapshot`:

| Field | Meaning |
| --- | --- |
| `cpu`, `gpu` | utilisation, 0..1 |
| `gpu_name` | the GPU's marketing name |
| `mem_used`, `mem_total` | bytes of RAM |
| `disk_free`, `disk_total` | bytes on the system volume |
| `listing` | the gauge the page has unfolded, if any: `Cpu` or `Memory` list apps, `Disk` lists storage |
| `storage` | a `Storage`: the measured parts with their largest items, and whether the scan is still running (see [Storage](#storage-statsdisk)) |
| `apps` | an `AppUsage` for each app worth listing (see [Apps](#apps-statsapps)) |
| `sources` | a `UsageSource` for each agent that is switched on and has a usage source, in the catalogue's order: what the usage cards list (see [Plan usage](#plan-usage)) |
| `sources_refreshing` | whether any of them is being read right now |
| `claude`, `chatgpt` | a `PlanUsage` each, kept for the dock and the week log |
| `claude_refreshing`, `chatgpt_refreshing` | whether a refresh is in flight |
| `history` | a `UsageHistory`: the last seven days of usage for each assistant (see [History](#history-statshistory)) |
| `heat` | the last two minutes of `Heat` readings, oldest first (see [Heat](#heat-statsheat)) |

The app only samples the hardware while the Stats page is visible, once per `stats.refresh_ms` (1 second by default, at least 250 ms; `Stats::sample`). Each background source publishes into shared state and calls the app's wake closure; `Stats::sync` then copies what is new into the snapshot on the main thread. Plan usage isn't sampled at all: it is read when something warrants it (see [Plan usage](#plan-usage)). A manual refresh (clicking a usage card) calls `Stats::refresh_usage`. The agents that get a card are the ones switched on in Settings › Assistant (`assistant.agents.<key>.enabled`, with `assistant.enabled` as the master switch); see [Configuration](Configuration.md).

## Hardware (`stats/sampler.rs`, `stats/hardware`)

The `notchbase-stats` thread owns a `Probe`. It publishes the static facts (GPU name, disk) immediately, waits up to a second for the first request, and then takes a sample for each request, never more often than every 400 ms, so bursts of requests collapse into one sample.

- **CPU** and **memory** come from the `sysinfo` crate (global CPU usage, used and total RAM). CPU usage needs two readings, so the first sample reports nothing.
- **Disk** is the system volume's free and total space, re-read at most every 10 seconds.
  - Windows: `GetDiskFreeSpaceExW` on `%SystemDrive%` (falling back to `C:`).
  - macOS: the boot volume's capacity keys through `CFURLCopyResourcePropertyForKey`, including the "available for important usage" figure that matches what Finder shows.
- **GPU**:
  - Windows: a PDH query on the counter `\GPU Engine(*engtype_3D)\Utilization Percentage`, summing every 3D engine instance. The name is the first non-software DXGI adapter's description.
  - macOS: the `IOAccelerator` service's `PerformanceStatistics` dictionary, key `Device Utilization %`, read through IOKit. The name comes from the accelerator's `model` property, with "GPU" appended when it is missing ("Apple M4" becomes "Apple M4 GPU").

## Heat (`stats/heat`)

The `notchbase-heat` thread takes a `Heat` reading every 2 seconds (`HEAT_EVERY`) and keeps the last 60 (`HEAT_KEPT`, two minutes). It runs from launch whether or not the Stats page is open, so the graph already has a past when the page appears; opening and closing the page leaves the readings alone (0.37.0 sampled only while the page showed, which left the graph empty on every opening; 0.37.1 put the always-on sampling back). It wakes the app only for the first reading and for throttle notices: `Stats::sync` copies the readings while the page samples, only when there are new ones. A gap of more than 30 seconds between readings (`BREAK`, the computer slept) clears them, since the graph spaces its readings evenly. On a computer that reports nothing, the thread parks after three empty readings and looks again when the page or the notices setting changes.

What a reading looks at (`Look`) depends on whether the page shows. An SMC read costs about 140 µs of kernel time and an M-series Mac has dozens of temperature keys (43 on an M5), so while the page is closed a reading refreshes every fourth key and averages the newest value of every key; while it shows, every key is read. The two stay within about 0.2 °C of each other, idle or under load. Measured on an M5: 0.02% of one core with the page closed, 0.06% with it open. On Windows a reading is one PDH collection of the zones and the speed limit either way. The HID fallback reads all of its sensors each time.

A `Heat` is the CPU and GPU temperature in °C, each optional, and a `Limit`: `Speed(share)` (the share of full speed the processor may run at), `Pressure(level)` (`Nominal`, `Moderate`, `Heavy` or `Critical`), or `Unknown`. A reading counts as throttled below 97% speed or above nominal pressure. Readings outside 5 to 130 °C are dropped as sensors that aren't wired up.

- macOS (`heat/macos.rs`), with no administrator rights:
  - Temperatures from the System Management Controller (`AppleSMC`, `IOConnectCallStructMethod`), the way Mac temperature apps read it. At start every key is listed once, and the temperature keys that read a plausible value are kept: `Tp` and `Te` (`flt`) for the CPU and `Tg` for the GPU on Apple silicon, `TC` and `TG` (`sp78`) on Intel. Each side is the average of its keys. Which key is which isn't documented by Apple; these are the prefixes other tools use.
  - When the SMC has no keys for a side, the HID temperature sensors are read for it instead (`IOHIDEventSystemClient`, usage page `0xff00`, usage 5): `pACC`/`eACC MTR Temp` (or `tdie`) for the CPU and `GPU MTR Temp` for the GPU.
  - Throttling is the system's thermal pressure level, `com.apple.system.thermalpressurelevel` through `notify_get_state` (the level `powermetrics` reports): nominal, moderate, heavy, then trapping and sleeping, which both count as critical. Apple silicon reports no speed percentage without administrator rights.
- Windows (`heat/windows.rs`), PDH counters that need no administrator rights:
  - The CPU temperature is the hottest ACPI thermal zone, `\Thermal Zone Information(*)\High Precision Temperature` (tenths of a kelvin), or `Temperature` (kelvins) where that's missing. Not every PC exposes a zone. Windows reports no GPU temperature here.
  - Throttling is `\Processor Information(_Total)\% Performance Limit`: 100 at full speed, lower while heat or power hold the processor back.
- Other systems report nothing.

### Throttle notices

The heat thread also turns readings into starts and ends of throttling (`Tracker`, `Throttle::Started` and `Throttle::Ended`). Throttling starts with the first throttled reading. It ends only after 20 seconds in a row at full speed (`CALM_FOR`), so a computer that hovers at its limit makes one start and one end instead of a notice every few seconds; a reading with no speed limit at all neither ends nor counts. Only a start or an end calls the app's wake closure. The app takes the change every frame, whatever page shows (`Stats::throttle_change`, `App::sync_throttle`), and when `stats.throttle_notices` is on it shows a small notice in the notch for 10 seconds (`notch/notice/throttle.rs`, slot `u16::MAX - 9`): an orange gauge (a red one when macOS reports critical pressure, as the Stats card shades it) with "Throttled" beside a camera, or "Throttled a lot, CPU 84°" on an island ("Throttled 22%" on Windows), and a green gauge with "Full speed", or "Back to full speed, CPU 71°". While it shows, it outranks every other notice except a ringing alarm such as the timer's (see [Notch](Notch.md)). Turning the setting off takes away a notice that is showing. The previews `throttled` and `unthrottled` show them.

## Plan usage

Plan usage is event-driven. A reader sleeps until one of these happens, and then reads the numbers at once (never more than once a minute for a provider, so a busy agent doesn't become a poll):

- **The Stats page opens.** `Panel::refresh` tells `Stats` whether the page shows (`Stats::set_usage_visible`), and becoming visible reads every switched-on provider, so the page never opens on a stale number. Closing the page lets the readers go back to sleep.
- **An agent's turn ends** (`Stats::usage_activity`), even while the page is closed, so the numbers are current when it opens.
- **Claude Code's status line pushes** (`Stats::claude_statusline`), which is exact, free and about 0.3 seconds behind.
- **The refresh button** (pressing a card, `Action::RefreshStats`), with a 10 second gap against bursts.

Only the agents switched on are read, and only their logins are touched: `Panel::refresh` passes the switched-on agents to `Stats::set_usage_providers` every frame (it only does work when the list changes), and an agent that is switched off isn't read at all. Turning an agent off removes its card.

Each agent's reading is a `UsageSource` (`notchbase_usage`), whatever it measures:

```rust
struct UsageSource {
    id: &'static str,                 // "claude" "codex" "gemini" "copilot"
    title: &'static str,
    state: State,                     // Loading, Ready, SignedOut, Expired, Error(message)
    windows: Vec<Window>,             // empty unless Ready
    updated_at: Option<SystemTime>,   // when the numbers were read
    fragile: bool,                    // an undocumented endpoint, which can change without notice
}
struct Window { label, used: Option<f32>, amount: Option<Amount>, resets_at, minutes, estimated }
```

`State::Ready` with no windows means the plan has no limits to show. `notchbase_usage::KNOWN` says which agents have a source and why the others (Cursor, Kiro, Droid, Qwen Code) don't; those get no card, not an empty one.

### The cards (`pages/stats/card`)

Each agent gets one glass card under the temperature card, in the catalogue's order, with its name, its limits and, per limit, a bar with the share used on the left of a caption on the right. A card says the following (`card/model.rs`):

| Provider | Limits |
| --- | --- |
| Claude, ChatGPT | **5-hour** and **Weekly** (named by their length) |
| Gemini | one per model, by name ("2.5 Pro", "2.5 Flash"), as "880 of 1000" requests |
| Copilot | **Premium requests** for the month, as "210 of 300", and **Chat** or **Completions** only when capped |

- The caption is "23% used" (or "Limit reached" at 100%, or the counts where the provider gives them) and, after a dot, when the limit resets: "resets in 2h 14m" under a day, "resets Thu 17:46" within the week, "resets in 8d" beyond it. Digits in the captions have one width (`font::figures`), so a percentage ticking over doesn't shift the words.
- The bar is the agent's own color for Claude (orange) and ChatGPT (green) and pearl for the others, turning **honey** from 70% to 85% used and **garnet** from 90% to 100% (`pages/stats/tone.rs`). An allowance spent beyond its limit shows a full garnet bar and the real counts.
- A provider with more than four limits shows the four fullest, in their own order, and "and 2 more" under them.
- **"Updated 12m ago"** appears on the right of the title only when the numbers are genuinely stale, older than `USAGE_STALE_AFTER` (20 minutes). Fresh numbers say nothing about their age.
- With no numbers a card says why in one sentence: "Sign in to Claude or Claude Code to see usage", "Use Codex on this computer to see ChatGPT usage", "Sign in to the Gemini CLI to see usage", "Sign in to GitHub Copilot in your editor to see usage" when signed out; "Open the Claude app or run “claude” to refresh usage", "Open the Gemini CLI to refresh usage", "Sign in to GitHub Copilot again to see usage" when the login was refused; the error's own words ("Can't reach Google", "Rate limited, try again later") when a read failed, with "Read from an unofficial service, which can change without notice" under it for a fragile source (Gemini, Copilot); "No usage limits on this plan". While the first reading is on its way the card shimmers, with room for its limits.
- Cards fold in and out as agents are switched on and off (`ui::rows`), and a page that was closed for half a second shows them as they are. Pressing a card reads every agent again; its refresh glyph turns while it reads.
- Under the cards, the week of the agent chosen in Settings (`assistant.provider`) is charted when that agent has a card and a history (see [History](#history-statshistory)).

### Claude (`crates/usage/src/claude`)

Claude usage comes from the first of these that has it:

1. **Claude Code's status line** (`claude/statusline.rs`): the JSON Claude Code pipes a status-line command carries `rate_limits.five_hour` and `seven_day` (`used_percentage`, `resets_at`), the same numbers Claude shows, pushed after every reply. The app takes it with `Stats::claude_statusline`. A window whose reset time has already passed is dropped.
2. **The Claude desktop app's history file** (`claude/desktop.rs`). The app keeps a `plan-usage-history.json` file with recent usage samples. notchbase looks for it in:
   - Windows: `%APPDATA%\Claude`, and, for the Microsoft Store (MSIX) build, `%LOCALAPPDATA%\Packages\Claude_*\LocalCache\Roaming\Claude`, because packaged apps keep their AppData inside the package;
   - macOS: `~/Library/Application Support/Claude` and `~/Library/Application Support/Claude-3p`;
   - elsewhere: `$XDG_CONFIG_HOME/Claude` or `~/.config/Claude`.

   The newest file wins. It is parsed defensively (schema version 2, size-limited to 8 MB, retried briefly if it is being written) and cached by path, size and modification time. The file's samples give the 5-hour and weekly percentages; their reset times are inferred by finding where the current window started in the series (a drop after a reset, or the first use after being idle) and adding the window's length, so windows read from the history are marked as estimates. If the latest sample is at most **20 minutes** old, it is used as is.
3. **The Anthropic usage endpoint** (`claude/api.rs`). If neither has fresh numbers, notchbase asks `https://api.anthropic.com/api/oauth/usage` with the OAuth access token of your Claude Code login, at most **once a minute** after a turn or the page opening (every 5 minutes for the dock). The endpoint isn't documented by Anthropic. The token is read from (`claude/credentials`):
   - on macOS, the login Keychain item "Claude Code-credentials" (and the variants Claude Code uses for a custom config directory, suffixed with part of the SHA-256 of the directory), through `/usr/bin/security`;
   - the `.credentials.json` file in `CLAUDE_CONFIG_DIR` or `~/.claude`.

   Tokens are never logged (their debug form is redacted), requests are HTTPS-only with no redirects and a 10 second timeout, and a Keychain token is kept in memory between refreshes so the Keychain is not asked every time. The response's `five_hour` and `seven_day` windows (and the newer `limits` list) are parsed into usage windows.

How failures are handled (`claude/state.rs`, `claude/refresh.rs`):

- `401` means the login expired: the card says to open the Claude app or run `claude`, after first retrying once with freshly read credentials if the token came from the cache.
- `429` honours `Retry-After` (up to an hour) before asking the endpoint again.
- If macOS denies Keychain access, notchbase stops asking automatically for 6 hours (pressing the card asks again), and the card says "Allow Keychain access to read Claude usage".
- If the endpoint fails but a history file exists, the (older) history is shown instead.
- Errors never replace good numbers younger than 30 minutes: the card keeps showing the last good usage.

The status line is the only source that needs setting up. notchbase puts itself in front of a status line the user already has (theirs still prints as before) and never adds one for someone who has none; where it isn't installed Claude still updates after every turn through the endpoint, at most a minute behind.

### ChatGPT through Codex (`crates/usage/src/codex`)

ChatGPT plan usage is read from the files the Codex CLI writes, with no network access at all:

1. The Codex home is `CODEX_HOME` or `~/.codex` (`codex/home.rs`).
2. `codex/rollouts.rs` lists session logs: `sessions/YYYY/MM/DD/rollout-*.jsonl` for the 7 most recent days (the 64 newest), plus the 16 newest in `archived_sessions`, sorted by modification time.
3. `codex/tail.rs` reads each file **backwards** from the end in 64 KB chunks (at most 2 MB per file, 8 MB and 8 files per scan), looking for the last `event_msg` of type `token_count` that carries `rate_limits` for the main `codex` limit.
4. `codex/snapshot.rs` parses the primary and secondary windows (percent used, window length, reset time or seconds until reset), and `codex/slots.rs` places them into the 5-hour and weekly slots by their length. If a window's reset time has already passed, it is shown as 0% and marked as an estimate.
5. While the Stats page is visible, and for 2 minutes after a Codex turn, the rollouts folder is watched with the operating system's file notifications (FSEvents, `ReadDirectoryChangesW`; `watch/`), and only the changed file's new lines are read, so a Codex turn reaches the card in under a second. The watcher is dropped after those 2 minutes, so nothing runs while nobody looks.

Results are cached per file (path, size, modification time) so an unchanged log is not re-read. If there is no Codex home or no usage in any log, the card says "Use Codex on this computer to see ChatGPT usage".

### Gemini (`crates/usage/src/gemini`)

Gemini's quota is read the way the Gemini CLI's own `/stats` reads it: `loadCodeAssist` names the project, then `retrieveUserQuota` on `https://cloudcode-pa.googleapis.com/v1internal` (Google's internal Code Assist API, so the source is marked fragile). The reply's buckets become one limit per model, the fullest bucket of each model winning, with the request counts. The login is the Gemini CLI's own, read-only: `~/.gemini/oauth_creds.json` (or `GEMINI_CLI_HOME`), or on a Mac the Keychain item `gemini-cli-oauth`. notchbase never renews it, since that would mean using the CLI's own OAuth client: a lapsed token makes the card say "Open the Gemini CLI to refresh usage", and the next read works once the CLI has renewed it. The refresh token is never read. On Windows the current CLI keeps its login in the Credential Manager, which isn't read yet, so the card says signed out unless an older `oauth_creds.json` is there.

### Copilot (`crates/usage/src/copilot`)

Copilot's premium-request allowance comes from `https://api.github.com/copilot_internal/user`, the call the Copilot editor plugins make for their quota display (not in GitHub's documentation, so the source is marked fragile), with the login those plugins keep (`~/.config/github-copilot/apps.json` or `hosts.json`; `%LOCALAPPDATA%\github-copilot` on Windows). The Copilot CLI keeps its login elsewhere, which isn't read, so someone who only uses the CLI sees "Sign in to GitHub Copilot in your editor to see usage".

## History (`stats/history`)

notchbase keeps a small local log of plan usage so the Stats page can show when you burn through your limits.

**What is logged.** Every time a reader hands `Stats::sync` a new `PlanUsage::Ready`, one line is appended to the log: `{"at_ms":…,"provider":"claude","five_hour":0.42,"weekly":0.17}`. `at_ms` is the usage's `fetched_at` (when the numbers were true, not when they were read), `provider` is `claude` or `codex`, and a window the plan doesn't have is left out. Usage with neither window is not logged. A sample is only kept if it is newer than the last one for that assistant, and identical numbers are logged at most every 10 minutes, so re-reading the same history file or rollout never adds lines. Nothing is logged while a [preview](Previews.md) runs. Usage is read when the Stats page opens and after an agent's turn, so the log covers those times.

**Where.** `usage-history.jsonl` in the data directory (`%APPDATA%\notchbase` on Windows, `~/Library/Application Support/notchbase` on macOS, or `NOTCHBASE_DATA_DIR`). It never leaves your computer.

**Retention.** The `notchbase-history` thread loads the file once at start (at most 4 MB of it) and then owns it, appending samples as they arrive over a channel. On load, unreadable lines are skipped and samples older than **14 days** are dropped; if anything was dropped the file is rewritten (through a temporary file and a rename). When the file grows past **2000 lines** it is compacted the same way down to the newest 1500 samples. A missing or broken file is never fatal: the page simply has less history.

**The week.** `history/week.rs` turns the samples into a `UsageHistory` with one `Week` per assistant: seven `Day { peak, hit_limit, weekday }`, six days ago through today in local time (the UTC offset comes from the platform's local clock, `platform::utc_offset_secs`). `peak` is the day's highest 5-hour usage (the weekly usage for a plan without a 5-hour window), `hit_limit` is whether either window reached 100% that day, and `weekday` is the day's initial. The weeks are recomputed when a sample arrives, when the file finishes loading, and after local midnight, and `Snapshot::history` only changes when they do.

## Apps (`stats/apps`)

While the Stats page lists apps (`Stats::list_apps`, from `Action::ListApps`), every sample request tells the `notchbase-stats` thread so, and the `Probe` reads the apps at most every 1.5 seconds. When the list is folded the reader is dropped, so nothing is measured for a list nobody sees. macOS and Windows can list apps (`LISTS_APPS`); elsewhere the gauges are not clickable and the reader returns nothing. The CPU and Memory gauges list apps; the Disk gauge opens the storage view below, on both systems.

- **Reading, macOS** (`apps/macos.rs`): `proc_listallpids`, then `proc_pid_rusage` (`RUSAGE_INFO_V4`) for each process: CPU time (user plus system, in Mach ticks) and the physical footprint, the memory figure Activity Monitor shows. Processes owned by other users, such as WindowServer and `kernel_task`, can't be read without privileges and are skipped.
- **Reading, Windows** (`apps/windows.rs`): `EnumProcesses`, then for each process `GetProcessTimes` (kernel plus user time, 100 ns units) and `GetProcessMemoryInfo` with `PROCESS_MEMORY_COUNTERS_EX2`: the **private working set**, the figure Task Manager's Memory column shows (shared pages aren't counted once per helper process). Before Windows 10 1809, which doesn't report it, the private commit is used. A process's program path (`QueryFullProcessImageNameW`), account (`OpenProcessToken`, compared with notchbase's own SID) and `IsProcessCritical` are looked up once per process and remembered, keyed by its start time so a reused process id isn't mistaken for the old process. Processes of other accounts, and ones Windows won't describe, are skipped.
- **Grouping, macOS**: a process belongs to the app macOS holds responsible for it (`responsible_pid`, shared with the [mixer](Sound-Mixer.md)), keyed by that app's bundle identifier with helper suffixes removed, so a browser's helpers and whatever runs inside a terminal count toward the app. Processes whose owner is not an app (no `NSRunningApplication`, or one that may not activate) are left out.
- **Grouping, Windows**: processes are grouped by the program file they run from (the lower-cased image path), so Chrome's renderers, an Electron app's helpers and a second window all count toward one app. Only your own apps are listed (`apps/rules.rs`): anything with a window on screen (visible, not owned by another window, not a tool window, not cloaked, the way Alt+Tab decides), plus anything outside the Windows folder that runs without one (OneDrive, a sync helper). Windowless services in the Windows folder (`svchost.exe` and the like) are not apps. The name and icon are the ones the [mixer](Sound-Mixer.md) shows (the file description of the program, and its icon), loaded once per app.
- **CPU** is the group's CPU time since the previous read, divided by the time between reads and the number of cores: a share of the whole machine, like the gauge, not a share of one core. The first read after the list opens waits 250 ms and reads again so the first list already has shares.
- **What is published**: the five heaviest apps by CPU and the five heaviest by memory (up to ten), each with a name and icon loaded once per app. The page picks and orders the five for the chosen resource (`stats::top`), and shows the gauge's value minus those five as "Everything else".
- **Quitting** (`Stats::quit_app`, on the main thread): only an app that is in the snapshot and marked `quittable` is touched. On macOS every running instance with that bundle identifier gets `terminate`, or `forceTerminate` when forced; an app can be quit unless it is notchbase itself, Finder, or an Apple agent without a Dock icon. On Windows the app is looked up again by its program path and everything is checked again at that moment: your own account, none of its processes critical (`IsProcessCritical`) or notchbase itself, not the shell or a system helper (`explorer.exe`, `dwm.exe`, `svchost.exe`, `RuntimeBroker.exe` and the like), and, for a program in the Windows folder, a window on screen (so Notepad can be quit and a system service can't). A quit posts `WM_CLOSE` to every top-level window of the app (the same as the close button, and it never waits for a frozen app); a forced quit calls `TerminateProcess` on each process of the app. An app with no window to close can only be force-quit.

## Storage (`stats/disk`)

Opening the storage view (`Stats::list_apps(Some(Disk))`) starts a scan on the `notchbase-disk` thread, unless one is running or the last one is less than ten minutes old; while the view stays open it is measured again when that goes stale. Four workers at utility priority (background mode on Windows) take roots from a queue, and after each root the `Storage` so far is published, so the view fills in as the scan goes (about 12 seconds for 190 GB on an M-series MacBook). App icons are loaded once, after the last root.

**Parts.** A `Storage` is a list of `PartUsage { part, size, items }`, largest first; a part under 8 MB is left out. `plan.rs` says which `Part` each root belongs to and how to list it:

| Root | Part | Items |
| --- | --- | --- |
| `/Applications`, `~/Applications` | Apps | each app |
| `~/Documents`, `~/Desktop`, `~/Downloads` | their own parts | large files, then top folders |
| `~/Pictures`, `~/Movies` | Photos and video | large files, then top folders |
| `~/Music` | Music | large files, then top folders |
| `~/Library/Application Support`, `Containers`, `Group Containers`, `Caches` ("Chrome cache"), the rest of `~/Library` | App data | each child |
| `~/Library/Developer`, `/opt`, `~/.cargo`, `~/.rustup`, `~/.npm` and other toolchain folders | Developer | each one whole |
| `~/Parallels`, `~/Virtual Machines`, `~/UTM` | Virtual machines | each machine |
| `/Library` | System and other | each child |
| everything else in the home folder, the Trash, `/Users/Shared` | Other files | large files, then top folders |

**On Windows** the same parts are filled from the Windows places (`plan::windows_roots`, and `AppData` in the profile standing in for `~/Library`):

| Root | Part | Items |
| --- | --- | --- |
| `%ProgramFiles%`, `%ProgramFiles(x86)%` | Apps | each program folder |
| `%ProgramData%` | System and other | each child |
| `%PUBLIC%` | Other files | large files, then top folders |
| `~\Documents`, `Desktop`, `Downloads` | their own parts | large files, then top folders |
| `~\Pictures`, `~\Videos` | Photos and video | large files, then top folders |
| `~\AppData\Local`, `Roaming`, `LocalLow` | App data | each child |
| `~\.cargo`, `.rustup`, `.nuget`, `.dotnet`, `scoop` and other toolchain folders | Developer | each one whole |
| everything else in the profile | Other files | large files, then top folders |

The Windows folder itself isn't measured (its `WinSxS` store is made of hard links that would be counted twice); it falls into "System and other", as do `pagefile.sys` and `hiberfil.sys`. Windows has no cheap block count, so a file is its length rounded up to a 4 KB cluster, a close estimate rather than the exact allocation. OneDrive files and folders that aren't downloaded (`FILE_ATTRIBUTE_OFFLINE`, `RECALL_ON_OPEN`, `RECALL_ON_DATA_ACCESS`) count as nothing and are never opened, so the scan doesn't fetch them. Junctions and symlinks are not followed (the standard library treats both as links), which also keeps the walk on its volume. App rows have no icons on Windows, because a program is a folder with no single icon.

**What is inside overrides where it is** (`scan.rs`). Wherever the walk finds a `node_modules` or `DerivedData` folder, or a `target` folder beside a `Cargo.toml`, it goes to **Developer** as "project folder", not to the part it sits in. The view only says what things are; it never suggests what to delete. A virtual machine (`.pvm`, `.utm`, `.vmwarevm`, or a `.vdi`, `.vmdk`, `.qcow2`, `.hdd`, `.vhdx` disk) goes to **Virtual machines**. A package (`.app`, `.photoslibrary`, `.bundle` and the like) is one item, never opened up. In a files part, any file of 50 MB or more is an item wherever it is nested, and each top-level folder is an item for what it holds beyond those files, so the items add up to the part. Reverse-domain names become readable (`com.google.Chrome` is "Chrome").

The walk does not follow symlinks or leave its volume, skips iCloud folders that are not downloaded (the `SF_DATALESS` flag, so nothing is fetched), and counts allocated blocks, so sizes are what things take on disk. A folder macOS will not let notchbase read counts as nothing and ends up in "System and other", which the page computes as the volume's used space minus everything measured. Without Full Disk Access, macOS asks once each for Desktop, Documents and Downloads the first time they are scanned.

## Tests

The usage cards (`pages/stats/card`) test the words for every `State`, `Window` and `Amount` (limits, counts, overspent allowances, resets, the four-limit cap, signed out and expired for each provider, the fragile note), the stale rule, the card heights and positions, the colors, and, through a headless page, that cards fold in and out with their agent's switch, that a page that was away shows them as they are and that pressing a card asks for a refresh. `Panel::refresh`'s wiring (which agents, whether the page shows) is tested in `app/panel.rs`. The previews `stats-usage`, `stats-usage-many` and `stats-usage-states` give headless snapshots of one card, four cards in different states and four cards without numbers, in both notch styles (see [Previews](Previews.md)). `stats/history` tests the sample format and corrupt lines, de-duplication and the 10 minute rule, pruning and thinning, loading, appending and compacting in temporary folders, the writer thread (including a read-only history that never writes), and day bucketing in UTC and New York time. `crates/usage` (shared with the dock) has tests for Claude's history file format and reset detection, the MSIX package lookup, credentials parsing and Keychain output decoding, the API response parser, RFC 3339 parsing, and the refresh and hold state machine, and for ChatGPT's rollout discovery, backward tailing across chunk boundaries, snapshot parsing, slot placement and resets, using fixture files in temporary folders. `stats/disk` measures small trees in temporary folders (large files listed flat with folders keeping the rest, build folders and machines leaving the part they sit in, readable names) and checks which part each home folder goes to. `stats/apps` tests the ranking, the leaders that get published, the rule for what may be quit, and reads the real machine without asserting particular values; on Windows `apps/rules.rs` (which runs everywhere) tests what counts as an app, which programs may never be quit and the CPU share arithmetic. `stats/hardware` has smoke tests that read the real machine without asserting particular values. `stats/heat` tests the two-minute log, that readings are taken while the page is closed, that a break of more than 30 seconds starts the graph afresh, what counts as throttled, dropping dead sensors, SMC value decoding and the macOS pressure levels, and reads the real machine (printing what it found) without asserting particular values.

Plan usage is read again when an agent's turn or tool finishes (Claude, Codex, Gemini, Copilot), not on a timer.
