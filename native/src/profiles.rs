use crate::{
    battery::History,
    fan::{Layout, Plan},
    model::Thermal,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub layout: Layout,
    pub plan: Plan,
    pub thermal: Option<Thermal>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub appearance: String,
    pub tray: bool,
    pub adapter_badge: bool,
    pub notify_ac: bool,
    pub notify_temp: bool,
    pub alert_c: u8,
    pub period: u32,
    pub profiles: Vec<Profile>,
    pub plugged: String,
    pub unplugged: String,
    pub auto_switch: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: "system".into(),
            tray: true,
            adapter_badge: false,
            notify_ac: false,
            notify_temp: false,
            alert_c: 85,
            period: 120,
            profiles: Vec::new(),
            plugged: String::new(),
            unplugged: String::new(),
            auto_switch: false,
        }
    }
}

impl Preferences {
    pub fn profile(&self, name: &str, layout: &Layout) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|item| item.name == name && item.layout == *layout)
    }

    pub fn save_profile(&mut self, profile: Profile) {
        self.remove(&profile.name);
        self.profiles.push(profile);
    }

    pub fn remove(&mut self, name: &str) {
        self.profiles.retain(|p| p.name != name);
        if self.plugged == name || self.unplugged == name {
            self.auto_switch = false;
        }
    }

    pub fn assigned(&self, ac: bool, layout: &Layout) -> Option<&Profile> {
        let name = match ac {
            true => &self.plugged,
            false => &self.unplugged,
        };
        self.profile(name, layout)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub preferences: Preferences,
    pub history: BTreeMap<String, History>,
}

impl Settings {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let mut settings: Self = serde_json::from_slice(&bytes)?;
        let preferences = &mut settings.preferences;
        preferences
            .profiles
            .retain(|p| !p.name.is_empty() && p.plan.valid_for(&p.layout));
        if !matches!(preferences.period, 60 | 120 | 300 | 600) {
            preferences.period = 120;
        }
        Ok(settings)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temporary, path)
    }
}

#[derive(Default)]
pub struct SourceTracker {
    stable: Option<bool>,
    pending: Option<Duration>,
}

impl SourceTracker {
    pub fn observe(&mut self, now: Duration, source: Option<bool>) -> Option<bool> {
        if self.stable.is_none() || source.is_none() || source == self.stable {
            self.stable = source;
            self.pending = None;
            return None;
        }
        let changed = *self.pending.get_or_insert(now);
        if now.saturating_sub(changed) < Duration::from_millis(2300) {
            return None;
        }
        self.stable = source;
        self.pending = None;
        source
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_and_reconnect_do_not_trigger_a_profile() {
        let mut tracker = SourceTracker::default();
        for (ms, ac, event) in [
            (0, Some(false), None),
            (100, Some(true), None),
            (2300, Some(true), None),
            (2400, Some(true), Some(true)),
            (2500, None, None),
            (5200, Some(false), None),
            (8300, Some(false), None),
        ] {
            assert_eq!(tracker.observe(Duration::from_millis(ms), ac), event);
        }
    }
}
