use crate::fan::{Layout, Plan, Reading, Speed};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Debug)]
struct Feedback {
    speed: Speed,
    changed: Instant,
    moving: bool,
    misses: u8,
    above: u8,
}

impl Feedback {
    fn check(
        &mut self,
        now: Instant,
        start: Instant,
        sample: &mut Reading,
        low: u16,
    ) -> Result<(), &'static str> {
        let elapsed = now.duration_since(self.changed).as_secs();
        let rpm = sample.rpm.unwrap();
        let level = sample.level.unwrap();
        match self.speed {
            Speed::Level(0) => {
                if elapsed >= 8 && level != 0 && !(level == 1 && rpm <= low) {
                    return Err("固件未保持 0 档");
                }
                Ok(())
            }
            Speed::Level(target) => {
                if now.duration_since(start).as_secs() >= 8 && rpm == 0 {
                    return Err("风扇已停转");
                }
                if elapsed >= 8 && level != target {
                    return Err("实际档位与请求不符");
                }
                Ok(())
            }
            Speed::Rpm(target) => {
                if target > 0 && rpm == 0 && (self.moving || elapsed >= 5) {
                    return Err("风扇转速异常");
                }
                self.moving |= rpm > 0;
                if elapsed < 13 {
                    return Ok(());
                }
                let floor = target < low;
                let tolerance = (target / 20).max(match floor {
                    true => 40,
                    false => 150,
                });
                if floor && rpm > target + tolerance && rpm <= low + (low / 20).max(150) {
                    self.misses = 0;
                    self.above = (self.above + 1).min(3);
                    sample.limited = self.above == 3;
                    return Ok(());
                }
                self.above = 0;
                if rpm.abs_diff(target) <= tolerance {
                    self.misses = 0;
                    return Ok(());
                }
                self.misses += 1;
                if self.misses >= 3 {
                    return Err("连续三次未达到目标转速");
                }
                Ok(())
            }
        }
    }
}

pub struct Guard {
    pub plan: Plan,
    start: Instant,
    deadline: Option<Instant>,
    governed: u8,
    last: BTreeMap<u8, Feedback>,
    changed: bool,
}

fn deadline(now: Instant, seconds: u32) -> Option<Instant> {
    (seconds > 0).then(|| now + Duration::from_secs(seconds.into()))
}

impl Guard {
    pub fn start(now: Instant, plan: Plan) -> Self {
        Self {
            deadline: deadline(now, plan.seconds),
            plan,
            start: now,
            governed: 0,
            last: BTreeMap::new(),
            changed: true,
        }
    }

    pub fn apply(&mut self, now: Instant, plan: Plan) {
        if self.plan.seconds != plan.seconds {
            self.deadline = deadline(now, plan.seconds);
        }
        self.plan = plan;
        self.governed = 0;
        self.changed = true;
    }

    pub fn remaining(&self, now: Instant) -> Option<u32> {
        self.deadline
            .map(|end| end.saturating_duration_since(now).as_secs_f64().ceil() as u32)
    }

