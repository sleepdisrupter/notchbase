//! Adds the notchbase MCP server to every AI client on this computer, and takes it out again. Settings calls
//! `scan` to show where things stand, `add_all` or `remove_all` for the button, and nothing here runs until then.
//!
//! - `clients.rs` lists the clients: how each is found, which file holds its servers, and what our entry looks like.
//! - `approve.rs` pre-approves notchbase's own four tools where a client documents a setting for it, and keeps track
//!   of what it wrote so a remove takes out only that.
//! - `format.rs` and `jsonc.rs` read and edit those files. Only our entry changes; comments, other servers and the
//!   layout stay as they were.
//! - `file.rs` saves safely: one backup beside the file the first time, then a temporary file renamed into place.
//! - `cli.rs` adds to Claude Code through its own command, as its docs advise.
//! - `env.rs` is the one place that knows the computer, so tests run against a temporary folder.
//!
//! Every call blocks on file access, and Claude Code's on a command, so run them off the UI thread.

mod approve;
mod cli;
mod clients;
mod env;
mod file;
mod format;
mod jsonc;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use approve::{Approve, Level, Plan};
use clients::{CLIENTS, Client, Place};
use format::{Edited, Found, Removed};

pub use env::{Env, Platform};

/// Where one client stands, as Settings shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Not on this computer, as far as we can tell.
    NotInstalled,
    NotAdded,
    Added,
    /// Added, but the entry runs a notchbase somewhere else, such as before the app was moved. Holds that path.
    OldPath(String),
    /// The config file couldn't be read. Holds why, in a sentence.
    Unreadable(String),
    /// The client already has a server called notchbase that isn't ours, which we leave alone.
    NameTaken,
}

#[derive(Clone, Debug)]
pub struct ClientStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub state: State,
    /// The config file we would edit.
    #[allow(
        dead_code,
        reason = "Settings names the file in the sentences the engine gives, and doesn't show it itself"
    )]
    pub file: Option<PathBuf>,
    /// Something to tell the person after adding, if there's anything.
    pub note: Option<&'static str>,
    /// Whether the client will use notchbase's tools without asking first.
    pub approvals: Approvals,
}

/// Whether a client asks before it first uses notchbase's tools (`notch_notify`, `notch_progress`, `notch_done`,
/// `notch_ask`). They only show something in the notch or ask the person, and can't run anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Approvals {
    /// The client documents no setting for it, so it asks the first time. Nothing is written.
    Unsupported,
    /// It could be pre-approved and isn't yet.
    Missing,
    /// Some of the four tools are, not all.
    Partial,
    InPlace,
    /// The person set it the other way (an ask or deny rule, `trust: false`), so it was left that way.
    Blocked,
    /// The file that holds it couldn't be read. Holds why, in a sentence.
    Unreadable(String),
}

/// What a call did to one client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    /// Was there pointing at an old path, now fixed.
    Updated,
    AlreadyAdded,
    Removed,
    /// Nothing of ours to remove.
    NotThere,
    NotInstalled,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub id: &'static str,
    pub name: &'static str,
    /// What happened, or in a sentence why nothing did.
    pub result: Result<Change, String>,
    /// What happened to the pre-approval of notchbase's tools. A problem here never undoes `result`: the server is
    /// added and the client simply asks the first time.
    pub approvals: Result<ApprovalChange, String>,
}

/// What a call did about pre-approving notchbase's tools in one client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalChange {
    /// The client has no documented setting, so it asks the first time and nothing was written.
    Unsupported,
    /// Nothing to do: not installed, or notchbase couldn't be added.
    Skipped,
    Added,
    AlreadyThere,
    /// Took out what notchbase had written.
    Removed,
    /// Nothing of ours to take out.
    NotThere,
}

/// How many clients are installed and how many of those have notchbase, for "Added to 5 of 6".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tally {
    pub installed: usize,
    pub added: usize,
    /// Of the added ones, how many can be pre-approved, and how many are.
    pub approvable: usize,
    pub approved: usize,
}

pub fn tally(statuses: &[ClientStatus]) -> Tally {
    let installed = statuses.iter().filter(|status| status.state != State::NotInstalled).count();
    let ours: Vec<&ClientStatus> = statuses.iter().filter(|status| status.state == State::Added).collect();
    let approvable = ours.iter().filter(|status| status.approvals != Approvals::Unsupported).count();
    let approved = ours.iter().filter(|status| status.approvals == Approvals::InPlace).count();
    Tally { installed, added: ours.len(), approvable, approved }
}

