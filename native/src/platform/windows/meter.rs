use super::sensors::{bytes, devices, query};
use serde::Deserialize;
use std::{ffi::OsString, fs::File, mem::size_of};
use windows::{
    Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW,
    },
    core::{GUID, PCWSTR, w},
};
use wmi::WMIConnection;

#[derive(Default)]
pub(super) struct Power {
    pub watts: [Option<f64>; 4],
    pub source: &'static str,
}

fn domain(name: &str) -> Option<usize> {
    let normalized = name
        .to_ascii_lowercase()
        .replace([' ', '_', '-', '.', '\t'], "");
    let cpu = normalized.strip_prefix("rapl").unwrap_or(&normalized);
    let name = cpu
        .strip_prefix("package")
        .or_else(|| cpu.strip_prefix("pkg"))?;
    match name.trim_start_matches(|c: char| c.is_ascii_digit()) {
        "" | "package" | "pkg" => Some(0),
        "pp0" | "cores" => Some(1),
        "pp1" => Some(2),
        "dram" => Some(3),
        _ => None,
    }
}

impl Power {
    fn add(&mut self, index: usize, watts: f64) {
        if (0.0..2000.0).contains(&watts) && (index != 0 || watts > 0.0) {
            *self.watts[index].get_or_insert(0.0) += watts;
        }
    }
}

struct Counters {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

impl Counters {
    fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut meters = Self {
                query,
                counter: PDH_HCOUNTER::default(),
            };
            if PdhAddEnglishCounterW(query, w!(r"\Energy Meter(*)\Power"), 0, &mut meters.counter)
                != 0
            {
                return None;
            }
            PdhCollectQueryData(query);
            Some(meters)
        }
    }

    fn sample(&self, power: &mut Power) {
        let mut size = 0;
        let mut count = 0;
        unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut size,
                    &mut count,
                    None,
                ) != PDH_MORE_DATA
            {
                return;
            }
            let length = (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
            let mut items = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); length];
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(items.as_mut_ptr()),
            ) != 0
            {
                return;
            }
            for row in items.iter().take(count as usize) {
                if row.FmtValue.CStatus <= 1
                    && let Ok(name) = row.szName.to_string()
                    && let Some(index) = domain(&name)
                {
                    power.add(index, row.FmtValue.Anonymous.doubleValue / 1000.0);
                }
            }
        }
    }
}

struct Meter {
    path: OsString,
    channels: Vec<Option<usize>>,
    last: Vec<u8>,
}

fn channels(version: u16, info: &[u8]) -> Option<Vec<Option<usize>>> {
    let word = |at| Some(usize::from(u16::from_le_bytes(bytes(info, at)?)));
    let (count, mut offset) = match version {
        1 => (1, 0),
        2 => (word(66)?, 68),
        _ => return None,
    };
    if count > 128 {
        return None;
    }
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        let unit = u32::from_le_bytes(bytes(info, offset)?);
        let position = match version {
            1 => 70,
            _ => offset + 4,
        };
        let size = word(position)?;
        if size < 2 || !size.is_multiple_of(2) {
            return None;
        }
        offset = position + 2 + size;
        let label = info
            .get(position + 2..offset)?
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        let key = match unit {
            0 => domain(String::from_utf16(&label).ok()?.trim_end_matches('\0')),
            _ => None,
        };
        names.push(key);
    }
    names.iter().any(Option::is_some).then_some(names)
}

fn watts(before: &[u8], after: &[u8]) -> Option<f64> {
    let counter = |data: &[u8], offset| Some(u64::from_le_bytes(bytes(data, offset)?));
    let ticks = counter(after, 8)?.checked_sub(counter(before, 8)?)?;
    if !(1_000_000..=65_000_000).contains(&ticks) {
        return None;
    }
    let energy = counter(after, 0)?.checked_sub(counter(before, 0)?)?;
    // EMI reports picowatt-hours against 100 ns timestamps.
    Some(energy as f64 * 0.036 / ticks as f64)
}

impl Meter {
    fn open(path: OsString) -> Option<Self> {
        let file = File::open(&path).ok()?;
        let version = u16::from_le_bytes(bytes(&query(&file, 0x224000, &[], 2)?, 0)?);
        let length = u32::from_le_bytes(bytes(&query(&file, 0x224004, &[], 4)?, 0)?);
        if !(1..=65536).contains(&length) {
            return None;
        }
        let info = query(&file, 0x224008, &[], length as usize)?;
        Some(Self {
            path,
            channels: channels(version, &info)?,
            last: Vec::new(),
        })
    }

