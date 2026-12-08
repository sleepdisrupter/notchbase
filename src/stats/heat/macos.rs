//! macOS: temperatures from the System Management Controller, the way most Mac temperature apps read them, and the
//! system's thermal pressure level for throttling. Neither needs administrator rights.
//!
//! Which SMC keys are which isn't documented. As other tools do, keys starting `Tp` or `Te` are taken as the CPU and
//! `Tg` as the GPU on Apple silicon, and `TC` and `TG` on Intel. When the SMC has none, the HID temperature sensors
//! are read instead (`pACC`/`eACC` or `tdie` for the CPU, `GPU MTR` for the GPU).
//!
//! An SMC read costs about 140 µs of kernel time and an M-series Mac has dozens of temperature keys, so while the
//! graph isn't on screen each reading refreshes only every `SHARE`th key and averages the newest value of every key.

use std::ffi::{CStr, c_char, c_void};
use std::ptr;

use block2::{DynBlock, RcBlock};

use crate::poll::Wake;

use super::{Heat, Limit, Look, Pressure, average};

type CFTypeRef = *const c_void;
type CFIndex = isize;
type KernReturn = i32;
type IoObject = u32;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: CFIndex = 3;
const IO_MAIN_PORT_DEFAULT: u32 = 0;

const SMC_CALL: u32 = 2;
const SMC_READ_BYTES: u8 = 5;
const SMC_READ_INDEX: u8 = 8;
const SMC_READ_KEY_INFO: u8 = 9;
const FLT: u32 = u32::from_be_bytes(*b"flt ");
const SP78: u32 = u32::from_be_bytes(*b"sp78");
const CPU_KEYS: [&[u8; 2]; 3] = [b"Tp", b"Te", b"TC"];
const GPU_KEYS: [&[u8; 2]; 2] = [b"Tg", b"TG"];
/// While the graph is hidden a reading refreshes one key in this many, so each key is read every 8 seconds.
const SHARE: usize = 4;

const HID_SENSOR_PAGE: i32 = 0xff00;
const HID_TEMPERATURE_USAGE: i32 = 5;
const HID_EVENT_TEMPERATURE: i64 = 15;
const HID_TEMPERATURE_FIELD: i32 = (HID_EVENT_TEMPERATURE as i32) << 16;

const PRESSURE_NAME: &CStr = c"com.apple.system.thermalpressurelevel";
const NOTIFY_OK: u32 = 0;

#[repr(C)]
struct CFDictionaryKeyCallBacks([usize; 6]);
#[repr(C)]
struct CFDictionaryValueCallBacks([usize; 5]);

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: CFDictionaryKeyCallBacks;
    static kCFTypeDictionaryValueCallBacks: CFDictionaryValueCallBacks;
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithBytes(alloc: CFTypeRef, bytes: *const u8, len: CFIndex, encoding: u32, ext: u8) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: CFIndex, encoding: u32) -> u8;
    fn CFNumberCreate(alloc: CFTypeRef, the_type: CFIndex, value: *const c_void) -> CFTypeRef;
    fn CFDictionaryCreate(
        alloc: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: CFIndex,
        key_callbacks: *const CFDictionaryKeyCallBacks,
        value_callbacks: *const CFDictionaryValueCallBacks,
    ) -> CFTypeRef;
    fn CFArrayGetCount(array: CFTypeRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: CFIndex) -> CFTypeRef;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
    fn IOServiceGetMatchingService(main_port: u32, matching: CFTypeRef) -> IoObject;
    fn IOServiceOpen(service: IoObject, task: u32, kind: u32, connect: *mut IoObject) -> KernReturn;
    fn IOServiceClose(connect: IoObject) -> KernReturn;
    fn IOObjectRelease(object: IoObject) -> KernReturn;
    fn IOConnectCallStructMethod(
        connect: IoObject,
        selector: u32,
        input: *const c_void,
        input_size: usize,
        output: *mut c_void,
        output_size: *mut usize,
    ) -> KernReturn;

    fn IOHIDEventSystemClientCreate(alloc: CFTypeRef) -> CFTypeRef;
    fn IOHIDEventSystemClientSetMatching(client: CFTypeRef, matching: CFTypeRef) -> i32;
    fn IOHIDEventSystemClientCopyServices(client: CFTypeRef) -> CFTypeRef;
    fn IOHIDServiceClientCopyProperty(service: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn IOHIDServiceClientCopyEvent(service: CFTypeRef, kind: i64, options: i32, timestamp: i64) -> CFTypeRef;
    fn IOHIDEventGetFloatValue(event: CFTypeRef, field: i32) -> f64;
}

