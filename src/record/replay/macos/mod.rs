//! ScreenCaptureKit supplies the latest display frame, including the pointer, on a serial queue.

mod encoder;
mod observer;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, Weak};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, Message, define_class, msg_send};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::kCGColorSpaceITUR_709;
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime};
use objc2_core_video::CVPixelBuffer;
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamFrameInfoStatus,
    SCStreamOutput, SCStreamOutputType,
};

use self::encoder::Encoder;
pub(super) use self::observer::{Observer, safe};
use super::ring::Cadence;
use super::{Shared, dimensions};
use crate::poll::lock;
use crate::record::{Display, macos::stream::display_filter};

const START_TIMEOUT: Duration = Duration::from_secs(4);
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

struct Frame {
    pixels: CFRetained<CVPixelBuffer>,
    at: Instant,
}

// These retained ScreenCaptureKit buffers are read only, and are handed from its serial output queue to one worker.
unsafe impl Send for Frame {}

type Latest = Mutex<Option<Frame>>;

struct Ingress {
    owner: Thread,
    frame: Latest,
    capture: Weak<Shared>,
    closed: AtomicBool,
}

impl Ingress {
    fn fail(&self, message: impl Into<String>) {
        if !self.closed.load(Ordering::Acquire)
            && let Some(capture) = self.capture.upgrade()
        {
            capture.interrupted(message.into());
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "NotchbaseReplayOutput"]
    #[ivars = Arc<Ingress>]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output_sample_buffer(&self, _: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            let ingress = self.ivars();
            if kind != SCStreamOutputType::Screen || ingress.closed.load(Ordering::Acquire) {
                return;
            }
            match frame_status(sample) {
                Some(SCFrameStatus::Started | SCFrameStatus::Complete) => {
                    if let Some(pixels) = unsafe { sample.image_buffer() } {
                        let at = capture_instant(unsafe { sample.presentation_time_stamp() });
                        *lock(&ingress.frame) = Some(Frame { pixels, at });
                        ingress.owner.unpark();
                    }
                }
                Some(SCFrameStatus::Blank | SCFrameStatus::Suspended | SCFrameStatus::Stopped) => {
                    ingress.fail("Replay paused because screen capture was interrupted");
                }
                _ => {}
            }
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, error: &NSError) {
            self.ivars().fail(error.localizedDescription().to_string());
        }
    }
);

fn frame_status(sample: &CMSampleBuffer) -> Option<SCFrameStatus> {
    let array = unsafe { sample.sample_attachments_array(false) }?;
    let array = unsafe { &*CFRetained::as_ptr(&array).as_ptr().cast::<AnyObject>() };
    let dictionary: Option<&AnyObject> = unsafe { msg_send![array, firstObject] };
    let status: Option<&AnyObject> = unsafe { msg_send![dictionary?, objectForKey: SCStreamFrameInfoStatus] };
    Some(SCFrameStatus(unsafe { msg_send![status?, integerValue] }))
}

fn capture_instant(pts: CMTime) -> Instant {
    let now = Instant::now();
    let clock = unsafe { CMClock::host_time_clock() };
    let latency = unsafe { clock.time().seconds() - pts.seconds() };
    if latency.is_finite() && (0.0..=1.0).contains(&latency) { now - Duration::from_secs_f64(latency) } else { now }
}

// SCShareableContent is an immutable snapshot taken by the system.
struct Content(Retained<SCShareableContent>);
unsafe impl Send for Content {}

fn shareable(shared: &Shared) -> Result<Content, String> {
    let (send, receive) = mpsc::sync_channel(1);
    let handler = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        let result = unsafe { content.as_ref() }.map(|content| Content(content.retain())).ok_or_else(|| {
            unsafe { error.as_ref() }
                .map_or_else(|| super::REOPEN.to_owned(), |error| error.localizedDescription().to_string())
        });
        let _ = send.send(result);
    });
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
    wait(shared, receive)
}

