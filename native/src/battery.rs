use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    pub pack_id: String,
    pub percent: Option<f64>,
    pub discharging: bool,
    pub full_wh: Option<f64>,
    pub design_wh: Option<f64>,
    pub now_wh: Option<f64>,
    pub watts: Option<f64>,
    pub volts: Option<f64>,
    pub cycles: Option<u32>,
    pub relative_health: Option<f64>,
}

impl Battery {
    pub fn health(&self) -> Option<f64> {
        self.relative_health
            .or_else(|| Some((100.0 * self.full_wh? / self.design_wh?).min(100.0)))
    }

    fn discharge(&self) -> Option<(f64, f64)> {
        let wh = self
            .now_wh
            .or_else(|| Some(self.full_wh? * self.percent? * 0.01))?;
        let watts = -self.watts?;
        let valid = self.discharging
            && (0.1..=1000.0).contains(&watts)
            && wh > 0.0
            && wh <= 1000.0
            && self.full_wh.is_none_or(|full| wh <= full * 1.05);
        valid.then_some((wh, watts))
    }
}

pub type History = BTreeMap<NaiveDate, f64>;

#[derive(Default)]
pub struct Monitor {
    rates: VecDeque<(Duration, f64)>,
    pub pack: String,
}

impl Monitor {
    pub fn observe(
        &mut self,
        now: Duration,
        model: &str,
        battery: Option<&Battery>,
        ac: Option<bool>,
    ) -> Option<u32> {
        let pack = battery
            .map(|b| {
                format!(
                    "{model}|{}|{:.2}",
                    URL_SAFE_NO_PAD.encode(Sha256::digest(b.pack_id.as_bytes())),
                    b.design_wh.unwrap_or_default()
                )
            })
            .unwrap_or_default();
        if pack != self.pack {
            self.rates.clear();
            self.pack = pack;
        }
        let (energy, watts) = match battery.and_then(Battery::discharge) {
            Some(pair) if ac != Some(true) => pair,
            _ => {
                self.rates.clear();
                return None;
            }
        };
        if let Some(&(at, _)) = self.rates.back() {
            if now < at || now - at > Duration::from_millis(6500) {
                self.rates.clear();
            }
            if at == now {
                self.rates.pop_back();
            }
        }
        self.rates.push_back((now, watts));
        let cutoff = now.saturating_sub(Duration::from_secs(120));
        while self.rates.get(1).is_some_and(|(at, _)| *at <= cutoff) {
            self.rates.pop_front();
        }
        let span = now - self.rates[0].0.max(cutoff);
        if span < Duration::from_secs(10) {
            return None;
        }
        // Each reading describes the interval up to the next poll.
        let used: f64 = self
            .rates
            .iter()
            .zip(self.rates.iter().skip(1))
            .map(|(&(at, power), &(next, _))| power * (next - at.max(cutoff)).as_secs_f64())
            .sum();
        let minutes = 60.0 * energy * span.as_secs_f64() / used;
        (minutes <= 7.0 * 24.0 * 60.0).then_some(minutes.round().max(1.0) as u32)
    }
}

pub fn record(history: &mut History, today: NaiveDate, full: f64) -> bool {
    if history
        .last_key_value()
        .is_some_and(|(date, _)| *date == today)
    {
        return false;
    }
    history.retain(|day, _| (0..365).contains(&(today - *day).num_days()));
    history.entry(today).or_insert(full);
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub mode: String,
    pub standard: bool,
    pub express: bool,
    pub custom: Option<Thresholds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thresholds {
    pub start: u8,
    pub stop: u8,
    pub min_start: u8,
    pub max_start: u8,
    pub min_stop: u8,
    pub max_stop: u8,
}

impl Thresholds {
    pub fn allowed(self, start: u8, stop: u8) -> bool {
        (self.min_start..=self.max_start).contains(&start)
            && (self.min_stop..=self.max_stop).contains(&stop)
            && stop.saturating_sub(start) >= 5
    }

    pub fn valid(self) -> bool {
        self.min_start >= 50
            && self.max_start <= 95
            && self.min_stop >= 55
            && self.max_stop <= 100
            && self.allowed(self.start, self.stop)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Charge {
    Standard,
    Express,
    Custom(u8, u8),
}

impl Limits {
    pub fn current(&self) -> Option<Charge> {
        match self.mode.as_str() {
            "Custom" => self.custom.map(|c| Charge::Custom(c.start, c.stop)),
            "Standard" => Some(Charge::Standard),
            "Express" | "Fast" | "ExpressCharge" => Some(Charge::Express),
            _ => None,
        }
    }

    pub fn supports(&self, target: Charge) -> bool {
        match target {
            Charge::Standard => self.standard,
            Charge::Express => self.express,
            Charge::Custom(start, stop) => self.custom.is_some_and(|c| c.allowed(start, stop)),
        }
    }

    pub fn presets(&self) -> Vec<(&'static str, Charge)> {
        let travel = match self.standard {
            true => Charge::Standard,
            false => Charge::Custom(90, 100),
        };
        [
            ("日常使用", Charge::Custom(60, 80)),
            ("长期接电", Charge::Custom(50, 60)),
            ("出行", travel),
            ("快速充电", Charge::Express),
        ]
        .into_iter()
        .filter(|&(_, target)| self.supports(target))
        .collect()
    }
}

#[cfg(any(target_os = "windows", test))]
pub fn write_order(before: Thresholds, start: u8, stop: u8) -> Vec<(&'static str, u8)> {
    let mut steps = Vec::new();
    if stop > before.stop {
        steps.push(("stop", stop));
    }
    if start != before.start {
        steps.push(("start", start));
    }
    if stop < before.stop {
        steps.push(("stop", stop));
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_weighted_runtime_expires_on_stale_samples_and_plug_in() {
        let mut monitor = Monitor::default();
        let mut pack = Battery {
            now_wh: Some(30.0),
            discharging: true,
            ..Default::default()
        };
        for (sec, power, expected) in [
            (0, 10.0, None),
            (4, 20.0, None),
            (10, 12.0, Some(113)),
            (17, 12.0, None),
        ] {
            pack.watts = Some(-power);
            assert_eq!(
                monitor.observe(Duration::from_secs(sec), "Dell", Some(&pack), Some(false)),
                expected
            );
        }
        assert_eq!(
            monitor.observe(Duration::from_secs(18), "Dell", Some(&pack), Some(true)),
            None
        );
        assert!(monitor.rates.is_empty());
    }

    #[test]
    fn retain_first_daily_capacity_and_widen_charge_range_before_narrowing() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        let mut history = History::new();
        record(&mut history, day, 72.0);
        record(&mut history, day, 71.5);
        assert_eq!(history[&day], 72.0);
        let bounds = Thresholds {
            start: 60,
            stop: 80,
            min_start: 50,
            max_start: 95,
            min_stop: 55,
            max_stop: 100,
        };
        assert!(!bounds.allowed(80, 84));
        assert_eq!(write_order(bounds, 90, 100), [("stop", 100), ("start", 90)]);
        assert_eq!(write_order(bounds, 50, 60), [("start", 50), ("stop", 60)]);
    }
}