unsafe extern "C" {
    static mach_task_self_: u32;
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
    fn notify_register_dispatch(
        name: *const c_char,
        token: *mut i32,
        queue: *mut c_void,
        handler: *const DynBlock<dyn Fn(i32)>,
    ) -> u32;
    fn notify_register_check(name: *const c_char, token: *mut i32) -> u32;
    fn notify_get_state(token: i32, state: *mut u64) -> u32;
    fn notify_cancel(token: i32) -> u32;
}

struct Cf(CFTypeRef);

impl Cf {
    fn owned(ptr: CFTypeRef) -> Option<Self> {
        (!ptr.is_null()).then_some(Self(ptr))
    }

    fn string(s: &str) -> Option<Self> {
        Self::owned(unsafe {
            CFStringCreateWithBytes(ptr::null(), s.as_ptr(), s.len() as CFIndex, K_CF_STRING_ENCODING_UTF8, 0)
        })
    }

    fn int(value: i32) -> Option<Self> {
        Self::owned(unsafe { CFNumberCreate(ptr::null(), K_CF_NUMBER_SINT32_TYPE, (&value as *const i32).cast()) })
    }
}

impl Drop for Cf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

pub(super) struct Reader {
    temperatures: Option<(Option<Smc>, Option<Hid>)>,
    pressure: Option<i32>,
}

impl Reader {
    /// `wake` is called when the thermal pressure level changes, so a throttle notice needn't wait for a reading.
    pub(super) fn open(wake: Wake) -> Option<Self> {
        let mut token = 0;
        let handler = RcBlock::new(move |_| wake());
        let notified = unsafe {
            notify_register_dispatch(PRESSURE_NAME.as_ptr(), &mut token, dispatch_get_global_queue(0, 0), &*handler)
        } == NOTIFY_OK;
        let pressure = (notified || unsafe { notify_register_check(PRESSURE_NAME.as_ptr(), &mut token) } == NOTIFY_OK)
            .then_some(token);
        Some(Self { temperatures: None, pressure })
    }

    pub(super) fn for_notice(&mut self, heat: Heat) -> Heat {
        let (cpu, gpu) = self.temperatures(true);
        Heat { cpu, gpu, ..heat }
    }

    pub(super) fn read(&mut self, look: Look) -> Heat {
        let limit = self.pressure.and_then(pressure).map_or(Limit::Unknown, Limit::Pressure);
        if look == Look::Limit {
            return Heat { limit, ..Heat::default() };
        }
        let (cpu, gpu) = self.temperatures(look == Look::Full);
        Heat { cpu, gpu, limit }
    }

    fn temperatures(&mut self, every_key: bool) -> (Option<f32>, Option<f32>) {
        let (smc, hid) = self.temperatures.get_or_insert_with(|| {
            let smc = Smc::open();
            let (smc_cpu, smc_gpu) = smc.as_ref().map_or((false, false), |s| (!s.cpu.is_empty(), !s.gpu.is_empty()));
            let hid = (!smc_cpu || !smc_gpu).then(|| Hid::open(!smc_cpu, !smc_gpu)).flatten();
            (smc, hid)
        });
        let (mut cpu, mut gpu) = smc.as_mut().map_or((None, None), |smc| smc.read(every_key));
        if let Some(hid) = hid {
            let (hid_cpu, hid_gpu) = hid.read();
            cpu = cpu.or(hid_cpu);
            gpu = gpu.or(hid_gpu);
        }
        (cpu, gpu)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(token) = self.pressure {
            unsafe { notify_cancel(token) };
        }
    }
}

fn pressure(token: i32) -> Option<Pressure> {
    let mut state = 0u64;
    (unsafe { notify_get_state(token, &mut state) } == NOTIFY_OK).then(|| level(state))
}

