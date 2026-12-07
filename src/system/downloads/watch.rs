//! Reads Downloads when its entries change, and checks byte counts while partial files exist.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Directory;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use self::windows::Directory;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use notchbase_sdk::protocol::{Download, DownloadChange};

use super::tracker::{Outcome, Tracker};
use super::{imp, scan};
use crate::poll::{Outbox, Shift, Worker};
use crate::system::permissions::{Access, Gate};

const THREAD: &str = "notchbase-downloads";
const EVERY: Duration = Duration::from_secs(1);
const JUST_LANDED: Duration = Duration::from_secs(10);
const RENAMED_ON_FINISH: &str = ".part";

pub struct Downloads {
    worker: Worker<Outbox<DownloadChange>>,
}

impl Downloads {
    pub fn start(folder: PathBuf) -> Self {
        Self { worker: Worker::start(THREAD, Outbox::default(), move |shift| watch(shift, &folder)) }
    }

    pub fn take_changes(&self) -> Vec<DownloadChange> {
        self.worker.state().take_all()
    }
}

fn watch(shift: &Shift<Outbox<DownloadChange>>, folder: &Path) {
    let mut tracker = Tracker::default();
    let mut published: Option<imp::Subscription> = None;
    let mut gate = Gate::new(Access::Downloads);
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let mut directory: Option<Directory> = None;
    while shift.on_duty() {
        let checkpoint = shift.checkpoint();
        if !gate.open() {
            shift.wait(checkpoint, Some(Instant::now() + EVERY));
            continue;
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let watching = {
            if directory.as_ref().is_some_and(|directory| !directory.ready()) {
                directory = None;
            }
            if directory.is_none() {
                directory = Directory::start(folder, shift.waker());
            }
            directory.is_some()
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let watching = false;
        let published = published.get_or_insert_with(|| imp::Subscription::start(folder));
        let active = if let Some(mut listing) = scan::list(folder) {
            published.fill(&mut listing);
            let outcomes = tracker.observe(&listing, Instant::now());
            if !outcomes.is_empty() {
                let changes: Vec<_> = outcomes.into_iter().map(|outcome| change(folder, outcome)).collect();
                shift.state().extend(changes);
            }
            !listing.partials.is_empty()
        } else {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                directory = None;
            }
            true
        };
        let until = next_check(Instant::now(), watching, active);
        shift.wait(checkpoint, until);
    }
}

fn next_check(now: Instant, watching: bool, active: bool) -> Option<Instant> {
    (active || !watching).then(|| now + EVERY)
}

fn change(folder: &Path, outcome: Outcome) -> DownloadChange {
    match outcome {
        Outcome::Progress(download) => DownloadChange::Progress { download },
        Outcome::Finished(download, name) => finished(folder, download, &name),
        Outcome::Stalled(download) => DownloadChange::Cancelled { download },
        Outcome::Lost(download) if download.id.ends_with(RENAMED_ON_FINISH) => {
            match scan::newest(folder, JUST_LANDED) {
                Some(name) => finished(folder, Download { name: name.clone(), ..download }, &name),
                None => DownloadChange::Cancelled { download },
            }
        }
        Outcome::Lost(download) => DownloadChange::Cancelled { download },
    }
}

fn finished(folder: &Path, download: Download, name: &str) -> DownloadChange {
    let path = folder.join(name);
    let size = std::fs::metadata(&path).map_or(download.received, |meta| meta.len());
    let download = Download { received: size, total: Some(size), ..download };
    DownloadChange::Finished { download, path: path.to_string_lossy().into_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_native_watch_needs_no_timer() {
        let now = Instant::now();
        assert_eq!(next_check(now, true, false), None);
        assert_eq!(next_check(now, true, true), Some(now + EVERY));
        assert_eq!(next_check(now, false, false), Some(now + EVERY));
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn directory_events_report_progress_and_completion() {
        use std::sync::{Arc, mpsc};

        const SOON: Duration = Duration::from_secs(10);
        let parent = std::env::temp_dir().join(format!("notchbase-watch-{}", std::process::id()));
        let folder = parent.join("Downloads");
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&folder).unwrap();
        let (event, received) = mpsc::channel();
        let directory = Directory::start(
            &folder,
            Arc::new(move || {
                let _ = event.send(());
            }),
        )
        .unwrap();
        #[cfg(target_os = "macos")]
        received.recv_timeout(SOON).expect("GCD registered the directory source");

        let mut tracker = Tracker::default();
        let mut scan = || {
            tracker
                .observe(&scan::list(&folder).unwrap(), Instant::now())
                .into_iter()
                .map(|outcome| change(&folder, outcome))
                .collect::<Vec<_>>()
        };
        assert!(scan().is_empty());

        std::fs::write(folder.join("clip.mp4.crdownload"), [0u8; 6]).unwrap();
        received.recv_timeout(SOON).expect("a new directory entry");
        assert!(directory.ready());
        let started = scan();
        let [DownloadChange::Progress { download }] = &started[..] else { panic!("{started:?}") };
        assert_eq!((download.name.as_str(), download.received), ("clip.mp4", 6));

        std::fs::write(folder.join("clip.mp4.crdownload"), [0u8; 9]).unwrap();
        std::fs::rename(folder.join("clip.mp4.crdownload"), folder.join("clip.mp4")).unwrap();
        received.recv_timeout(SOON).expect("an entry was renamed");
        assert!(directory.ready());
        let landed = scan();
        let [DownloadChange::Finished { download, path }] = &landed[..] else { panic!("{landed:?}") };
        assert_eq!((download.received, download.total), (9, Some(9)));
        assert_eq!(PathBuf::from(path), folder.join("clip.mp4"));
        drop(directory);
        let _ = std::fs::remove_dir_all(&parent);
    }
}
