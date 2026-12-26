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
    pub alert_seconds: u32,
    pub period: u32,
    pub profiles: Vec<Profile>,
    pub plugged: String,
    pub unplugged: String,
    pub auto_switch: bool,
    pub assigned_layout: Option<Layout>,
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
            alert_seconds: 10,
            period: 120,
            profiles: Vec::new(),
            plugged: String::new(),
            unplugged: String::new(),
            auto_switch: false,
            assigned_layout: None,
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
        if let Some(existing) = self
            .profiles
            .iter_mut()
            .find(|p| p.layout == profile.layout && p.name == profile.name)
        {
            if self.assigned_layout.as_ref() == Some(&profile.layout)
                && (self.plugged == profile.name || self.unplugged == profile.name)
            {
                self.auto_switch = false;
            }
            *existing = profile;
            return;
        }
        self.profiles.push(profile);
    }

    pub fn remove(&mut self, name: &str, layout: &Layout) {
        self.profiles
            .retain(|p| p.name != name || p.layout != *layout);
        if self.assigned_layout.as_ref() != Some(layout) {
            return;
        }
        for assignment in [&mut self.plugged, &mut self.unplugged] {
            if assignment == name {
                self.auto_switch = false;
                assignment.clear();
            }
        }
    }

    pub fn assign(&mut self, ac: bool, layout: Layout, name: &str) {
        self.auto_switch = false;
        if self.assigned_layout.as_ref() != Some(&layout) {
            self.plugged.clear();
            self.unplugged.clear();
            self.assigned_layout = Some(layout);
        }
        let assignment = match ac {
            true => &mut self.plugged,
            false => &mut self.unplugged,
        };
        name.clone_into(assignment);
    }

    pub fn assigned(&self, ac: bool, layout: &Layout) -> Option<&Profile> {
        if self.assigned_layout.as_ref() != Some(layout) {
            return None;
        }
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
        preferences.alert_c = preferences.alert_c.clamp(1, 88);
        preferences.alert_seconds = preferences.alert_seconds.clamp(1, 3600);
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
    fn assignments_do_not_follow_a_name_across_bios_revisions() {
        let mut prefs = Preferences::default();
        let a = crate::demo::layout();
        let b = Layout {
            bios: "different".into(),
            ..a.clone()
        };
        for layout in [&a, &b] {
            prefs.save_profile(Profile {
                name: "Desk".into(),
                plan: Plan::new(layout, true),
                layout: layout.clone(),
                thermal: None,
            });
        }
        prefs.assign(true, a.clone(), "Desk");
        prefs.auto_switch = true;
        assert!(prefs.assigned(true, &b).is_none());
        prefs.remove("Desk", &b);
        assert!(prefs.auto_switch && prefs.assigned(true, &a).is_some());
        prefs.remove("Desk", &a);
        assert!(!prefs.auto_switch && prefs.plugged.is_empty());
    }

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