/// The running notchbase executable: the same rule the hook installer uses.
pub fn own_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|error| format!("Couldn't find notchbase's own location: {error}"))
}

/// Where every client stands. Reads files, runs nothing, changes nothing.
pub fn scan(env: &Env, exe: &Path) -> Vec<ClientStatus> {
    let exe = exe.to_str().unwrap_or_default();
    CLIENTS.iter().map(|client| status(env, client, exe)).collect()
}

/// Adds notchbase to every installed client, and fixes entries that point at an old copy of the app.
pub fn add_all(env: &Env, exe: &Path) -> Result<Vec<Outcome>, String> {
    let exe = checked(env, exe)?;
    Ok(CLIENTS.iter().map(|client| outcome(client, add(env, client, exe))).collect())
}

/// Takes our entry out of every installed client, leaving everything else as it was.
pub fn remove_all(env: &Env, exe: &Path) -> Result<Vec<Outcome>, String> {
    let exe = checked(env, exe)?;
    Ok(CLIENTS.iter().map(|client| outcome(client, remove(env, client, exe))).collect())
}

/// Adds to one client by its id.
pub fn add_one(env: &Env, id: &str, exe: &Path) -> Result<Outcome, String> {
    let exe = checked(env, exe)?;
    let client =
        CLIENTS.iter().find(|client| client.id == id).ok_or_else(|| format!("There's no client called {id}."))?;
    Ok(outcome(client, add(env, client, exe)))
}

/// Removes from one client by its id.
pub fn remove_one(env: &Env, id: &str, exe: &Path) -> Result<Outcome, String> {
    let exe = checked(env, exe)?;
    let client =
        CLIENTS.iter().find(|client| client.id == id).ok_or_else(|| format!("There's no client called {id}."))?;
    Ok(outcome(client, remove(env, client, exe)))
}

fn outcome(client: &Client, (result, approvals): Done) -> Outcome {
    Outcome { id: client.id, name: client.name, result, approvals }
}

/// What a call did to one client: to the server entry, and to the approvals of its tools.
type Done = (Result<Change, String>, Result<ApprovalChange, String>);

/// The path as text, if it is one a client could run later: absolute, and not somewhere that disappears.
fn checked<'a>(env: &Env, exe: &'a Path) -> Result<&'a str, String> {
    let text = exe.to_str().ok_or("notchbase's location isn't a path other apps can use.")?;
    let absolute = match env.platform {
        Platform::Windows => text.get(1..3) == Some(":\\") || text.get(1..3) == Some(":/") || text.starts_with("\\\\"),
        Platform::Mac => text.starts_with('/'),
    };
    if !absolute {
        return Err("notchbase's location isn't a full path.".to_string());
    }
    if text.contains("/AppTranslocation/") || text.starts_with("/Volumes/") {
        return Err("Move notchbase to your Applications folder first, then try again.".to_string());
    }
    Ok(text)
}

fn status(env: &Env, client: &Client, exe: &str) -> ClientStatus {
    let place = (client.find)(env);
    let state = match &place {
        None => State::NotInstalled,
        Some(place) => match found(env, client, place, exe) {
            Ok(Found::Missing) => State::NotAdded,
            Ok(Found::Current) => State::Added,
            Ok(Found::Old(path)) => State::OldPath(path),
            Ok(Found::Other) => State::NameTaken,
            Err(why) => State::Unreadable(why),
        },
    };
    let approvals = approvals_status(env, client, place.as_ref(), exe);
    ClientStatus {
        id: client.id,
        name: client.name,
        state,
        file: place.map(|place| place.file),
        note: client.note,
        approvals,
    }
}

fn approvals_status(env: &Env, client: &Client, place: Option<&Place>, exe: &str) -> Approvals {
    if matches!(client.approve, Approve::No) {
        return Approvals::Unsupported;
    }
    let Some(place) = place else { return Approvals::Missing };
    let level = match client.approve {
        Approve::Spot(spot) => {
            let file = place.approvals_file();
            file::read(file)
                .and_then(|text| spot.level(text.as_deref()).map_err(|why| explain_approvals(client, place, &why)))
        }
        _ => file::read(&place.file).and_then(|text| {
            client
                .format
                .approvals(client.approve, text.as_deref(), exe, env.platform)
                .map_err(|why| explain(client, &place.file, &why))
        }),
    };
    match level {
        Ok(Level::Missing) => Approvals::Missing,
        Ok(Level::Partial) => Approvals::Partial,
        Ok(Level::InPlace) => Approvals::InPlace,
        Ok(Level::Blocked) => Approvals::Blocked,
        Err(why) => Approvals::Unreadable(why),
    }
}

