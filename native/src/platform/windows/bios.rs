use super::port::Method;
use crate::{
    battery::{Charge, Limits, Thresholds, write_order},
    model::{ATTRIBUTES, Attributes, Setting, SettingWrite, Thermal},
};
use serde::Deserialize;
use std::{collections::BTreeMap, thread, time::Duration};
use windows::{
    Win32::System::{
        Ole::SafeArrayCreateVector,
        Variant::{VARIANT, VT_ARRAY, VT_UI1},
    },
    core::w,
};
use wmi::{Variant, WMIConnection, WMIError};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PRIMARY: &str = "PrimaryBattChargeCfg";
const START: &str = "CustomChargeStart";
const STOP: &str = "CustomChargeStop";
const MANAGEMENT: &str = "ThermalManagement";

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Choice {
    attribute_name: String,
    current_value: String,
    possible_value: Option<Vec<String>>,
    read_only: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Integer {
    attribute_name: String,
    current_value: i32,
    lower_bound: i32,
    upper_bound: i32,
    scalar_increment: Option<i32>,
    display_name: Option<String>,
    read_only: Option<bool>,
}

struct Primary {
    limits: Limits,
    token: String,
    express: Option<String>,
}

pub(super) struct Bios(WMIConnection);

fn mode_name(value: Thermal) -> &'static str {
    match value {
        Thermal::Balanced => "Optimized",
        Thermal::Cool => "Cool",
        Thermal::Quiet => "Quiet",
        Thermal::Performance => "UltraPerformance",
    }
}

fn write(api: &Method, key: &str, value: &str) -> Result<()> {
    let result = api.invoke(|args| {
        args.put_property("AttributeName", key)?;
        args.put_property("AttributeValue", value)?;
        args.put_property("SecType", 0u32)?;
        args.put_property("SecHndCount", 0u32)?;
        // WMI expects a typed byte array even with no BIOS password. Empty Variant::Array becomes NULL.
        unsafe {
            let mut handle = VARIANT::default();
            let bytes = SafeArrayCreateVector(VT_UI1, 0, 0);
            if bytes.is_null() {
                return Err(WMIError::ResultEmpty);
            }
            let inner = &mut *handle.Anonymous.Anonymous;
            inner.vt = VT_ARRAY | VT_UI1;
            inner.Anonymous.parray = bytes;
            args.inner.Put(w!("SecHandle"), 0, &handle, 0)?;
        }
        Ok(())
    })?;
    match result.get_property("Status")? {
        Variant::UI4(0) | Variant::I4(0) | Variant::UI2(0) | Variant::UI1(0) => Ok(()),
        status => Err(format!("BIOS 拒绝了 {key}（{status:?}）").into()),
    }
}

impl Bios {
    pub fn open() -> Result<Self> {
        Ok(Self(WMIConnection::with_namespace_path(
            r"ROOT\dcim\sysman\biosattributes",
        )?))
    }

    fn choice(&self, key: &str) -> Result<Choice> {
        self.0
            .raw_query(format!(
                "SELECT * FROM EnumerationAttribute WHERE AttributeName='{key}'"
            ))?
            .into_iter()
            .next()
            .ok_or_else(|| format!("系统没有提供 {key}").into())
    }

    pub fn thermal(&self, request: Option<Thermal>) -> Result<(Option<Thermal>, Vec<Thermal>)> {
        let attr = self.choice(MANAGEMENT)?;
        let mut current = Thermal::ALL
            .into_iter()
            .find(|&m| mode_name(m) == attr.current_value);
        let options = attr.possible_value.unwrap_or_default();
        let modes = Thermal::ALL
            .into_iter()
            .filter(|&m| attr.read_only == Some(false) && options.iter().any(|s| s == mode_name(m)))
            .collect::<Vec<_>>();
        if let Some(next) = request
            && current != Some(next)
        {
            if !modes.contains(&next) {
                return Err("此设备不允许选择该散热模式".into());
            }
            let api = Method::new(&self.0, "BIOSAttributeInterface", "SetAttribute")?;
            write(&api, MANAGEMENT, mode_name(next))?;
            thread::sleep(Duration::from_millis(400));
            if self.choice(MANAGEMENT)?.current_value != mode_name(next) {
                return Err("未能确认散热模式已切换".into());
            }
            current = Some(next);
        }
        Ok((current, modes))
    }

    fn pair<T: serde::de::DeserializeOwned>(
        &self,
        class: &str,
        first: &str,
        second: &str,
    ) -> Result<Vec<T>> {
        // Older BIOS providers accept only one attribute in a WHERE clause.
        let query = format!("SELECT * FROM {class} WHERE AttributeName=");
        if let Ok(rows) = self
            .0
            .raw_query::<T>(format!("{query}'{first}' OR AttributeName='{second}'"))
            && rows.len() == 2
        {
            return Ok(rows);
        }
        let mut rows = self.0.raw_query(format!("{query}'{first}'"))?;
        rows.extend(self.0.raw_query::<T>(format!("{query}'{second}'"))?);
        Ok(rows)
    }

