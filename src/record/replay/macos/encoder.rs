//! Pass ScreenCaptureKit's NV12 buffers directly to the hardware encoder.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2_core_media::{CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetH264ParameterSetAtIndex};
use objc2_core_video::CVPixelBuffer;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use crate::poll::lock;

use super::super::h264::{Format, MAX_SAMPLE, Unit};

type Cf = *const c_void;
type Session = NonNull<c_void>;
type Output = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, u32, *const CMSampleBuffer);

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    fn VTCompressionSessionCreate(
        allocator: Cf,
        width: i32,
        height: i32,
        codec: u32,
        specification: Cf,
        attributes: Cf,
        compressed_allocator: Cf,
        output: Output,
        context: *mut c_void,
        session: *mut Option<Session>,
    ) -> i32;
    fn VTSessionSetProperty(session: Session, key: Cf, value: Cf) -> i32;
    fn VTCompressionSessionPrepareToEncodeFrames(session: Session) -> i32;
    fn VTCompressionSessionEncodeFrame(
        session: Session,
        pixels: &CVPixelBuffer,
        timestamp: CMTime,
        duration: CMTime,
        properties: Cf,
        frame: *mut c_void,
        flags: *mut u32,
    ) -> i32;
    fn VTCompressionSessionCompleteFrames(session: Session, end: CMTime) -> i32;
    fn VTCompressionSessionInvalidate(session: Session);
    static kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: Cf;
    static kVTCompressionPropertyKey_RealTime: Cf;
    static kVTCompressionPropertyKey_ProfileLevel: Cf;
    static kVTProfileLevel_H264_Main_AutoLevel: Cf;
    static kVTCompressionPropertyKey_AllowFrameReordering: Cf;
    static kVTCompressionPropertyKey_AverageBitRate: Cf;
    static kVTCompressionPropertyKey_DataRateLimits: Cf;
    static kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration: Cf;
    static kVTCompressionPropertyKey_ExpectedFrameRate: Cf;
    static kVTEncodeFrameOptionKey_ForceKeyFrame: Cf;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Cf);
}

const H264: u32 = u32::from_be_bytes(*b"avc1");
const HARDWARE: &str = "Replay hardware H.264 encoder is unavailable";

type Encoded = Result<(Unit, Option<Format>), String>;

struct Callback {
    size: [u16; 2],
    result: Mutex<Option<Encoded>>,
}

pub(super) struct Encoder {
    session: Session,
    callback: Box<Callback>,
    force_idr: Retained<NSDictionary<NSString, NSNumber>>,
}

impl Encoder {
    pub fn open(size: [u16; 2]) -> Result<Self, String> {
        let mut callback = Box::new(Callback { size, result: Mutex::default() });
        let specification = flags(unsafe { kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder });
        let mut session = None;
        let status = unsafe {
            VTCompressionSessionCreate(
                ptr::null(),
                i32::from(size[0]),
                i32::from(size[1]),
                H264,
                cf(&*specification),
                ptr::null(),
                ptr::null(),
                output,
                ptr::from_mut(&mut *callback).cast(),
                &mut session,
            )
        };
        check(status, HARDWARE)?;
        let session = session.ok_or(HARDWARE)?;
        let encoder = Self { session, callback, force_idr: flags(unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }) };
        let rate = NSNumber::numberWithInt(3_000_000);
        let fps = NSNumber::numberWithInt(30);
        let interval = NSNumber::numberWithInt(2);
        let yes = NSNumber::numberWithBool(true);
        let no = NSNumber::numberWithBool(false);
        for (key, value) in unsafe {
            [
                (kVTCompressionPropertyKey_RealTime, &*yes),
                (kVTCompressionPropertyKey_AllowFrameReordering, &*no),
                (kVTCompressionPropertyKey_AverageBitRate, &*rate),
                (kVTCompressionPropertyKey_ExpectedFrameRate, &*fps),
                (kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, &*interval),
            ]
        } {
            check(unsafe { VTSessionSetProperty(session, key, cf(value)) }, HARDWARE)?;
        }
        check(
            unsafe {
                VTSessionSetProperty(
                    session,
                    kVTCompressionPropertyKey_ProfileLevel,
                    kVTProfileLevel_H264_Main_AutoLevel,
                )
            },
            HARDWARE,
        )?;
        let limits = NSArray::from_retained_slice(&[NSNumber::numberWithInt(500_000), NSNumber::numberWithInt(1)]);
        // Some hardware only supports the average bitrate target. The ring enforces the hard byte cap.
        let _ = unsafe { VTSessionSetProperty(session, kVTCompressionPropertyKey_DataRateLimits, cf(&*limits)) };
        check(unsafe { VTCompressionSessionPrepareToEncodeFrames(session) }, HARDWARE)?;
        Ok(encoder)
    }

    pub fn encode(&self, pixels: &CVPixelBuffer, at: u64, force: bool) -> Encoded {
        let timestamp = unsafe { CMTime::new(at as i64, 1_000) };
        let properties = if force { cf(&*self.force_idr) } else { ptr::null() };
        unsafe {
            check(
                VTCompressionSessionEncodeFrame(
                    self.session,
                    pixels,
                    timestamp,
                    CMTime::new(1, 30),
                    properties,
                    ptr::null_mut(),
                    ptr::null_mut(),
                ),
                "Replay couldn't encode the screen",
            )?;
            // Keep at most one raw input in flight. A failed/dropped output is a discontinuity.
            check(
                VTCompressionSessionCompleteFrames(self.session, timestamp),
                "Replay couldn't complete an encoded frame",
            )?;
        }
        lock(&self.callback.result).take().ok_or_else(|| "Replay hardware encoder dropped a frame".to_owned())?
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            VTCompressionSessionInvalidate(self.session);
            CFRelease(self.session.as_ptr());
        }
    }
}

