//! Other systems report nothing.

use super::Heat;

pub(super) struct Reader;

impl Reader {
    pub(super) fn open() -> Option<Self> {
        None
    }

    pub(super) fn read(&mut self) -> Heat {
        Heat::default()
    }
}