    fn thresholds(&self, active: bool) -> Option<Thresholds> {
        let values = self.pair::<Integer>("IntegerAttribute", START, STOP).ok()?;
        let find = |key: &str| {
            values
                .iter()
                .find(|v| v.attribute_name == key && (!active || v.read_only == Some(false)))
        };
        let a = find(START)?;
        let b = find(STOP)?;
        let min_start = a.lower_bound.max(50);
        let max_stop = b.upper_bound.min(100);
        if min_start > 95 || max_stop < 55 {
            return None;
        }
        let thresholds = Thresholds {
            start: a.current_value.try_into().ok()?,
            stop: b.current_value.try_into().ok()?,
            min_start: min_start as u8,
            max_start: a.upper_bound.min(max_stop - 5).try_into().ok()?,
            min_stop: b.lower_bound.max(min_start + 5).try_into().ok()?,
            max_stop: max_stop as u8,
        };
        thresholds.valid().then_some(thresholds)
    }

    fn primary(&self) -> Result<Primary> {
        let attrs = self.pair::<Choice>("EnumerationAttribute", PRIMARY, "AdvBatteryChargeCfg")?;
        if attrs.iter().any(|a| {
            a.attribute_name == "AdvBatteryChargeCfg" && a.current_value.trim() == "Enabled"
        }) {
            return Err("请先在 BIOS 中关闭高级电池充电模式".into());
        }
        let attr = attrs
            .into_iter()
            .find(|a| a.attribute_name == PRIMARY && a.read_only == Some(false))
            .ok_or("无法更改电池充电模式")?;
        let options = attr.possible_value.unwrap_or_default();
        let token = attr.current_value;
        if !options.contains(&token) {
            return Err("无法识别当前的充电模式".into());
        }
        let express = options
            .iter()
            .find(|value| {
                ["Express", "ExpressCharge", "Express Charge"]
                    .iter()
                    .any(|v| value.eq_ignore_ascii_case(v))
            })
            .cloned();
        let standard = options.iter().any(|v| v == "Standard");
        let custom = options
            .iter()
            .any(|v| v == "Custom")
            .then(|| self.thresholds(token == "Custom"))
            .flatten();
        if custom.is_none() && (token == "Custom" || !standard || express.is_none()) {
            return Err("没有可用的电池充电选项".into());
        }
        let mode = match express.as_ref() == Some(&token) {
            true => "Express".into(),
            false => token.clone(),
        };
        Ok(Primary {
            limits: Limits {
                mode,
                express: express.is_some(),
                standard,
                custom,
            },
            token,
            express,
        })
    }

    fn charge_write(&self, api: &Method, key: &str, value: &str) -> Result<Primary> {
        write(api, key, value)?;
        for delay in [0, 300] {
            thread::sleep(Duration::from_millis(delay));
            if let Ok(status) = self.primary() {
                let committed = match key {
                    START => status
                        .limits
                        .custom
                        .is_some_and(|c| c.start.to_string() == value),
                    STOP => status
                        .limits
                        .custom
                        .is_some_and(|c| c.stop.to_string() == value),
                    _ => status.token == value,
                };
                if committed {
                    return Ok(status);
                }
            }
        }
        Err(format!("未能确认充电设置 {key}").into())
    }

    fn set_charge(
        &self,
        api: &Method,
        mut status: Primary,
        token: &str,
        levels: Option<(u8, u8)>,
    ) -> Result<Limits> {
        if let Some((start, stop)) = levels
            && (token == "Custom"
                || status
                    .limits
                    .custom
                    .is_some_and(|c| (c.start, c.stop) != (start, stop)))
        {
            if status.token != "Custom" {
                status = self.charge_write(api, PRIMARY, "Custom")?;
            }
            let previous = status
                .limits
                .custom
                .filter(|c| c.allowed(start, stop))
                .ok_or("充电阈值已超出 BIOS 允许的范围")?;
            for (step, value) in write_order(previous, start, stop) {
                let key = match step {
                    "start" => START,
                    _ => STOP,
                };
                status = self.charge_write(api, key, &value.to_string())?;
            }
            if !status
                .limits
                .custom
                .is_some_and(|c| (c.start, c.stop) == (start, stop))
            {
                return Err("BIOS 返回的充电阈值与目标不一致".into());
            }
        }
        if status.token != token {
            status = self.charge_write(api, PRIMARY, token)?;
        }
        Ok(status.limits)
    }

