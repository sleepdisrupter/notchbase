//! Turns a power setting on or off with `pmset`, which takes an administrator. The first time asks for the password and
//! adds a sudoers rule that allows only that setting's two commands, so later switches need none.

use std::ffi::{CStr, CString, c_char, c_void};
use std::process::{Command, Stdio};
use std::ptr;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn AuthorizationCreate(
        rights: *const c_void,
        environment: *const c_void,
        flags: u32,
        auth: *mut *mut c_void,
    ) -> i32;
    fn AuthorizationFree(auth: *mut c_void, flags: u32) -> i32;
    fn AuthorizationExecuteWithPrivileges(
        auth: *mut c_void,
        tool: *const c_char,
        flags: u32,
        argv: *const *const c_char,
        pipe: *mut *mut libc::FILE,
    ) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Setting {
    /// No sleep at all, whatever happens to the lid or the charger.
    NoSleep,
    LowPower,
}

impl Setting {
    fn name(self) -> &'static CStr {
        match self {
            Setting::NoSleep => c"disablesleep",
            Setting::LowPower => c"lowpowermode",
        }
    }

    /// The rule's file. Each setting has its own, so allowing one says nothing about the other.
    fn rule(self) -> &'static CStr {
        match self {
            Setting::NoSleep => c"notchbase",
            Setting::LowPower => c"notchbase-low-power",
        }
    }
}

const FLAG_DEFAULTS: u32 = 0;
const FLAG_DESTROY_RIGHTS: u32 = 1 << 3;

const SUDO: &str = "/usr/bin/sudo";
const PMSET: &str = "/usr/bin/pmset";
const DONE: &str = "notchbase-granted";

const GRANT: &CStr = c"set -e
dir=/etc/sudoers.d
file=$dir/$4
mkdir -p -m 755 \"$dir\"
tmp=$(mktemp \"$dir/.notchbase.XXXXXX\")
trap 'rm -f \"$tmp\"' EXIT
printf '%s ALL=(root) NOPASSWD: /usr/bin/pmset -a %s 0, /usr/bin/pmset -a %s 1\\n' \"$1\" \"$3\" \"$3\" > \"$tmp\"
chmod 440 \"$tmp\"
chown root:wheel \"$tmp\"
/usr/sbin/visudo -cf \"$tmp\" > /dev/null
mv \"$tmp\" \"$file\"
/usr/bin/pmset -a \"$3\" \"$2\"
echo notchbase-granted
";

pub(crate) fn request(setting: Setting, on: bool, report: impl FnOnce(bool) + Send + 'static) {
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || report(run(setting, on)));
}

fn run(setting: Setting, on: bool) -> bool {
    let value = if on { "1" } else { "0" };
    quietly(setting, value) || grant(setting, value) && quietly(setting, value)
}

fn quietly(setting: Setting, value: &str) -> bool {
    let Ok(name) = setting.name().to_str() else { return false };
    Command::new(SUDO)
        .args(["-n", PMSET, "-a", name, value])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn grant(setting: Setting, value: &str) -> bool {
    let (Some(user), Ok(value)) = (account(), CString::new(value)) else {
        return false;
    };
    let user = CString::new(user).expect("a checked account name has no NUL");
    let argv: [*const c_char; 8] = [
        c"-c".as_ptr(),
        GRANT.as_ptr(),
        c"notchbase".as_ptr(),
        user.as_ptr(),
        value.as_ptr(),
        setting.name().as_ptr(),
        setting.rule().as_ptr(),
        ptr::null(),
    ];
    unsafe {
        let mut auth: *mut c_void = ptr::null_mut();
        if AuthorizationCreate(ptr::null(), ptr::null(), FLAG_DEFAULTS, &mut auth) != 0 {
            return false;
        }
        let mut pipe: *mut libc::FILE = ptr::null_mut();
        let launched =
            AuthorizationExecuteWithPrivileges(auth, c"/bin/sh".as_ptr(), FLAG_DEFAULTS, argv.as_ptr(), &mut pipe);
        AuthorizationFree(auth, FLAG_DESTROY_RIGHTS);
        launched == 0 && !pipe.is_null() && finished(pipe)
    }
}

unsafe fn finished(pipe: *mut libc::FILE) -> bool {
    let mut output = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let read = unsafe { libc::fread(chunk.as_mut_ptr().cast(), 1, chunk.len(), pipe) };
        if read == 0 {
            break;
        }
        output.extend_from_slice(&chunk[..read]);
    }
    unsafe { libc::fclose(pipe) };
    String::from_utf8_lossy(&output).lines().any(|line| line.trim() == DONE)
}

fn account() -> Option<String> {
    let name = unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() {
            return None;
        }
        CStr::from_ptr((*entry).pw_name).to_str().ok()?.to_owned()
    };
    plain(&name).then_some(name)
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_go_in_the_rule() {
        assert!(plain("johnnikitin"));
        assert!(plain("j.doe_2-x"));
        for bad in ["", "-ALL", ".hidden", "a b", "a,b", "a\nb", "a#b", "a\\b", "%wheel", "a=b"] {
            assert!(!plain(bad), "{bad:?} must not reach sudoers");
        }
    }

    #[test]
    fn grant_allows_only_the_two_switches() {
        let script = GRANT.to_str().unwrap();
        assert!(script.contains("NOPASSWD: /usr/bin/pmset -a %s 0, /usr/bin/pmset -a %s 1\\n' \"$1\" \"$3\" \"$3\""));
        assert!(script.find("visudo -cf").unwrap() < script.find("mv ").unwrap(), "check before installing");
        assert!(script.trim_end().ends_with(DONE));
    }

    /// Runs the line that writes the rule, as the shell does, and lets `visudo` judge it.
    #[test]
    fn the_rule_names_only_its_own_setting() {
        let line = GRANT.to_str().unwrap().lines().find(|line| line.starts_with("printf")).unwrap();
        let line = line.split(" > ").next().unwrap();
        for setting in [Setting::NoSleep, Setting::LowPower] {
            let name = setting.name().to_str().unwrap();
            let output = Command::new("/bin/sh").args(["-c", line, "notchbase", "john", "1", name]).output().unwrap();
            let rule = String::from_utf8(output.stdout).unwrap();
            let allowed = format!("/usr/bin/pmset -a {name} 0, /usr/bin/pmset -a {name} 1");
            assert_eq!(rule, format!("john ALL=(root) NOPASSWD: {allowed}\n"));
        }
        assert_ne!(Setting::NoSleep.rule(), Setting::LowPower.rule());
    }

    #[test]
    fn tests_never_show_the_dialog() {
        let reported = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = reported.clone();
        request(Setting::LowPower, true, move |_| seen.store(true, std::sync::atomic::Ordering::SeqCst));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!reported.load(std::sync::atomic::Ordering::SeqCst), "nothing should run under test");
    }
}
