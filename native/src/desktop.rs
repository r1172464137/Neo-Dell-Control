use crate::{
    model::{Command, Frame},
    profiles::Preferences,
    store::Store,
    ui::Icon,
};
use nsh_core::{
    desktop::CloseReason,
    element::{
        ImageSrc,
        desktop::{self, MenuItem, current_window, quit, set_tray, tray},
    },
    notifications::Notification,
    prelude::*,
};
use std::time::Duration;

pub fn show(store: Store) {
    let window = current_window();
    store.hidden.set(false);
    window.show();
    window.focus();
}

fn tray_icon(watts: Option<u16>) -> ImageSrc {
    let body = match watts {
        None => Icon::Logo.drawing().replace("currentColor", "#2997ff"),
        Some(watts) => {
            let digits = watts.to_string();
            let mut glyphs = String::new();
            let offset = (24 - digits.len() * 8) / 2;
            for (i, digit) in digits.bytes().enumerate() {
                let mask = [63, 6, 91, 79, 102, 109, 125, 7, 127, 111][(digit - b'0') as usize];
                let mut path = String::new();
                for (bit, segment) in [
                    "M1 0h4", "M6 1v5", "M6 8v5", "M1 14h4", "M0 8v5", "M0 1v5", "M1 7h4",
                ]
                .iter()
                .enumerate()
                {
                    if mask & (1 << bit) != 0 {
                        path.push_str(segment);
                    }
                }
                let x = offset + i * 8 + 1;
                glyphs.push_str(&format!(
                    r#"<path transform="translate({x} 5)" d="{path}"/>"#
                ));
            }
            format!(
                r##"<g fill="none" stroke="#2498ff" stroke-width="1.9" stroke-linecap="round">{glyphs}</g>"##
            )
        }
    };
    ImageSrc::svg_markup(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{body}</svg>"#
    ))
}

fn menu(store: Store) {
    let frame = store.frame.get();
    let prefs = store.prefs.get();
    let busy = store.busy.get() || store.confirming.get();
    let mut tooltip = frame.title();
    if let Some(temp) = frame.cpu_c() {
        tooltip.push_str(&format!("\nCPU  {temp:.0} °C"));
    }
    if let Some(temp) = frame.gpu_c {
        tooltip.push_str(&format!("    GPU  {temp:.0} °C"));
    }
    for (id, fan) in &frame.fans {
        if let Some(rpm) = fan.rpm {
            tooltip.push_str(&format!("\n风扇 {id}    {rpm} RPM"));
        }
    }
    if let Some(watts) = frame.adapter_w {
        tooltip.push_str(&format!("\n适配器    {watts} W"));
    }
    let mut items = vec![
        MenuItem::new("打开 Neo Dell Control").on_select(move || show(store)),
        MenuItem::new(frame.control_status()).disabled(true),
    ];
    if !frame.modes.is_empty() {
        let modes = frame.modes.iter().map(|&mode| {
            MenuItem::new(mode.name())
                .checked(frame.thermal == Some(mode))
                .disabled(busy || frame.session.restore_failed || frame.thermal == Some(mode))
                .on_select(move || store.send(Command::Thermal(mode)))
        });
        items.push(MenuItem::submenu("散热模式", modes));
    }
    let profiles: Vec<_> = prefs
        .profiles
        .into_iter()
        .filter(|p| p.layout == frame.layout)
        .map(|profile| {
            MenuItem::new(profile.name.clone())
                .disabled(busy || frame.session.restore_failed)
                .on_select(move || store.apply(profile.clone()))
        })
        .collect();
    if !profiles.is_empty() {
        items.push(MenuItem::submenu("方案", profiles));
    }
    if !frame.idle() {
        items.push(
            MenuItem::new("交还 BIOS")
                .disabled(busy)
                .on_select(move || store.send(Command::Restore)),
        );
    }
    items.push(MenuItem::separator());
    items.push(MenuItem::new("退出").on_select(quit));
    let badge = frame.adapter_w.filter(|w| prefs.adapter_badge && *w < 1000);
    set_tray(
        tray()
            .tooltip(tooltip)
            .icon(tray_icon(badge))
            .menu(items)
            .on_click(move |_| show(store)),
    );
}

