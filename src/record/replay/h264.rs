//! Validate access units and translate Annex B output to the MP4 sample format.

pub(super) const MAX_SAMPLE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Format {
    pub size: [u16; 2],
    pub avcc: Vec<u8>,
}

impl Format {
    pub fn from_parameter_sets(size: [u16; 2], sps: &[u8], pps: &[u8]) -> Result<Self, &'static str> {
        if sps.len() < 4 || sps[0] & 31 != 7 || pps.first().is_none_or(|header| header & 31 != 8) {
            return Err("Replay encoder returned invalid H.264 parameter sets");
        }
        let mut avcc = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
        for (count, nal) in [(None, sps), (Some(1), pps)] {
            avcc.extend(count);
            let len = u16::try_from(nal.len()).map_err(|_| "Replay encoder parameter set is too large")?;
            avcc.extend(len.to_be_bytes());
            avcc.extend(nal);
        }
        Ok(Self { size, avcc })
    }
}

pub(super) struct Unit {
    pub bytes: Vec<u8>,
    pub idr: bool,
    #[cfg(any(windows, test))]
    pub sps: Option<Vec<u8>>,
    #[cfg(any(windows, test))]
    pub pps: Option<Vec<u8>>,
}

impl Unit {
    pub fn avcc(mut bytes: Vec<u8>) -> Result<Self, &'static str> {
        const INVALID: &str = "Replay encoder returned an invalid H.264 access unit";
        if bytes.is_empty() || bytes.len() > MAX_SAMPLE {
            return Err(INVALID);
        }
        let (mut read, mut written) = (0, 0);
        let mut idr = false;
        let mut picture = false;
        #[cfg(any(windows, test))]
        let (mut sps, mut pps) = (None, None);
        while read < bytes.len() {
            let tail = &bytes[read..];
            let prefix: [u8; 4] = tail.get(..4).ok_or(INVALID)?.try_into().map_err(|_| INVALID)?;
            let len = u32::from_be_bytes(prefix) as usize;
            let nal = tail.get(4..4 + len).ok_or(INVALID)?;
            let header = *nal.first().ok_or(INVALID)?;
            if header & 0x80 != 0 {
                return Err(INVALID);
            }
            let kind = header & 31;
            match kind {
                1..=4 => picture = true,
                5 => {
                    picture = true;
                    idr = true;
                }
                #[cfg(any(windows, test))]
                7 => sps = Some(nal.to_vec()),
                #[cfg(any(windows, test))]
                8 => pps = Some(nal.to_vec()),
                _ => {}
            }
            let end = read + 4 + len;
            // avc1 carries parameter sets in avcC. Keep the sample's video and supplemental NALs.
            if !matches!(kind, 7 | 8) {
                if read != written {
                    bytes.copy_within(read..end, written);
                }
                written += end - read;
            }
            read = end;
        }
        bytes.truncate(written);
        if !picture {
            return Err(INVALID);
        }
        Ok(Self {
            bytes,
            idr,
            #[cfg(any(windows, test))]
            sps,
            #[cfg(any(windows, test))]
            pps,
        })
    }

    #[cfg(any(windows, test))]
    pub fn annex_b(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_SAMPLE {
            return Err("Replay encoder returned an oversized H.264 access unit");
        }
        // An AVCC length of 256 to 511 contains a three-byte start-code pattern.
        if bytes.first_chunk::<4>().is_some_and(|length| {
            let length = u32::from_be_bytes(*length) as usize;
            length > 1 && length <= bytes.len() - 4
        }) && let Ok(unit) = Self::avcc(bytes.to_vec())
        {
            return Ok(unit);
        }
        let Some((first, prefix)) = start_code(bytes) else {
            return Self::avcc(bytes.to_vec());
        };
        if bytes[..first].iter().any(|&b| b != 0) {
            return Self::avcc(bytes.to_vec());
        }
        let mut tail = &bytes[first + prefix..];
        let mut avcc = Vec::with_capacity(bytes.len());
        while !tail.is_empty() {
            let next = start_code(tail);
            let end = next.map_or(tail.len(), |(index, _)| index);
            let nal = trim_zeroes(&tail[..end]);
            avcc.extend((nal.len() as u32).to_be_bytes());
            avcc.extend(nal);
            let Some((index, prefix)) = next else { break };
            tail = &tail[index + prefix..];
        }
        Self::avcc(avcc)
    }
}

#[cfg(any(windows, test))]
pub(super) fn start_code(bytes: &[u8]) -> Option<(usize, usize)> {
    let i = bytes.windows(3).position(|window| window == [0, 0, 1])?;
    Some(if i > 0 && bytes[i - 1] == 0 { (i - 1, 4) } else { (i, 3) })
}

#[cfg(any(windows, test))]
pub(super) fn trim_zeroes(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.iter().rposition(|byte| *byte != 0).map_or(0, |end| end + 1)]
}
