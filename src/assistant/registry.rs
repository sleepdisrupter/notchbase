//! Every agent notchbase can watch, one entry each: who it is, how its hooks are read, and how ours are installed.
//!
//! To add an agent: write `hook/<name>.rs` (reads its payloads, renders its replies) and `install/<name>.rs` (where its
//! hooks live and what they look like), then add one entry below.

use std::time::Duration;

use super::hook::{self, Adapter};
use super::install::{self, Setup};
use super::provider::{Approvals, Brand, Def, Provider, Usage};

pub(super) struct Entry {
    pub(super) def: Def,
    pub(super) hook: Adapter,
    pub(super) install: Setup,
}

const HOUR: u64 = 60 * 60;

static ENTRIES: [Entry; 10] = [
    Entry {
        def: Def::new("claude", "Claude", "Claude Code", Brand::Claude)
            .usage(Usage::Claude)
            .approvals(Approvals::Questions)
            .hold(Duration::from_secs(4 * HOUR), Duration::from_secs(25))
            .interrupts(),
        hook: hook::claude::ADAPTER,
        install: install::claude::SETUP,
    },
    Entry {
        def: Def::new("codex", "ChatGPT", "Codex", Brand::ChatGpt)
            .legacy("chatgpt")
            .usage(Usage::Codex)
            .approvals(Approvals::Permissions)
            .trust("Run /hooks in Codex to trust it, again if notchbase moves"),
        hook: hook::codex::ADAPTER,
        install: install::codex::SETUP,
    },
    Entry {
        def: Def::new("gemini", "Gemini", "Gemini CLI", Brand::Initial('G')),
        hook: hook::gemini::ADAPTER,
        install: install::gemini::SETUP,
    },
    Entry {
        def: Def::new("cursor", "Cursor", "Cursor", Brand::Initial('C')),
        hook: hook::cursor::ADAPTER,
        install: install::cursor::SETUP,
    },
    Entry {
        def: Def::new("copilot", "Copilot", "GitHub Copilot", Brand::Initial('P')),
        hook: hook::copilot::ADAPTER,
        install: install::copilot::SETUP,
    },
    Entry {
        def: Def::new("qwen", "Qwen", "Qwen Code", Brand::Initial('Q')).approvals(Approvals::Permissions),
        hook: hook::qwen::ADAPTER,
        install: install::qwen::SETUP,
    },
    Entry {
        def: Def::new("droid", "Droid", "Factory Droid", Brand::Initial('D')),
        hook: hook::droid::ADAPTER,
        install: install::droid::SETUP,
    },
    Entry {
        def: Def::new("kiro", "Kiro", "Kiro", Brand::Initial('K')).approvals(Approvals::Permissions),
        hook: hook::kiro::ADAPTER,
        install: install::kiro::SETUP,
    },
    Entry {
        def: Def::new("junie", "Junie", "Junie", Brand::Initial('J')),
        hook: hook::junie::ADAPTER,
        install: install::junie::SETUP,
    },
    Entry {
        def: Def::new("auggie", "Auggie", "Auggie", Brand::Initial('A')),
        hook: hook::auggie::ADAPTER,
        install: install::auggie::SETUP,
    },
];

pub(super) fn entries() -> &'static [Entry] {
    &ENTRIES
}

pub(super) fn entry(provider: Provider) -> &'static Entry {
    entries().iter().find(|entry| entry.def.key == provider.key()).unwrap_or(&ENTRIES[0])
}
