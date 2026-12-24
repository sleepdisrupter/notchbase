//! No menu bar to tuck away.

use crate::platform::BarSeat;
use crate::poll::{Shift, Wake};

use super::{Desk, Room, Seat};

pub const SUPPORTED: bool = false;

pub(super) fn work(_: &Shift<Desk>) {}

pub struct BarItems;

impl BarItems {
    pub fn new(_: Wake) -> Option<Self> {
        None
    }

    pub fn hide(&mut self) {}

    pub fn fit(&mut self, _: Vec<Room>) {}

    pub fn settle(&mut self) {}

    pub fn reveal(&mut self) {}

    pub fn widen(&mut self) {}

    pub fn narrow(&mut self) {}

    pub fn remember_places(&mut self) {}

    pub fn place(&self) -> Option<Seat> {
        None
    }

    pub fn cover(&mut self, _: bool) {}

    pub fn set_width(&mut self, _: f32) {}

    pub fn seat(&self) -> Option<BarSeat> {
        None
    }
}