    pub fn charge(&self, request: Option<Charge>) -> Result<Option<Limits>> {
        let next = match request {
            None => return Ok(self.primary().ok().map(|p| p.limits)),
            Some(next) => next,
        };
        let before = self.primary()?;
        if !before.limits.supports(next) {
            return Err("充电选项已变化，请重新读取".into());
        }
        let old_token = before.token.clone();
        let old_limits = before.limits.custom.map(|c| (c.start, c.stop));
        let (token, levels) = match next {
            Charge::Standard => ("Standard".to_owned(), None),
            Charge::Express => (before.express.clone().unwrap(), None),
            Charge::Custom(a, b) => ("Custom".to_owned(), Some((a, b))),
        };
        let api = Method::new(&self.0, "BIOSAttributeInterface", "SetAttribute")?;
        match self.set_charge(&api, before, &token, levels) {
            Ok(updated) => Ok(Some(updated)),
            Err(error) => {
                let restored = self
                    .primary()
                    .and_then(|now| self.set_charge(&api, now, &old_token, old_limits));
                match restored {
                    Ok(_) => Err(format!("{error}，已恢复原充电设置").into()),
                    Err(failure) => Err(format!("{error}，恢复原设置失败。{failure}").into()),
                }
            }
        }
    }
}

impl Choice {
    fn setting(self) -> Option<Setting> {
        let options = self.possible_value?;
        if !(2..=32).contains(&options.len()) || !options.contains(&self.current_value) {
            return None;
        }
        for (index, option) in options.iter().enumerate() {
            if option.len() > 48
                || !option
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !option
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_% .+-".contains(&c))
                || options[..index]
                    .iter()
                    .any(|v| v.eq_ignore_ascii_case(option))
            {
                return None;
            }
        }
        Some(Setting {
            current: self.current_value,
            locked: self.read_only != Some(false),
            options,
            ..Default::default()
        })
    }
}

impl Integer {
    fn power_limit(&self) -> Option<(&'static str, Setting)> {
        let name = self.attribute_name.to_ascii_lowercase();
        let key = match name.as_str() {
            "cpupowerlimit1" | "packagepowerlimit1" | "powerlimit1" | "pl1" => "pl1",
            "cpupowerlimit2" | "packagepowerlimit2" | "powerlimit2" | "pl2" => "pl2",
            _ => return None,
        };
        let label = self.display_name.as_deref()?.to_ascii_lowercase();
        if !["cpu", "package"]
            .iter()
            .any(|part| name.contains(part) || label.contains(part))
            || ["platform", "override", "enable", "window", "percent", "%"]
                .iter()
                .any(|part| label.contains(part))
        {
            return None;
        }
        let mut units = label.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_');
        let scale = match () {
            _ if units
                .clone()
                .any(|s| matches!(s, "mw" | "milliwatt" | "milliwatts"))
                || label.contains("milli watt") =>
            {
                1000
            }
            _ if units.any(|s| matches!(s, "w" | "watt" | "watts")) => 1,
            _ => return None,
        };
        let low = self.lower_bound;
        let high = self.upper_bound;
        let step = self.scalar_increment?;
        let value = self.current_value;
        if low < 0
            || value <= 0
            || !(low..=high).contains(&value)
            || high > 1000 * scale
            || !(1..=high - low).contains(&step)
            || (value - low) % step != 0
        {
            return None;
        }
        let min = match low {
            0 => step,
            _ => low,
        };
        Some((
            key,
            Setting {
                current: value.to_string(),
                min,
                max: high,
                step,
                scale,
                locked: self.read_only != Some(false),
                ..Default::default()
            },
        ))
    }
}

struct Options {
    items: Attributes,
    names: BTreeMap<&'static str, String>,
}

impl Options {
    fn prepare(&mut self, has_switch: bool) {
        let items = &mut self.items;
        for (preferred, alternate) in [
            ("lightExt", "light"),
            ("graphics", "switchable"),
            ("fnMode", "fnBehavior"),
        ] {
            if items.contains_key(preferred) {
                items.remove(alternate);
            }
        }
        if has_switch
            && !items
                .get("graphics")
                .or_else(|| items.get("switchable"))
                .is_some_and(|mode| {
                    mode.current.eq_ignore_ascii_case("Enabled")
                        || mode.current.eq_ignore_ascii_case("Hybrid")
                })
        {
            items.remove("direct");
            items.remove("dock");
        }
        let disabled = |items: &Attributes, key: &str| {
            items
                .get(key)
                .is_some_and(|s| s.current.eq_ignore_ascii_case("Disabled"))
        };
        if disabled(items, "fnLock") {
            items.remove("fnMode");
        }
        if disabled(items, "lid")
            && let Some(open) = items.get_mut("open")
        {
            open.locked = true;
        }
        if disabled(items, "light") || disabled(items, "lightExt") {
            for key in ["timeoutAc", "timeoutBattery"] {
                if let Some(item) = items.get_mut(key) {
                    item.locked = true;
                }
            }
        }
        if let (Some(a), Some(b)) = (items.get("pl1"), items.get("pl2"))
            && a.scale == b.scale
            && self.names["pl1"].strip_suffix('1') == self.names["pl2"].strip_suffix('2')
            && a.current.parse::<i32>().unwrap() <= b.current.parse::<i32>().unwrap()
        {
            return;
        }
        items.remove("pl1");
        items.remove("pl2");
    }

