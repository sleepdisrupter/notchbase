//! What the "Add notchbase to your AIs" section says, in plain words, from where each AI client stands and what the
//! last run did. Nothing here draws, and nothing here looks at the computer: the app gives it a `ConnectView`.

use crate::assistant::connect::{Approvals, Change, ClientStatus, Outcome, State, tally};
use crate::bridge::{Connect, ConnectView, Report};

pub(in crate::pages::settings) const TITLE: &str = "Add notchbase to your AIs";
const DOT: &str = " \u{b7} ";

/// The clients on this computer. The rest aren't listed, and nothing is offered for them.
pub(super) fn installed(view: &ConnectView) -> impl Iterator<Item = &ClientStatus> {
    view.clients.iter().filter(|client| client.state != State::NotInstalled)
}

/// "AI" or "AIs" for `n`.
fn ais(n: usize) -> &'static str {
    if n == 1 { "AI" } else { "AIs" }
}

/// The row's second line when nothing is running: where things stand, in a few words.
pub(super) fn count(view: &ConnectView) -> String {
    if !view.scanned {
        return "Looking for AIs\u{2026}".to_owned();
    }
    let found = tally(&view.clients);
    let old = view.clients.iter().filter(|client| matches!(client.state, State::OldPath(_))).count();
    let (n, added) = (found.installed, found.added);
    match (n, added, old) {
        (0, ..) => "No AIs found yet".to_owned(),
        (1, 1, 0) => "Added to your 1 AI".to_owned(),
        (_, 0, 0) => format!("{n} {} found, none added yet", ais(n)),
        (_, 0, old) => format!("{n} {} found, {old} out of date", ais(n)),
        (_, added, 0) if added == n => format!("Added to all {n}"),
        (_, added, 0) => format!("Added to {added} of {n}"),
        (_, added, old) => format!("Added to {added} of {n}, {old} out of date"),
    }
}

/// What the row says while a job runs.
fn working(job: Connect) -> &'static str {
    match job {
        Connect::Scan => "Looking for AIs\u{2026}",
        Connect::AddAll | Connect::Add(_) => "Adding\u{2026}",
        Connect::RemoveAll | Connect::Remove(_) => "Removing\u{2026}",
    }
}

/// The row's second line: what is happening, else what the last run did, else where things stand.
pub(super) fn detail(view: &ConnectView) -> String {
    match (view.busy, view.report.as_ref().and_then(result)) {
        // A look at the start doesn't hide the count that is already there.
        (Some(job), _) if job != Connect::Scan || !view.scanned => working(job).to_owned(),
        (_, Some(said)) => said,
        _ => count(view),
    }
}

/// One short line for what a run did, such as "Added to 4 AIs, 1 needs a look". A run that couldn't start has no
/// line: its sentence goes under the row instead.
pub(super) fn result(report: &Report) -> Option<String> {
    if report.failed.is_some() {
        return None;
    }
    let outcomes = || report.outcomes.iter().filter(|outcome| outcome.result != Ok(Change::NotInstalled));
    let problems = outcomes().filter(|outcome| outcome.result.is_err()).count();
    let done = |wanted: &[Change]| {
        outcomes().filter(|outcome| outcome.result.as_ref().is_ok_and(|change| wanted.contains(change))).count()
    };
    let look = match problems {
        0 => String::new(),
        1 => ", 1 needs a look".to_owned(),
        n => format!(", {n} need a look"),
    };
    let alone = || {
        let outcome = report.outcomes.first()?;
        Some(match &outcome.result {
            Ok(Change::Added | Change::AlreadyAdded) => format!("Added to {}", outcome.name),
            Ok(Change::Updated) => format!("Updated {}", outcome.name),
            Ok(Change::Removed) => format!("Removed from {}", outcome.name),
            Ok(Change::NotThere) => format!("Nothing to remove from {}", outcome.name),
            Ok(Change::NotInstalled) => format!("{} isn't on this computer", outcome.name),
            Err(_) => format!("{} needs a look", outcome.name),
        })
    };
    match report.run {
        Connect::Scan => None,
        Connect::Add(_) | Connect::Remove(_) => alone(),
        Connect::AddAll => {
            let added = done(&[Change::Added, Change::Updated, Change::AlreadyAdded]);
            Some(match (added, problems) {
                (0, 0) => "No AIs found yet".to_owned(),
                (0, _) => format!("Nothing added{look}"),
                _ => format!("Added to {added} {}{look}", ais(added)),
            })
        }
        Connect::RemoveAll => {
            let removed = done(&[Change::Removed]);
            Some(match (removed, problems) {
                (0, 0) => "Nothing to remove".to_owned(),
                (0, _) => format!("Nothing removed{look}"),
                _ => format!("Removed from {removed} {}{look}", ais(removed)),
            })
        }
    }
}