fn found(env: &Env, client: &Client, place: &Place, exe: &str) -> Result<Found, String> {
    let text = file::read(&place.file)?;
    client.format.judge(text.as_deref(), exe, env.platform).map_err(|why| explain(client, &place.file, &why))
}

/// An error in words: which client, which file, and that it was left as it was.
fn explain(client: &Client, file: &Path, why: &str) -> String {
    format!("{}'s settings file ({}) {why}, so it was left untouched.", client.name, file.display())
}

/// The same, for the file that holds approvals.
fn explain_approvals(client: &Client, place: &Place, why: &str) -> String {
    let what = if place.approvals.is_some() { "permissions file" } else { "settings file" };
    format!("{}'s {what} ({}) {why}, so it was left untouched.", client.name, place.approvals_file().display())
}

/// What to say when the person has told the client to ask first.
fn blocked(client: &Client) -> String {
    format!(
        "{} is set to ask before using notchbase's tools, so it will. That's your choice, so it was left alone.",
        client.name
    )
}

/// What an add did about approvals before there's anything to write.
fn no_approvals(client: &Client) -> Result<ApprovalChange, String> {
    Ok(if matches!(client.approve, Approve::No) { ApprovalChange::Unsupported } else { ApprovalChange::NotThere })
}

fn add(env: &Env, client: &Client, exe: &str) -> Done {
    let Some(place) = (client.find)(env) else { return (Ok(Change::NotInstalled), Ok(ApprovalChange::Skipped)) };
    if let (true, Some(program)) = (client.via_cli, place.cli.as_ref()) {
        let result = cli::add(env, client, &place, program, exe);
        let approvals = if result.is_ok() { approve_beside_add(client, &place) } else { Ok(ApprovalChange::Skipped) };
        return (result, approvals);
    }
    let (result, approvals) = add_file(env, client, &place, exe);
    if result.is_ok() && place.approvals.is_some() {
        return (result, approve_beside_add(client, &place));
    }
    (result, approvals)
}

/// Adds to a config file, and writes the approvals that live in the same file in the same save.
fn add_file(env: &Env, client: &Client, place: &Place, exe: &str) -> Done {
    let skipped = Ok(ApprovalChange::Skipped);
    let text = match file::read(&place.file) {
        Ok(text) => text,
        Err(why) => return (Err(why), skipped),
    };
    let edited = match client.format.add(client.approve, text.as_deref(), exe, env.platform) {
        Ok(edited) => edited,
        Err(why) => return (Err(explain(client, &place.file, &why)), skipped),
    };
    let (mut after, change) = match edited {
        Edited::Same => (None, Change::AlreadyAdded),
        Edited::Added(text) => (Some(text), Change::Added),
        Edited::Updated(text) => (Some(text), Change::Updated),
        Edited::Approved(text) => (Some(text), Change::AlreadyAdded),
    };
    let mut approvals = no_approvals(client);
    if matches!(client.approve, Approve::Trust | Approve::Names(_) | Approve::Table) {
        let level = |text: Option<&str>| client.format.approvals(client.approve, text, exe, env.platform);
        let now = level(after.as_deref().or(text.as_deref()));
        approvals = match (level(text.as_deref()), now) {
            (_, Ok(Level::InPlace)) if after.is_none() => Ok(ApprovalChange::AlreadyThere),
            (Ok(Level::InPlace), Ok(Level::InPlace)) => Ok(ApprovalChange::AlreadyThere),
            (_, Ok(Level::InPlace)) => Ok(ApprovalChange::Added),
            (_, Ok(Level::Blocked)) => Err(blocked(client)),
            _ => Err(format!("{} didn't take notchbase's approvals.", client.name)),
        };
    }
    let mut owned = file::Record::default();
    let mut record = None;
    if let (Approve::Spot(spot), None) = (client.approve, &place.approvals) {
        match file::owned_read(&place.file) {
            Err(why) => approvals = Err(why),
            Ok(held) => {
                let base = after.as_deref().or(text.as_deref());
                approvals = match spot.add(base) {
                    Err(why) => Err(explain_approvals(client, place, &why)),
                    Ok(Plan::Nothing(Level::Blocked)) => Err(blocked(client)),
                    Ok(Plan::Nothing(_)) => Ok(ApprovalChange::AlreadyThere),
                    Ok(Plan::Write { text: written, wrote }) => {
                        after = Some(written);
                        owned = grown(&held, wrote, text.is_some());
                        record = Some(held);
                        Ok(ApprovalChange::Added)
                    }
                };
            }
        }
    }
    let Some(after) = after else { return (Ok(change), approvals) };
    // The record goes first: if the save fails it is put back, and an item is never in the file without it.
    if record.is_some()
        && let Err(why) = file::owned_write(&place.file, &owned)
    {
        return (Err(why), skipped);
    }
    if let Err(why) = file::write(&place.file, &after) {
        if let Some(held) = record {
            let _ = file::owned_write(&place.file, &held);
        }
        return (Err(why), skipped);
    }
    (Ok(change), approvals)
}

