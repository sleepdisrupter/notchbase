//! What counts as an app on Windows, what may be quit, and how CPU time becomes a share. These are plain functions
//! over paths and numbers, so they run (and are tested) on every system.

use std::time::Duration;

/// The shell and the system's own helpers. Closing any of these takes the desktop or a service down with it.
const PROTECTED: [&str; 24] = [
    "explorer.exe",
    "dwm.exe",
    "winlogon.exe",
    "csrss.exe",
    "wininit.exe",
    "smss.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "fontdrvhost.exe",
    "ctfmon.exe",
    "conhost.exe",
    "dllhost.exe",
    "runtimebroker.exe",
    "applicationframehost.exe",
    "searchhost.exe",
    "searchindexer.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "textinputhost.exe",
    "securityhealthsystray.exe",
    "logonui.exe",
];

/// An image path in the one spelling used as a key: lower case, so two spellings of one file group together.
pub(super) fn key_of(path: &str) -> String {
    path.trim().to_lowercase()
}

pub(super) fn file_name(key: &str) -> &str {
    key.rsplit(['\\', '/']).next().unwrap_or(key)
}

/// Whether `key` is `dir` or below it, by whole path parts, so `c:\windows` doesn't claim `c:\windows-old`.
pub(super) fn is_inside(key: &str, dir: &str) -> bool {
    let dir = dir.trim_end_matches(['\\', '/']).to_lowercase();
    !dir.is_empty() && key.strip_prefix(&dir).is_some_and(|rest| rest.starts_with(['\\', '/']))
}

/// Your own apps: anything with a window on screen, and anything you installed (outside the Windows folder) that
/// runs without one. The system's windowless services are not apps.
pub(super) fn is_listed(own: bool, windowed: bool, in_windows: bool) -> bool {
    own && (windowed || !in_windows)
}

/// An app may be quit unless it is the shell or a system helper, or lives in the Windows folder without a window.
pub(super) fn may_quit(key: &str, windowed: bool, in_windows: bool) -> bool {
    !PROTECTED.contains(&file_name(key)) && (windowed || !in_windows)
}

/// A share of the whole machine: `busy` is CPU time in 100 ns units, spent over `elapsed` on `cores` cores.
pub(super) fn share(busy: u64, elapsed: Duration, cores: f64) -> f32 {
    let capacity = elapsed.as_nanos() as f64 * cores;
    if capacity > 0.0 { (busy as f64 * 100.0 / capacity) as f32 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_of_one_file_share_a_key() {
        assert_eq!(
            key_of(r" C:\Program Files\Google\Chrome\Application\chrome.exe "),
            key_of(r"c:\PROGRAM FILES\google\chrome\application\Chrome.EXE")
        );
        assert_eq!(file_name(r"c:\windows\system32\notepad.exe"), "notepad.exe");
        assert_eq!(file_name("notepad.exe"), "notepad.exe");
    }

    #[test]
    fn a_folder_claims_only_its_own_paths() {
        assert!(is_inside(r"c:\windows\system32\notepad.exe", r"C:\Windows"));
        assert!(is_inside(r"c:\windows\explorer.exe", r"C:\Windows\"));
        assert!(!is_inside(r"c:\windows-old\a.exe", r"C:\Windows"));
        assert!(!is_inside(r"c:\windows", r"C:\Windows"));
        assert!(!is_inside(r"c:\apps\a.exe", ""));
    }

    #[test]
    fn only_your_own_apps_are_listed() {
        assert!(is_listed(true, true, true), "Notepad has a window, even from the Windows folder");
        assert!(is_listed(true, false, false), "an installed helper without a window");
        assert!(!is_listed(true, false, true), "a windowless system process");
        assert!(!is_listed(false, true, false), "another user's app");
    }

    #[test]
    fn the_shell_and_system_helpers_have_no_quit() {
        assert!(may_quit(r"c:\program files\google\chrome\chrome.exe", true, false));
        assert!(may_quit(r"c:\windows\system32\notepad.exe", true, true));
        assert!(!may_quit(r"c:\windows\explorer.exe", true, true));
        assert!(!may_quit(r"c:\users\me\appdata\local\x\svchost.exe", true, false));
        assert!(!may_quit(r"c:\windows\system32\somehelper.exe", false, true));
        assert!(may_quit(r"c:\program files\onedrive\onedrive.exe", false, false));
    }

    #[test]
    fn cpu_share_is_of_the_whole_machine() {
        let second = Duration::from_secs(1);
        // One core busy for the whole second, on eight cores.
        assert!((share(10_000_000, second, 8.0) - 0.125).abs() < 1e-6);
        assert!((share(20_000_000, second, 2.0) - 1.0).abs() < 1e-6);
        assert_eq!(share(5, Duration::ZERO, 8.0), 0.0);
    }
}
