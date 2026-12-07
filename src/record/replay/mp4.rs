//! Write a fast-start MP4 with one AVC track, decode order equal to presentation order.

use std::io::{self, Write};

use super::ring::{Clip, MAX_HOLD};

const TIMESCALE: u32 = 1_000;
const UNITY: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000];
const FTYP: &[u8] = b"\0\0\0\x20ftypisom\0\0\x02\0isomiso2avc1mp41";

pub(super) fn write(mut clip: Clip, mut file: impl Write, live: impl Fn() -> bool) -> io::Result<()> {
    let index = Index::new(&clip)?;
    let mut moov = Boxes::default();
    moov.atom(b"moov", |b| {
        b.full(b"mvhd", 0, |b| {
            b.words(&[0, 0, TIMESCALE, index.duration, 0x10000, 0x01000000, 0, 0]);
            b.words(&UNITY);
            b.zeroes(24);
            b.word(2);
        });
        b.atom(b"trak", |b| {
            b.full(b"tkhd", 7, |b| {
                b.words(&[0, 0, 1, 0, index.duration, 0, 0, 0, 0]);
                b.words(&UNITY);
                b.words(&clip.format.size.map(|n| u32::from(n) << 16));
            });
            b.atom(b"mdia", |b| {
                b.full(b"mdhd", 0, |b| b.words(&[0, 0, TIMESCALE, index.duration, 0x55c4_0000]));
                b.full(b"hdlr", 0, |b| {
                    b.word(0);
                    b.raw(b"vide");
                    b.zeroes(12);
                    b.raw(b"VideoHandler\0");
                });
                b.atom(b"minf", |b| {
                    b.full(b"vmhd", 1, |b| b.zeroes(8));
                    b.atom(b"dinf", |b| {
                        b.full(b"dref", 0, |b| {
                            b.word(1);
                            b.full(b"url ", 1, |_| {});
                        })
                    });
                    sample_table(b, &clip, &index);
                });
            });
        });
    });
    let offset = length(FTYP.len() + moov.bytes.len() + 8)?;
    let patch = moov.chunk_offset.ok_or_else(invalid)?;
    moov.bytes[patch..patch + 4].copy_from_slice(&offset.to_be_bytes());
    file.write_all(FTYP)?;
    file.write_all(&moov.bytes)?;
    file.write_all(&index.mdat.to_be_bytes())?;
    file.write_all(b"mdat")?;
    while let Some(sample) = clip.samples.pop_front() {
        if !live() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Replay save cancelled"));
        }
        file.write_all(&sample.data.bytes)?;
    }
    file.flush()
}

fn sample_table(b: &mut Boxes, clip: &Clip, index: &Index) {
    b.atom(b"stbl", |b| {
        b.full(b"stsd", 0, |b| {
            b.word(1);
            b.atom(b"avc1", |b| {
                b.zeroes(6);
                b.half(1);
                b.zeroes(16);
                for side in clip.format.size {
                    b.half(side);
                }
                b.words(&[0x0048_0000, 0x0048_0000, 0]);
                b.half(1);
                b.zeroes(32);
                b.half(24);
                b.half(u16::MAX);
                b.atom(b"avcC", |b| b.raw(&clip.format.avcc));
            });
        });
        b.full(b"stts", 0, |b| {
            b.word(index.timing.len() as u32);
            for &(count, delta) in &index.timing {
                b.words(&[count, delta]);
            }
        });
        b.full(b"stss", 0, |b| {
            b.word(clip.samples.iter().filter(|sample| sample.idr).count() as u32);
            for (i, sample) in clip.samples.iter().enumerate() {
                if sample.idr {
                    b.word(i as u32 + 1);
                }
            }
        });
        b.full(b"stsc", 0, |b| b.words(&[1, 1, clip.samples.len() as u32, 1]));
        b.full(b"stsz", 0, |b| {
            b.words(&[0, clip.samples.len() as u32]);
            for sample in &clip.samples {
                b.word(sample.data.bytes.len() as u32);
            }
        });
        b.full(b"stco", 0, |b| {
            b.word(1);
            b.chunk_offset = Some(b.bytes.len());
            b.word(0);
        });
    });
}

struct Index {
    duration: u32,
    mdat: u32,
    timing: Vec<(u32, u32)>,
}

impl Index {
    fn new(clip: &Clip) -> io::Result<Self> {
        let first = clip.samples.front().filter(|sample| sample.idr).ok_or_else(invalid)?;
        let duration = clip.end.checked_sub(first.at).and_then(|n| u32::try_from(n).ok()).ok_or_else(invalid)?;
        let mut mdat = 8;
        let mut timing: Vec<(u32, u32)> = Vec::new();
        let ends = clip.samples.iter().skip(1).map(|sample| sample.at).chain([clip.end]);
        for (sample, end) in clip.samples.iter().zip(ends) {
            let delta = end.checked_sub(sample.at).filter(|n| (1..=MAX_HOLD).contains(n)).ok_or_else(invalid)? as u32;
            if let Some((count, _)) = timing.last_mut().filter(|(_, prior)| delta == *prior) {
                *count += 1;
            } else {
                timing.push((1, delta));
            }
            mdat += sample.data.bytes.len();
        }
        Ok(Self { duration, mdat: length(mdat)?, timing })
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Replay sample timing is invalid")
}

fn length(value: usize) -> io::Result<u32> {
    u32::try_from(value).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Replay MP4 exceeds its size limit"))
}

#[derive(Default)]
struct Boxes {
    bytes: Vec<u8>,
    chunk_offset: Option<usize>,
}

impl Boxes {
    fn atom(&mut self, name: &[u8; 4], body: impl FnOnce(&mut Self)) {
        let start = self.bytes.len();
        self.word(0);
        self.raw(name);
        body(self);
        let size = (self.bytes.len() - start) as u32;
        self.bytes[start..start + 4].copy_from_slice(&size.to_be_bytes());
    }

    fn full(&mut self, name: &[u8; 4], flags: u32, body: impl FnOnce(&mut Self)) {
        self.atom(name, |b| {
            b.word(flags);
            body(b);
        });
    }

    fn word(&mut self, value: u32) {
        self.raw(&value.to_be_bytes());
    }

    fn words(&mut self, values: &[u32]) {
        for &value in values {
            self.word(value);
        }
    }

    fn half(&mut self, value: u16) {
        self.raw(&value.to_be_bytes());
    }

    fn zeroes(&mut self, count: usize) {
        self.bytes.resize(self.bytes.len() + count, 0);
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }
}
