//! Watch while the Stats page is visible or a Codex turn ran recently. Only the affected rollout is read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime};

use crate::schedule::{Demand, Next, Request};
use crate::{PlanUsage, Wake, lock, watch};

use super::state::{Outcome, Shared};
use super::{home, refresh, rollouts, scan, slots, tail};

const MAX_PATHS: usize = 64;

pub(super) struct Control {
    signal: Arc<(Mutex<Signal>, Condvar)>,
    shared: Arc<Mutex<Shared>>,
    wake: Wake,
    started: bool,
}

#[derive(Default)]
struct Signal {
    demand: Demand,
    changes: Changes,
    busy: bool,
    closed: bool,
}

#[derive(Default)]
struct Changes {
    paths: BTreeSet<PathBuf>,
    rescan: bool,
}

impl Changes {
    fn add(&mut self, path: Option<PathBuf>) {
        if self.rescan {
            return;
        }
        if let Some(path) = path.filter(|_| self.paths.len() < MAX_PATHS) {
            self.paths.insert(path);
        } else {
            self.paths.clear();
            self.rescan = true;
        }
    }

    fn any(&self) -> bool {
        self.rescan || !self.paths.is_empty()
    }
}

impl Control {
    pub(super) fn new(shared: Arc<Mutex<Shared>>, wake: Wake) -> Self {
        Self { signal: Arc::default(), shared, wake, started: false }
    }

    pub(super) fn set(&mut self, enabled: bool, visible: bool) {
        let (state, changed) = &*self.signal;
        let mut state = lock(state);
        let before = state.demand.configured();
        let opened = state.demand.set(enabled, visible);
        if before != (enabled, visible) {
            changed.notify_one();
        }
        drop(state);
        if opened {
            self.start();
        }
    }

    pub(super) fn request(&mut self, request: Request) {
        let (state, changed) = &*self.signal;
        let mut state = lock(state);
        if !state.demand.configured().0 {
            return;
        }
        state.demand.request(request, Instant::now());
        drop(state);
        changed.notify_one();
        self.start();
    }

    pub(super) fn busy(&self) -> bool {
        let state = lock(&self.signal.0);
        state.busy || state.demand.pending()
    }

    fn start(&mut self) {
        if self.started {
            return;
        }
        let signal = Arc::clone(&self.signal);
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        self.started = std::thread::Builder::new()
            .name("notchbase-codex".into())
            .spawn(move || run(&signal, &shared, &wake))
            .is_ok();
        if !self.started {
            lock(&self.signal.0).demand = Demand::default();
            lock(&self.shared).apply(Outcome::Failed("Couldn't start the usage refresh".into()));
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        lock(&self.signal.0).closed = true;
        self.signal.1.notify_one();
    }
}

#[derive(Default)]
struct Reader {
    watching: Option<watch::Watch>,
    cache: scan::Cache,
    tails: BTreeMap<PathBuf, tail::Cursor>,
}

fn run(signal: &Arc<(Mutex<Signal>, Condvar)>, shared: &Mutex<Shared>, wake: &Wake) {
    let mut reader = Reader::default();
    let (state, changed) = &**signal;
    let mut input = lock(state);
    while !input.closed {
        let now = Instant::now();
        let Next::Run(request) = input.demand.next(now, |_| Some(now)) else {
            if !input.demand.active(now) && reader.watching.is_some() {
                input.changes = Changes::default();
                drop(input);
                reader.watching = None;
                reader.tails.clear();
                input = lock(state);
                continue;
            }
            if input.demand.active(now) && input.changes.any() {
                let changes = std::mem::take(&mut input.changes);
                drop(input);
                let updated = reader.changes(changes, shared);
                if updated {
                    wake();
                }
                input = lock(state);
                continue;
            }
            input = match input.demand.expires().filter(|&at| at > now) {
                Some(at) => changed.wait_timeout(input, at - now).unwrap_or_else(std::sync::PoisonError::into_inner).0,
                None => changed.wait(input).unwrap_or_else(std::sync::PoisonError::into_inner),
            };
            continue;
        };
        let scan = reader.watching.is_none() || matches!(request, Request::Open | Request::Manual);
        input.busy = scan;
        drop(input);
        if scan {
            reader.begin(signal, shared);
        }
        input = lock(state);
        input.busy = false;
        if scan {
            drop(input);
            wake();
            input = lock(state);
        }
    }
}

impl Reader {
    fn begin(&mut self, signal: &Arc<(Mutex<Signal>, Condvar)>, shared: &Mutex<Shared>) {
        let home = home::locate(|name| std::env::var_os(name));
        if self.watching.is_none()
            && let Some(home) = home.as_deref()
            && let Some((root, target)) = watch_root(home)
        {
            let signal = Arc::clone(signal);
            self.watching = watch::start(
                &root,
                Arc::new(move |path| {
                    let path = match path {
                        Some(path) if is_rollout(&target, &path) => Some(path),
                        Some(path) if path == target || target.starts_with(&path) => None,
                        Some(_) => return,
                        None => None,
                    };
                    let (state, changed) = &*signal;
                    let mut state = lock(state);
                    if state.demand.active(Instant::now()) {
                        state.changes.add(path);
                        changed.notify_one();
                    }
                }),
            );
        }
        let outcome = refresh::check(home, &mut self.cache, SystemTime::now());
        lock(shared).apply(outcome);
    }

