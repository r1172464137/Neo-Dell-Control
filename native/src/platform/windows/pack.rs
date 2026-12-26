use super::{
    power_source,
    sensors::{bytes, devices, query},
};
use crate::battery::Battery;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use std::fs::File;
use windows::core::GUID;
use wmi::WMIConnection;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    instance_name: String,
    power_online: bool,
    charging: bool,
    discharging: bool,
    charge_rate: Option<u32>,
    discharge_rate: Option<u32>,
    remaining_capacity: Option<u32>,
    voltage: Option<u32>,
}

#[derive(Default)]
struct Pack {
    id: String,
    design: Option<u32>,
    full: Option<u32>,
    cycles: Option<u32>,
    relative: bool,
    unique: Option<String>,
}

struct Dynamic {
    ac: bool,
    discharging: bool,
    remaining: Option<u32>,
    watts: Option<f64>,
    volts: Option<f64>,
}

fn positive(value: u32) -> bool {
    (1..0x7fff_ffff).contains(&value)
}

fn ratio(a: u32, b: u32) -> f64 {
    (100.0 * f64::from(a) / f64::from(b)).min(100.0)
}

fn milli(n: u32) -> f64 {
    f64::from(n) / 1000.0
}

impl Pack {
    fn properties(&mut self, wmi: &WMIConnection) {
        let read = |class: &str, key: &str| {
            let mut rows = wmi
                .exec_query(format!("SELECT InstanceName,{key} FROM {class}"))
                .ok()?;
            rows.find_map(|row| {
                let row = row.ok()?;
                let name = String::try_from(row.get_property("InstanceName").ok()?).ok()?;
                if !name.eq_ignore_ascii_case(&self.id) {
                    return None;
                }
                u32::try_from(row.get_property(key).ok()?).ok()
            })
        };
        self.full =
            read("BatteryFullChargedCapacity", "FullChargedCapacity").filter(|&v| positive(v));
        self.design = read("BatteryStaticData", "DesignedCapacity").filter(|&v| positive(v));
        self.cycles = read("BatteryCycleCount", "CycleCount").filter(|&v| positive(v));
        self.relative =
            read("BatteryStaticData", "Capabilities").is_some_and(|n| n & 0x4000_0000 != 0);
    }

    fn native(&mut self, need_status: bool) -> Option<Dynamic> {
        const INFO: u32 = 0x294044;
        let mut packs = devices(GUID::from_u128(0x72631e54_78a4_11d0_bcf7_00aa00b7b32a))
            .into_iter()
            .filter_map(|path| {
                let file = File::open(path).ok()?;
                let tag = u32::from_le_bytes(bytes(&query(&file, 0x294040, &[0], 4)?, 0)?);
                if tag == 0 {
                    return None;
                }
                let info = query(&file, INFO, &[tag, 0, 0], 36)?;
                let flags = u32::from_le_bytes(bytes(&info, 0)?);
                if info.len() != 36 || flags & 0xA000_0000 != 0x8000_0000 {
                    return None;
                }
                Some((file, tag, info, flags))
            });
        let (file, tag, info, flags) = packs.next()?;
        if packs.next().is_some() {
            return None;
        }
        self.relative = flags & 0x4000_0000 != 0;
        let value =
            |offset| Some(u32::from_le_bytes(bytes(&info, offset)?)).filter(|&v| positive(v));
        self.cycles = self.cycles.or_else(|| value(32));
        self.full = self.full.or_else(|| value(16));
        self.design = self.design.or_else(|| value(12));
        self.unique = query(&file, INFO, &[tag, 7, 0], 256)
            .filter(|v| v.len() > 2)
            .map(|v| URL_SAFE_NO_PAD.encode(v));
        if !need_status {
            return None;
        }
        let status = query(&file, 0x29404c, &[tag, 0, 0, 0, 0], 16)?;
        let flags = u32::from_le_bytes(bytes(&status, 0)?);
        let remaining = u32::from_le_bytes(bytes(&status, 4)?);
        let volts = u32::from_le_bytes(bytes(&status, 8)?);
        let flow = i32::from_le_bytes(bytes(&status, 12)?);
        Some(Dynamic {
            ac: flags & 1 != 0,
            discharging: flags & 2 != 0,
            remaining: (remaining < 0x7fff_ffff).then_some(remaining),
            watts: (flow != i32::MIN).then_some(f64::from(flow) / 1000.0),
            volts: (1..1_000_000).contains(&volts).then_some(milli(volts)),
        })
    }

