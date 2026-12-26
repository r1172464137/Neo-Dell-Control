use crate::{
    battery::{Battery, Charge, Limits},
    fan::{Layout, Plan, Reading},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Thermal {
    Balanced,
    Cool,
    Quiet,
    Performance,
}

impl Thermal {
    pub const ALL: [Self; 4] = [Self::Balanced, Self::Cool, Self::Quiet, Self::Performance];

    pub fn name(self) -> &'static str {
        match self {
            Self::Balanced => "均衡",
            Self::Cool => "凉爽",
            Self::Quiet => "静音",
            Self::Performance => "超高性能",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Cool => "cool",
            Self::Quiet => "quiet",
            Self::Performance => "performance",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == value)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub maker: String,
    pub processor: String,
    pub memory_gib: Option<f64>,
    pub graphics: Vec<String>,
    pub board: String,
    pub sku: String,
    pub driver: String,
    pub displays: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub active: bool,
    pub full: bool,
    pub remaining: Option<u32>,
    pub restore_failed: bool,
    pub message: String,
}

impl Session {
    pub fn status(&self) -> String {
        match (self.active, self.remaining) {
            _ if self.restore_failed => "恢复失败".into(),
            (false, _) => "BIOS 自动".into(),
            (true, None) => "手动控制".into(),
            (true, Some(left)) => format!("手动控制  {:02}:{:02}", left / 60, left % 60),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub layout: Layout,
    pub device: Device,
    pub fans: BTreeMap<u8, Reading>,
    pub temps: BTreeMap<u8, u8>,
    pub gpu_c: Option<f64>,
    pub cpu_w: Option<f64>,
    pub rails: [Option<f64>; 3],
    pub gpu_w: Option<f64>,
    pub ac: Option<bool>,
    pub adapter_w: Option<u16>,
    pub battery: Option<Battery>,
    pub thermal: Option<Thermal>,
    pub modes: Vec<Thermal>,
    pub session: Session,
    pub unavailable: String,
}

impl Frame {
    pub fn dell(&self) -> bool {
        self.device.maker.to_ascii_lowercase().starts_with("dell")
    }

    pub fn control_status(&self) -> String {
        if self.idle() && !self.layout.controllable() {
            return "只读".into();
        }
        self.session.status()
    }

    pub fn title(&self) -> String {
        let model = self.layout.model.trim();
        let lower = model.to_ascii_lowercase();
        if lower.contains("mb16250") || lower.contains("pro max plus 16") {
            return "Dell Pro Max 16 Plus".into();
        }
        if lower.contains("da16260") {
            return "Dell XPS 16".into();
        }
        if model.is_empty() {
            return "本机".into();
        }
        if self.dell() && !lower.starts_with("dell") {
            return format!("Dell {model}");
        }
        model.into()
    }

    pub fn cpu_c(&self) -> Option<f64> {
        self.temps.get(&1).copied().map(f64::from)
    }

    pub fn peak(&self) -> Option<u8> {
        self.temps.values().copied().max()
    }

    pub fn idle(&self) -> bool {
        !self.session.active && !self.session.restore_failed
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub current: String,
    pub locked: bool,
    pub options: Vec<String>,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub scale: i32,
}

pub type Attributes = BTreeMap<String, Setting>;

pub const ATTRIBUTES: &[(&str, &str, &str)] = &[
    ("light", "KeyboardIllumination", "键盘背光"),
    ("lightExt", "KeyboardIlluminationExt", "键盘背光扩展"),
    ("timeoutAc", "KbdBacklightTimeoutAc", "接电时背光超时"),
    (
        "timeoutBattery",
        "KbdBacklightTimeoutBatt",
        "电池供电时背光超时",
    ),
    ("fnLock", "FnLock", "Fn 键锁定"),
    ("fnMode", "FnLockMode", "Fn 键锁定模式"),
    ("fnBehavior", "FunctionKeyBehavior", "功能键行为"),
    ("lid", "LidSwitch", "上盖开关"),
    ("open", "PowerOnLidOpen", "开盖开机"),
    ("usb", "UsbPowerShare", "USB 关机供电"),
    ("graphics", "HybridGraphics", "混合显卡"),
    ("switchable", "SwitchableGraphics", "可切换显卡"),
    ("direct", "GraphicSpecMode", "独显直连"),
    ("optimus", "Optimus", "Optimus"),
    ("dock", "DockDisplayThruIntGfx", "扩展坞使用集显"),
    ("pl1", "PL1", "持续功耗上限"),
    ("pl2", "PL2", "短时功耗上限"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingWrite {
    pub key: String,
    pub value: String,
    pub expected: String,
}

#[derive(Clone, Debug)]
pub enum Command {
    Poll { gpu: bool },
    Probe,
    Thermal(Thermal),
    Apply(Box<Layout>, Plan, Option<Thermal>),
    Restore,
    Charge(Option<Charge>),
    Attributes(Option<SettingWrite>),
    ServiceTag,
    Diagnostics,
    Exit,
}

pub enum Reply {
    Frame(Box<Frame>),
    Charge(Option<Limits>),
    Attributes(Attributes),
    Tag(String),
    Diagnostics(String),
    Error(String),
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub at: f64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub cpu_w: Option<f64>,
    pub gpu_w: Option<f64>,
}

impl Point {
    pub fn sample(at: f64, frame: &Frame) -> Self {
        Self {
            at,
            cpu: frame.cpu_c(),
            gpu: frame.gpu_c,
            cpu_w: frame.cpu_w,
            gpu_w: frame.gpu_w,
        }
    }
}
