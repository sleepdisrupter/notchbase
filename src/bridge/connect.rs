//! "Add notchbase to your AIs" as Settings sees it: where each AI client stands, what is running, and what the last
//! run did. The page only ever reads this; the app runs the engine on a worker and fills it in.

use crate::assistant::connect::{ClientStatus, Outcome};

/// What the Settings row can ask the app to do about the AI clients.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connect {
    /// Look at every client again. Sent once when Settings › Assistant opens.
    Scan,
    AddAll,
    RemoveAll,
    /// One client, by its id.
    Add(&'static str),
    Remove(&'static str),
}

#[derive(Clone, Debug, Default)]
pub struct ConnectView {
    /// Every client as of the last scan. The ones that aren't installed are in it too, and the rows leave them out.
    pub clients: Vec<ClientStatus>,
    /// Whether a scan has finished yet, so "none found" isn't said before anyone has looked.
    pub scanned: bool,
    /// What is running now. Only one thing at a time does.
    pub busy: Option<Connect>,
    pub report: Option<Report>,
}

/// What the last add or remove did. It stays until the next one starts, or Settings is opened again.
#[derive(Clone, Debug)]
pub struct Report {
    /// Counts up, so a page can tell a new report from the one it has already shown.
    pub serial: u64,
    pub run: Connect,
    /// The whole run couldn't start, in a sentence (notchbase isn't at a full path, or runs from a disk image).
    pub failed: Option<String>,
    /// One per client, as the engine gave them.
    pub outcomes: Vec<Outcome>,
}

impl ConnectView {
    pub fn outcome(&self, id: &str) -> Option<&Outcome> {
        self.report.as_ref()?.outcomes.iter().find(|outcome| outcome.id == id)
    }
}

#[cfg(test)]
pub mod connect_sample {
    //! A made-up machine with AI clients in every state, for the page's tests and snapshots. Nothing here looks at
    //! the real one.

    use std::path::PathBuf;

    use crate::assistant::connect::{Approvals, ClientStatus, State};

    use super::ConnectView;

    pub fn client(
        id: &'static str,
        name: &'static str,
        state: State,
        approvals: Approvals,
        note: Option<&'static str>,
    ) -> ClientStatus {
        ClientStatus {
            id,
            name,
            state,
            file: Some(PathBuf::from(format!("/Users/test/.{id}/mcp.json"))),
            note,
            approvals,
        }
    }

    /// Claude Code and Codex added; Cursor not yet; Claude Desktop left from an older copy of the app; Zed's file
    /// broken; Windsurf with a server of that name that isn't ours; Gemini added but asking each time. VS Code isn't
    /// installed.
    pub fn mixed() -> ConnectView {
        let broken = "Zed's settings file (/Users/test/.config/zed/settings.json) isn't valid JSON (expected a comma \
                      or a closing brace at line 4, column 5), so it was left untouched."
            .to_owned();
        ConnectView {
            clients: vec![
                client("claude-code", "Claude Code", State::Added, Approvals::InPlace, None),
                client("codex", "Codex", State::Added, Approvals::InPlace, None),
                client("gemini-cli", "Gemini CLI", State::Added, Approvals::Blocked, None),
                client("cursor", "Cursor", State::NotAdded, Approvals::Unsupported, None),
                client(
                    "claude-desktop",
                    "Claude Desktop",
                    State::OldPath("/Users/test/Downloads/notchbase".into()),
                    Approvals::Unsupported,
                    Some("Quit and reopen Claude Desktop to finish. It stops waiting for a tool after about a minute."),
                ),
                client("zed", "Zed", State::Unreadable(broken), Approvals::Missing, None),
                client("windsurf", "Windsurf", State::NameTaken, Approvals::Unsupported, None),
                client("vscode", "VS Code", State::NotInstalled, Approvals::Unsupported, None),
            ],
            scanned: true,
            busy: None,
            report: None,
        }
    }
}
