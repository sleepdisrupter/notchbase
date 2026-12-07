//! Puts notchbase's hooks into an agent's config and takes them out again: settings.json for Claude Code, hooks.json for
//! Codex, and so on. Only our handlers are touched, and installing twice changes nothing. Each agent has an adapter in
//! its own file: where its config lives and what our hooks look like there.

pub(super) mod auggie;
pub(super) mod claude;
pub(super) mod codex;
pub(super) mod copilot;
pub(super) mod cursor;
pub(super) mod droid;
pub(in crate::assistant) mod exe;
pub(super) mod gemini;
mod hooks;
mod json_file;
pub(super) mod junie;
pub(super) mod kiro;
pub(super) mod qwen;
mod statusline;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::provider::Provider;
use super::registry;
use hooks::Spec;

pub(super) use json_file::write_private;

/// Which hooks to install. Progress alone leaves out the ones that answer, so the agent is never held up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hooks {
    Questions,
    Progress,
}

/// Where an agent keeps its hooks and what ours look like there. Registered in `registry.rs`.
pub(super) struct Setup {
    /// The environment variable that moves its config folder, if it has one.
    pub(super) env: &'static str,
    /// Whether that variable names the home folder the config folder sits in, instead of the config folder itself.
    pub(super) env_is_home: bool,
    /// Its config folder under the home folder.
    pub(super) folder: &'static str,
    /// The file in it that holds the hooks, possibly in a folder of its own that is made when needed.
    pub(super) file: &'static str,
    pub(super) spec: fn(&str) -> Spec,
    /// A file in the config folder that shows the agent is really there, for a folder other tools share.
    pub(super) proof: &'static str,
}

impl Setup {
    /// A config folder that the environment variable replaces, like `CLAUDE_CONFIG_DIR`.
    pub(super) const fn new(
        env: &'static str,
        folder: &'static str,
        file: &'static str,
        spec: fn(&str) -> Spec,
    ) -> Self {
        Self { env, env_is_home: false, folder, file, spec, proof: "" }
    }

    pub(super) const fn env_is_home(mut self) -> Self {
        self.env_is_home = true;
        self
    }

    pub(super) const fn proof(mut self, file: &'static str) -> Self {
        self.proof = file;
        self
    }
}

pub fn install(provider: Provider, hooks: Hooks) -> Result<(), String> {
    install_in(&existing_config(provider)?, provider, &exe::current()?, hooks)
}

pub fn uninstall(provider: Provider) -> Result<(), String> {
    uninstall_in(&config_dir(provider).ok_or_else(no_home)?, provider)
}

/// Puts `notchbase statusline` in Claude Code's settings as its status line, which gives the Stats page Claude's exact
/// plan usage. Their own status line, if they have one, still shows: it is run after ours. See `statusline.rs`.
pub fn install_statusline() -> Result<(), String> {
    let dir = existing_config(Provider::Claude)?;
    let exe = exe::current()?;
    let command = exe::statusline_command(&exe, cfg!(windows), exe::git_bash().is_some());
    statusline::install_in(&settings_of(&dir), &data_dir()?, &command)
}

/// Takes `notchbase statusline` out of Claude Code's settings and puts their own status line back.
pub fn uninstall_statusline() -> Result<(), String> {
    let dir = config_dir(Provider::Claude).ok_or_else(no_home)?;
    statusline::uninstall_in(&settings_of(&dir), &data_dir()?)
}

fn settings_of(dir: &Path) -> PathBuf {
    dir.join(registry::entry(Provider::Claude).install.file)
}

fn data_dir() -> Result<PathBuf, String> {
    crate::platform::data_dir().ok_or_else(|| "Couldn't find notchbase's data folder".to_owned())
}

/// Whether the hooks are in place exactly as install would write them.
pub fn installed(provider: Provider, hooks: Hooks) -> bool {
    let Some(dir) = config_dir(provider) else { return false };
    exe::current().is_ok_and(|exe| installed_in(&dir, provider, &exe, hooks))
}

/// Whether the agent looks set up on this computer: its config folder exists, and holds its proof file when other
/// tools use the folder too.
pub fn detected(provider: Provider) -> bool {
    let proof = registry::entry(provider).install.proof;
    config_dir(provider).is_some_and(|dir| dir.is_dir() && (proof.is_empty() || dir.join(proof).exists()))
}

fn install_in(dir: &Path, provider: Provider, exe: &str, hooks: Hooks) -> Result<(), String> {
    let setup = &registry::entry(provider).install;
    install_file(&dir.join(setup.file), &(setup.spec)(exe).reaching(hooks))
}

fn uninstall_in(dir: &Path, provider: Provider) -> Result<(), String> {
    let setup = &registry::entry(provider).install;
    let file = dir.join(setup.file);
    if !file.exists() {
        return Ok(());
    }
    uninstall_file(&file, &(setup.spec)(""))
}

fn installed_in(dir: &Path, provider: Provider, exe: &str, hooks: Hooks) -> bool {
    let setup = &registry::entry(provider).install;
    installed_file(&dir.join(setup.file), &(setup.spec)(exe).reaching(hooks))
}

fn install_file(file: &Path, spec: &Spec) -> Result<(), String> {
    edit(file, |root| hooks::apply(root, spec))
}

fn uninstall_file(file: &Path, spec: &Spec) -> Result<(), String> {
    let mut gone = false;
    edit(file, |root| {
        hooks::strip(root, spec)?;
        gone = spec.owned && root.is_empty();
        Ok(())
    })?;
    if gone {
        fs::remove_file(file).map_err(|error| format!("Couldn't remove {}: {error}", file.display()))?;
    }
    Ok(())
}

fn installed_file(file: &Path, spec: &Spec) -> bool {
    let Ok(doc) = json_file::load(file) else {
        return false;
    };
    let mut root = doc.root.clone();
    doc.existed && hooks::apply(&mut root, spec).is_ok() && root == doc.root
}

fn edit(file: &Path, change: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>) -> Result<(), String> {
    let doc = json_file::load(file)?;
    let mut root = doc.root.clone();
    change(&mut root).map_err(|reason| format!("{reason} in {}, so it was left untouched", file.display()))?;
    if doc.existed && root == doc.root {
        return Ok(());
    }
    json_file::save(file, &root, &doc)
}

fn existing_config(provider: Provider) -> Result<PathBuf, String> {
    let dir = config_dir(provider).ok_or_else(no_home)?;
    if !dir.is_dir() {
        return Err(format!("{} isn't set up on this computer yet ({} doesn't exist)", provider.app(), dir.display()));
    }
    Ok(dir)
}

fn config_dir(provider: Provider) -> Option<PathBuf> {
    config_dir_with(provider, &|name| std::env::var_os(name).map(PathBuf::from))
}

fn config_dir_with(provider: Provider, var: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let setup = &registry::entry(provider).install;
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let set = |name: &str| var(name).filter(|dir| !dir.to_string_lossy().trim().is_empty());
    let moved = if setup.env.is_empty() { None } else { set(setup.env) };
    match moved {
        Some(dir) if setup.env_is_home => Some(dir.join(setup.folder)),
        Some(dir) => Some(dir),
        None => set(home).map(|dir| dir.join(setup.folder)),
    }
}

fn no_home() -> String {
    "Couldn't find your home folder".to_owned()
}