fn flags(key: Cf) -> Retained<NSDictionary<NSString, NSNumber>> {
    let key = unsafe { &*key.cast::<NSString>() };
    NSDictionary::from_slices(&[key], &[&*NSNumber::numberWithBool(true)])
}

fn cf<T>(value: &T) -> Cf {
    ptr::from_ref(value).cast()
}

fn check(status: i32, message: &str) -> Result<(), String> {
    if status == 0 { Ok(()) } else { Err(format!("{message} ({status})")) }
}

unsafe extern "C" fn output(context: *mut c_void, _: *mut c_void, status: i32, _: u32, sample: *const CMSampleBuffer) {
    let callback = unsafe { &*context.cast::<Callback>() };
    let result = check(status, "Replay encoder failed").and_then(|()| {
        let sample = unsafe { sample.as_ref() }.ok_or("Replay encoder produced no sample")?;
        access_unit(sample, callback.size)
    });
    *lock(&callback.result) = Some(result);
}

fn access_unit(sample: &CMSampleBuffer, size: [u16; 2]) -> Encoded {
    let data = unsafe { sample.data_buffer() }.ok_or("Replay encoder produced an empty sample")?;
    let length = unsafe { data.data_length() };
    if !(1..=MAX_SAMPLE).contains(&length) {
        return Err("Replay encoder produced a sample over its size limit".into());
    }
    let mut bytes = vec![0; length];
    let destination = NonNull::new(bytes.as_mut_ptr().cast()).expect("nonempty allocation");
    check(unsafe { data.copy_data_bytes(0, length, destination) }, "Couldn't read the replay access unit")?;
    let unit = Unit::avcc(bytes)?;
    let format = unit.idr.then(|| format(sample, size)).transpose()?;
    Ok((unit, format))
}

fn format(sample: &CMSampleBuffer, size: [u16; 2]) -> Result<Format, String> {
    let description = unsafe { sample.format_description() }.ok_or("Replay encoder produced no format")?;
    let parameter_set = |index| {
        let (mut bytes, mut length, mut prefix) = (ptr::null(), 0, 0);
        let status = unsafe {
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                &description,
                index,
                &mut bytes,
                &mut length,
                ptr::null_mut(),
                &mut prefix,
            )
        };
        check(status, "Replay couldn't read the H.264 format")?;
        if bytes.is_null() || prefix != 4 || !(1..=u16::MAX as usize).contains(&length) {
            return Err("Replay encoder returned an unsupported H.264 format".into());
        }
        Ok::<_, String>(unsafe { std::slice::from_raw_parts(bytes, length) })
    };
    Format::from_parameter_sets(size, parameter_set(0)?, parameter_set(1)?).map_err(str::to_owned)
}
