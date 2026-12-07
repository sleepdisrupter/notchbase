//! Windows: the hottest ACPI thermal zone stands in for the CPU, and the processor's performance limit says how much
//! it is held back. Both are PDH counters that need no administrator rights. Windows reports no GPU temperature here.

use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::core::{PCWSTR, w};

use super::{Heat, Limit, plausible};

/// Tenths of a kelvin, on Windows 10 and later.
const ZONES_PRECISE: PCWSTR = w!("\\Thermal Zone Information(*)\\High Precision Temperature");
/// Whole kelvins.
const ZONES: PCWSTR = w!("\\Thermal Zone Information(*)\\Temperature");
/// 100 while the processor may run at full speed, lower while power or heat hold it back.
const PERFORMANCE_LIMIT: PCWSTR = w!("\\Processor Information(_Total)\\% Performance Limit");
const PDH_OK: u32 = 0;
const ITEM_SIZE: usize = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
const READ_ATTEMPTS: usize = 2;
const KELVIN: f64 = 273.15;

struct Query(PDH_HQUERY);

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

pub(super) struct Reader {
    query: Query,
    /// The zones counter, and what one of its units is in kelvins.
    zones: Option<(PDH_HCOUNTER, f64)>,
    limit: Option<PDH_HCOUNTER>,
    items: Vec<PDH_FMT_COUNTERVALUE_ITEM_W>,
}

impl Reader {
    pub(super) fn open(_wake: crate::poll::Wake, temperatures: bool) -> Option<Self> {
        Self::open_query(temperatures, true)
    }

    fn open_query(temperatures: bool, speed: bool) -> Option<Self> {
        let mut handle = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) } != PDH_OK {
            return None;
        }
        let query = Query(handle);
        let add = |path: PCWSTR| {
            let mut counter = PDH_HCOUNTER::default();
            (unsafe { PdhAddEnglishCounterW(query.0, path, 0, &mut counter) } == PDH_OK).then_some(counter)
        };
        let zones = temperatures
            .then(|| add(ZONES_PRECISE).map(|c| (c, 0.1)).or_else(|| add(ZONES).map(|c| (c, 1.0))))
            .flatten();
        let limit = speed.then(|| add(PERFORMANCE_LIMIT)).flatten();
        if zones.is_none() && limit.is_none() {
            return None;
        }
        Some(Self { query, zones, limit, items: Vec::new() })
    }

    pub(super) fn event_driven(&self) -> bool {
        false
    }

    pub(super) fn read(&mut self, temperatures: bool) -> Heat {
        if unsafe { PdhCollectQueryData(self.query.0) } != PDH_OK {
            return Heat::default();
        }
        let cpu = temperatures.then(|| self.hottest_zone()).flatten();
        let limit = self.limit.and_then(value).filter(|percent| *percent > 0.0);
        Heat { cpu, gpu: None, limit: limit.map_or(Limit::Unknown, |percent| Limit::Speed((percent / 100.0) as f32)) }
    }

    pub(super) fn for_notice(&mut self, heat: Heat) -> Heat {
        let cpu = if self.zones.is_some() {
            self.hottest_zone()
        } else {
            Self::open_query(true, false).and_then(|mut reader| reader.read(true).cpu)
        };
        Heat { cpu, ..heat }
    }

    fn hottest_zone(&mut self) -> Option<f32> {
        let (counter, unit) = self.zones?;
        let zones = self.items(counter)?;
        zones
            .iter()
            .filter(|item| matches!(item.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA))
            .map(|item| (unsafe { item.FmtValue.Anonymous.doubleValue } * unit - KELVIN) as f32)
            .filter_map(plausible)
            .reduce(f32::max)
    }

    fn items(&mut self, counter: PDH_HCOUNTER) -> Option<&[PDH_FMT_COUNTERVALUE_ITEM_W]> {
        for _ in 0..READ_ATTEMPTS {
            let (mut bytes, mut count) = (0u32, 0u32);
            match unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None) } {
                PDH_OK => return Some(&[]),
                PDH_MORE_DATA => {}
                _ => return None,
            }
            let len = (bytes as usize).div_ceil(ITEM_SIZE).max(1);
            self.items.clear();
            self.items.resize(len, PDH_FMT_COUNTERVALUE_ITEM_W::default());
            let mut bytes = (len * ITEM_SIZE) as u32;
            let buffer = Some(self.items.as_mut_ptr());
            match unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, buffer) } {
                PDH_OK => return Some(&self.items[..(count as usize).min(len)]),
                PDH_MORE_DATA => {}
                _ => return None,
            }
        }
        None
    }
}

fn value(counter: PDH_HCOUNTER) -> Option<f64> {
    let mut out = PDH_FMT_COUNTERVALUE::default();
    if unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut out) } != PDH_OK {
        return None;
    }
    if !matches!(out.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
        return None;
    }
    let value = unsafe { out.Anonymous.doubleValue };
    value.is_finite().then_some(value)
}
