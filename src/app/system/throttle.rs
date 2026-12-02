//! Throttling notices: when the computer starts slowing itself down to cool off, and when it's back at full speed.

use crate::config;
use crate::notch::notice::throttle::{SLOT, notice};

use super::super::App;

const NOT_SAVED: &str = "Couldn't save the throttle notices setting";

impl App {
    /// Takes the latest start or end of throttling, and shows it when `stats.throttle_notices` is on.
    pub(in crate::app) fn sync_throttle(&mut self) {
        let Some(change) = self.panel.stats.throttle_change() else { return };
        if !config::current().stats.throttle_notices {
            return;
        }
        let notice = notice(change);
        self.update_notch(|notch| notch.show_notice(SLOT, notice.clone()));
    }

    pub(in crate::app) fn set_throttle_notices(&mut self, on: bool) {
        if let Err(err) = self.config.update(|config| config.stats.throttle_notices = on) {
            self.report(NOT_SAVED, err);
        }
        if !on {
            self.update_notch(|notch| notch.dismiss_notice(SLOT));
        }
        self.redraw_notch();
    }
}
