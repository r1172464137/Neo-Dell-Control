mod bios;
mod gpu;
mod meter;
mod pack;
mod port;
mod sensors;
pub(super) mod session;

use crate::battery::Battery;
use crate::model::{Command, Frame, Reply, Session};
use bios::Bios;
use port::{Gate, Port};
use sensors::Sensor;
use serde::Deserialize;
use session::{Client, Request};
use std::time::{Duration, Instant};
use windows::Win32::{
    System::{
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::GetPhysicallyInstalledSystemMemory,
    },
    UI::Shell::IsUserAnAdmin,
};
use wmi::WMIConnection;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Computer {
    manufacturer: String,
    model: String,
    total_physical_memory: Option<u64>,
    #[serde(rename = "SystemSKUNumber")]
    sku: Option<String>,
}

fn field(cim: &WMIConnection, class: &str, key: &str) -> String {
    cim.exec_query(format!("SELECT {key} FROM {class}"))
        .ok()
        .and_then(|mut rows| rows.next()?.ok()?.get_property(key).ok())
        .and_then(|value| String::try_from(value).ok())
        .unwrap_or_default()
        .trim()
        .into()
}

fn identity() -> Result<Frame, String> {
    let cim = WMIConnection::new().map_err(|e| e.to_string())?;
    let computer=cim.raw_query::<Computer>("SELECT Manufacturer,Model,TotalPhysicalMemory,SystemSKUNumber FROM Win32_ComputerSystem")
        .map_err(|e|e.to_string())?.into_iter().next().ok_or("无法读取设备型号")?;
    let mut frame = Frame::default();
    frame.layout.model = computer.model.trim().into();
    frame.layout.bios = field(&cim, "Win32_BIOS", "SMBIOSBIOSVersion");
    frame.device.maker = computer.manufacturer.trim().into();
    frame.device.sku = computer.sku.unwrap_or_default().trim().to_ascii_uppercase();
    if matches!(
        frame.device.sku.as_str(),
        "DEFAULT STRING" | "TO BE FILLED BY O.E.M."
    ) {
        frame.device.sku.clear();
    }
    let mut kb = 0;
    frame.device.memory_gib = match unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) } {
        Ok(()) if kb > 0 => Some(kb as f64 / 1048576.0),
        _ => computer
            .total_physical_memory
            .map(|bytes| bytes as f64 / 1073741824.0),
    };
    Ok(frame)
}

fn authorize(frame: &Frame) -> Result<(), String> {
    if !frame.dell() {
        return Err("未检测到 Dell 设备".into());
    }
    if !unsafe { IsUserAnAdmin() }.as_bool() {
        return Err("请以管理员身份运行以访问 Dell 固件".into());
    }
    Ok(())
}

fn power_source() -> (Option<bool>, Option<u8>) {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return (None, None);
    }
    let ac = (status.ACLineStatus <= 1).then_some(status.ACLineStatus == 1);
    let percent = (status.BatteryLifePercent <= 100 && status.BatteryFlag & 128 == 0)
        .then_some(status.BatteryLifePercent);
    (ac, percent)
}

pub struct Hardware {
    frame: Frame,
    port: Option<Port>,
    client: Option<Client>,
    next_poll: Instant,
    next_profile: Instant,
    next_adapter: Instant,
    trace: String,
    battery: Sensor<Option<(Battery, Option<bool>)>>,
    cpu: Sensor<meter::Power>,
    graphics: Option<Sensor<gpu::Sample>>,
    gpu_state: &'static str,
    power_source: &'static str,
}

impl Hardware {
    pub fn new() -> Self {
        let mut frame = identity().unwrap_or_else(|message| Frame {
            unavailable: message,
            ..Default::default()
        });
        let mut graphics = None;
        if let Ok(cim) = WMIConnection::new() {
            frame.device.processor = field(&cim, "Win32_Processor", "Name");
            frame.device.board = field(&cim, "Win32_BaseBoard", "Product");
            graphics = gpu::Graphics::detect(&cim, &mut frame.device.graphics)
                .map(|device| Sensor::start(device.interval(), move || device.monitor()));
        }
        let now = Instant::now();
        Self {
            frame,
            port: None,
            client: None,
            next_poll: now,
            next_profile: now,
            next_adapter: now,
            trace: String::new(),
            battery: Sensor::start(Duration::from_millis(1350), pack::monitor),
            cpu: Sensor::start(Duration::from_millis(950), meter::monitor),
            power_source: "Sampling",
            graphics,
            gpu_state: "Sampling",
        }
    }

