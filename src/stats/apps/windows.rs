//! Per-app usage on Windows: CPU time and private memory of your own processes, grouped by the program file they run
//! from, so a browser's helpers count toward the browser. A share is of the whole machine, like the gauge.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, WPARAM};
use ::windows::Win32::Security::{GetLengthSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use ::windows::Win32::System::ProcessStatus::{
    EnumProcesses, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    PROCESS_MEMORY_COUNTERS_EX2,
};
use ::windows::Win32::System::Threading::{
    GetProcessTimes, IsProcessCritical, OpenProcess, OpenProcessToken, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, WM_CLOSE, WS_EX_TOOLWINDOW,
};
use ::windows::core::{BOOL, PWSTR};

use super::rules::{is_inside, is_listed, key_of, may_quit, share};
use super::{AppUsage, leading_keys};
use crate::audio::load_label;

const PRIME: Duration = Duration::from_millis(250);
const FORCED: u32 = 1;
const MAX_PATH_UNITS: usize = 1024;
const SPARE_PIDS: usize = 256;
const CLOAKED: u32 = 14;
/// Slots for process ids: more than any machine runs, so one `EnumProcesses` call is enough.
const PIDS: usize = 16 * 1024;

/// A process handle that closes itself.
struct Process(HANDLE);

impl Process {
    fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Self> {
        if pid == 0 {
            return None;
        }
        unsafe { OpenProcess(access, false, pid) }.ok().map(Self)
    }

    /// Created and used up CPU time, both in 100 ns units.
    fn times(&self) -> Option<(u64, u64)> {
        let (mut created, mut exited, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetProcessTimes(self.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
        let ticks = |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        Some((ticks(created), ticks(kernel) + ticks(user)))
    }

    /// The memory only this process uses (private working set, the figure Task Manager shows), or its private
    /// commit before Windows 10 version 1809, which doesn't report it.
    fn memory(&self) -> u64 {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        counters.cb = size;
        let read = unsafe {
            GetProcessMemoryInfo(self.0, std::ptr::from_mut(&mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), size)
        };
        if read.is_ok() {
            return counters.PrivateWorkingSetSize as u64;
        }
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        counters.cb = size;
        let read = unsafe {
            GetProcessMemoryInfo(self.0, std::ptr::from_mut(&mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), size)
        };
        if read.is_ok() { counters.PrivateUsage as u64 } else { 0 }
    }

    fn path(&self) -> Option<String> {
        let mut buf = [0u16; MAX_PATH_UNITS];
        let mut len = buf.len() as u32;
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
        Some(String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]))
    }

    fn is_critical(&self) -> bool {
        let mut critical = BOOL(0);
        // When Windows won't say, the process is treated as critical.
        unsafe { IsProcessCritical(self.0, &mut critical) }.map_or(true, |()| critical.as_bool())
    }

    /// The account the process runs as, as the bytes of its SID.
    fn user(&self) -> Option<Vec<u8>> {
        let mut token = HANDLE::default();
        unsafe { OpenProcessToken(self.0, TOKEN_QUERY, &mut token) }.ok()?;
        let token = Process(token);
        let mut needed = 0u32;
        // The first call only measures.
        let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
        if needed == 0 {
            return None;
        }
        // Aligned for the TOKEN_USER the buffer starts with.
        let mut buf = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
        unsafe { GetTokenInformation(token.0, TokenUser, Some(buf.as_mut_ptr().cast()), needed, &mut needed) }.ok()?;
        let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let len = unsafe { GetLengthSid(sid) } as usize;
        (len > 0).then(|| unsafe { std::slice::from_raw_parts(sid.0.cast::<u8>(), len) }.to_vec())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn all_pids() -> Vec<u32> {
    let mut pids = vec![0u32; PIDS];
    let mut bytes = 0u32;
    let listed = unsafe { EnumProcesses(pids.as_mut_ptr(), (pids.len() * size_of::<u32>()) as u32, &mut bytes) };
    if listed.is_err() {
        return Vec::new();
    }
    pids.truncate(bytes as usize / size_of::<u32>());
    pids.retain(|pid| *pid > 4);
    pids
}

struct Window {
    handle: HWND,
    pid: u32,
    /// On screen and alone at the top, the way a window in Alt+Tab is.
    shows: bool,
}

fn windows() -> Vec<Window> {
    let mut found: Vec<Window> = Vec::with_capacity(SPARE_PIDS);
    unsafe extern "system" fn each(handle: HWND, found: LPARAM) -> BOOL {
        let found = unsafe { &mut *(found.0 as *mut Vec<Window>) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(handle, Some(&mut pid)) };
        found.push(Window { handle, pid, shows: shows(handle) });
        BOOL(1)
    }
    let _ = unsafe { EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut found) as isize)) };
    found
}