fn wait<T>(shared: &Shared, receive: mpsc::Receiver<Result<T, String>>) -> Result<T, String> {
    let until = Instant::now() + START_TIMEOUT;
    while shared.live() && Instant::now() < until {
        match receive.recv_timeout(Duration::from_millis(80)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    Err("Replay couldn't start screen capture. Check Screen Recording access and re-arm".into())
}

struct Capture {
    stream: Retained<SCStream>,
    output: Retained<Output>,
    ingress: Arc<Ingress>,
}

impl Capture {
    fn open(shared: &Arc<Shared>, display: Display, [width, height]: [u16; 2]) -> Result<Self, String> {
        let Content(content) = shareable(shared)?;
        let (_, filter) = display_filter(&content, display.id)?;
        let ingress = Arc::new(Ingress {
            owner: thread::current(),
            frame: Mutex::default(),
            capture: Arc::downgrade(shared),
            closed: AtomicBool::new(false),
        });
        let output: Retained<Output> = unsafe { msg_send![super(Output::alloc().set_ivars(ingress.clone())), init] };
        let config = unsafe { SCStreamConfiguration::new() };
        let stream = unsafe {
            config.setWidth(width as usize);
            config.setHeight(height as usize);
            config.setShowsCursor(true);
            config.setQueueDepth(3);
            config.setMinimumFrameInterval(CMTime::new(1, 30));
            config.setPixelFormat(u32::from_be_bytes(*b"420v"));
            config.setColorSpaceName(kCGColorSpaceITUR_709);
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(ProtocolObject::from_ref(&*output)),
            );
            let queue = DispatchQueue::new("notchbase.replay.capture", None);
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|error| error.localizedDescription().to_string())?;
            stream
        };
        let capture = Self { stream, output, ingress };
        let (send, receive) = mpsc::sync_channel(1);
        let handler = RcBlock::new(move |error: *mut NSError| {
            let result =
                unsafe { error.as_ref() }.map_or(Ok(()), |error| Err(error.localizedDescription().to_string()));
            let _ = send.send(result);
        });
        unsafe { capture.stream.startCaptureWithCompletionHandler(Some(&handler)) };
        wait(shared, receive)?;
        Ok(capture)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.ingress.closed.store(true, Ordering::Release);
        lock(&self.ingress.frame).take();
        let (send, receive) = mpsc::sync_channel(1);
        let done = RcBlock::new(move |_: *mut NSError| {
            let _ = send.send(());
        });
        unsafe {
            let _ = self
                .stream
                .removeStreamOutput_type_error(ProtocolObject::from_ref(&*self.output), SCStreamOutputType::Screen);
            self.stream.stopCaptureWithCompletionHandler(Some(&done));
        }
        let _ = receive.recv_timeout(STOP_TIMEOUT);
    }
}

pub(super) fn run(shared: &Arc<Shared>, display: Display) -> Result<(), String> {
    autoreleasepool(|_| {
        let size = dimensions(display.size, 2);
        let encoder = Encoder::open(size)?;
        let capture = Capture::open(shared, display, size)?;
        let mut cadence = Cadence::default();
        let mut current = None::<Frame>;
        let mut last = Instant::now();
        while shared.live() {
            let fresh = lock(&capture.ingress.frame).take();
            let changed = fresh.is_some();
            if let Some(frame) = fresh {
                current = Some(frame);
            }
            if let Some(frame) = &current {
                let at = shared.at(if changed { frame.at } else { Instant::now() });
                if let Some(force) = cadence.next(at, changed) {
                    let (unit, format) = autoreleasepool(|_| encoder.encode(&frame.pixels, at, force))?;
                    cadence.accepted(at, unit.idr)?;
                    shared.push(at, unit, format)?;
                    last = Instant::now();
                }
            } else if last.elapsed() >= START_TIMEOUT {
                return Err("Replay didn't receive a frame from this display".into());
            }
            shared.service_save();
            let refresh = Duration::from_millis(cadence.refresh_in(shared.at(Instant::now())));
            thread::park_timeout(if current.is_some() { refresh.max(Duration::from_millis(5)) } else { START_TIMEOUT });
        }
        Ok(())
    })
}
