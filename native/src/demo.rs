use crate::{
    battery::{Battery, Charge, Limits, Thresholds},
    fan::{Layout, Reading},
    guard::Guard,
    model::{Attributes, Command, Device, Frame, Point, Reply, Session, Setting, Thermal},
};
use std::time::{Duration, Instant};

pub fn layout() -> Layout {
    Layout {
        model: "Dell Pro Max 16 Plus MB16250".into(),
        bios: "Test".into(),
        tables: [
            (1, vec![0, 4300, 5600]),
            (2, vec![0, 2400, 3700, 5400]),
            (3, vec![0, 2300, 3100, 4100]),
        ]
        .into(),
        probes: vec![1, 3],
    }
}

pub fn point(at: f64) -> Point {
    let progress = ((at + 120.0) / 120.0).clamp(0.0, 1.0);
    let wave = 1.6 * (at / 6.3).sin()
        + 0.5 * (at / 2.4).sin()
        + 0.24 * (at * 2.07).sin()
        + 0.16 * (at * 5.7).sin();
    Point {
        at,
        cpu: Some(44.0 + 18.0 * progress + wave + 1.2 * (at / 13.5).sin()),
        gpu: Some(40.0 + 8.0 * progress + 0.67 * wave),
        cpu_w: Some(13.2 + 1.7 * wave),
        gpu_w: Some(7.8 + 0.9 * wave),
    }
}

pub fn frame() -> Frame {
    Frame {
        layout: layout(),
        device: Device {
            maker: "Dell Inc.".into(),
            processor: "Intel Core Ultra 9".into(),
            memory_gib: Some(64.0),
            graphics: vec!["Intel Graphics".into(), "NVIDIA RTX PRO".into()],
            driver: "模拟设备".into(),
            displays: vec!["内置屏幕 · Intel Graphics".into()],
            ..Default::default()
        },
        fans: [(1, 2840), (2, 2360), (3, 1920)]
            .map(|(id, rpm)| {
                (
                    id,
                    Reading {
                        rpm: Some(rpm),
                        level: Some(1),
                        ..Default::default()
                    },
                )
            })
            .into(),
        temps: [(1, 62), (3, 45)].into(),
        gpu_c: Some(48.0),
        cpu_w: Some(13.2),
        gpu_w: Some(7.8),
        ac: Some(true),
        adapter_w: Some(130),
        battery: Some(Battery {
            pack_id: "demo".into(),
            percent: Some(76.0),
            discharging: false,
            now_wh: Some(54.72),
            full_wh: Some(72.0),
            design_wh: Some(80.0),
            volts: Some(12.03),
            watts: Some(12.5),
            cycles: Some(42),
            relative_health: None,
        }),
        thermal: Some(Thermal::Balanced),
        modes: Thermal::ALL.to_vec(),
        ..Default::default()
    }
}

pub struct Demo {
    pub frame: Frame,
    guard: Option<Guard>,
    limits: Limits,
    attributes: Attributes,
    start: Instant,
}

impl Demo {
    pub fn new() -> Self {
        let attributes = [
            ("light", "Bright", vec!["Off", "Dim", "Bright"]),
            ("fnLock", "Enabled", vec!["Enabled", "Disabled"]),
            ("open", "Disabled", vec!["Enabled", "Disabled"]),
            ("graphics", "Enabled", vec!["Enabled", "Disabled"]),
        ]
        .map(|(key, current, values)| {
            (
                key.into(),
                Setting {
                    current: current.into(),
                    options: values.into_iter().map(String::from).collect(),
                    ..Default::default()
                },
            )
        })
        .into();
        Self {
            start: Instant::now(),
            frame: frame(),
            guard: None,
            attributes,
            limits: Limits {
                mode: "Custom".into(),
                standard: true,
                express: true,
                custom: Some(Thresholds {
                    start: 60,
                    stop: 80,
                    min_start: 50,
                    max_start: 95,
                    min_stop: 55,
                    max_stop: 100,
                }),
            },
        }
    }

    fn restore(&mut self) {
        self.guard = None;
        self.frame.fans = frame().fans;
        self.frame.session = Session::default();
    }

    fn tick(&mut self, now: Instant) {
        let t = now
            .duration_since(self.start)
            .saturating_sub(Duration::from_secs(8))
            .as_secs_f64();
        let sample = point(t);
        self.frame
            .temps
            .insert(1, sample.cpu.unwrap().round() as u8);
        self.frame.gpu_c = sample.gpu;
        self.frame.gpu_w = sample.gpu_w;
        self.frame.cpu_w = sample.cpu_w;
        if let Some(guard) = &mut self.guard {
            if guard.remaining(now) == Some(0) {
                self.restore();
                return;
            }
            let result = guard.tick(
                now,
                &self.frame.layout,
                &self.frame.temps,
                &mut self.frame.fans,
                false,
            );
            match result {
                Ok(writes) => {
                    for (id, speed) in writes {
                        let reading = self.frame.fans.get_mut(&id).unwrap();
                        reading.rpm = Some(speed.nominal(&self.frame.layout.tables[&id]));
                        if let crate::fan::Speed::Level(level) = speed {
                            reading.level = Some(level);
                        }
                    }
                    self.frame.session.active = true;
                    self.frame.session.full = guard.plan.fixed_max(&self.frame.layout);
                    self.frame.session.remaining = guard.remaining(now);
                }
                Err(message) => {
                    self.restore();
                    self.frame.session.message = message;
                }
            }
        }
    }

    pub fn handle(&mut self, request: Command) -> Result<Reply, String> {
        let now = Instant::now();
        match request {
            Command::Poll { .. } | Command::Probe => {}
            Command::Thermal(mode) => self.frame.thermal = Some(mode),
            Command::Apply(layout, plan, mode) => {
                if *layout != self.frame.layout || !plan.valid_for(&layout) {
                    return Err("风扇配置与当前设备不匹配".into());
                }
                if let Some(mode) = mode {
                    self.frame.thermal = Some(mode);
                }
                match &mut self.guard {
                    Some(guard) => guard.apply(now, plan),
                    None => self.guard = Some(Guard::start(now, plan)),
                }
            }
            Command::Restore | Command::Exit => self.restore(),
            Command::Charge(change) => {
                if let Some(target) = change {
                    if !self.limits.supports(target) || !self.frame.idle() {
                        return Err("无法应用充电设置".into());
                    }
                    self.limits.mode = match target {
                        Charge::Standard => "Standard",
                        Charge::Express => "Express",
                        Charge::Custom(start, stop) => {
                            let thresholds = self.limits.custom.as_mut().unwrap();
                            thresholds.start = start;
                            thresholds.stop = stop;
                            "Custom"
                        }
                    }
                    .into();
                }
                return Ok(Reply::Charge(Some(self.limits.clone())));
            }
            Command::Attributes(change) => {
                if let Some(change) = change {
                    let item = self.attributes.get_mut(&change.key).unwrap();
                    if !self.frame.idle()
                        || item.current != change.expected
                        || !item.options.contains(&change.value)
                    {
                        return Err("设备设置已改变，请重新读取".into());
                    }
                    item.current = change.value;
                }
                return Ok(Reply::Attributes(self.attributes.clone()));
            }
            Command::ServiceTag => return Ok(Reply::Tag("ABC1234".into())),
            Command::Diagnostics => {
                return Ok(Reply::Diagnostics(
                    "模拟设备 · 3 组风扇 · 2 个温度探头".into(),
                ));
            }
        }
        self.tick(now);
        Ok(Reply::Frame(Box::new(self.frame.clone())))
    }
}
