//! Where the front app's menus end, so the notch can step aside when they run under it.

mod edge;

#[cfg(target_os = "macos")]
mod macos;

use egui::Rect;

use crate::poll::Latest;
#[cfg(target_os = "macos")]
use crate::poll::Worker;

pub use edge::edge_in;

pub struct MenuWatch {
    #[cfg(target_os = "macos")]
    worker: Worker<Latest<Vec<Rect>>>,
    #[cfg(not(target_os = "macos"))]
    latest: Latest<Vec<Rect>>,
}

impl MenuWatch {
    pub fn start() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self { worker: Worker::start("notchbase-menus", Latest::default(), macos::watch) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let latest = Latest::default();
            latest.publish(Vec::new());
            Self { latest }
        }
    }

    pub fn take(&self) -> Option<Vec<Rect>> {
        #[cfg(target_os = "macos")]
        let latest = self.worker.state();
        #[cfg(not(target_os = "macos"))]
        let latest = &self.latest;
        latest.take()
    }
}