    fn changes(&mut self, changes: Changes, shared: &Mutex<Shared>) -> bool {
        if changes.rescan {
            self.tails.clear();
            let home = home::locate(|name| std::env::var_os(name));
            let outcome = refresh::check(home, &mut self.cache, SystemTime::now());
            let mut shared = lock(shared);
            let version = shared.version;
            shared.apply(outcome);
            return version != shared.version;
        }

        let now = SystemTime::now();
        let mut best = None;
        for path in changes.paths {
            let Some(rollout) = rollouts::stat(path.clone()) else {
                self.tails.remove(&path);
                continue;
            };
            if self.tails.len() >= MAX_PATHS && !self.tails.contains_key(&path) {
                self.tails.pop_first();
            }
            if let Ok(Some(found)) =
                self.tails.entry(path).or_default().update(&rollout.path, rollout.len, rollout.modified)
                && best.as_ref().is_none_or(|previous: &super::snapshot::Snapshot| found.at > previous.at)
            {
                best = Some(found);
            }
        }
        let Some(best) = best else { return false };
        let mut shared = lock(shared);
        if matches!(&shared.usage, PlanUsage::Ready { fetched_at, .. } if *fetched_at > best.at) {
            return false;
        }
        let version = shared.version;
        shared.apply(Outcome::Ready(slots::usage(&best, now)));
        version != shared.version
    }
}

fn watch_root(home: &Path) -> Option<(PathBuf, PathBuf)> {
    if let Ok(root) = home.canonicalize()
        && root.is_dir()
    {
        return Some((root.clone(), root));
    }
    let parent = home.parent()?.canonicalize().ok()?;
    let target = parent.join(home.file_name()?);
    Some((parent, target))
}

fn is_rollout(home: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(home) else { return false };
    let valid_dir = relative.starts_with("sessions") || relative.starts_with("archived_sessions");
    valid_dir
        && relative
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex::fixture::{Scratch, T0, at, stamp, token_count};

    const A: &str = "sessions/2026/09/21/rollout-2026-09-21T08-00-00-a.jsonl";
    const B: &str = "archived_sessions/rollout-2026-09-19T08-00-00-b.jsonl";
    /// A reset far ahead, so the windows aren't read as already over against the real clock.
    const FAR: u64 = 4_000_000_000;

    #[test]
    fn puts_the_newest_notified_account_snapshot_in_stats() {
        let dir = Scratch::new();
        let line = |when, used| {
            token_count(
                &stamp(when),
                &format!(
                    r#"{{"limit_id":"codex","primary":{{"used_percent":{used},"window_minutes":300,"resets_at":{FAR}}},"secondary":{{"used_percent":50,"window_minutes":10080,"resets_at":{FAR}}}}}"#
                ),
            )
        };
        let a = dir.write(A, &[line(T0, 50)], at(T0));
        let b = dir.write(B, &[line(T0 + 1, 75)], at(T0 + 1));
        assert!(is_rollout(dir.path(), &a));
        assert!(is_rollout(dir.path(), &b));
        assert!(!is_rollout(dir.path(), &dir.path().join("log").join("rollout-a.jsonl")));
        let shared = Mutex::new(Shared::default());
        let mut reader = Reader::default();
        let mut changes = Changes::default();
        changes.add(Some(b));
        assert!(reader.changes(changes, &shared));
        let mut changes = Changes::default();
        changes.add(Some(a));
        assert!(!reader.changes(changes, &shared));
        assert!(
            matches!(&lock(&shared).usage, PlanUsage::Ready { fetched_at, five_hour: Some(five), weekly: Some(week) }
            if *fetched_at == at(T0 + 1) && five.used == 0.75 && week.used == 0.5)
        );
    }

    #[test]
    fn loss_of_file_names_requests_one_bounded_rescan() {
        let mut changes = Changes::default();
        for i in 0..=MAX_PATHS {
            changes.add(Some(i.to_string().into()));
        }
        assert!(changes.rescan);
        assert!(changes.paths.is_empty());
    }
}
