//! Arm intent survives a temporary blocker. Every interruption ends the current capture generation.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pause {
    Locked,
    Asleep,
    Battery,
    PowerSaver,
    Thermal,
    Recording,
}

impl Pause {
    pub fn message(self) -> &'static str {
        match self {
            Self::Locked => "Replay paused while the screen is locked",
            Self::Asleep => "Replay paused while the display sleeps",
            Self::Battery => "Replay paused on low battery",
            Self::PowerSaver => "Replay paused in power saver",
            Self::Thermal => "Replay paused while the Mac cools down",
            Self::Recording => "Replay paused while recording",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Power {
    pub plugged: bool,
    pub level: Option<u8>,
    pub saver: bool,
    pub hot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Off,
    Pause(Pause),
    Capture,
}

#[derive(Default)]
pub(super) struct Policy {
    pub armed: bool,
    pub locked: bool,
    pub asleep: bool,
    pub manual: bool,
    battery: bool,
    saver: bool,
    hot: bool,
}

impl Policy {
    pub fn power(&mut self, power: Power) {
        self.battery =
            !power.plugged && power.level.is_none_or(|level| if self.battery { level < 25 } else { level <= 20 });
        self.saver = power.saver;
        self.hot = power.hot;
    }

    pub fn target(&self) -> Target {
        if !self.armed {
            return Target::Off;
        }
        for (blocked, reason) in [
            (self.locked, Pause::Locked),
            (self.asleep, Pause::Asleep),
            (self.manual, Pause::Recording),
            (self.battery, Pause::Battery),
            (self.saver, Pause::PowerSaver),
            (self.hot, Pause::Thermal),
        ] {
            if blocked {
                return Target::Pause(reason);
            }
        }
        Target::Capture
    }
}
