//! Replay's media and lifecycle contracts, with synthetic access units and no capture or clipboard.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::h264::{Format, Unit};
use super::policy::{Pause, Policy, Power, Target};
use super::ring::{Cadence, MAX_HOLD, Push, Ring, STATIC_REFRESH};
use super::{Capture, Display, Gate, OFF, Replay, Shared, mp4};
use crate::poll::lock;

fn format() -> Format {
    Format::from_parameter_sets([1920, 1080], &[0x67, 0x42, 0, 0x28], &[0x68, 1]).unwrap()
}

fn sample(at: u64, idr: bool, size: usize, ring: &mut Ring) {
    let mut bytes = vec![0x55; size];
    bytes[..4].copy_from_slice(&((size - 4) as u32).to_be_bytes());
    bytes[4] = if idr { 0x65 } else { 0x41 };
    let unit = Unit::avcc(bytes).unwrap();
    ring.push(at, unit, idr.then(format)).unwrap();
}

fn second_grid(window: u64, cap: usize, until: u64) -> Ring {
    let mut ring = Ring::with_cap(window, cap);
    for at in (0..=until).step_by(500) {
        sample(at, at % 2_000 == 0, 16, &mut ring);
    }
    ring
}

#[test]
fn replay_stays_idle_until_armed() {
    let mut replay = Replay::new(Arc::new(|| panic!("off replay should not wake the loop")));
    assert!(!replay.armed());
    assert!(replay.display.is_none());
    replay.set_length(300);
    replay.manual(true);
    replay.manual(false);
    replay.maintain();
    assert_eq!(replay.save(Instant::now()).unwrap_err(), OFF);
    assert!(replay.observer.is_none());
    assert!(replay.released(), "no capture worker, encoder or ring");
    let state = lock(&replay.gate.state);
    assert!(state.worker.is_none() && !state.exporting);
    assert_eq!(state.generation, 0);
}

#[test]
fn disarm_releases_buffer_even_while_capture_is_tearing_down() {
    let mut replay = Replay::new(Arc::new(|| {}));
    replay.gate.update(|policy| policy.armed = true);
    replay.display = Some(Display { id: 0, origin: [0, 0], size: [1920, 1080], scale: 1.0 });
    let ring = second_grid(60_000, 100_000, 3_000);
    let clip = ring.clip(3_000).unwrap();
    let payload = Arc::downgrade(&clip.samples.front().unwrap().data);
    drop(clip);
    let shared = Arc::new(Shared {
        gate: replay.gate.clone(),
        generation: 1,
        origin: Instant::now(),
        ring: Mutex::new(ring),
        request: Default::default(),
        ready: Default::default(),
        cancel_export: Default::default(),
    });
    replay.capture = Some(Capture {
        shared: shared.clone(),
        thread: std::thread::spawn(|| {}),
        done: Arc::new(AtomicBool::new(true)),
    });

    replay.disarm();
    assert!(!replay.armed());
    assert!(replay.display.is_none());
    assert!(!shared.live());
    assert!(payload.upgrade().is_none(), "the capture allocation can outlive the encoded history");
    shared.push(3_001, Unit::avcc(vec![0, 0, 0, 1, 0x65]).unwrap(), Some(format())).unwrap();
    assert_eq!(lock(&shared.ring).span(), None);
    replay.maintain();
    assert!(replay.released());
}

#[test]
fn window_trimming_keeps_the_gop_needed_for_a_cut() {
    let ring = second_grid(5_000, 100_000, 14_500);
    assert_eq!(ring.span(), Some((8_000, 14_500)));
    let clip = ring.clip(14_900).unwrap();
    assert_eq!(clip.samples.front().unwrap().at, 8_000);
    assert!(clip.samples.front().unwrap().idr);
    assert_eq!(clip.end, 14_900);
}

#[test]
fn cutoff_is_exact_and_first_picture_is_an_idr() {
    let ring = second_grid(4_000, 100_000, 10_000);
    let clip = ring.clip(10_000).unwrap();
    assert_eq!(clip.samples.front().unwrap().at, 6_000);
    assert!(clip.samples.front().unwrap().idr);
    assert_eq!(clip.samples.back().unwrap().at, 9_500);
    assert_eq!(clip.end, 10_000);
}

#[test]
fn exporting_partial_history_and_after_byte_eviction() {
    let mut ring = Ring::with_cap(300_000, 160);
    for at in (0..=8_500).step_by(500) {
        sample(at, at % 2_000 == 0, 16, &mut ring);
    }
    assert_eq!(ring.span(), Some((4_000, 8_500)));
    let clip = ring.clip(8_700).unwrap();
    assert_eq!(clip.samples.front().unwrap().at, 4_000);
    assert_eq!(clip.end, 8_700);
    assert!(clip.samples.iter().map(|sample| sample.data.bytes.len()).sum::<usize>() <= 160);

    let partial = second_grid(300_000, 100_000, 2_000);
    assert!(partial.clip(1_999).is_none());
    assert!(partial.clip(2_000).is_some());
}