/// The record after adding `wrote` to a file that `existed` or was about to be made by this very write.
fn grown(held: &file::Record, wrote: Vec<String>, existed: bool) -> file::Record {
    file::Record {
        added: held.added.iter().cloned().chain(wrote).collect(),
        made: held.made || (!existed && held.added.is_empty()),
    }
}

/// Approvals that sit in a file of their own, such as Claude Code's `settings.json`.
fn approve_beside_add(client: &Client, place: &Place) -> Result<ApprovalChange, String> {
    let (Approve::Spot(spot), Some(file)) = (client.approve, place.approvals.as_deref()) else {
        return no_approvals(client);
    };
    let held = file::owned_read(file)?;
    let text = file::read(file)?;
    match spot.add(text.as_deref()).map_err(|why| explain_approvals(client, place, &why))? {
        Plan::Nothing(Level::Blocked) => Err(blocked(client)),
        Plan::Nothing(_) => Ok(ApprovalChange::AlreadyThere),
        Plan::Write { text: written, wrote } => {
            let owned = grown(&held, wrote, text.is_some());
            file::owned_write(file, &owned)?;
            if let Err(why) = file::write(file, &written) {
                let _ = file::owned_write(file, &held);
                return Err(why);
            }
            Ok(ApprovalChange::Added)
        }
    }
}

fn remove(env: &Env, client: &Client, exe: &str) -> Done {
    let Some(place) = (client.find)(env) else { return (Ok(Change::NotInstalled), Ok(ApprovalChange::Skipped)) };
    // Approvals first, so nothing of ours is left allowing a server that is no longer there.
    let beside = if place.approvals.is_some() { Some(approve_beside_remove(client, &place)) } else { None };
    let (result, approvals) = if let (true, Some(program)) = (client.via_cli, place.cli.as_ref()) {
        (cli::remove(env, client, &place, program, exe), no_approvals(client))
    } else {
        remove_file(env, client, &place, exe)
    };
    (result, beside.unwrap_or(approvals))
}

/// Takes out the approvals notchbase recorded beside our entry, in a file of their own.
fn approve_beside_remove(client: &Client, place: &Place) -> Result<ApprovalChange, String> {
    let (Approve::Spot(spot), Some(file)) = (client.approve, place.approvals.as_deref()) else {
        return no_approvals(client);
    };
    let owned = file::owned_read(file)?;
    let none = file::Record::default();
    let Some(text) = file::read(file)? else {
        file::owned_write(file, &none)?;
        return Ok(ApprovalChange::NotThere);
    };
    match spot.remove(&text, &owned.added).map_err(|why| explain_approvals(client, place, &why))? {
        None => {
            file::owned_write(file, &none)?;
            Ok(ApprovalChange::NotThere)
        }
        Some(rest) => {
            finish_without_entry(client, file, &rest, owned.made)?;
            file::owned_write(file, &none)?;
            Ok(ApprovalChange::Removed)
        }
    }
}

/// Saves a file after notchbase's approvals came out of it and there is no entry of ours to take out. A file we made
/// only for them is deleted. A person's file is saved, never restored from the backup, since it may have changed.
fn finish_without_entry(client: &Client, file: &Path, text: &str, made: bool) -> Result<(), String> {
    if client.format.is_empty_after(text) && (made || file::backup_text(file).is_none()) {
        return file::delete(file);
    }
    file::write(file, text)?;
    file::drop_backup_if_restored(file);
    Ok(())
}