    fn sample(&mut self, now: Instant) -> Result<(), String> {
        authorize(&self.frame)?;
        let _gate = Gate::lock()?;
        if self.port.is_none() {
            self.port = Some(Port::open(&self.frame.layout)?);
        }
        let port = self.port.as_ref().unwrap();
        port.sample(&mut self.frame)?;
        self.frame.layout = port.layout.clone();
        self.frame.device.driver = "Dell LegacyDiags · WMI".into();
        self.frame.unavailable.clear();
        if !port.verified() {
            self.frame.layout.tables.clear();
            self.frame.unavailable = "风扇或温度传感器未识别完整".into();
        }
        if now >= self.next_profile {
            self.next_profile = now + Duration::from_secs(30);
            let (current, modes) = Bios::open()
                .and_then(|bios| bios.thermal(None))
                .unwrap_or_default();
            self.frame.thermal = current;
            self.frame.modes = modes;
        }
        if now >= self.next_adapter {
            self.frame.adapter_w = port.adapter();
            let seconds = match (self.frame.ac, self.frame.adapter_w) {
                (Some(true), None) => 2,
                _ => 10,
            };
            self.next_adapter = now + Duration::from_secs(seconds);
        }
        Ok(())
    }

    fn active(&mut self, request: Request) {
        let report = self.client.as_mut().unwrap().exchange(request);
        self.frame.session = report.session;
        self.frame.fans = report.fans;
        self.frame.temps = report.temps;
        self.frame.adapter_w = report.adapter_w;
        self.frame.thermal = report.thermal.or(self.frame.thermal);
        self.trace = report.trace;
        if !self.frame.session.active {
            self.client = None;
            self.next_poll = Instant::now();
            self.next_profile = self.next_poll;
            self.next_adapter = self.next_poll;
        }
    }

    fn poll(&mut self, gpu: bool) {
        let now = Instant::now();
        let (source, _) = power_source();
        let battery = self.battery.read().and_then(Option::as_ref);
        self.frame.battery = battery.map(|(battery, _)| battery.clone());
        let ac = source.or_else(|| battery.and_then(|(_, on_ac)| *on_ac));
        let graphics = self
            .graphics
            .as_mut()
            .filter(|_| gpu)
            .and_then(Sensor::read);
        self.frame.gpu_c = graphics.and_then(|g| g.celsius);
        self.frame.gpu_w = graphics.and_then(|g| g.watts);
        self.gpu_state = graphics.map_or("Idle", |g| g.state);
        let cpu = self.cpu.read();
        self.power_source = cpu.map_or("Sampling", |data| data.source);
        let [pkg, cores, uncore, dram] = cpu.map(|s| s.watts).unwrap_or_default();
        self.frame.cpu_w = pkg;
        self.frame.rails = [cores, uncore, dram];
        if ac != self.frame.ac {
            self.next_adapter = now;
            self.frame.ac = ac;
        }
        if self.client.is_some() {
            self.active(Request::Poll);
            return;
        }
        if now < self.next_poll {
            return;
        }
        self.next_poll = now + Duration::from_millis(1800);
        if let Err(reason) = self.sample(now) {
            self.port = None;
            self.frame.layout.tables.clear();
            self.frame.layout.probes.clear();
            self.frame.temps.clear();
            self.frame.fans.clear();
            self.frame.modes.clear();
            self.frame.thermal = None;
            self.frame.adapter_w = None;
            self.frame.unavailable = reason;
            self.next_poll = now + Duration::from_secs(5);
        }
    }

    fn restore(&mut self) -> Result<(), String> {
        if self.client.is_some() {
            self.active(Request::Stop);
            return Ok(());
        }
        authorize(&self.frame)?;
        let _gate = Gate::lock()?;
        let port = self
            .port
            .as_mut()
            .filter(|p| p.verified())
            .ok_or("无法访问风扇控制接口")?;
        let restored = port.restore();
        self.trace = std::mem::take(&mut port.trace);
        self.frame.session = Session {
            restore_failed: !restored,
            message: match restored {
                true => "BIOS 已接管风扇".into(),
                false => "未能确认 BIOS 接管，已尝试最高档。请重试恢复。".into(),
            },
            ..Default::default()
        };
        self.next_poll = Instant::now();
        Ok(())
    }