pub fn attach(store: Store) {
    on_key("ctrl+q", |_| quit());
    let window = current_window();
    window.on_focus_change(move |focus| {
        if !focus {
            store.tag.set(String::new());
        }
    });
    window.on_close_press(move |reason| {
        if reason == CloseReason::System || store.demo || !store.prefs.with(|p| p.tray) {
            quit();
            return;
        }
        store.hidden.set(true);
        current_window().hide();
    });
    desktop::on_reopen(move || show(store));
    if store.demo {
        return;
    }
    effect(move || {
        if store.prefs.with(|p| p.tray) {
            menu(store);
            return;
        }
        set_tray(None);
    });
    if std::env::args_os().any(|arg| arg == "--tray") && store.prefs.with_untracked(|p| p.tray) {
        set_timeout(Duration::ZERO, move || {
            store.hidden.set(true);
            current_window().hide();
        });
    }
    cleanup(|| set_tray(None));
}

#[derive(Default)]
pub struct Alerts {
    hot_since: Option<Duration>,
    last: Duration,
    sent: bool,
    wait_for_adapter: Option<u8>,
}

impl Alerts {
    pub fn observe(
        &mut self,
        now: Duration,
        prefs: &Preferences,
        frame: &Frame,
        switched: Option<bool>,
    ) {
        if switched == Some(true) && prefs.notify_ac {
            self.wait_for_adapter = Some(6);
        }
        if frame.ac != Some(true) || !prefs.notify_ac {
            self.wait_for_adapter = None;
        }
        if let Some(wait) = self.wait_for_adapter {
            self.wait_for_adapter = Some(wait.saturating_sub(1));
            if frame.adapter_w.is_some() || wait == 0 {
                let summary = frame
                    .adapter_w
                    .map_or("已接通电源".into(), |w| format!("已接通电源 · {w} W"));
                let _ =
                    show_notification(Notification::new("charger", "Neo Dell Control", summary));
                self.wait_for_adapter = None;
            }
        }
        let peak = frame.peak().unwrap_or_default();
        let hot = prefs.notify_temp
            && frame.session.active
            && !frame.session.full
            && peak > prefs.alert_c;
        if !hot || now.saturating_sub(self.last) > Duration::from_millis(2500) {
            self.hot_since = None;
            self.sent = false;
        }
        self.last = now;
        if !hot {
            return;
        }
        let start = self.hot_since.get_or_insert(now);
        if !self.sent && now.saturating_sub(*start).as_secs() >= prefs.alert_seconds.into() {
            let body = format!(
                "最高温度 {peak} °C，连续 {} 秒超过 {} °C。",
                prefs.alert_seconds, prefs.alert_c
            );
            let _ = show_notification(Notification::new("heat", "温度提醒", body));
            self.sent = true;
        }
    }
}

#[cfg(target_os = "windows")]
pub async fn login(change: Option<bool>) -> Result<bool, String> {
    use std::{os::windows::process::CommandExt, process::Command};
    let (tx, rx) = async_channel::bounded(1);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let mode = match change {
            None => "status",
            Some(true) => "on",
            Some(false) => "off",
        };
        let script =
            include_str!("../../windows/startup.ps1").replace("Dell Control", "Neo Dell Control");
        let reply = Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .env("DELL_CONTROL_EXE", exe)
            .env("DELL_CONTROL_STARTUP", mode)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output();
        let _ = tx.send_blocking(reply);
    });
    let output = rx.recv().await.unwrap().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("无法访问 Windows 计划任务，请检查管理员权限".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim() == "on")
}

#[cfg(target_os = "linux")]
pub async fn login(change: Option<bool>) -> Result<bool, String> {
    if let Some(enabled) = change {
        desktop::set_launch_at_login(enabled)
            .await
            .map_err(|e| format!("{e:?}"))?;
    }
    Ok(desktop::launch_at_login().await)
}