fn shows(handle: HWND) -> bool {
    if !unsafe { IsWindowVisible(handle) }.as_bool()
        || unsafe { GetWindow(handle, GW_OWNER) }.is_ok_and(|owner| !owner.is_invalid())
    {
        return false;
    }
    let style = unsafe { GetWindowLongW(handle, GWL_EXSTYLE) } as u32;
    if style & WS_EX_TOOLWINDOW.0 != 0 {
        return false;
    }
    // A Store app that is closed keeps a window that nobody can see.
    let mut cloaked = 0u32;
    let read = unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute(
            handle.0,
            CLOAKED as _,
            std::ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    read != 0 || cloaked == 0
}

struct Identity {
    created: u64,
    key: String,
    mine: bool,
    critical: bool,
}

#[derive(Default)]
struct Reading {
    busy: u64,
    memory: u64,
    windowed: bool,
    critical: bool,
    mine: bool,
}

struct Label {
    name: String,
    icon: Option<Arc<egui::ColorImage>>,
}

pub(in crate::stats) struct Watch {
    cores: f64,
    me: Option<Vec<u8>>,
    own_key: Option<String>,
    windows_dir: String,
    known: HashMap<u32, Option<Identity>>,
    labels: HashMap<String, Label>,
    spent: HashMap<u32, u64>,
    read_at: Option<Instant>,
}

impl Watch {
    pub(in crate::stats) fn open() -> Self {
        let me = Process::open(std::process::id(), PROCESS_QUERY_LIMITED_INFORMATION);
        Self {
            cores: thread::available_parallelism().map_or(1.0, |cores| cores.get() as f64),
            own_key: me.as_ref().and_then(Process::path).map(|path| key_of(&path)),
            me: me.as_ref().and_then(Process::user),
            windows_dir: windows_dir(),
            known: HashMap::new(),
            labels: HashMap::new(),
            spent: HashMap::new(),
            read_at: None,
        }
    }

    pub(in crate::stats) fn sample(&mut self) -> Vec<AppUsage> {
        if self.read_at.is_none() {
            self.read();
            // The first read only sets a baseline, so wait a moment and read again.
            thread::sleep(PRIME);
        }
        let (readings, elapsed) = self.read();
        self.usage(&readings, elapsed)
    }

    fn read(&mut self) -> (HashMap<String, Reading>, Duration) {
        let now = Instant::now();
        let elapsed = self.read_at.replace(now).map_or(Duration::ZERO, |at| now.duration_since(at));
        let windowed: HashSet<u32> =
            windows().into_iter().filter(|window| window.shows).map(|window| window.pid).collect();
        let mut spent = HashMap::new();
        let mut readings: HashMap<String, Reading> = HashMap::new();
        for pid in all_pids() {
            let Some(process) = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { continue };
            let Some((created, ticks)) = process.times() else { continue };
            // A new process can reuse an id, so what was learned about the old one is dropped.
            if self.known.get(&pid).is_some_and(|known| known.as_ref().is_none_or(|known| known.created != created)) {
                self.known.remove(&pid);
            }
            let identity = self
                .known
                .entry(pid)
                .or_insert_with(|| identify(&process, created, self.me.as_deref(), self.own_key.as_deref()));
            let Some(identity) = identity else { continue };
            let reading = readings.entry(identity.key.clone()).or_default();
            reading.busy += self.spent.get(&pid).map_or(0, |before| ticks.saturating_sub(*before));
            reading.memory += process.memory();
            reading.windowed |= windowed.contains(&pid);
            reading.critical |= identity.critical;
            reading.mine |= identity.mine;
            spent.insert(pid, ticks);
        }
        self.known.retain(|pid, _| spent.contains_key(pid));
        self.spent = spent;
        let in_windows = |key: &str| is_inside(key, &self.windows_dir);
        readings.retain(|key, reading| is_listed(true, reading.windowed, in_windows(key)));
        (readings, elapsed)
    }

    fn usage(&mut self, readings: &HashMap<String, Reading>, elapsed: Duration) -> Vec<AppUsage> {
        let shared = |reading: &Reading| share(reading.busy, elapsed, self.cores);
        let leaders =
            leading_keys(readings.iter().map(|(key, reading)| (key.as_str(), shared(reading), reading.memory)));
        self.labels.retain(|key, _| readings.contains_key(key));
        let mut apps = Vec::with_capacity(leaders.len());
        for key in leaders {
            let reading = &readings[key];
            let label = self.labels.entry(key.to_owned()).or_insert_with(|| {
                let label = load_label(key);
                Label { name: label.name, icon: label.icon }
            });
            let quittable = !reading.mine
                && !reading.critical
                && may_quit(key, reading.windowed, is_inside(key, &self.windows_dir));
            apps.push(AppUsage {
                key: key.to_owned(),
                name: label.name.clone(),
                icon: label.icon.clone(),
                cpu: shared(reading).clamp(0.0, 1.0),
                memory: reading.memory,
                quittable,
            });
        }
        apps
    }
}

/// What a process is: its program, and whether it's one of yours. `None` for a process that isn't (another user's,
/// or one whose file Windows won't name).
fn identify(process: &Process, created: u64, me: Option<&[u8]>, own_key: Option<&str>) -> Option<Identity> {
    let user = process.user()?;
    if me != Some(user.as_slice()) {
        return None;
    }
    let key = key_of(&process.path()?);
    let mine = own_key == Some(key.as_str());
    Some(Identity { created, mine, critical: process.is_critical(), key })
}

fn windows_dir() -> String {
    std::env::var("SystemRoot").or_else(|_| std::env::var("windir")).unwrap_or_else(|_| r"C:\Windows".to_owned())
}

/// Asks every process of the app to close, or ends them. Everything is checked again here, because the list on
/// screen may be a second old.
pub(in crate::stats) fn quit(key: &str, force: bool) -> bool {
    let Some(me) = Process::open(std::process::id(), PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    let (me, own_key) = (me.user(), me.path().map(|path| key_of(&path)));
    let all = windows();
    let mut group = Vec::new();
    let mut critical = false;
    for pid in all_pids() {
        let Some(process) = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { continue };
        let Some(identity) = identify(&process, 0, me.as_deref(), own_key.as_deref()) else { continue };
        if identity.key != key {
            continue;
        }
        // One of these is notchbase itself or something Windows can't do without: leave the whole app alone.
        critical |= identity.critical || identity.mine;
        group.push(pid);
    }
    let windowed = all.iter().any(|window| window.shows && group.contains(&window.pid));
    if critical || !may_quit(key, windowed, is_inside(key, &windows_dir())) {
        return false;
    }
    let mut asked = false;
    for pid in group {
        if force {
            asked |= end(pid);
        } else {
            asked |=
                all.iter().filter(|window| window.pid == pid).fold(false, |sent, window| close(window.handle) | sent);
        }
    }
    asked
}

/// A polite request, the same as the window's close button. It is posted, so a frozen app can't hold us up.
fn close(window: HWND) -> bool {
    unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
}

fn end(pid: u32) -> bool {
    Process::open(pid, PROCESS_TERMINATE).is_some_and(|process| unsafe { TerminateProcess(process.0, FORCED) }.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_found_and_never_quittable() {
        let me = std::process::id();
        assert!(all_pids().contains(&me));
        let process = Process::open(me, PROCESS_QUERY_LIMITED_INFORMATION).expect("own process opens");
        assert!(process.memory() > 0);
        let user = process.user().expect("own account");
        let path = process.path().expect("own program");
        let identity = identify(&process, 0, Some(&user), Some(&key_of(&path))).expect("own process is identified");
        assert!(identity.mine && !quit(&identity.key, true), "notchbase never ends itself");
    }

    #[test]
    fn sample_reports_sane_shares() {
        let mut watch = Watch::open();
        for app in watch.sample() {
            assert!((0.0..=1.0).contains(&app.cpu), "{}: {}", app.name, app.cpu);
            assert!(!app.key.is_empty() && !app.name.is_empty());
        }
        assert!(watch.read_at.is_some());
    }
}
