use crate::{
    battery::{Battery, Charge, Limits, Thresholds},
    fan::{Reading, Speed, Tables},
    model::{Attributes, Command, Device, Frame, Reply, Session, Thermal},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process,
    time::Instant,
};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::DynamicType,
};

const SERVICE: &str = "org.dellcontrol.Fans";
const PROFILE: &str = "/sys/firmware/acpi/platform_profile";

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().into()
}

fn number(path: impl AsRef<Path>) -> Option<f64> {
    read(path).parse().ok().filter(|v: &f64| v.is_finite())
}

fn entries(dir: &str) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    paths.sort();
    paths
}

fn battery(path: &Path) -> Battery {
    let volts = number(path.join("voltage_now")).map(|v| v / 1e6);
    let energy = |field: &str| {
        number(path.join(format!("energy_{field}")))
            .map(|energy| energy / 1e6)
            .or_else(|| {
                Some(
                    number(path.join(format!("charge_{field}")))?
                        * number(path.join("voltage_min_design"))?
                        / 1e12,
                )
            })
            .filter(|value| *value > 0.0 || (*value == 0.0 && field == "now"))
    };
    let discharging = read(path.join("status")) == "Discharging";
    let watts = number(path.join("power_now"))
        .filter(|w| *w != 0.0)
        .or_else(|| Some(volts? * number(path.join("current_now"))?))
        .map(|w| {
            w.abs() / 1e6
                * match discharging {
                    true => -1.0,
                    false => 1.0,
                }
        });
    Battery {
        pack_id: read(path.join("serial_number")),
        discharging,
        volts,
        watts,
        percent: number(path.join("capacity")).filter(|v| (0.0..=100.0).contains(v)),
        cycles: read(path.join("cycle_count"))
            .parse()
            .ok()
            .filter(|&v| v < i32::MAX as u32),
        full_wh: energy("full"),
        design_wh: energy("full_design"),
        now_wh: energy("now"),
    }
}

fn power(frame: &mut Frame) {
    frame.battery = None;
    frame.ac = None;
    for path in entries("/sys/class/power_supply") {
        if read(path.join("scope")) == "Device" {
            continue;
        }
        match read(path.join("type")).as_str() {
            "Battery" if frame.battery.is_none() && read(path.join("present")) != "0" => {
                frame.battery = Some(battery(&path))
            }
            "Mains" | "USB" | "USB_C" | "USB_PD" => match read(path.join("online")).as_str() {
                "1" => frame.ac = Some(true),
                "0" if frame.ac.is_none() => frame.ac = Some(false),
                _ => {}
            },
            _ => {}
        }
    }
}

fn device() -> Device {
    let cpu = read("/proc/cpuinfo")
        .lines()
        .find_map(|s| {
            s.strip_prefix("model name")?
                .split_once(':')
                .map(|(_, model)| model.trim().to_string())
        })
        .unwrap_or_default();
    let memory = read("/proc/meminfo").lines().find_map(|s| {
        s.strip_prefix("MemTotal:")?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    });
    let mut device = Device {
        processor: cpu,
        memory_gib: memory.map(|kb| kb as f64 / 1048576.0),
        maker: read("/sys/class/dmi/id/sys_vendor"),
        board: read("/sys/class/dmi/id/board_name"),
        sku: read("/sys/class/dmi/id/product_sku"),
        ..Default::default()
    };
    for dir in entries("/sys/class/drm") {
        let card = dir.file_name().unwrap().to_string_lossy();
        if !card.starts_with("card") {
            continue;
        }
        if card.contains('-') {
            if read(dir.join("status")) == "connected" {
                device.displays.push(card.into_owned());
            }
            continue;
        }
        let vendor = read(dir.join("device/vendor"));
        let vendor = match vendor.as_str() {
            "0x8086" => "Intel",
            "0x1002" => "AMD",
            "0x10de" => "NVIDIA",
            v => v,
        };
        let id = read(dir.join("device/device"));
        if !vendor.is_empty() {
            device.graphics.push(format!("{vendor} {id} · {card}"));
        }
    }
    device
}

