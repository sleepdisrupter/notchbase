//! Receive session, suspend and power broadcasts on a hidden window that exists only while replay is armed.

use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    GetSystemPowerStatus, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, SYSTEM_POWER_STATUS,
    UnregisterPowerSettingNotification,
};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_UNLOCK, WTSActive,
    WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSRegisterSessionNotification, WTSSessionInfoEx,
    WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::super::{Gate, policy::Power};

struct Events {
    gate: Arc<Gate>,
    observing: AtomicBool,
    suspended: AtomicBool,
    screen_off: AtomicBool,
}

pub(in super::super) struct Observer {
    events: Arc<Events>,
    window: usize,
}

impl Observer {
    pub fn start(gate: Arc<Gate>) -> Result<Self, String> {
        let (send, receive) = mpsc::sync_channel(0);
        let events = Arc::new(Events {
            gate,
            observing: AtomicBool::new(true),
            suspended: AtomicBool::new(false),
            screen_off: AtomicBool::new(false),
        });
        let observes = events.clone();
        std::thread::Builder::new()
            .name("notchbase-replay-policy".into())
            .spawn(move || unsafe { listen(&observes, send) })
            .map_err(|error| error.to_string())?;
        let window = receive
            .recv_timeout(Duration::from_secs(1))
            .ok()
            .flatten()
            .ok_or("Replay couldn't observe Windows session and power changes")?;
        Ok(Self { events, window })
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.events.observing.store(false, Ordering::Release);
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
    }
}

unsafe fn listen(events: &Events, send: mpsc::SyncSender<Option<usize>>) {
    let module = unsafe { GetModuleHandleW(ptr::null()) };
    let class = w!("NotchbaseReplayPolicy");
    let registered =
        WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module, lpszClassName: class, ..Default::default() };
    unsafe { RegisterClassW(&registered) };
    let window = unsafe {
        CreateWindowExW(
            0,
            class,
            class,
            WS_POPUP,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            module,
            ptr::from_ref(events).cast(),
        )
    };
    if window.is_null() {
        let _ = send.send(None);
        return;
    }
    let session = unsafe { WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) } != 0;
    let notifications = [
        GUID_ACDC_POWER_SOURCE,
        GUID_BATTERY_PERCENTAGE_REMAINING,
        GUID_POWER_SAVING_STATUS,
        GUID_CONSOLE_DISPLAY_STATE,
    ]
    .map(|guid| unsafe { RegisterPowerSettingNotification(window, &guid, DEVICE_NOTIFY_WINDOW_HANDLE) });
    if session && notifications.iter().all(|handle| *handle != 0) {
        events.gate.update(|policy| policy.locked = !safe());
        read_power(&events.gate);
        if send.send(Some(window as usize)).is_ok() {
            let mut msg = MSG::default();
            while unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) } > 0 {
                unsafe { DispatchMessageW(&msg) };
            }
        }
    } else {
        let _ = send.send(None);
    }
    for handle in notifications.into_iter().filter(|handle| *handle != 0) {
        unsafe { UnregisterPowerSettingNotification(handle) };
    }
    if session {
        unsafe { WTSUnRegisterSessionNotification(window) };
    }
    unsafe { DestroyWindow(window) };
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_NCCREATE {
        let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize) };
    }
    let events = unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Events).as_ref() };
    if let Some(events) = events.filter(|events| events.observing.load(Ordering::Acquire)) {
        match message {
            WM_WTSSESSION_CHANGE => {
                let locked = matches!(wparam as u32, WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT);
                events.gate.update(|policy| policy.locked = locked || !safe());
            }
            WM_POWERBROADCAST => power_change(events, wparam as u32, lparam),
            WM_DISPLAYCHANGE => {
                events.gate.unavailable("Replay paused because the display changed. Re-arm to continue")
            }
            _ => {}
        }
    }
    if message == WM_CLOSE {
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn power_change(events: &Events, change: u32, data: LPARAM) {
    match change {
        PBT_APMSUSPEND => events.suspended.store(true, Ordering::Release),
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => events.suspended.store(false, Ordering::Release),
        PBT_POWERSETTINGCHANGE => {
            if let Some(setting) = unsafe { (data as *const POWERBROADCAST_SETTING).as_ref() }
                && same_guid(setting.PowerSetting, GUID_CONSOLE_DISPLAY_STATE)
                && setting.DataLength == 4
            {
                let state = unsafe { setting.Data.as_ptr().cast::<u32>().read_unaligned() };
                events.screen_off.store(state == 0, Ordering::Release);
            }
        }
        _ => {}
    }
    events.gate.update(|policy| {
        policy.asleep = events.suspended.load(Ordering::Acquire) || events.screen_off.load(Ordering::Acquire);
    });
    read_power(&events.gate);
}

fn read_power(gate: &Gate) {
    let mut status = SYSTEM_POWER_STATUS::default();
    let ok = unsafe { GetSystemPowerStatus(&mut status) } != 0;
    let power = Power {
        plugged: ok && status.ACLineStatus == 1,
        level: (ok && status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent),
        saver: ok && status.SystemStatusFlag == 1,
        hot: false,
    };
    gate.update(|policy| policy.power(power));
}

pub(in super::super) fn safe() -> bool {
    let (mut buffer, mut bytes) = (ptr::null_mut(), 0);
    let asked = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        )
    };
    if asked == 0 || buffer.is_null() {
        return false;
    }
    let available = (bytes as usize) >= size_of::<WTSINFOEXW>() && {
        let info = unsafe { buffer.cast::<WTSINFOEXW>().read_unaligned() };
        let session = unsafe { info.Data.WTSInfoExLevel1 };
        info.Level == 1 && session.SessionState == WTSActive && session.SessionFlags as u32 == WTS_SESSIONSTATE_UNLOCK
    };
    unsafe { WTSFreeMemory(buffer.cast()) };
    available
}

fn same_guid(left: windows_sys::core::GUID, right: windows_sys::core::GUID) -> bool {
    left.data1 == right.data1 && left.data2 == right.data2 && left.data3 == right.data3 && left.data4 == right.data4
}
