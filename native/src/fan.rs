use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Tables = BTreeMap<u8, Vec<u16>>;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub model: String,
    pub bios: String,
    pub tables: Tables,
    pub probes: Vec<u8>,
}

impl Layout {
    pub fn controllable(&self) -> bool {
        !self.tables.is_empty()
            && self.probes.contains(&1)
            && self.tables.iter().all(|(id, levels)| {
                (1..=16).contains(id)
                    && levels.len() >= 2
                    && levels[1..].iter().all(|speed| (1..=30000).contains(speed))
            })
    }

    pub fn continuous(&self, fan: u8) -> bool {
        let table = &self.tables[&fan];
        table.len() >= 3 && table[1..].windows(2).all(|pair| pair[0] < pair[1])
    }

    pub fn measured(&self, fan: u8) -> bool {
        let table = &self.tables[&fan];
        fan == 1
            && self.model.to_ascii_uppercase().contains("DA16260")
            && self.bios.trim() == "1.13.0"
            && self.continuous(fan)
            && table[1] == 2800
            && table.last() == Some(&3900)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Speed {
    Level(u8),
    Rpm(u16),
}

impl Speed {
    pub fn nominal(self, table: &[u16]) -> u16 {
        match self {
            Self::Level(level) => table[usize::from(level)],
            Self::Rpm(rpm) => rpm,
        }
    }

    pub fn order(self) -> u8 {
        match self {
            Self::Level(0) => 2,
            Self::Level(_) => 0,
            Self::Rpm(_) => 1,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    pub level: Option<u8>,
    pub rpm: Option<u16>,
    pub target: Option<Speed>,
    pub limited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Curve {
    pub continuous: bool,
    pub temps: [u8; 7],
    pub speeds: [u16; 7],
}

fn nearest(table: &[u16], rpm: u16) -> u8 {
    (1..table.len())
        .rev()
        .min_by_key(|&index| table[index].abs_diff(rpm))
        .unwrap() as u8
}

impl Curve {
    pub fn preset(table: &[u16], continuous: bool) -> Self {
        let top = *table.last().unwrap();
        let low = table[1];
        let mut speeds = match continuous {
            true => [30, 36, 46, 62, 83, 95, 100].map(|pct| {
                ((f64::from(top) * f64::from(pct) / 1000.0).round_ties_even() as u16 * 10).min(top)
            }),
            false => [0u32, 0, 20, 45, 100, 100, 100].map(|pct| {
                let desired = low + (u32::from(top.saturating_sub(low)) * pct / 100) as u16;
                table[usize::from(nearest(table, desired))]
            }),
        };
        speeds[6] = top;
        Self {
            continuous,
            temps: [25, 40, 50, 60, 70, 78, 85],
            speeds,
        }
    }

    pub fn move_point(&mut self, table: &[u16], index: usize, temp: i32, speed: i32) {
        let left = match index {
            0 => 20,
            _ => self.temps[index - 1] + 3,
        };
        let right = match index {
            6 => 90,
            _ => self.temps[index + 1] - 3,
        };
        self.temps[index] = temp.clamp(left.into(), right.into()) as u8;
        if index == 6 {
            return;
        }
        let lower = match (index, self.continuous) {
            (0, true) => 0,
            (0, false) => table[1],
            _ => self.speeds[index - 1],
        };
        let speed = speed.clamp(lower.into(), self.speeds[index + 1].into()) as u16;
        self.speeds[index] = match self.continuous {
            true => speed,
            false => table[usize::from(nearest(table, speed))],
        };
    }

    pub fn at(&self, temperature: u8, table: &[u16]) -> Speed {
        let next = self.temps.partition_point(|&t| t <= temperature);
        let previous = next.saturating_sub(1);
        let low = self.speeds[previous];
        if !self.continuous {
            return Speed::Level(nearest(table, low));
        }
        if next == 0 || next == 7 {
            return Speed::Rpm(low);
        }
        let change = f64::from(self.speeds[next] - low)
            * f64::from(temperature - self.temps[previous])
            / f64::from(self.temps[next] - self.temps[previous]);
        Speed::Rpm(low + change.round_ties_even() as u16)
    }

    fn valid(&self, table: &[u16]) -> bool {
        self.temps[0] >= 20
            && self.temps[6] <= 90
            && self
                .temps
                .windows(2)
                .all(|p| p[1].saturating_sub(p[0]) >= 3)
            && self.speeds[6] == *table.last().unwrap()
            && self.speeds.is_sorted()
            && (self.continuous || self.speeds.iter().all(|rpm| table[1..].contains(rpm)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Fixed(Speed),
    Curve(Curve),
}

impl Target {
    pub fn speed(&self, temperature: u8, table: &[u16]) -> Speed {
        match self {
            Self::Fixed(speed) => *speed,
            Self::Curve(curve) => curve.at(temperature, table),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub seconds: u32,
    pub targets: BTreeMap<u8, Target>,
}

impl Plan {
    pub fn new(layout: &Layout, curves: bool) -> Self {
        let targets = layout
            .tables
            .iter()
            .map(|(&id, table)| {
                let target = match curves {
                    true => Target::Curve(Curve::preset(table, layout.measured(id))),
                    false => Target::Fixed(Speed::Level((table.len() - 1) as u8)),
                };
                (id, target)
            })
            .collect();
        Self {
            seconds: match cfg!(target_os = "windows") {
                true => 0,
                false => 30,
            },
            targets,
        }
    }

    pub fn curves(&self) -> bool {
        matches!(self.targets.values().next(), Some(Target::Curve(_)))
    }

    pub fn valid_for(&self, layout: &Layout) -> bool {
        if !layout.controllable() || !layout.tables.keys().eq(self.targets.keys()) {
            return false;
        }
        let min_duration = match self
            .targets
            .values()
            .all(|t| matches!(t, Target::Fixed(Speed::Level(_))))
        {
            true => 10,
            false => 30,
        };
        if self.seconds != 0 && !(min_duration..=3600).contains(&self.seconds) {
            return false;
        }
        self.targets.iter().all(|(&id, target)| {
            let table = &layout.tables[&id];
            match target {
                Target::Fixed(Speed::Level(level)) => {
                    !self.curves()
                        && usize::from(*level) < table.len()
                        && (*level != 0 || table[0] < table[1])
                }
                Target::Fixed(Speed::Rpm(rpm)) => {
                    !self.curves() && layout.continuous(id) && rpm <= table.last().unwrap()
                }
                Target::Curve(curve) => {
                    self.curves()
                        && (!curve.continuous || layout.continuous(id))
                        && curve.valid(table)
                }
            }
        })
    }

    pub fn fixed_max(&self, layout: &Layout) -> bool {
        self.targets.iter().all(|(id, target)| {
            let table = &layout.tables[id];
            match target {
                Target::Fixed(Speed::Level(level)) => usize::from(*level) + 1 == table.len(),
                Target::Fixed(Speed::Rpm(rpm)) => Some(rpm) == table.last(),
                Target::Curve(_) => false,
            }
        })
    }

    pub fn has_stop(&self) -> bool {
        self.targets.values().any(|target| match target {
            Target::Fixed(speed) => matches!(speed, Speed::Rpm(0) | Speed::Level(0)),
            Target::Curve(curve) => curve.speeds[0] == 0,
        })
    }

    #[cfg(any(target_os = "linux", test))]
    pub fn service_json(&self, layout: &Layout) -> String {
        let mut level = Vec::new();
        let mut rpm = Vec::new();
        let mut curve = Vec::new();
        let mut level_curve = Vec::new();
        for (&id, target) in &self.targets {
            match target {
                Target::Fixed(Speed::Level(value)) => level.push(format!("{id}={value}")),
                Target::Fixed(Speed::Rpm(value)) => rpm.push(format!("{id}={value}")),
                Target::Curve(map) => {
                    let pairs = map
                        .temps
                        .iter()
                        .zip(map.speeds)
                        .map(|(temp, rpm)| {
                            let value = match map.continuous {
                                true => rpm,
                                false => u16::from(nearest(&layout.tables[&id], rpm)),
                            };
                            format!("{temp}:{value}")
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    let list = match map.continuous {
                        true => &mut curve,
                        false => &mut level_curve,
                    };
                    list.push(format!("{id}={pairs}"));
                }
            }
        }
        serde_json::json!({
            "seconds": self.seconds, "desktop": true,
            "level": level, "rpm": rpm, "curve": curve, "level_curve": level_curve,
        })
        .to_string()
    }
}
