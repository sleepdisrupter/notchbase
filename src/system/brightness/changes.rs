//! Brightness changes made anywhere, for the indicator. Windows tells us when the display's brightness changes (the
//! Fn keys, the Settings slider, the quick-settings flyout) through a power-setting notification: nothing polls, and
//! nothing runs between changes. A Mac reports its own brightness keys instead (see `macos.rs`).

#[cfg(any(windows, test))]
use std::time::{Duration, Instant};

/// Registering sends the current level at once, and that isn't a change.
#[cfg(any(windows, test))]
const SETTLE: Duration = Duration::from_secs(1);

/// Turns the notifications into at most one new level per change.
#[cfg(any(windows, test))]
#[derive(Default)]
struct Observed {
    last: Option<u32>,
    quiet_until: Option<Instant>,
    pending: Option<f32>,
}

#[cfg(any(windows, test))]
impl Observed {
    fn arm(&mut self, now: Instant) {
        *self = Self { quiet_until: Some(now + SETTLE), ..Self::default() };
    }

    fn observe(&mut self, percent: u32, now: Instant) {
        if percent > 100 {
            return;
        }
        let changed = self.last.replace(percent) != Some(percent);
        if changed && self.quiet_until.is_none_or(|until| now >= until) {
            self.pending = Some(percent as f32 / 100.0);
        }
    }

    fn take(&mut self) -> Option<f32> {
        self.pending.take()
    }
}

/// A level from a notification's data: one `DWORD`, 0 to 100.
#[cfg(any(windows, test))]
fn percent_in(data: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = data.try_into().ok()?;
    let percent = u32::from_le_bytes(bytes);
    (percent <= 100).then_some(percent)
}

#[cfg(windows)]
pub use windows::Changes;

#[cfg(not(windows))]
pub use other::Changes;

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::sync::{Mutex, PoisonError};
    use std::time::Instant;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, POWERBROADCAST_SETTING, PowerSettingRegisterNotification,
        PowerSettingUnregisterNotification,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE};
    use windows_sys::core::GUID;

    use super::{Observed, percent_in};

    /// `GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS`: the brightness the user chose, as a percentage. Windows writes it
    /// when the Fn keys or a slider change the level, not when the ambient light sensor nudges the panel, so it
    /// stays as quiet as the Mac's key presses. (`GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS` would follow the sensor.)
    const BRIGHTNESS: GUID = GUID::from_u128(0xaded5e82_b909_4619_9949_f5d71dac0bcb);

    static OBSERVED: Mutex<Observed> = Mutex::new(Observed { last: None, quiet_until: None, pending: None });

    pub struct Changes {
        registration: Option<*mut c_void>,
    }

    // The registration handle is only passed back to Windows when dropped.
    unsafe impl Send for Changes {}

    impl Changes {
        pub fn start() -> Self {
            OBSERVED.lock().unwrap_or_else(PoisonError::into_inner).arm(Instant::now());
            // Windows only reads the parameters during the call.
            let mut parameters =
                DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(changed), Context: std::ptr::null_mut() };
            let recipient = std::ptr::from_mut(&mut parameters) as HANDLE;
            let mut registration = std::ptr::null_mut();
            let status = unsafe {
                PowerSettingRegisterNotification(&BRIGHTNESS, DEVICE_NOTIFY_CALLBACK, recipient, &mut registration)
            };
            Self { registration: (status == 0 && !registration.is_null()).then_some(registration) }
        }

        pub fn take(&self) -> Option<f32> {
            OBSERVED.lock().unwrap_or_else(PoisonError::into_inner).take()
        }
    }

    impl Drop for Changes {
        fn drop(&mut self) {
            if let Some(registration) = self.registration.take() {
                unsafe { PowerSettingUnregisterNotification(registration as isize) };
            }
            OBSERVED.lock().unwrap_or_else(PoisonError::into_inner).take();
        }
    }

    fn same(a: &GUID, b: &GUID) -> bool {
        (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
    }

    /// Runs on a thread of Windows' own, once per change.
    unsafe extern "system" fn changed(_context: *const c_void, kind: u32, setting: *const c_void) -> u32 {
        if kind != PBT_POWERSETTINGCHANGE || setting.is_null() {
            return 0;
        }
        let setting = unsafe { &*setting.cast::<POWERBROADCAST_SETTING>() };
        if same(&BRIGHTNESS, &setting.PowerSetting) {
            let data = unsafe { std::slice::from_raw_parts(setting.Data.as_ptr(), setting.DataLength as usize) };
            if let Some(percent) = percent_in(data) {
                OBSERVED.lock().unwrap_or_else(PoisonError::into_inner).observe(percent, Instant::now());
            }
        }
        0
    }
}

#[cfg(not(windows))]
mod other {
    /// A Mac catches its brightness keys instead, so there is nothing to watch.
    pub struct Changes;

    impl Changes {
        pub fn start() -> Self {
            Self
        }

        pub fn take(&self) -> Option<f32> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_registering_reports_is_not_a_change() {
        let start = Instant::now();
        let mut seen = Observed::default();
        seen.arm(start);
        seen.observe(40, start);
        assert_eq!(seen.take(), None, "the current level, reported on registration");
        seen.observe(40, start + SETTLE * 2);
        assert_eq!(seen.take(), None, "the same level again");
        seen.observe(45, start + SETTLE * 2);
        assert_eq!(seen.take(), Some(0.45));
        assert_eq!(seen.take(), None, "taken once");
    }

    #[test]
    fn two_reports_of_one_change_show_once() {
        let mut seen = Observed::default();
        let now = Instant::now();
        seen.observe(70, now);
        seen.take();
        seen.observe(80, now);
        seen.observe(80, now);
        assert_eq!(seen.take(), Some(0.8));
        seen.observe(0, now);
        assert_eq!(seen.take(), Some(0.0));
    }

    #[test]
    fn only_a_percentage_is_a_level() {
        assert_eq!(percent_in(&65u32.to_le_bytes()), Some(65));
        assert_eq!(percent_in(&101u32.to_le_bytes()), None);
        assert_eq!(percent_in(&[1, 2]), None);
        assert_eq!(percent_in(&[]), None);
        let mut seen = Observed::default();
        seen.observe(300, Instant::now());
        assert_eq!(seen.take(), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn nothing_to_watch_off_windows() {
        assert_eq!(Changes::start().take(), None);
    }
}
