//! Other systems report nothing.

use super::Heat;

pub(super) struct Reader;

impl Reader {
    pub(super) fn open(_wake: crate::poll::Wake, _temperatures: bool) -> Option<Self> {
        None
    }

    pub(super) fn event_driven(&self) -> bool {
        false
    }

    pub(super) fn for_notice(&mut self, heat: Heat) -> Heat {
        heat
    }

    pub(super) fn read(&mut self, _temperatures: bool) -> Heat {
        Heat::default()
    }
}
