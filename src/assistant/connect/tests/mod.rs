//! Tests for the MCP installer. Every one runs in a temporary home folder, with an `Env` that never looks at the real
//! machine and a runner that never starts a program.

mod approvals;
mod claude_code;
mod detect;
mod golden;
mod jsonc;
mod matrix;
mod states;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::env::{Env, Platform};

pub(super) const MAC_EXE: &str = "/Applications/notchbase.app/Contents/MacOS/notchbase";
pub(super) const MOVED_MAC_EXE: &str = "/Users/test/Apps/notchbase";
pub(super) const WIN_EXE: &str = r"C:\Users\Test User\AppData\Local\Programs\notchbase\notchbase.exe";
pub(super) const MOVED_WIN_EXE: &str = r"D:\Apps\notch base\notchbase.exe";

pub(super) fn exe_for(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => MAC_EXE,
        Platform::Windows => WIN_EXE,
    }
}

pub(super) fn moved_exe_for(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => MOVED_MAC_EXE,
        Platform::Windows => MOVED_WIN_EXE,
    }
}

/// A folder under the system's temporary folder, removed when dropped.
pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "notchbase-connect-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A pretend computer: a temporary home folder laid out for one OS.
pub(super) struct Machine {
    pub(super) dir: TempDir,
    pub(super) env: Env,
}

impl Machine {
    pub(super) fn new(platform: Platform) -> Machine {
        let dir = TempDir::new();
        let env = Env::in_home(platform, &dir.path().join("home"));
        fs::create_dir_all(&env.home).unwrap();
        Machine { dir, env }
    }

    pub(super) fn exe(&self) -> &'static str {
        exe_for(self.env.platform)
    }

    pub(super) fn path(&self, relative: &str) -> PathBuf {
        relative.split('/').fold(self.env.home.clone(), |path, part| path.join(part))
    }

    pub(super) fn make_dir(&self, relative: &str) {
        fs::create_dir_all(self.path(relative)).unwrap();
    }

    pub(super) fn write(&self, relative: &str, text: &str) {
        let file = self.path(relative);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    pub(super) fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).unwrap()
    }

    pub(super) fn exists(&self, relative: &str) -> bool {
        self.path(relative).exists()
    }

    /// Every file and folder under the home folder, to see that nothing was created.
    pub(super) fn tree(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let mut pending = vec![self.env.home.clone()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                paths.push(entry.path());
                if entry.path().is_dir() {
                    pending.push(entry.path());
                }
            }
        }
        paths.sort();
        paths
    }

    /// Every file under the home folder with its bytes, to compare before and after.
    pub(super) fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut pending = vec![self.env.home.clone()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.insert(path.clone(), fs::read(path).unwrap());
                }
            }
        }
        files
    }
}
