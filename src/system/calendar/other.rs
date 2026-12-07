//! Other systems have no calendar to read.

use notchbase_sdk::protocol::EventDraft;

const UNSUPPORTED: &str = "Editing events needs Apple Calendar";

pub(super) struct Store;

impl Store {
    pub(super) fn save(&mut self, _draft: &EventDraft) -> Result<(), String> {
        Err(UNSUPPORTED.to_owned())
    }

    pub(super) fn delete(&mut self, _id: &str) -> Result<(), String> {
        Err(UNSUPPORTED.to_owned())
    }
}
