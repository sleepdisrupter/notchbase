//! Reads the calendar when EventKit changes or a tool asks for another range or makes an edit.

#[cfg(target_os = "macos")]
use std::sync::Mutex;

use notchbase_sdk::protocol::CalendarFeed;

use super::change::Change;
use crate::poll::{Latest, Outbox};

#[derive(Default)]
struct Shared {
    latest: Latest<CalendarFeed>,
    problems: Outbox<String>,
    #[cfg(target_os = "macos")]
    changes: Outbox<Change>,
    #[cfg(target_os = "macos")]
    reach: Mutex<Option<[u64; 2]>>,
}

pub struct SystemCalendar {
    #[cfg(target_os = "macos")]
    worker: crate::poll::Worker<Shared>,
    #[cfg(not(target_os = "macos"))]
    shared: Shared,
}

impl SystemCalendar {
    pub fn start() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self { worker: crate::poll::Worker::start("notchbase-calendar", Shared::default(), mac::watch) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let shared = Shared::default();
            shared.latest.publish(CalendarFeed::Unavailable);
            Self { shared }
        }
    }

    fn shared(&self) -> &Shared {
        #[cfg(target_os = "macos")]
        {
            self.worker.state()
        }
        #[cfg(not(target_os = "macos"))]
        {
            &self.shared
        }
    }

    pub fn take(&self) -> Option<CalendarFeed> {
        self.shared().latest.take()
    }

    pub fn change(&self, change: Change) {
        #[cfg(target_os = "macos")]
        {
            self.shared().changes.push(change);
            self.worker.wake();
        }
        #[cfg(not(target_os = "macos"))]
        if let Err(error) = change.apply(&mut super::imp::Store) {
            self.shared().problems.push(error);
        }
    }

    pub fn reach(&self, range: Option<[u64; 2]>) {
        #[cfg(target_os = "macos")]
        {
            if mac::set_reach(self.shared(), range) {
                self.worker.wake();
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = range;
    }

    pub fn take_problems(&self) -> Vec<String> {
        self.shared().problems.take_all()
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::time::{Duration, Instant};

    use notchbase_sdk::now_ms;
    use objc2::rc::autoreleasepool;
    use objc2_event_kit::EKEventStoreChangedNotification;
    use objc2_foundation::NSNotificationCenter;

    use super::{CalendarFeed, Shared};
    use crate::poll::{Observation, Shift, lock};
    use crate::system::calendar::{imp::Store, window};

    const ASKING: Duration = Duration::from_secs(1);
    const DENIED: Duration = Duration::from_secs(30);
    // Even without edits, extend the rolling range so future events enter the feed.
    const EXTEND_WINDOW: Duration = Duration::from_secs(60 * 60);

    pub(super) fn set_reach(shared: &Shared, range: Option<[u64; 2]>) -> bool {
        let mut reach = lock(&shared.reach);
        std::mem::replace(&mut *reach, range) != range
    }

    pub(super) fn watch(shift: &Shift<Shared>) {
        let _observer = autoreleasepool(|_| {
            Observation::new(
                &NSNotificationCenter::defaultCenter(),
                unsafe { EKEventStoreChangedNotification },
                shift.waker(),
            )
        });
        let mut store = autoreleasepool(|_| Store::new());
        let shared = shift.state();
        while shift.on_duty() {
            let checkpoint = shift.checkpoint();
            let wait = autoreleasepool(|_| {
                let changes = shared.changes.take_all();
                if !changes.is_empty() {
                    let problems: Vec<_> = changes.iter().filter_map(|change| change.apply(&mut store).err()).collect();
                    shared.problems.extend(problems);
                }
                let (from, to) = window::around(now_ms(), *lock(&shared.reach));
                let feed = store.feed(from, to);
                let wait = refresh_after(&feed);
                shared.latest.publish(feed);
                wait
            });
            shift.wait(checkpoint, Some(Instant::now() + wait));
        }
    }

    fn refresh_after(feed: &CalendarFeed) -> Duration {
        match feed {
            CalendarFeed::Waiting => ASKING,
            CalendarFeed::Events { .. } => EXTEND_WINDOW,
            _ => DENIED,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_a_changed_range_needs_a_refetch() {
            let shared = Shared::default();
            assert!(!set_reach(&shared, None));
            assert!(set_reach(&shared, Some([1, 2])));
            assert!(!set_reach(&shared, Some([1, 2])));
            assert!(set_reach(&shared, None));
        }

        #[test]
        fn events_refresh_for_the_rolling_window_and_permissions_get_shorter_retries() {
            assert_eq!(refresh_after(&CalendarFeed::Waiting), ASKING);
            assert_eq!(refresh_after(&CalendarFeed::Denied), DENIED);
            assert_eq!(
                refresh_after(&CalendarFeed::Events { events: Vec::new(), calendars: Vec::new() }),
                EXTEND_WINDOW
            );
        }
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use notchbase_sdk::protocol::EventDraft;

    use super::*;

    #[test]
    fn unavailable_calendar_has_no_worker_but_still_replies_to_edits() {
        let calendar = SystemCalendar::start();
        assert_eq!(calendar.take(), Some(CalendarFeed::Unavailable));
        assert_eq!(calendar.take(), None);
        calendar.reach(Some([1, 2]));
        calendar.change(Change::Delete("event".to_owned()));
        calendar.change(Change::Save(EventDraft::default()));
        assert_eq!(calendar.take_problems(), ["Editing events needs Apple Calendar"; 2]);
        assert!(calendar.take_problems().is_empty());
    }
}