    fn sample(&mut self, power: &mut Power) -> Option<()> {
        let file = File::open(&self.path).ok()?;
        let length = 16 * self.channels.len();
        let next = query(&file, 0x22400c, &[], length)?;
        if next.len() != length {
            return None;
        }
        for ((before, after), key) in self
            .last
            .chunks_exact(16)
            .zip(next.chunks_exact(16))
            .zip(&self.channels)
        {
            if let Some(index) = key
                && let Some(w) = watts(before, after)
            {
                power.add(*index, w);
            }
        }
        self.last = next;
        Some(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Energy {
    name: String,
    power: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Reading {
    name: String,
    value: f64,
    identifier: String,
}

struct Provider {
    name: &'static str,
    bus: WMIConnection,
}

impl Provider {
    fn read(&self) -> Option<Power> {
        let mut power = Power {
            source: self.name,
            ..Default::default()
        };
        if self.name == "Windows WMI" {
            let rows = self
                .bus
                .raw_query::<Energy>(
                    "SELECT Name, Power FROM Win32_PerfFormattedData_PowerMeterCounter_EnergyMeter",
                )
                .ok()?;
            for row in rows {
                if let Some(index) = domain(&row.name) {
                    power.add(index, row.power as f64 / 1000.0);
                }
            }
            return power.watts[0].map(|_| power);
        }
        let rows = self
            .bus
            .raw_query::<Reading>(
                "SELECT Name, Value, Identifier FROM Sensor WHERE SensorType='Power'",
            )
            .ok()?;
        for row in rows {
            let id = row.identifier.to_ascii_lowercase();
            let mut parts = id.split('/');
            if parts.next() != Some("")
                || !matches!(parts.next(), Some("intelcpu" | "amdcpu"))
                || !parts.next().is_some_and(|n| n.parse::<u32>().is_ok())
                || parts.next() != Some("power")
            {
                continue;
            }
            match row.name.as_str() {
                "CPU Package" => power.add(0, row.value),
                "CPU Cores" => power.add(1, row.value),
                _ => {}
            }
        }
        power.watts[0].map(|_| power)
    }
}

pub(super) fn monitor() -> impl FnMut() -> Power {
    let mut counter = None;
    let mut meters = Vec::new();
    let mut fallback: Option<Provider> = None;
    let mut step = 0_u32;
    move || {
        let refresh = step.is_multiple_of(15);
        step = step.wrapping_add(1);
        if refresh && counter.is_none() {
            counter = Counters::open();
        }
        let mut result = Power {
            source: "Windows Energy Meter",
            ..Default::default()
        };
        if let Some(pdh) = &counter {
            pdh.sample(&mut result);
        }
        if result.watts[0].is_some() {
            return result;
        }
        if refresh && meters.is_empty() {
            meters = devices(GUID::from_u128(0x45bd8344_7ed6_49cf_a440_c276c933b053))
                .into_iter()
                .filter_map(Meter::open)
                .collect();
        }
        let mut emi = Power {
            source: "Windows EMI",
            ..Default::default()
        };
        meters.retain_mut(|meter| meter.sample(&mut emi).is_some());
        if emi.watts[0].is_some() {
            for (channel, measured) in emi.watts.iter_mut().zip(result.watts) {
                *channel = measured.or(*channel);
            }
            return emi;
        }
        if let Some(power) = fallback.as_ref().and_then(Provider::read) {
            return power;
        }
        fallback = None;
        if refresh {
            for name in ["Windows WMI", "LibreHardwareMonitor", "OpenHardwareMonitor"] {
                let connection = match name {
                    "Windows WMI" => WMIConnection::new(),
                    _ => WMIConnection::with_namespace_path(&format!(r"ROOT\{name}")),
                };
                if let Ok(bus) = connection {
                    let provider = Provider { name, bus };
                    if let Some(sample) = provider.read() {
                        fallback = Some(provider);
                        return sample;
                    }
                }
            }
        }
        result.source = "Unavailable";
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn emi_channels_keep_their_units_across_counter_resets() {
        let label = "RAPL Package-0 PP0\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut info = vec![0; 72];
        info[66] = 1;
        info.extend((label.len() as u16).to_le_bytes());
        info.extend(label);
        assert_eq!(channels(2, &info), Some(vec![Some(1)]));
        info.pop();
        assert_eq!(channels(2, &info), None);
        let sample = |p: u64, t: u64| [p.to_le_bytes(), t.to_le_bytes()].concat();
        assert_eq!(
            watts(&sample(0, 0), &sample(5_000_000_000, 10_000_000)),
            Some(18.0)
        );
        assert_eq!(watts(&sample(9, 0), &sample(0, 10_000_000)), None);
    }
}