/// What the section's one big button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Offer {
    Add,
    /// Some entries point at an old copy of the app, or aren't pre-approved yet, and nothing is missing.
    Update,
    Remove,
}

impl Offer {
    pub(super) fn label(self) -> &'static str {
        match self {
            Offer::Add => "Add to all",
            Offer::Update => "Update",
            Offer::Remove => "Remove",
        }
    }

    pub(super) fn ask(self) -> Connect {
        match self {
            Offer::Add | Offer::Update => Connect::AddAll,
            Offer::Remove => Connect::RemoveAll,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Plan {
    /// The one main action, if there's anything it could do.
    pub(super) primary: Option<Offer>,
    /// Whether Remove is offered quietly as well, because the main action is something else.
    pub(super) quiet_remove: bool,
}

/// Whether the entry could be pre-approved and isn't: another pass of Add fixes it.
fn unapproved(client: &ClientStatus) -> bool {
    client.state == State::Added && matches!(client.approvals, Approvals::Missing | Approvals::Partial)
}

pub(super) fn plan(view: &ConnectView) -> Plan {
    let all = || installed(view);
    let missing = all().filter(|client| client.state == State::NotAdded).count();
    let stale = all().filter(|client| matches!(client.state, State::OldPath(_)) || unapproved(client)).count();
    let removable = all().filter(|client| matches!(client.state, State::Added | State::OldPath(_))).count();
    let primary = if missing > 0 {
        Some(Offer::Add)
    } else if stale > 0 {
        Some(Offer::Update)
    } else if removable > 0 {
        Some(Offer::Remove)
    } else {
        None
    };
    Plan { primary, quiet_remove: removable > 0 && primary != Some(Offer::Remove) }
}

/// The mark at the end of a client's row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// A jade check.
    Added,
    /// A dim dot.
    Off,
    /// A honey dot.
    Old,
    /// A garnet dot, with the reason under it.
    Problem,
}

/// What one client's row says, and what its own button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Line {
    pub(super) status: String,
    pub(super) mark: Mark,
    /// Plain words under the status: why it can't be read, what went wrong, what to do next.
    pub(super) reason: Option<String>,
    /// A button for this client alone, as its label and what it asks.
    pub(super) own: Option<(&'static str, Connect)>,
}

fn added(client: &ClientStatus) -> String {
    let how = match client.approvals {
        Approvals::InPlace => return "Added".to_owned(),
        Approvals::Unsupported => "asks the first time",
        Approvals::Blocked => "you set it to ask each time",
        Approvals::Missing | Approvals::Partial => "not pre-approved yet",
        Approvals::Unreadable(_) => "can't read its permissions",
    };
    format!("Added{DOT}{how}")
}

/// One client's row. `told` is what the last run did to it, if there was one: its problems go under the line, and
/// so does what the client needs from the person to finish.
pub(super) fn line(client: &ClientStatus, told: Option<&Outcome>) -> Line {
    let name = client.name;
    let (status, mut mark, mut reason, own) = match &client.state {
        State::Added => {
            let reason = match &client.approvals {
                Approvals::Unreadable(why) => Some(why.clone()),
                _ => None,
            };
            let own = if unapproved(client) {
                ("Update", Connect::Add(client.id))
            } else {
                ("Remove", Connect::Remove(client.id))
            };
            (added(client), Mark::Added, reason, Some(own))
        }
        State::NotAdded => ("Not added".to_owned(), Mark::Off, None, Some(("Add", Connect::Add(client.id)))),
        State::OldPath(path) => (
            "Update needed (old path)".to_owned(),
            Mark::Old,
            Some(format!("It runs a copy of notchbase at {path}.")),
            Some(("Update", Connect::Add(client.id))),
        ),
        State::Unreadable(why) => ("Can't read its settings".to_owned(), Mark::Problem, Some(why.clone()), None),
        State::NameTaken => (
            "Name taken by another server".to_owned(),
            Mark::Problem,
            Some(format!("{name} has a server called notchbase that isn't ours, so it was left alone.")),
            None,
        ),
        State::NotInstalled => ("Not on this computer".to_owned(), Mark::Off, None, None),
    };
    if let Some(told) = told {
        match &told.result {
            Err(why) => {
                mark = Mark::Problem;
                reason = Some(why.clone());
            }
            Ok(Change::Added | Change::Updated) => reason = client.note.map(str::to_owned).or(reason),
            Ok(_) => {}
        }
        // The server is added all the same; the client just asks the first time.
        if let (Ok(_), Err(why)) = (&told.result, &told.approvals) {
            reason = Some(match reason {
                Some(first) if first != *why => format!("{first} {why}"),
                _ => why.clone(),
            });
        }
    }
    Line { status, mark, reason, own }
}

#[cfg(test)]
mod tests {
    use crate::assistant::connect::ApprovalChange;
    use crate::bridge::connect_sample::{client, mixed};

    use super::*;

    fn view(clients: Vec<ClientStatus>) -> ConnectView {
        ConnectView { clients, scanned: true, busy: None, report: None }
    }

    fn one(state: State, approvals: Approvals) -> ClientStatus {
        client("cursor", "Cursor", state, approvals, None)
    }

    fn told(
        result: Result<Change, String>,
        approvals: Result<ApprovalChange, String>,
        run: Connect,
    ) -> (Report, Outcome) {
        let outcome = Outcome { id: "cursor", name: "Cursor", result, approvals };
        (Report { serial: 1, run, failed: None, outcomes: vec![outcome.clone()] }, outcome)
    }

    #[test]
    fn the_count_reads_like_a_sentence() {
        let added = |n: usize| (0..n).map(|_| one(State::Added, Approvals::InPlace));
        let missing = |n: usize| (0..n).map(|_| one(State::NotAdded, Approvals::Unsupported));
        assert_eq!(count(&ConnectView::default()), "Looking for AIs\u{2026}");
        assert_eq!(count(&view(Vec::new())), "No AIs found yet");
        let gone = one(State::NotInstalled, Approvals::Unsupported);
        assert_eq!(count(&view(vec![gone.clone()])), "No AIs found yet", "one that isn't installed isn't found");
        assert_eq!(count(&view(added(3).chain(missing(2)).chain([gone]).collect())), "Added to 3 of 5");
        assert_eq!(count(&view(added(6).collect())), "Added to all 6");
        assert_eq!(count(&view(missing(6).collect())), "6 AIs found, none added yet");
        assert_eq!(count(&view(missing(1).collect())), "1 AI found, none added yet");
        assert_eq!(count(&view(added(1).collect())), "Added to your 1 AI");
        let old = || one(State::OldPath("/old".into()), Approvals::Unsupported);
        assert_eq!(count(&view(added(4).chain(missing(1)).chain([old()]).collect())), "Added to 4 of 6, 1 out of date");
        assert_eq!(count(&view(vec![old(), old()])), "2 AIs found, 2 out of date");
        let mixed = mixed();
        assert_eq!(count(&mixed), "Added to 3 of 7, 1 out of date", "seven are installed; VS Code isn't");
    }

    #[test]
    fn the_second_line_follows_what_is_running_then_what_was_done() {
        let mut shown = mixed();
        assert_eq!(detail(&shown), count(&shown));
        shown.busy = Some(Connect::AddAll);
        assert_eq!(detail(&shown), "Adding\u{2026}");
        shown.busy = Some(Connect::Remove("cursor"));
        assert_eq!(detail(&shown), "Removing\u{2026}");
        shown.busy = Some(Connect::Scan);
        assert_eq!(detail(&shown), count(&shown), "looking again doesn't hide what is already known");
        shown.scanned = false;
        assert_eq!(detail(&shown), "Looking for AIs\u{2026}");
        shown.scanned = true;
        shown.busy = None;
        shown.report = Some(told(Ok(Change::Added), Ok(ApprovalChange::Unsupported), Connect::Add("cursor")).0);
        assert_eq!(detail(&shown), "Added to Cursor");
    }

    #[test]
    fn the_result_line_counts_what_happened_and_what_needs_a_look() {
        let outcome = |id, name, result| Outcome { id, name, result, approvals: Ok(ApprovalChange::Unsupported) };
        let report = |run, outcomes| Report { serial: 1, run, failed: None, outcomes };
        let ok = |change| Ok(change);
        let broken = || Err("Zed's settings file isn't valid JSON, so it was left untouched.".to_owned());
        let five = (0..5).map(|_| outcome("a", "A", ok(Change::Added)));
        let said = |run, outcomes: Vec<Outcome>| result(&report(run, outcomes));
        assert_eq!(said(Connect::AddAll, five.clone().collect()).as_deref(), Some("Added to 5 AIs"));
        let with_one_broken: Vec<Outcome> = five.clone().take(4).chain([outcome("zed", "Zed", broken())]).collect();
        assert_eq!(said(Connect::AddAll, with_one_broken).as_deref(), Some("Added to 4 AIs, 1 needs a look"));
        let two_broken: Vec<Outcome> =
            five.clone().take(1).chain((0..2).map(|_| outcome("z", "Z", broken()))).collect();
        assert_eq!(said(Connect::AddAll, two_broken).as_deref(), Some("Added to 1 AI, 2 need a look"));
        let only_broken = vec![outcome("z", "Z", broken())];
        assert_eq!(said(Connect::AddAll, only_broken).as_deref(), Some("Nothing added, 1 needs a look"));
        let not_installed = vec![outcome("v", "V", ok(Change::NotInstalled)), outcome("a", "A", ok(Change::Updated))];
        assert_eq!(
            said(Connect::AddAll, not_installed).as_deref(),
            Some("Added to 1 AI"),
            "the ones not installed don't count"
        );
        let none_installed = vec![outcome("v", "V", ok(Change::NotInstalled))];
        assert_eq!(said(Connect::AddAll, none_installed).as_deref(), Some("No AIs found yet"));
        let already = vec![outcome("a", "A", ok(Change::AlreadyAdded)), outcome("b", "B", ok(Change::Added))];
        assert_eq!(said(Connect::AddAll, already).as_deref(), Some("Added to 2 AIs"), "already there still counts");

        let gone: Vec<Outcome> = (0..3).map(|_| outcome("a", "A", ok(Change::Removed))).collect();
        assert_eq!(said(Connect::RemoveAll, gone).as_deref(), Some("Removed from 3 AIs"));
        let nothing = vec![outcome("a", "A", ok(Change::NotThere))];
        assert_eq!(said(Connect::RemoveAll, nothing).as_deref(), Some("Nothing to remove"));

        let one = |change| said(Connect::Add("cursor"), vec![outcome("cursor", "Cursor", change)]);
        assert_eq!(one(ok(Change::Updated)).as_deref(), Some("Updated Cursor"));
        assert_eq!(one(broken()).as_deref(), Some("Cursor needs a look"));
        let removed = said(Connect::Remove("cursor"), vec![outcome("cursor", "Cursor", ok(Change::Removed))]);
        assert_eq!(removed.as_deref(), Some("Removed from Cursor"));
        assert_eq!(said(Connect::Scan, Vec::new()), None);
    }

    #[test]
    fn a_problem_with_approvals_is_not_a_needs_a_look() {
        let (report, _) =
            told(Ok(Change::Added), Err("Cursor's permissions file isn't valid JSON.".into()), Connect::AddAll);
        assert_eq!(result(&report).as_deref(), Some("Added to 1 AI"));
    }

    #[test]
    fn a_run_that_could_not_start_says_nothing_in_the_line() {
        let report = Report {
            serial: 1,
            run: Connect::AddAll,
            failed: Some("Move notchbase first.".into()),
            outcomes: Vec::new(),
        };
        assert_eq!(result(&report), None);
    }

    #[test]
    fn the_main_action_follows_what_is_missing() {
        let plan_of = |clients| plan(&view(clients));
        let added = || one(State::Added, Approvals::InPlace);
        let missing = || one(State::NotAdded, Approvals::Unsupported);
        let old = || one(State::OldPath("/old".into()), Approvals::Unsupported);
        let broken = || one(State::Unreadable("it broke".into()), Approvals::Missing);
        let taken = || one(State::NameTaken, Approvals::Unsupported);
        assert_eq!(plan_of(vec![]), Plan { primary: None, quiet_remove: false });
        assert_eq!(plan_of(vec![missing(), missing()]), Plan { primary: Some(Offer::Add), quiet_remove: false });
        assert_eq!(plan_of(vec![added(), missing()]), Plan { primary: Some(Offer::Add), quiet_remove: true });
        assert_eq!(plan_of(vec![added(), old()]), Plan { primary: Some(Offer::Update), quiet_remove: true });
        assert_eq!(plan_of(vec![added(), added()]), Plan { primary: Some(Offer::Remove), quiet_remove: false });
        assert_eq!(plan_of(vec![missing(), old()]).primary, Some(Offer::Add), "missing comes before out of date");
        let unapproved = one(State::Added, Approvals::Missing);
        assert_eq!(
            plan_of(vec![unapproved]).primary,
            Some(Offer::Update),
            "one that could be pre-approved is an update"
        );
        let blocked = one(State::Added, Approvals::Blocked);
        assert_eq!(plan_of(vec![blocked]).primary, Some(Offer::Remove), "what the person set is left alone");
        assert_eq!(
            plan_of(vec![broken(), taken()]),
            Plan { primary: None, quiet_remove: false },
            "Add can't fix those"
        );
        assert_eq!(plan_of(vec![added(), broken()]).primary, Some(Offer::Remove));
        let gone = one(State::NotInstalled, Approvals::Unsupported);
        assert_eq!(
            plan_of(vec![gone, added()]).primary,
            Some(Offer::Remove),
            "one that isn't installed asks for nothing"
        );
        assert_eq!(
            (Offer::Add.ask(), Offer::Update.ask(), Offer::Remove.ask()),
            (Connect::AddAll, Connect::AddAll, Connect::RemoveAll)
        );
    }

    #[test]
    fn each_state_has_its_words_and_its_mark() {
        let said = |state, approvals| line(&one(state, approvals), None);
        let added = said(State::Added, Approvals::InPlace);
        assert_eq!(
            (added.status.as_str(), added.mark, added.own),
            ("Added", Mark::Added, Some(("Remove", Connect::Remove("cursor"))))
        );
        let off = said(State::NotAdded, Approvals::Unsupported);
        assert_eq!(
            (off.status.as_str(), off.mark, off.own),
            ("Not added", Mark::Off, Some(("Add", Connect::Add("cursor"))))
        );
        let old = said(State::OldPath("/Users/test/Downloads/notchbase".into()), Approvals::Unsupported);
        assert_eq!((old.status.as_str(), old.mark), ("Update needed (old path)", Mark::Old));
        assert_eq!(old.own, Some(("Update", Connect::Add("cursor"))));
        assert!(old.reason.as_deref().is_some_and(|why| why.contains("/Users/test/Downloads/notchbase")));
        let unreadable = said(State::Unreadable("isn't valid JSON".into()), Approvals::Missing);
        assert_eq!(
            (unreadable.status.as_str(), unreadable.mark, unreadable.own),
            ("Can't read its settings", Mark::Problem, None)
        );
        assert_eq!(unreadable.reason.as_deref(), Some("isn't valid JSON"));
        let taken = said(State::NameTaken, Approvals::Unsupported);
        assert_eq!(
            (taken.status.as_str(), taken.mark, taken.own),
            ("Name taken by another server", Mark::Problem, None)
        );
        assert_eq!(
            taken.reason.as_deref(),
            Some("Cursor has a server called notchbase that isn't ours, so it was left alone.")
        );
    }

    #[test]
    fn an_added_client_says_how_it_asks() {
        let says = |approvals| line(&one(State::Added, approvals), None).status;
        assert_eq!(says(Approvals::InPlace), "Added");
        assert_eq!(says(Approvals::Unsupported), "Added \u{b7} asks the first time");
        assert_eq!(says(Approvals::Blocked), "Added \u{b7} you set it to ask each time");
        assert_eq!(says(Approvals::Missing), "Added \u{b7} not pre-approved yet");
        assert_eq!(says(Approvals::Partial), "Added \u{b7} not pre-approved yet");
        let unreadable = line(&one(State::Added, Approvals::Unreadable("its file broke".into())), None);
        assert_eq!(unreadable.status, "Added \u{b7} can't read its permissions");
        assert_eq!(unreadable.reason.as_deref(), Some("its file broke"));
        let partial = line(&one(State::Added, Approvals::Partial), None);
        assert_eq!(partial.own, Some(("Update", Connect::Add("cursor"))), "one more pass pre-approves it");
    }

    #[test]
    fn a_run_puts_its_problems_under_the_client_in_the_engines_words() {
        let sentence = "Cursor's settings file (/Users/test/.cursor/mcp.json) isn't valid JSON (expected a comma), so it was left untouched.";
        let (_, outcome) = told(Err(sentence.into()), Ok(ApprovalChange::Skipped), Connect::AddAll);
        let after = line(&one(State::Unreadable(sentence.into()), Approvals::Missing), Some(&outcome));
        assert_eq!((after.mark, after.reason.as_deref()), (Mark::Problem, Some(sentence)));
        // The rescan after an error found nothing more than before, so the sentence isn't said twice.
        assert_eq!(after.reason.iter().count(), 1);
    }

    #[test]
    fn what_the_client_needs_next_shows_after_an_add_and_goes_with_the_next_look() {
        let desktop = client(
            "claude-desktop",
            "Claude Desktop",
            State::Added,
            Approvals::Unsupported,
            Some("Quit and reopen Claude Desktop to finish. It stops waiting for a tool after about a minute."),
        );
        let outcome = Outcome {
            id: "claude-desktop",
            name: "Claude Desktop",
            result: Ok(Change::Added),
            approvals: Ok(ApprovalChange::Unsupported),
        };
        assert_eq!(line(&desktop, Some(&outcome)).reason.as_deref(), desktop.note);
        assert_eq!(line(&desktop, None).reason, None, "without a run there is nothing to finish");
    }

    #[test]
    fn a_problem_with_approvals_shows_under_a_client_that_was_added() {
        let why = "Cursor's permissions file (/Users/test/x) isn't valid JSON, so it was left untouched.";
        let (_, outcome) = told(Ok(Change::Added), Err(why.into()), Connect::AddAll);
        let after = line(&one(State::Added, Approvals::Unreadable(why.into())), Some(&outcome));
        assert_eq!(after.mark, Mark::Added, "the server is in; only the first-use question remains");
        assert_eq!(after.reason.as_deref(), Some(why));
    }
}
