//! Other systems have no output to read and no keys to take.

use std::sync::Arc;
use std::sync::mpsc::Sender;

use super::Reading;
use super::steps::{Change, Steps};
use super::tap::TapState;
use super::watch::Event;

pub const STEPS: Steps = Steps { coarse: 16.0, fine: 64.0 };

pub struct Output;

impl Output {
    pub fn open(_events: Sender<Event>) -> Self {
        Self
    }

    pub fn event_driven(&self) -> bool {
        true
    }

    pub fn read(&mut self) -> Option<Reading> {
        None
    }

    pub fn apply(&mut self, _change: Change) {}
}

pub struct KeyTap;

impl KeyTap {
    pub fn install(_keys: Sender<Event>, _state: Arc<TapState>) -> Result<Self, String> {
        Err("volume keys can't be watched here".into())
    }
}