    pub fn tick(
        &mut self,
        now: Instant,
        layout: &Layout,
        temps: &BTreeMap<u8, u8>,
        fans: &mut BTreeMap<u8, Reading>,
        reassert: bool,
    ) -> Result<Vec<(u8, Speed)>, String> {
        let peak = layout
            .probes
            .iter()
            .map(|id| {
                temps
                    .get(id)
                    .copied()
                    .filter(|t| (1..=127).contains(t))
                    .ok_or_else(|| format!("温度传感器 {id} 没有有效读数"))
            })
            .try_fold(0, |hottest: u8, value| value.map(|t| hottest.max(t)))?;
        if peak >= 90 && !self.plan.fixed_max(layout) {
            return Err(format!("温度达到 {peak} °C，触发 90 °C 保护"));
        }
        if peak >= self.governed || self.governed - peak >= 3 {
            self.governed = peak;
        }

        let mut writes = Vec::new();
        for (&id, target) in &self.plan.targets {
            let table = &layout.tables[&id];
            let sample = fans
                .get_mut(&id)
                .filter(|fan| {
                    fan.rpm.is_some_and(|rpm| rpm <= 30000)
                        && fan
                            .level
                            .is_some_and(|level| usize::from(level) < table.len())
                })
                .ok_or_else(|| format!("风扇 {id} 读数不完整"))?;
            sample.limited = false;
            let mut speed = target.speed(self.governed, table);
            let previous = self.last.get_mut(&id).filter(|_| !reassert);
            if let Some(previous) = previous {
                if self.plan.curves()
                    && !self.changed
                    && let (Speed::Rpm(old), Speed::Rpm(new)) = (previous.speed, speed)
                    && old > 0
                    && new > 0
                    && new != *table.last().unwrap()
                    && (old.abs_diff(new) < 60
                        || now.duration_since(previous.changed).as_secs() < 3)
                {
                    speed = previous.speed;
                }
                if previous.speed == speed
                    || (matches!(previous.speed, Speed::Rpm(1..)) && sample.rpm == Some(0))
                {
                    previous
                        .check(now, self.start, sample, table[1])
                        .map_err(|e| format!("风扇 {id} · {e}"))?;
                }
                if previous.speed == speed {
                    sample.target = Some(speed);
                    continue;
                }
            }
            self.last.insert(
                id,
                Feedback {
                    speed,
                    changed: now,
                    moving: sample.rpm.unwrap() > 0,
                    misses: 0,
                    above: 0,
                },
            );
            sample.target = Some(speed);
            writes.push((id, speed));
        }
        self.changed = false;
        writes.sort_by_key(|(_, speed)| speed.order());
        Ok(writes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{demo, fan::Target};

    #[test]
    fn only_a_fixed_maximum_bypasses_the_cutoff() {
        let now = Instant::now();
        let mut frame = demo::frame();
        frame.temps.insert(3, 91);
        for curves in [false, true] {
            let mut guard = Guard::start(now, Plan::new(&frame.layout, curves));
            let result = guard.tick(now, &frame.layout, &frame.temps, &mut frame.fans, false);
            assert_eq!(result.is_err(), curves);
        }
        let mut plan = Plan::new(&frame.layout, false);
        plan.targets.insert(1, Target::Fixed(Speed::Rpm(5590)));
        let mut guard = Guard::start(now, plan);
        assert!(
            guard
                .tick(now, &frame.layout, &frame.temps, &mut frame.fans, false)
                .unwrap_err()
                .contains("90 °C")
        );
        frame.temps.remove(&3);
        assert!(
            guard
                .tick(now, &frame.layout, &frame.temps, &mut frame.fans, false)
                .is_err()
        );
    }

    #[test]
    fn edits_keep_the_deadline_and_distinguish_zero_rpm_from_stage_zero() {
        let now = Instant::now();
        let mut frame = demo::frame();
        let mut plan = Plan::new(&frame.layout, false);
        plan.seconds = 30;
        let mut guard = Guard::start(now, plan.clone());
        plan.targets.insert(1, Target::Fixed(Speed::Level(0)));
        plan.targets.insert(2, Target::Fixed(Speed::Rpm(0)));
        let json: serde_json::Value =
            serde_json::from_str(&plan.service_json(&frame.layout)).unwrap();
        assert_eq!(json["level"][0], "1=0");
        assert_eq!(json["rpm"][0], "2=0");
        let later = now + Duration::from_secs(12);
        guard.apply(later, plan.clone());
        assert_eq!(guard.remaining(later), Some(18));
        let changes = guard
            .tick(later, &frame.layout, &frame.temps, &mut frame.fans, false)
            .unwrap();
        assert_eq!(
            changes,
            [
                (3, Speed::Level(3)),
                (2, Speed::Rpm(0)),
                (1, Speed::Level(0))
            ]
        );
        plan.seconds = 0;
        guard.apply(later, plan);
        assert_eq!(guard.remaining(later), None);
    }

    #[test]
    fn curves_hold_while_cooling_and_constrain_dragged_points() {
        let now = Instant::now();
        let mut frame = demo::frame();
        let mut plan = Plan::new(&frame.layout, true);
        if let Target::Curve(map) = plan.targets.get_mut(&1).unwrap() {
            map.move_point(&frame.layout.tables[&1], 6, 30, 0);
            assert_eq!((map.temps[6], map.speeds[6]), (81, 5600));
            map.move_point(&frame.layout.tables[&1], 3, 60, 5600);
        }
        assert!(plan.valid_for(&frame.layout));
        let mut guard = Guard::start(now, plan);
        for (temp, expected) in [(60, 2), (58, 2), (57, 1)] {
            frame.temps.insert(1, temp);
            guard
                .tick(now, &frame.layout, &frame.temps, &mut frame.fans, false)
                .unwrap();
            assert_eq!(frame.fans[&1].target, Some(Speed::Level(expected)));
        }
    }

    #[test]
    fn a_low_firmware_floor_is_local_but_a_stall_stops_control() {
        let now = Instant::now();
        let mut frame = demo::frame();
        let mut plan = Plan::new(&frame.layout, false);
        plan.targets.insert(1, Target::Fixed(Speed::Rpm(110)));
        plan.targets.insert(2, Target::Fixed(Speed::Rpm(3700)));
        plan.targets.insert(3, Target::Fixed(Speed::Rpm(2300)));
        let mut guard = Guard::start(now, plan);
        for (id, rpm) in [(1, 287), (2, 3700), (3, 2300)] {
            frame.fans.get_mut(&id).unwrap().rpm = Some(rpm);
        }
        for second in [0, 13, 14, 15] {
            guard
                .tick(
                    now + Duration::from_secs(second),
                    &frame.layout,
                    &frame.temps,
                    &mut frame.fans,
                    false,
                )
                .unwrap();
        }
        assert!(frame.fans[&1].limited);
        assert!(!frame.fans[&2].limited);
        frame.fans.get_mut(&2).unwrap().rpm = Some(0);
        assert!(
            guard
                .tick(
                    now + Duration::from_secs(16),
                    &frame.layout,
                    &frame.temps,
                    &mut frame.fans,
                    false
                )
                .is_err()
        );
    }
}
