//! Where things live on this computer. Everything the installer looks at comes through one `Env`, so a test can point
//! it at a temporary folder and an OS of its choice, and nothing ever has to read the real home folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The operating system the paths are laid out for. A value rather than a `cfg`, so tests can check both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(windows) { Platform::Windows } else { Platform::Mac }
    }
}

/// Runs a client's own command line tool. Only Claude Code uses one, and tests give it a stand-in.
pub trait Runner: Send + Sync {
    /// Runs `program` and returns what it printed, or what went wrong in a sentence.
    fn run(&self, program: &Path, args: &[String]) -> Result<String, String>;
}

/// Everything the installer reads from the machine: the folders, the apps, and the environment overrides.
#[derive(Clone)]
pub struct Env {
    pub platform: Platform,
    /// The home folder: `~` on a Mac, `%USERPROFILE%` on Windows.
    pub home: PathBuf,
    /// `%APPDATA%` on Windows.
    pub app_data: PathBuf,
    /// `%LOCALAPPDATA%` on Windows.
    pub local_app_data: PathBuf,
    /// Where macOS apps live: `/Applications` and `~/Applications`.
    pub applications: Vec<PathBuf>,
    /// Folders to look for a client's command line tool in. A menu bar app gets a thin `PATH`, so this adds the usual
    /// install places.
    pub path_dirs: Vec<PathBuf>,
    /// The environment variables that move a client's config folder, when set and absolute.
    pub overrides: BTreeMap<String, PathBuf>,
    pub runner: Arc<dyn Runner>,
}

/// The variables that move a config folder, each documented by its client.
const OVERRIDES: [&str; 5] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "COPILOT_HOME", "KIRO_HOME", "XDG_CONFIG_HOME"];

impl Env {
    /// The real machine. Reads the environment once; nothing here touches a file.
    pub fn current() -> Result<Self, String> {
        let platform = Platform::current();
        let home_var = if platform == Platform::Windows { "USERPROFILE" } else { "HOME" };
        let home = std::env::var_os(home_var)
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .ok_or("Couldn't find your home folder.")?;
        let mut env = Self::in_home(platform, &home);
        if platform == Platform::Windows {
            if let Some(dir) = absolute_var("APPDATA") {
                env.app_data = dir;
            }
            if let Some(dir) = absolute_var("LOCALAPPDATA") {
                env.local_app_data = dir;
            }
        } else {
            env.applications = vec![PathBuf::from("/Applications"), home.join("Applications")];
        }
        env.path_dirs = path_dirs(platform, &env);
        env.overrides =
            OVERRIDES.iter().filter_map(|name| absolute_var(name).map(|dir| (name.to_string(), dir))).collect();
        env.runner = Arc::new(SystemRunner { path: std::env::join_paths(&env.path_dirs).unwrap_or_default() });
        Ok(env)
    }

    /// A machine laid out under one home folder, with the Windows folders where Windows puts them. Tests start here.
    pub fn in_home(platform: Platform, home: &Path) -> Self {
        let mut env = Env {
            platform,
            home: home.to_path_buf(),
            app_data: home.join("AppData").join("Roaming"),
            local_app_data: home.join("AppData").join("Local"),
            applications: vec![home.join("Applications")],
            path_dirs: Vec::new(),
            overrides: BTreeMap::new(),
            runner: Arc::new(NoRunner),
        };
        env.path_dirs = vec![home.join(".local").join("bin")];
        env
    }

    pub fn var(&self, name: &str) -> Option<&Path> {
        self.overrides.get(name).map(PathBuf::as_path)
    }

    /// `~/.config`, or `$XDG_CONFIG_HOME` when it is set. Windows tools that follow the same convention use it too.
    pub fn xdg_config(&self) -> PathBuf {
        self.var("XDG_CONFIG_HOME").map_or_else(|| self.home.join(".config"), Path::to_path_buf)
    }

    /// An app's data folder: `~/Library/Application Support/<name>` on a Mac, `%APPDATA%\<name>` on Windows.
    pub fn app_support(&self, name: &str) -> PathBuf {
        match self.platform {
            Platform::Mac => self.home.join("Library").join("Application Support").join(name),
            Platform::Windows => self.app_data.join(name),
        }
    }

    /// VS Code's user folder, which holds `mcp.json` and the extensions' storage.
    pub fn vscode_user(&self) -> PathBuf {
        self.app_support("Code").join("User")
    }

    /// Whether a macOS app bundle named `<name>.app` is installed. Always false on Windows.
    pub fn has_app(&self, name: &str) -> bool {
        self.platform == Platform::Mac && self.applications.iter().any(|root| root.join(format!("{name}.app")).is_dir())
    }

    /// Whether `%LOCALAPPDATA%\Programs\<folder>\<exe>` exists. Always false on a Mac.
    pub fn has_program(&self, folder: &str, exe: &str) -> bool {
        self.platform == Platform::Windows && self.local_app_data.join("Programs").join(folder).join(exe).is_file()
    }

    /// Finds a command line tool in the usual places, with Windows' extensions when laid out for Windows.
    pub fn binary(&self, name: &str) -> Option<PathBuf> {
        let names: Vec<String> = match self.platform {
            Platform::Mac => vec![name.to_string()],
            Platform::Windows => ["exe", "cmd", "bat"].iter().map(|ext| format!("{name}.{ext}")).collect(),
        };
        self.path_dirs.iter().flat_map(|dir| names.iter().map(move |file| dir.join(file))).find(|path| path.is_file())
    }
}

fn absolute_var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|dir| dir.is_absolute())
}

fn path_dirs(platform: Platform, env: &Env) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
    let home = &env.home;
    let usual = match platform {
        Platform::Mac => vec![
            home.join(".local/bin"),
            home.join(".claude/local"),
            home.join(".npm-global/bin"),
            home.join(".bun/bin"),
            home.join(".cargo/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ],
        Platform::Windows => vec![
            home.join(".local").join("bin"),
            home.join(".claude").join("local"),
            env.app_data.join("npm"),
            env.local_app_data.join("devin").join("bin"),
            env.local_app_data.join("Programs").join("Kiro").join("bin"),
        ],
    };
    for dir in usual {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The stand-in for a machine where nothing may be run.
struct NoRunner;

impl Runner for NoRunner {
    fn run(&self, program: &Path, _args: &[String]) -> Result<String, String> {
        Err(format!("Running {} isn't allowed here.", program.display()))
    }
}

/// Runs the real program, hidden on Windows, and gives up after a while so a prompt can't hang the app. It gets the usual
/// install folders on its `PATH`, since an app started from the dock has a thin one and a script like npm's `claude`
/// needs to find `node`.
struct SystemRunner {
    path: std::ffi::OsString,
}

const RUN_LIMIT: Duration = Duration::from_secs(30);

impl Runner for SystemRunner {
    fn run(&self, program: &Path, args: &[String]) -> Result<String, String> {
        let mut command = Command::new(program);
        command.args(args).env("PATH", &self.path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        hide_window(&mut command);
        let mut child = command.spawn().map_err(|error| format!("Couldn't start {}: {error}", program.display()))?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if started.elapsed() < RUN_LIMIT => std::thread::sleep(Duration::from_millis(40)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{} didn't finish in time.", program.display()));
                }
                Err(error) => return Err(format!("Couldn't wait for {}: {error}", program.display())),
            }
        }
        let output = child.wait_with_output().map_err(|error| error.to_string())?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.lines().find(|line| !line.trim().is_empty()).unwrap_or("it failed").trim().to_string();
        Err(format!("{} said: {said}", program.display()))
    }
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}