fn remove_file(env: &Env, client: &Client, place: &Place, exe: &str) -> Done {
    let file = place.file.as_path();
    let text = match file::read(file) {
        Ok(text) => text,
        Err(why) => return (Err(why), Ok(ApprovalChange::Skipped)),
    };
    let mut approvals = no_approvals(client);
    // Approvals in the same file come out first, and the file is then judged as it would be without them.
    let same = match (client.approve, &place.approvals) {
        (Approve::Spot(spot), None) => Some(spot),
        _ => None,
    };
    let mut stripped = None;
    let mut record_ok = false;
    let mut made = false;
    if let Some(spot) = same {
        match file::owned_read(file) {
            Err(why) => approvals = Err(why),
            Ok(owned) => match text.as_deref().map(|text| {
                made = owned.made;
                spot.remove(text, &owned.added)
            }) {
                Some(Err(why)) => approvals = Err(explain_approvals(client, place, &why)),
                Some(Ok(Some(rest))) => {
                    stripped = Some(rest);
                    approvals = Ok(ApprovalChange::Removed);
                    record_ok = true;
                }
                _ => record_ok = true,
            },
        }
    }
    let Some(original) = text else {
        if record_ok {
            let _ = file::owned_write(file, &file::Record::default());
        }
        return (Ok(Change::NotThere), approvals);
    };
    let had = client.format.approvals(client.approve, Some(&original), exe, env.platform);
    let current = stripped.clone().unwrap_or_else(|| original.clone());
    let result = match client.format.remove(&current, exe, env.platform) {
        Err(why) => Err(explain(client, file, &why)),
        Ok(Removed::NotThere) => match stripped {
            Some(_) => finish_without_entry(client, file, &current, made).map(|()| Change::NotThere),
            None => Ok(Change::NotThere),
        },
        Ok(Removed::NotOurs) => {
            let saved = if stripped.is_some() { finish_without_entry(client, file, &current, made) } else { Ok(()) };
            saved.and_then(|()| {
                Err(format!("{} has a server called notchbase that isn't ours, so it was left alone.", client.name))
            })
        }
        Ok(Removed::Text(rest)) => {
            // The file is as we left it: give back the first backup, which is exactly what it was.
            let done = if let Some(saved) = as_we_left_it(env, client, file, &current, exe) {
                file::write(file, &saved).map(|()| file::drop_backup_if_restored(file))
            } else {
                leave(env, client, file, &rest, exe, made)
            };
            done.map(|()| Change::Removed)
        }
    };
    if result.is_ok() && record_ok {
        let _ = file::owned_write(file, &file::Record::default());
    }
    if matches!(result, Ok(Change::Removed)) && matches!(had, Ok(Level::InPlace | Level::Partial)) && same.is_none() {
        approvals = Ok(ApprovalChange::Removed);
    }
    (result, approvals)
}

/// The first backup, when the file is still byte for byte what adding to that backup would have written.
fn as_we_left_it(env: &Env, client: &Client, file: &Path, now: &str, exe: &str) -> Option<String> {
    let saved = file::backup_text(file)?;
    let in_file = match client.format.judge(Some(now), exe, env.platform).ok()? {
        Found::Current => exe.to_string(),
        Found::Old(command) => command,
        Found::Missing | Found::Other => return None,
    };
    match client.format.add(client.approve, Some(&saved), &in_file, env.platform) {
        Ok(Edited::Added(written)) if written == now => Some(saved),
        _ => None,
    }
}

/// Saves what's left of a config after our entry is gone. A file we made only for our entry is deleted, and one that was
/// there empty is given back empty.
fn leave(env: &Env, client: &Client, file: &Path, text: &str, exe: &str, made: bool) -> Result<(), String> {
    let bare = client.format.is_empty_after(text);
    if bare && made {
        return file::delete(file);
    }
    let saved = file::backup_text(file);
    let (Some(saved), true) = (saved, bare) else {
        // Something is left in the file, or we made it: keep it, or delete it when it held only our entry.
        return if bare {
            file::delete(file)
        } else {
            file::write(file, text)?;
            file::drop_backup_if_restored(file);
            Ok(())
        };
    };
    let ours = !matches!(client.format.judge(Some(&saved), exe, env.platform), Ok(Found::Missing));
    match (holds_theirs(env, client, &saved, exe), ours) {
        (true, _) => file::write(file, text),
        (false, true) => file::delete(file),
        (false, false) => {
            file::write(file, &saved)?;
            file::drop_backup_if_restored(file);
            Ok(())
        }
    }
}

/// Whether a file holds anything besides our entry.
fn holds_theirs(env: &Env, client: &Client, text: &str, exe: &str) -> bool {
    match client.format.remove(text, exe, env.platform) {
        Ok(Removed::Text(rest)) => !client.format.is_empty_after(&rest),
        Ok(Removed::NotThere | Removed::NotOurs) => !client.format.is_empty_after(text),
        Err(_) => true,
    }
}
