//! Claude Code keeps its servers in `~/.claude.json`, a file it rewrites itself while running, so its own docs say to
//! add through `claude mcp`. That command runs here; the file is only read, to check it worked. When there's no
//! `claude` command to run, the file is edited directly like any other client's.

use std::path::Path;

use serde_json::json;

use super::clients::{Client, Place};
use super::env::Env;
use super::file;
use super::format::{Found, NAME};
use super::{Change, explain};

pub(super) fn add(env: &Env, client: &Client, place: &Place, program: &Path, exe: &str) -> Result<Change, String> {
    let before = judge(env, client, &place.file, exe)?;
    match before {
        Found::Current => return Ok(Change::AlreadyAdded),
        Found::Other => return Err(format!("{} already has a server called notchbase that isn't ours.", client.name)),
        Found::Old(_) => run(env, program, &["mcp", "remove", "--scope", "user", NAME])?,
        Found::Missing => {}
    }
    let entry = json!({ "type": "stdio", "command": exe, "args": ["mcp"] }).to_string();
    run(env, program, &["mcp", "add-json", "--scope", "user", NAME, &entry])?;
    if judge(env, client, &place.file, exe)? != Found::Current {
        return Err(format!("{} ran the command, but notchbase isn't in its settings yet.", client.name));
    }
    Ok(if before == Found::Missing { Change::Added } else { Change::Updated })
}

pub(super) fn remove(env: &Env, client: &Client, place: &Place, program: &Path, exe: &str) -> Result<Change, String> {
    match judge(env, client, &place.file, exe)? {
        Found::Missing => return Ok(Change::NotThere),
        Found::Other => {
            return Err(format!(
                "{} has a server called notchbase that isn't ours, so it was left alone.",
                client.name
            ));
        }
        Found::Current | Found::Old(_) => {}
    }
    run(env, program, &["mcp", "remove", "--scope", "user", NAME])?;
    if judge(env, client, &place.file, exe)? != Found::Missing {
        return Err(format!("{} ran the command, but notchbase is still in its settings.", client.name));
    }
    Ok(Change::Removed)
}

fn judge(env: &Env, client: &Client, file: &Path, exe: &str) -> Result<Found, String> {
    let text = file::read(file)?;
    client.format.judge(text.as_deref(), exe, env.platform).map_err(|why| explain(client, file, &why))
}

fn run(env: &Env, program: &Path, args: &[&str]) -> Result<(), String> {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    env.runner.run(program, &args).map(|_| ())
}