    fn validate(&self, change: &SettingWrite) -> Result<&str> {
        let key = change.key.as_str();
        let setting = self
            .items
            .get(key)
            .filter(|s| !s.locked)
            .ok_or("此设置不可修改")?;
        if setting.current != change.expected {
            return Err("设备设置已经变化，请重新读取".into());
        }
        let name = self.names[key].as_str();
        if setting.options.contains(&change.value) {
            return Ok(name);
        }
        if !setting.options.is_empty() {
            return Err("选项不在固件支持的范围内".into());
        }
        let watts = change.value.parse::<i32>()?;
        let between = match key {
            "pl1" => watts <= self.items["pl2"].current.parse::<i32>()?,
            _ => watts >= self.items["pl1"].current.parse::<i32>()?,
        };
        if !between
            || change.value != watts.to_string()
            || !(setting.min..=setting.max).contains(&watts)
            || (watts - setting.min) % setting.step != 0
        {
            return Err("功耗上限超出允许范围".into());
        }
        Ok(name)
    }
}

impl Bios {
    fn options(&self) -> Result<Options> {
        let mut settings = Options {
            items: Attributes::new(),
            names: BTreeMap::new(),
        };
        let mut has_switch = false;
        for row in self.0.exec_query("SELECT * FROM EnumerationAttribute")? {
            let row = row?;
            let name = String::try_from(row.get_property("AttributeName")?)?;
            let key = match ATTRIBUTES.iter().find(|(key, field, _)| {
                !matches!(*key, "pl1" | "pl2") && field.eq_ignore_ascii_case(&name)
            }) {
                Some(&(key, ..)) => key,
                None => continue,
            };
            has_switch |= matches!(key, "graphics" | "switchable");
            if let Ok(attr) = row.into_desr::<Choice>()
                && let Some(item) = attr.setting()
            {
                settings.names.insert(key, name);
                settings.items.insert(key.to_string(), item);
            }
        }
        if let Ok(rows) = self.0.exec_query("SELECT * FROM IntegerAttribute") {
            for row in rows.flatten() {
                if let Ok(attr) = row.into_desr::<Integer>()
                    && let Some((key, item)) = attr.power_limit()
                {
                    settings.names.insert(key, attr.attribute_name);
                    settings.items.insert(key.to_string(), item);
                }
            }
        }
        settings.prepare(has_switch);
        Ok(settings)
    }

    pub fn attributes(&self, request: Option<SettingWrite>) -> Result<Attributes> {
        let before = self.options()?;
        let change = match request {
            Some(change) => change,
            None => return Ok(before.items),
        };
        let name = before.validate(&change)?;
        if change.expected == change.value {
            return Ok(before.items);
        }
        let api = Method::new(&self.0, "BIOSAttributeInterface", "SetAttribute")?;
        write(&api, name, &change.value)?;
        for delay in [0, 350] {
            thread::sleep(Duration::from_millis(delay));
            let updated = self.options()?;
            if updated
                .items
                .get(&change.key)
                .is_some_and(|v| v.current == change.value)
                && updated.names[change.key.as_str()] == name
            {
                return Ok(updated.items);
            }
        }
        Err("已发送更改，BIOS 尚未返回目标值".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expose_only_matching_cpu_limits_with_explicit_units() {
        let mut limit = Integer {
            attribute_name: "PL1".into(),
            current_value: 45000,
            lower_bound: 0,
            upper_bound: 100000,
            scalar_increment: Some(500),
            display_name: Some("CPU power (mW)".into()),
            read_only: Some(false),
        };
        let (key, setting) = limit.power_limit().unwrap();
        assert_eq!((key, setting.scale, setting.min), ("pl1", 1000, 500));
        limit.display_name = Some("CPU override window (mW)".into());
        assert!(limit.power_limit().is_none());
        let mut options = Options {
            items: [("pl1".into(), setting.clone()), ("pl2".into(), setting)].into(),
            names: [("pl1", "PL1".into()), ("pl2", "CpuPowerLimit2".into())].into(),
        };
        options.prepare(false);
        assert!(options.items.is_empty());
    }
}