#[test]
fn byte_eviction_does_not_mutate_export_samples() {
    let mut ring = second_grid(5_000, 160, 4_000);
    let clip = ring.clip(4_200).unwrap();
    for at in (4_500..=8_500).step_by(500) {
        sample(at, at % 2_000 == 0, 16, &mut ring);
    }
    assert_eq!(clip.samples.front().unwrap().at, 0);
    assert_eq!(clip.samples.back().unwrap().at, 4_000);
    assert!(ring.span().unwrap().0 > 0);
    let mut file = Vec::new();
    mp4::write(clip, &mut file, || true).unwrap();
    assert!(file.ends_with(&[0x55; 11]));
}

#[test]
fn an_export_that_holds_evicted_samples_cannot_grow_the_ring() {
    let mut ring = second_grid(60_000, 144, 4_000);
    ring.limit_export(8);
    let clip = ring.clip(4_100).unwrap();
    let picture =
        |idr| Unit::avcc(vec![0, 0, 0, 12, if idr { 0x65 } else { 0x41 }, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]).unwrap();
    assert_eq!(ring.push(4_500, picture(false), None).unwrap(), Push::CancelExport);
    assert_eq!(ring.push(5_000, picture(false), None).unwrap(), Push::Skipped);
    drop(clip);
    assert_eq!(ring.push(5_100, picture(true), Some(format())).unwrap(), Push::Stored);
    assert_eq!(ring.span(), Some((5_100, 5_100)));
    for at in (5_600..=7_100).step_by(500) {
        sample(at, false, 16, &mut ring);
    }
    assert!(ring.clip(7_200).is_some());
}

#[test]
fn static_refresh_and_discontinuity_keep_each_hold_bounded() {
    let mut cadence = Cadence::default();
    let mut ring = Ring::new(60_000);
    for at in (0..=60_000).step_by(STATIC_REFRESH as usize) {
        assert_eq!(cadence.next(at, false), Some(true));
        cadence.accepted(at, true).unwrap();
        sample(at, true, 16, &mut ring);
        assert!(cadence.next(at + STATIC_REFRESH - 1, false).is_none());
    }
    let clip = ring.clip(60_500).unwrap();
    assert!(clip.samples.len() > 60);
    assert!(clip.samples.iter().zip(clip.samples.iter().skip(1)).all(|(a, b)| b.at - a.at <= MAX_HOLD));
    assert!(ring.clip(61_501).is_none());
    sample(65_000, true, 16, &mut ring);
    assert_eq!(ring.span(), Some((65_000, 65_000)));
    assert!(ring.clip(65_350).is_none());
}

#[test]
fn timestamp_discontinuity_and_late_output_across_pause() {
    let start = Instant::now();
    let gate = std::sync::Arc::new(Gate { wake: std::sync::Arc::new(|| {}), state: Default::default() });
    gate.update(|policy| policy.armed = true);
    let shared = |generation, origin| Shared {
        gate: gate.clone(),
        generation,
        origin,
        ring: std::sync::Mutex::new(Ring::new(60_000)),
        request: Default::default(),
        ready: Default::default(),
        cancel_export: Default::default(),
    };
    let before = shared(1, start);
    assert_eq!(before.at(start + Duration::from_millis(2_250)), 2_250);
    assert!(before.live());
    gate.update(|p| p.locked = true);
    gate.update(|p| p.locked = false);
    let after = shared(3, start + Duration::from_secs(40));
    assert!(!before.live());
    assert!(after.live());
    assert_eq!(after.at(start + Duration::from_millis(40_200)), 200);
    assert!(crate::poll::lock(&after.ring).clip(200).is_none());
    let mut stale = vec![0, 0, 0, 1, 0x65];
    before.push(2_251, Unit::avcc(std::mem::take(&mut stale)).unwrap(), Some(format())).unwrap();
    assert_eq!(crate::poll::lock(&before.ring).span(), None);
}