fn sensors(frame: &mut Frame) {
    frame.temps.clear();
    frame.fans.clear();
    frame.cpu_w = None;
    frame.gpu_w = None;
    frame.rails = [None; 3];
    frame.gpu_c = None;
    let mut cpu = None;
    let mut paths: Vec<_> = entries("/sys/class/hwmon")
        .into_iter()
        .map(|p| (read(p.join("name")), p))
        .collect();
    paths.sort_by_key(|(driver, _)| driver == "dell_ddv");
    for (driver, path) in paths {
        let temperature = |i| {
            number(path.join(format!("temp{i}_input")))
                .map(|t| t / 1000.0)
                .filter(|t| (1.0..=127.0).contains(t))
        };
        let watts = || {
            number(path.join("power1_average"))
                .or_else(|| number(path.join("power1_input")))
                .map(|p| p / 1e6)
        };
        match driver.as_str() {
            "dell_smm" | "dell_ddv" => {
                for i in 1..=10 {
                    if let Some(t) = temperature(i) {
                        frame.temps.entry(i).or_insert(t.round() as u8);
                        if read(path.join(format!("temp{i}_label"))) == "Video" {
                            frame.gpu_c = Some(t);
                        }
                    }
                }
                for i in 1..=16 {
                    let rpm = read(path.join(format!("fan{i}_input"))).parse::<u16>().ok();
                    if rpm.is_some() {
                        frame.fans.entry(i).or_insert(Reading {
                            rpm,
                            ..Default::default()
                        });
                    }
                }
            }
            "coretemp" | "k10temp" | "zenpower" => {
                cpu = temperature(1);
                frame.cpu_w = watts();
            }
            "nvidia" | "amdgpu" | "nouveau" | "xe" => {
                frame.gpu_c = temperature(1).or(frame.gpu_c);
                frame.gpu_w = watts().or(frame.gpu_w);
            }
            _ => {}
        }
    }
    if let Some(t) = cpu {
        frame.temps.entry(1).or_insert(t.round() as u8);
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Fan {
    level: Option<u8>,
    rpm: Option<u16>,
    target_level: Option<u8>,
    target_rpm: Option<u16>,
    limited: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct State {
    version: u8,
    active: bool,
    error: bool,
    full: bool,
    restore_failed: bool,
    remaining_s: Option<f64>,
    message: String,
    tables: Tables,
    fans: BTreeMap<u8, Fan>,
    passive: BTreeMap<u8, Fan>,
    #[serde(rename = "temperatures_C")]
    temperatures: BTreeMap<String, u8>,
    #[serde(rename = "power_W")]
    power: BTreeMap<String, f64>,
    #[serde(rename = "adapter_W")]
    adapter: Option<u16>,
}

impl State {
    fn merge(self, frame: &mut Frame) {
        frame.session = Session {
            active: self.active,
            restore_failed: self.restore_failed,
            full: self.full,
            remaining: self.remaining_s.map(|seconds| seconds.ceil() as u32),
            message: match self.error || self.restore_failed {
                true => self.message,
                false => String::new(),
            },
        };
        if !self.tables.is_empty() {
            frame.layout.tables = self.tables;
        }
        if self.active {
            for (name, t) in self.temperatures {
                if let Some(id) = name.strip_prefix("temp").and_then(|id| id.parse().ok()) {
                    frame.temps.insert(id, t);
                }
            }
            if frame.layout.probes.is_empty() {
                frame.layout.probes = frame.temps.keys().copied().collect();
            }
        }
        for (id, fan) in self.passive.into_iter().chain(self.fans) {
            let target = fan
                .target_rpm
                .map(Speed::Rpm)
                .or_else(|| fan.target_level.map(Speed::Level));
            frame.fans.insert(
                id,
                Reading {
                    rpm: fan.rpm,
                    level: fan.level,
                    limited: fan.limited,
                    target,
                },
            );
        }
        frame.adapter_w = self.adapter.filter(|_| frame.ac != Some(false));
        frame.cpu_w = self.power.get("package-0").copied().or(frame.cpu_w);
        frame.rails = ["core", "uncore", "dram"].map(|name| self.power.get(name).copied());
        frame.device.driver = format!("Dell Control D-Bus v{}", self.version);
        if frame.layout.tables.is_empty() {
            frame.unavailable = match Path::new("/dev/dell-fan").exists() {
                true => "检测固件以读取风扇档位和可调转速范围",
                false => "未加载 dell_fan 内核模块。仍可查看系统传感器。",
            }
            .into();
        }
    }
}

#[derive(Deserialize)]
struct Firmware {
    #[serde(rename = "temperatures_C")]
    temperatures: BTreeMap<u8, u8>,
}

#[derive(Deserialize)]
struct BiosResult {
    status: String,
    #[serde(default)]
    items: Attributes,
}

#[derive(Deserialize)]
struct Tag {
    tag: String,
}

pub struct Hardware {
    frame: Frame,
    bus: Option<Proxy<'static>>,
    owned: bool,
    energy: Option<(Instant, f64)>,
    nvidia: bool,
}

impl Hardware {
    pub fn new() -> Self {
        let mut frame = Frame {
            device: device(),
            ..Default::default()
        };
        frame.layout.model = read("/sys/class/dmi/id/product_name");
        frame.layout.bios = read("/sys/class/dmi/id/bios_version");
        let nvidia = Path::new("/proc/driver/nvidia/version").exists();
        Self {
            frame,
            bus: None,
            owned: false,
            energy: None,
            nvidia,
        }
    }

    fn call<R: DeserializeOwned>(
        &self,
        method: &str,
        args: &(impl Serialize + DynamicType),
    ) -> Result<R, String> {
        let proxy = self.bus.as_ref().ok_or("无法连接 Dell Control 系统服务")?;
        let response: String = proxy
            .call(method, args)
            .map_err(|error| format!("{method} · {error}"))?;
        serde_json::from_str(&response).map_err(|error| format!("{method} · {error}"))
    }

    fn profile(&mut self, mode: Thermal) -> Result<(), String> {
        let state: State = self.call("Profile", &(mode.key(),))?;
        state.merge(&mut self.frame);
        self.frame.thermal = Some(mode);
        Ok(())
    }

    fn poll(&mut self) {
        power(&mut self.frame);
        sensors(&mut self.frame);
        self.frame.thermal = Thermal::parse(&read(PROFILE));
        self.frame.modes = read(format!("{PROFILE}_choices"))
            .split_whitespace()
            .filter_map(Thermal::parse)
            .collect();
        if let Some(energy) = number("/sys/class/powercap/intel-rapl:0/energy_uj") {
            let now = Instant::now();
            if let Some((at, previous)) = self.energy.replace((now, energy))
                && energy >= previous
            {
                self.frame.cpu_w = Some((energy - previous) / 1e6 / (now - at).as_secs_f64());
            }
        }
        if self.nvidia
            && (self.frame.gpu_c.is_none() || self.frame.gpu_w.is_none())
            && let Ok(output) = process::Command::new("nvidia-smi")
                .args([
                    "--query-gpu=temperature.gpu,power.draw",
                    "--format=csv,noheader,nounits",
                    "-i",
                    "0",
                ])
                .output()
            && let Some((t, w)) = String::from_utf8_lossy(&output.stdout)
                .trim()
                .split_once(',')
        {
            self.frame.gpu_c = self.frame.gpu_c.or_else(|| t.trim().parse().ok());
            self.frame.gpu_w = self.frame.gpu_w.or_else(|| w.trim().parse().ok());
        }
        let dell = self
            .frame
            .device
            .maker
            .to_ascii_lowercase()
            .starts_with("dell");
        self.frame.device.driver = "Linux hwmon".into();
        if !dell && !Path::new("/dev/dell-fan").exists() {
            self.frame.unavailable = "未检测到受支持的 Dell 设备".into();
            return;
        }
        if self.bus.is_none() {
            self.bus = Connection::system()
                .and_then(|c| Proxy::new_owned(c, SERVICE, "/org/dellcontrol/Fans", SERVICE))
                .ok();
        }
        match self.call::<State>("State", &()) {
            Ok(state) => {
                self.owned &= state.active;
                state.merge(&mut self.frame);
            }
            Err(reason) => {
                self.frame.unavailable = reason.clone();
                self.frame.layout.tables.clear();
                self.frame.layout.probes.clear();
                self.frame.adapter_w = None;
                if !self.frame.idle() {
                    self.frame.session = Session {
                        restore_failed: true,
                        message: reason,
                        ..Default::default()
                    };
                }
                self.bus = None;
            }
        }
    }

    fn charge(&self, change: Option<Charge>) -> Result<Reply, String> {
        if self.bus.is_none() && change.is_none() {
            return Ok(Reply::Charge(None));
        }
        let request = match change {
            None => (-1, -1),
            Some(Charge::Standard) => (0, 0),
            Some(Charge::Express) => (-2, -2),
            Some(Charge::Custom(start, stop)) => (i32::from(start), i32::from(stop)),
        };
        let v: serde_json::Value = self.call("Charge", &request)?;
        match v["status"].as_str() {
            Some("ready" | "saved") => {}
            Some("unsupported") => return Ok(Reply::Charge(None)),
            _ => return Err("充电设置未通过验证，请重新读取".into()),
        }
        let custom = match v["custom"].as_bool() {
            Some(true) => {
                let c: Thresholds = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                if !c.valid() {
                    return Err("固件报告了无效的充电范围".into());
                }
                Some(c)
            }
            _ => None,
        };
        let limits = Limits {
            mode: v["mode"].as_str().unwrap_or_default().into(),
            standard: v["standard"].as_bool() == Some(true),
            express: v["express"].as_bool() == Some(true),
            custom,
        };
        Ok(Reply::Charge(Some(limits)))
    }

    pub fn handle(&mut self, command: Command) -> Result<Reply, String> {
        match command {
            Command::Poll => self.poll(),
            Command::Probe => {
                self.bus = None;
                self.poll();
                let tables: Tables = self.call("Probe", &())?;
                let snapshot: Firmware = self.call("Firmware", &())?;
                let mut layout = self.frame.layout.clone();
                layout.tables = tables;
                layout.probes = snapshot.temperatures.keys().copied().collect();
                if !layout.controllable() {
                    return Err("未读取到完整风扇档位或温度".into());
                }
                self.frame.layout = layout;
                self.poll();
                self.frame.temps.extend(snapshot.temperatures);
            }
            Command::Apply(layout, plan, mode) => {
                if *layout != self.frame.layout
                    || !plan.valid_for(&layout)
                    || self.frame.session.restore_failed
                {
                    return Err("风扇配置与当前固件不匹配".into());
                }
                if let Some(mode) = mode
                    && Some(mode) != self.frame.thermal
                {
                    self.profile(mode)?;
                }
                let action = match self.frame.session.active {
                    true => "Apply",
                    false => "Start",
                };
                let state: State = self.call(action, &(plan.service_json(&layout),))?;
                self.owned = state.active;
                state.merge(&mut self.frame);
            }
            Command::Thermal(mode) => self.profile(mode)?,
            Command::Restore => {
                let action = match self.frame.session.active {
                    true => "Stop",
                    false => "Auto",
                };
                let state: State = self.call(action, &())?;
                self.owned &= state.active;
                state.merge(&mut self.frame);
            }
            Command::Charge(change) => return self.charge(change),
            Command::Attributes(change) => {
                if self.bus.is_none() && change.is_none() {
                    return Ok(Reply::Attributes(Default::default()));
                }
                let args = change
                    .map(|write| (write.key, write.value, write.expected))
                    .unwrap_or_default();
                let result: BiosResult = self.call("DellSettings", &args)?;
                return match result.status.as_str() {
                    "ready" | "saved" | "unsupported" => Ok(Reply::Attributes(result.items)),
                    "stale" => Err("设置已被更改，请重新读取".into()),
                    _ => Err("写入未通过回读验证，请在 BIOS 中检查当前值".into()),
                };
            }
            Command::ServiceTag => {
                let tag: Tag = self.call("ServiceTag", &())?;
                return Ok(Reply::Tag(tag.tag));
            }
            Command::Diagnostics => {
                let report: serde_json::Value = self.call("Diagnostics", &())?;
                return Ok(Reply::Diagnostics(
                    serde_json::to_string_pretty(&report).unwrap(),
                ));
            }
            Command::Exit => {
                if self.owned {
                    let _: State = self.call("Stop", &())?;
                }
            }
        }
        Ok(Reply::Frame(Box::new(self.frame.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_state_keeps_the_desktop_heartbeat_and_fan_units() {
        let mut frame = crate::demo::frame();
        let state: State = serde_json::from_str(
            r#"{"active":true,"version":4,"remaining_s":3.1,
            "fans":{"1":{"level":1,"rpm":2450,"target_rpm":2100,"limited":true}},
            "temperatures_C":{"temp1":67},"adapter_W":130}"#,
        )
        .unwrap();
        state.merge(&mut frame);
        assert_eq!(frame.fans[&1].target, Some(Speed::Rpm(2100)));
        assert_eq!(frame.cpu_c(), Some(67.0));
        assert_eq!(frame.session.remaining, Some(4));
        let plan = crate::fan::Plan::new(&frame.layout, false);
        let data: serde_json::Value =
            serde_json::from_str(&plan.service_json(&frame.layout)).unwrap();
        assert_eq!(data["desktop"], true);
    }
}
