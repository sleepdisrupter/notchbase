//! Other systems report nothing.

use super::{Heat, Look};

pub(super) struct Reader;

impl Reader {
    pub(super) fn open(_wake: crate::poll::Wake) -> Option<Self> {
        None
    }

    pub(super) fn for_notice(&mut self, heat: Heat) -> Heat {
        heat
    }

    pub(super) fn read(&mut self, _look: Look) -> Heat {
        Heat::default()
    }
}
