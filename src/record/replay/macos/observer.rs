//! Observe policy on the app's run loop. An unknown or inactive login session is ineligible.

use std::ffi::c_void;
use std::sync::Arc;

use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSWorkspace, NSWorkspaceDidWakeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_core_foundation::{CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotificationCenter, NSProcessInfo, NSProcessInfoPowerStateDidChangeNotification,
    NSProcessInfoThermalState, NSProcessInfoThermalStateDidChangeNotification, NSString,
};

use super::super::{Gate, policy::Power};
use crate::poll::Observation;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> *mut c_void;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> i32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSNotificationCreateRunLoopSource(
        callback: extern "C" fn(*const c_void),
        context: *const c_void,
    ) -> *mut CFRunLoopSource;
    fn IOPSCopyPowerSourcesInfo() -> *mut c_void;
    fn IOPSGetProvidingPowerSourceType(info: *const c_void) -> *const c_void;
}

pub(in super::super) struct Observer {
    _events: Vec<Observation>,
    source: CFRetained<CFRunLoopSource>,
    run_loop: CFRetained<CFRunLoop>,
    _gate: Arc<Gate>,
}

impl Observer {
    pub fn start(gate: Arc<Gate>) -> Result<Self, String> {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let app = NSNotificationCenter::defaultCenter();
        let distributed = NSDistributedNotificationCenter::defaultCenter();
        let power = {
            let gate = gate.clone();
            Arc::new(move || read_power(&gate))
        };
        let mut events = unsafe {
            vec![
                Observation::new(&app, NSProcessInfoPowerStateDidChangeNotification, power.clone()),
                Observation::new(&app, NSProcessInfoThermalStateDidChangeNotification, power),
            ]
        };
        for (name, asleep) in unsafe {
            [
                (NSWorkspaceWillSleepNotification, true),
                (NSWorkspaceScreensDidSleepNotification, true),
                (NSWorkspaceDidWakeNotification, false),
                (NSWorkspaceScreensDidWakeNotification, false),
            ]
        } {
            let gate = gate.clone();
            events.push(Observation::new(
                &workspace,
                name,
                Arc::new(move || {
                    gate.update(|policy| {
                        policy.asleep = asleep || sleeping();
                        if !asleep {
                            policy.locked = !session_available();
                        }
                    });
                }),
            ));
        }
        let screen_locked = NSString::from_str("com.apple.screenIsLocked");
        let screen_unlocked = NSString::from_str("com.apple.screenIsUnlocked");
        for (center, name, locked) in unsafe {
            [
                (&*workspace, NSWorkspaceSessionDidResignActiveNotification, true),
                (&*workspace, NSWorkspaceSessionDidBecomeActiveNotification, false),
                (&**distributed, &*screen_locked, true),
                (&**distributed, &*screen_unlocked, false),
            ]
        } {
            let gate = gate.clone();
            events.push(Observation::new(
                center,
                name,
                Arc::new(move || {
                    gate.update(|policy| policy.locked = locked || !session_available());
                }),
            ));
        }
        let displays = gate.clone();
        events.push(Observation::new(
            &app,
            unsafe { NSApplicationDidChangeScreenParametersNotification },
            Arc::new(move || {
                displays.unavailable("Replay paused because the display changed. Re-arm to continue");
            }),
        ));
        let run_loop = CFRunLoop::current().ok_or("Replay couldn't observe power changes")?;
        let raw = unsafe { IOPSNotificationCreateRunLoopSource(power_changed, Arc::as_ptr(&gate).cast()) };
        let source = std::ptr::NonNull::new(raw).ok_or("Replay couldn't observe power changes")?;
        let source = unsafe { CFRetained::from_raw(source) };
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        gate.update(|policy| {
            policy.locked = !session_available();
            policy.asleep = sleeping();
        });
        read_power(&gate);
        Ok(Self { _events: events, source, run_loop, _gate: gate })
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.run_loop.remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
    }
}

extern "C" fn power_changed(context: *const c_void) {
    let gate = unsafe { &*context.cast::<Gate>() };
    read_power(gate);
}

fn read_power(gate: &Gate) {
    let power = autoreleasepool(|_| {
        let process = NSProcessInfo::processInfo();
        let power = crate::system::power::read();
        let ac = unsafe { Retained::from_raw(IOPSCopyPowerSourcesInfo().cast::<AnyObject>()) }.is_some_and(|info| {
            let source =
                unsafe { IOPSGetProvidingPowerSourceType(Retained::as_ptr(&info).cast()).cast::<NSString>().as_ref() };
            source.is_some_and(|source| *source == *NSString::from_str("AC Power"))
        });
        Power {
            plugged: ac || power.plugged,
            level: power.level,
            saver: process.isLowPowerModeEnabled(),
            hot: process.thermalState().0 >= NSProcessInfoThermalState::Serious.0,
        }
    });
    gate.update(|policy| policy.power(power));
}

pub(in super::super) fn safe() -> bool {
    session_available() && !sleeping() && crate::platform::screen_capture_access(false)
}

fn sleeping() -> bool {
    unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 }
}

fn session_available() -> bool {
    autoreleasepool(|_| {
        let Some(session) = (unsafe { Retained::from_raw(CGSessionCopyCurrentDictionary().cast::<AnyObject>()) })
        else {
            return false;
        };
        let flag = |key| {
            let key = NSString::from_str(key);
            let flag: Option<&AnyObject> = unsafe { msg_send![&*session, objectForKey: &*key] };
            flag.is_some_and(|flag| unsafe { msg_send![flag, boolValue] })
        };
        flag("kCGSSessionOnConsoleKey") && flag("kCGSessionLoginDoneKey") && !flag("CGSSessionScreenIsLocked")
    })
}