    pub fn handle(&mut self, command: Command) -> Result<Reply, String> {
        match command {
            Command::Poll { gpu } => self.poll(gpu),
            Command::Probe => {
                if !self.frame.idle() {
                    return Err("请先恢复 BIOS 控制".into());
                }
                self.port = None;
                self.next_poll = Instant::now();
                self.next_profile = self.next_poll;
                self.poll(false);
                if !self.frame.unavailable.is_empty() {
                    return Err(self.frame.unavailable.clone());
                }
            }
            Command::Apply(layout, plan, mode) => {
                if self.frame.session.restore_failed {
                    return Err("请先恢复 BIOS 控制".into());
                }
                if *layout != self.frame.layout {
                    return Err("风扇配置已变化，请重新检测".into());
                }
                match self.client {
                    Some(_) => self.active(Request::Apply(plan, mode)),
                    None => {
                        authorize(&self.frame)?;
                        self.client = Some(
                            Client::launch().map_err(|e| format!("无法启动风扇保护进程。{e}"))?,
                        );
                        self.active(Request::Start(*layout, plan, mode));
                    }
                }
            }
            Command::Thermal(mode) => {
                if self.frame.session.restore_failed {
                    return Err("请先恢复 BIOS 控制".into());
                }
                match self.client {
                    Some(_) => self.active(Request::Mode(mode)),
                    None => {
                        authorize(&self.frame)?;
                        let _gate = Gate::lock()?;
                        let (current, modes) = Bios::open()
                            .and_then(|bios| bios.thermal(Some(mode)))
                            .map_err(|e| e.to_string())?;
                        self.frame.thermal = current;
                        self.frame.modes = modes;
                    }
                }
            }
            Command::Restore => self.restore()?,
            Command::Charge(request) => {
                if request.is_none() && (!self.frame.idle() || authorize(&self.frame).is_err()) {
                    return Ok(Reply::Charge(None));
                }
                authorize(&self.frame)?;
                if !self.frame.idle() {
                    return Err("请先恢复 BIOS 控制".into());
                }
                let _gate = Gate::lock()?;
                return Bios::open()
                    .and_then(|bios| bios.charge(request))
                    .map(Reply::Charge)
                    .map_err(|e| e.to_string());
            }
            Command::Attributes(change) => {
                if change.is_none() && (!self.frame.idle() || authorize(&self.frame).is_err()) {
                    return Ok(Reply::Attributes(Default::default()));
                }
                authorize(&self.frame)?;
                if !self.frame.idle() {
                    return Err("请先恢复 BIOS 控制".into());
                }
                let _gate = Gate::lock()?;
                return Bios::open()
                    .and_then(|bios| bios.attributes(change))
                    .map(Reply::Attributes)
                    .map_err(|e| e.to_string());
            }
            Command::ServiceTag => {
                if !self.frame.dell() {
                    return Err("没有可用的 Dell 服务标签".into());
                }
                let cim = WMIConnection::new().map_err(|e| e.to_string())?;
                let tag = field(&cim, "Win32_BIOS", "SerialNumber").to_ascii_uppercase();
                if tag.len() != 7 || !tag.bytes().all(|ch| ch.is_ascii_alphanumeric()) {
                    return Err("无法读取服务标签".into());
                }
                return Ok(Reply::Tag(tag));
            }
            Command::Diagnostics => {
                let f = &self.frame;
                return Ok(Reply::Diagnostics(format!(
                    "{} · BIOS {}\n{}\n{}\n{}\nCPU power  {}  {:?}\nGPU  {}  {:?} °C  {:?} W\nFan tables  {:?}\nSensors  {:?}\nFans  {:?}\n{}\n{}",
                    f.title(),
                    f.layout.bios,
                    f.device.driver,
                    f.unavailable,
                    f.control_status(),
                    self.power_source,
                    f.cpu_w,
                    self.gpu_state,
                    f.gpu_c,
                    f.gpu_w,
                    f.layout.tables,
                    f.temps,
                    f.fans,
                    f.session.message,
                    self.trace
                )));
            }
            Command::Exit => {
                if self.client.is_some() {
                    self.active(Request::Stop);
                }
            }
        }
        Ok(Reply::Frame(Box::new(self.frame.clone())))
    }
}