#[test]
fn lifecycle_covers_arm_lock_sleep_battery_saver_and_manual_priority() {
    let mut policy = Policy::default();
    assert_eq!(policy.target(), Target::Off);
    policy.armed = true;
    assert_eq!(policy.target(), Target::Capture);
    policy.locked = true;
    assert_eq!(policy.target(), Target::Pause(Pause::Locked));
    policy.locked = false;
    policy.asleep = true;
    assert_eq!(policy.target(), Target::Pause(Pause::Asleep));
    policy.asleep = false;
    let power = |level, plugged, saver, hot| Power { level, plugged, saver, hot };
    for n in [20, 23, 24] {
        policy.power(power(Some(n), false, false, false));
        assert_eq!(policy.target(), Target::Pause(Pause::Battery));
    }
    policy.power(power(Some(25), false, false, false));
    assert_eq!(policy.target(), Target::Capture);
    policy.power(power(Some(90), true, true, false));
    assert_eq!(policy.target(), Target::Pause(Pause::PowerSaver));
    policy.power(power(None, true, false, true));
    assert_eq!(policy.target(), Target::Pause(Pause::Thermal));
    policy.power(power(None, true, false, false));
    policy.manual = true;
    assert_eq!(policy.target(), Target::Pause(Pause::Recording));
    policy.manual = false;
    assert_eq!(policy.target(), Target::Capture);
    policy.armed = false;
    assert_eq!(policy.target(), Target::Off);
}

#[test]
fn idr_is_read_from_the_bitstream_and_annex_b_normalizes() {
    let annex_b = [0, 0, 0, 1, 0x67, 0x42, 0, 0x28, 0, 0, 1, 0x68, 1, 0, 0, 1, 0x65, 0xe0];
    let unit = Unit::annex_b(&annex_b).unwrap();
    assert!(unit.idr);
    assert_eq!(unit.sps.as_deref(), Some(&[0x67, 0x42, 0, 0x28][..]));
    assert_eq!(unit.pps.as_deref(), Some(&[0x68, 1][..]));
    assert_eq!(unit.bytes, [0, 0, 0, 2, 0x65, 0xe0]);
    assert!(!Unit::avcc(vec![0, 0, 0, 1, 0x41]).unwrap().idr);
    assert!(Unit::avcc(vec![0, 0, 0, 2, 0x65]).is_err());
}

#[test]
fn mp4_tables_match_the_samples_and_have_no_edit_list() {
    let ring = second_grid(4_000, 100_000, 10_000);
    let clip = ring.clip(10_250).unwrap();
    let mut file = Vec::new();
    mp4::write(clip, &mut file, || true).unwrap();
    let root = atoms(&file);
    assert_eq!(root.iter().map(|a| a.0).collect::<Vec<_>>(), [*b"ftyp", *b"moov", *b"mdat"]);
    let moov = child(&root, b"moov");
    assert_eq!(word(child(&atoms(moov), b"mvhd"), 16), 4_250);
    let trak = atoms(child(&atoms(moov), b"trak"));
    assert!(!trak.iter().any(|atom| atom.0 == *b"edts"));
    assert_eq!(word(child(&trak, b"tkhd"), 20), 4_250);
    let mdia = atoms(child(&trak, b"mdia"));
    assert_eq!(word(child(&mdia, b"mdhd"), 16), 4_250);
    let minf = atoms(child(&mdia, b"minf"));
    let table = atoms(child(&minf, b"stbl"));
    let avc1 = child(&atoms(&child(&table, b"stsd")[8..]), b"avc1");
    assert_eq!(child(&atoms(&avc1[78..]), b"avcC"), format().avcc);
    assert_eq!(words(child(&table, b"stts")), [0, 2, 8, 500, 1, 250]);
    assert_eq!(words(child(&table, b"stss")), [0, 3, 1, 5, 9]);
    assert_eq!(words(child(&table, b"stsc")), [0, 1, 1, 9, 1]);
    assert_eq!(words(child(&table, b"stsz")), [0, 0, 9, 16, 16, 16, 16, 16, 16, 16, 16, 16]);
    let payload = child(&root, b"mdat");
    let offset = word(child(&table, b"stco"), 8) as usize;
    assert_eq!(offset, file.len() - payload.len());
    assert_eq!(payload.len(), 9 * 16);
    assert_eq!(&payload[..5], &[0, 0, 0, 12, 0x65]);
}

#[test]
fn export_checks_for_cancellation_before_writing_sample_payload() {
    let ring = second_grid(4_000, 100_000, 10_000);
    let clip = ring.clip(10_250).unwrap();
    assert_eq!(mp4::write(clip, Vec::new(), || false).unwrap_err().kind(), std::io::ErrorKind::Interrupted);
}

fn atoms(mut bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let size = word(bytes, 0) as usize;
        assert!((8..=bytes.len()).contains(&size));
        found.push((bytes[4..8].try_into().unwrap(), &bytes[8..size]));
        bytes = &bytes[size..];
    }
    found
}

fn child<'a>(atoms: &[([u8; 4], &'a [u8])], name: &[u8; 4]) -> &'a [u8] {
    atoms.iter().find(|atom| atom.0 == *name).unwrap().1
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().copied().map(u32::from_be_bytes).collect()
}