    fn reading(
        &self,
        status: Option<Dynamic>,
        percent: Option<u8>,
    ) -> Option<(Battery, Option<bool>)> {
        if status.is_none() && percent.is_none() && self.full.is_none() {
            return None;
        }
        let remaining = status.as_ref().and_then(|s| s.remaining);
        let percent = remaining
            .zip(self.full)
            .map(|(r, f)| ratio(r, f))
            .or_else(|| percent.map(f64::from));
        let mut battery = Battery {
            pack_id: self.unique.clone().unwrap_or_else(|| self.id.clone()),
            percent,
            cycles: self.cycles,
            volts: status.as_ref().and_then(|s| s.volts),
            discharging: status.as_ref().is_some_and(|s| s.discharging),
            ..Default::default()
        };
        match self.relative {
            true => {
                battery.relative_health = self
                    .full
                    .zip(self.design)
                    .map(|(full, design)| ratio(full, design))
            }
            false => {
                let wh = |value: Option<u32>| value.filter(|&v| v <= 1_000_000).map(milli);
                battery.design_wh = wh(self.design);
                battery.full_wh = wh(self.full);
                battery.now_wh = wh(remaining);
                battery.watts = status
                    .as_ref()
                    .and_then(|s| s.watts)
                    .filter(|value| value.abs() <= 1000.0);
            }
        }
        Some((battery, status.map(|s| s.ac)))
    }
}

pub(super) fn monitor() -> impl FnMut() -> Option<(Battery, Option<bool>)> {
    let wmi = WMIConnection::with_namespace_path(r"ROOT\WMI").ok();
    let mut pack = Pack::default();
    let mut tick = 0u32;
    move || {
        let percent = power_source().1;
        let status = wmi.as_ref().and_then(|bus| {
            bus.raw_query::<Status>("SELECT * FROM BatteryStatus")
                .ok()?
                .into_iter()
                .next()
        });
        let id = status
            .as_ref()
            .map(|s| s.instance_name.as_str())
            .unwrap_or_default();
        let refresh = tick.is_multiple_of(30) || pack.id != id;
        tick = tick.wrapping_add(1);
        if refresh {
            pack = Pack {
                id: id.to_owned(),
                ..Default::default()
            };
            if !id.is_empty()
                && let Some(bus) = &wmi
            {
                pack.properties(bus);
            }
        }
        let live = status.map(|s| {
            let rate = match (s.discharging, s.charging) {
                (true, _) => s.discharge_rate.filter(|&v| positive(v)).map(|v| -milli(v)),
                (_, true) => s.charge_rate.filter(|&v| positive(v)).map(milli),
                _ => Some(0.0),
            };
            Dynamic {
                ac: s.power_online,
                discharging: s.discharging,
                remaining: s.remaining_capacity.filter(|&n| n < 0x7fff_ffff),
                watts: rate,
                volts: s.voltage.filter(|v| (1..1_000_000).contains(v)).map(milli),
            }
        });
        if live.is_none() && percent.is_none() && !refresh && pack.full.is_none() {
            return None;
        }
        let need_status = live
            .as_ref()
            .is_none_or(|s| s.remaining.is_none() || (!pack.relative && s.watts.is_none()));
        let fallback = (refresh || need_status)
            .then(|| pack.native(need_status))
            .flatten();
        pack.reading(fallback.or(live), percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_units_are_ratios_and_never_watt_hours() {
        let pack = Pack {
            design: Some(100),
            full: Some(90),
            relative: true,
            ..Default::default()
        };
        let live = Dynamic {
            ac: false,
            discharging: true,
            remaining: Some(45),
            watts: Some(-10.0),
            volts: None,
        };
        let (reading, _) = pack.reading(Some(live), None).unwrap();
        assert_eq!(reading.health(), Some(90.0));
        assert_eq!(reading.percent, Some(50.0));
        assert!(reading.full_wh.is_none() && reading.watts.is_none() && reading.now_wh.is_none());
    }
}