/// The levels from `OSThermalNotification.h`: nominal, moderate, heavy, trapping and sleeping.
fn level(state: u64) -> Pressure {
    match state {
        0 => Pressure::Nominal,
        1 => Pressure::Moderate,
        2 => Pressure::Heavy,
        _ => Pressure::Critical,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcVersion {
    major: u8,
    minor: u8,
    build: u8,
    reserved: u8,
    release: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcLimits {
    version: u16,
    length: u16,
    cpu: u32,
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcKeyInfo {
    size: u32,
    kind: u32,
    attributes: u8,
}

/// `SMCKeyData_t`, 80 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcData {
    key: u32,
    version: SmcVersion,
    limits: SmcLimits,
    info: SmcKeyInfo,
    result: u8,
    status: u8,
    command: u8,
    index: u32,
    bytes: [u8; 32],
}

const _: () = assert!(std::mem::size_of::<SmcData>() == 80);

#[derive(Clone, Copy)]
struct SmcKey {
    key: u32,
    info: SmcKeyInfo,
}

/// A temperature key and the newest value read from it.
#[derive(Clone, Copy)]
struct Sensor {
    key: SmcKey,
    celsius: Option<f32>,
}

struct Smc {
    connection: IoObject,
    cpu: Vec<Sensor>,
    gpu: Vec<Sensor>,
    /// Which share of the keys the next partial reading refreshes.
    turn: usize,
}

impl Smc {
    fn open() -> Option<Self> {
        let matching = unsafe { IOServiceMatching(c"AppleSMC".as_ptr()) };
        if matching.is_null() {
            return None;
        }
        // IOServiceGetMatchingService takes the matching dictionary's reference.
        let service = unsafe { IOServiceGetMatchingService(IO_MAIN_PORT_DEFAULT, matching) };
        if service == 0 {
            return None;
        }
        let mut connection = 0;
        let opened = unsafe { IOServiceOpen(service, mach_task_self_, 0, &mut connection) };
        unsafe { IOObjectRelease(service) };
        if opened != 0 {
            return None;
        }
        let mut smc = Self { connection, cpu: Vec::new(), gpu: Vec::new(), turn: 0 };
        smc.find_sensors();
        (!smc.cpu.is_empty() || !smc.gpu.is_empty()).then_some(smc)
    }

    fn call(&self, input: &SmcData) -> Option<SmcData> {
        call(self.connection, input)
    }

    fn info(&self, key: u32) -> Option<SmcKeyInfo> {
        self.call(&SmcData { key, command: SMC_READ_KEY_INFO, ..SmcData::default() }).map(|out| out.info)
    }

    fn bytes(&self, key: SmcKey) -> Option<[u8; 32]> {
        bytes(self.connection, key)
    }

    fn count(&self) -> u32 {
        let key = u32::from_be_bytes(*b"#KEY");
        let Some(info) = self.info(key) else { return 0 };
        self.bytes(SmcKey { key, info }).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn find_sensors(&mut self) {
        for index in 0..self.count() {
            let Some(out) = self.call(&SmcData { command: SMC_READ_INDEX, index, ..SmcData::default() }) else {
                continue;
            };
            let name = out.key.to_be_bytes();
            let starts = |prefixes: &[&[u8; 2]]| prefixes.iter().any(|p| name.starts_with(&p[..]));
            let (is_cpu, is_gpu) = (starts(&CPU_KEYS), starts(&GPU_KEYS));
            if !is_cpu && !is_gpu {
                continue;
            }
            let Some(info) = self.info(out.key) else { continue };
            let key = SmcKey { key: out.key, info };
            // A key that reads nothing sensible now never will.
            let Some(celsius) = celsius(self.connection, key) else { continue };
            let sensor = Sensor { key, celsius: Some(celsius) };
            if is_cpu { self.cpu.push(sensor) } else { self.gpu.push(sensor) }
        }
    }

    /// The average of each side's keys: every key read now, or only this turn's share with the others as last read.
    fn read(&mut self, every_key: bool) -> (Option<f32>, Option<f32>) {
        let turn = self.turn;
        self.turn = (turn + 1) % SHARE;
        let connection = self.connection;
        for sensors in [&mut self.cpu, &mut self.gpu] {
            for (index, sensor) in sensors.iter_mut().enumerate() {
                if every_key || index % SHARE == turn {
                    sensor.celsius = celsius(connection, sensor.key);
                }
            }
        }
        let side = |sensors: &[Sensor]| average(sensors.iter().filter_map(|sensor| sensor.celsius));
        (side(&self.cpu), side(&self.gpu))
    }
}

fn call(connection: IoObject, input: &SmcData) -> Option<SmcData> {
    let mut output = SmcData::default();
    let mut size = std::mem::size_of::<SmcData>();
    let status = unsafe {
        IOConnectCallStructMethod(
            connection,
            SMC_CALL,
            (input as *const SmcData).cast(),
            std::mem::size_of::<SmcData>(),
            (&mut output as *mut SmcData).cast(),
            &mut size,
        )
    };
    (status == 0 && output.result == 0).then_some(output)
}

fn bytes(connection: IoObject, key: SmcKey) -> Option<[u8; 32]> {
    let input = SmcData { key: key.key, info: key.info, command: SMC_READ_BYTES, ..SmcData::default() };
    call(connection, &input).map(|out| out.bytes)
}

fn celsius(connection: IoObject, key: SmcKey) -> Option<f32> {
    let bytes = bytes(connection, key)?;
    average([decode(key.info, &bytes)?])
}

impl Drop for Smc {
    fn drop(&mut self) {
        unsafe { IOServiceClose(self.connection) };
    }
}

/// A temperature in °C from an SMC value: `flt ` (a little-endian float) or `sp78` (big-endian fixed point).
fn decode(info: SmcKeyInfo, bytes: &[u8; 32]) -> Option<f32> {
    match (info.kind, info.size) {
        (FLT, 4) => Some(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
        (SP78, 2) => Some(f32::from(i16::from_be_bytes([bytes[0], bytes[1]])) / 256.0),
        _ => None,
    }
}

/// The service references belong to `_services`, kept alive alongside them.
struct Hid {
    _client: Cf,
    _services: Cf,
    cpu: Vec<CFTypeRef>,
    gpu: Vec<CFTypeRef>,
}

impl Hid {
    fn open(want_cpu: bool, want_gpu: bool) -> Option<Self> {
        let client = Cf::owned(unsafe { IOHIDEventSystemClientCreate(ptr::null()) })?;
        let (page_key, usage_key) = (Cf::string("PrimaryUsagePage")?, Cf::string("PrimaryUsage")?);
        let (page, usage) = (Cf::int(HID_SENSOR_PAGE)?, Cf::int(HID_TEMPERATURE_USAGE)?);
        let keys = [page_key.0, usage_key.0];
        let values = [page.0, usage.0];
        let matching = Cf::owned(unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                2,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            )
        })?;
        unsafe { IOHIDEventSystemClientSetMatching(client.0, matching.0) };
        let services = Cf::owned(unsafe { IOHIDEventSystemClientCopyServices(client.0) })?;
        let product = Cf::string("Product")?;
        let (mut acc, mut tdie, mut gpu) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..unsafe { CFArrayGetCount(services.0) } {
            let service = unsafe { CFArrayGetValueAtIndex(services.0, i) };
            let Some(name) = Cf::owned(unsafe { IOHIDServiceClientCopyProperty(service, product.0) }) else {
                continue;
            };
            let Some(name) = string(name.0) else { continue };
            if name.contains("ACC MTR Temp") {
                acc.push(service);
            } else if name.contains("tdie") {
                tdie.push(service);
            } else if name.starts_with("GPU MTR Temp") {
                gpu.push(service);
            }
        }
        let cpu = if acc.is_empty() { tdie } else { acc };
        let (cpu, gpu) = (if want_cpu { cpu } else { Vec::new() }, if want_gpu { gpu } else { Vec::new() });
        (!cpu.is_empty() || !gpu.is_empty()).then_some(Self { _client: client, _services: services, cpu, gpu })
    }

    fn read(&self) -> (Option<f32>, Option<f32>) {
        let side = |services: &[CFTypeRef]| average(services.iter().filter_map(|service| hid_celsius(*service)));
        (side(&self.cpu), side(&self.gpu))
    }
}

fn hid_celsius(service: CFTypeRef) -> Option<f32> {
    let event = Cf::owned(unsafe { IOHIDServiceClientCopyEvent(service, HID_EVENT_TEMPERATURE, 0, 0) })?;
    Some(unsafe { IOHIDEventGetFloatValue(event.0, HID_TEMPERATURE_FIELD) } as f32)
}

fn string(value: CFTypeRef) -> Option<String> {
    if unsafe { CFGetTypeID(value) != CFStringGetTypeID() } {
        return None;
    }
    let mut buf = [0 as c_char; 128];
    let ok = unsafe { CFStringGetCString(value, buf.as_mut_ptr(), buf.len() as CFIndex, K_CF_STRING_ENCODING_UTF8) };
    (ok != 0).then(|| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smc_values_decode() {
        let mut bytes = [0u8; 32];
        bytes[..4].copy_from_slice(&61.5f32.to_le_bytes());
        assert_eq!(decode(SmcKeyInfo { size: 4, kind: FLT, attributes: 0 }, &bytes), Some(61.5));
        bytes[..2].copy_from_slice(&[0x3c, 0x80]);
        assert_eq!(decode(SmcKeyInfo { size: 2, kind: SP78, attributes: 0 }, &bytes), Some(60.5));
        assert_eq!(decode(SmcKeyInfo { size: 1, kind: FLT, attributes: 0 }, &bytes), None);
    }

    #[test]
    fn pressure_levels() {
        assert_eq!(level(0), Pressure::Nominal);
        assert_eq!(level(1), Pressure::Moderate);
        assert_eq!(level(2), Pressure::Heavy);
        assert_eq!(level(3), Pressure::Critical);
        assert_eq!(level(4), Pressure::Critical);
    }
}
