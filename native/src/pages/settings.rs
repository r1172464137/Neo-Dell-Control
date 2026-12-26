use crate::{
    desktop,
    store::Store,
    ui::{self, row},
};
use nsh_base::SliderValue;
use nsh_core::prelude::*;

fn startup(store: Store) -> View {
    let enabled = signal(false);
    let pending = signal(!store.demo);
    let sync = move |change| {
        if store.demo {
            return;
        }
        spawn(async move {
            match desktop::login(change).await {
                Ok(value) => enabled.set(value),
                Err(error) => store.message.set(error),
            }
            pending.set(false);
        });
    };
    sync(None);
    let label = match cfg!(target_os = "windows") {
        true => "登录时在托盘启动",
        false => "登录时启动",
    };
    ui::field(
        label,
        ui::toggle(
            label,
            move || enabled.get(),
            move |value| {
                pending.set(true);
                if value && cfg!(target_os = "windows") {
                    store.change(|p| p.tray = true);
                }
                sync(Some(value));
            },
        )
        .disabled(move || store.demo || pending.get()),
    )
}

fn alerts(store: Store) -> View {
    let temperature = signal(store.prefs.with_untracked(|p| p.alert_c));
    let delay = signal(store.prefs.with_untracked(|p| p.alert_seconds));
    let active = move || store.prefs.with(|p| p.notify_temp);
    ui::group()
        .child(ui::heading("通知"))
        .child(ui::field(
            "接通电源时显示适配器功率",
            ui::toggle(
                "接通电源时通知",
                move || store.prefs.with(|p| p.notify_ac),
                move |enabled| store.change(|p| p.notify_ac = enabled),
            ),
        ))
        .child(ui::line())
        .child(ui::field(
            "手动控制期间持续高温提醒",
            ui::toggle("高温提醒", active, move |enabled| {
                store.change(|p| p.notify_temp = enabled)
            }),
        ))
        .child(when(active, move || {
            ui::stack()
                .child(
                    row()
                        .gap_4()
                        .child(ui::hint("最高温度超过").w(px(110.0)))
                        .child(
                            ui::rail(
                                "温度阈值",
                                1.0,
                                88.0,
                                1.0,
                                move || SliderValue::Single(temperature.get().into()),
                                move |v| temperature.set(v.end() as u8),
                            )
                            .on_change_end(move |_: &SliderValue| {
                                store.change(|p| p.alert_c = temperature.get())
                            })
                            .flex_1(),
                        )
                        .child(
                            text(move || format!("{} °C", temperature.get()))
                                .tabular_nums()
                                .text_right()
                                .w(px(87.0)),
                        ),
                )
                .child(
                    row()
                        .gap_4()
                        .child(ui::hint("持续时间").w(px(110.0)))
                        .child(
                            ui::rail(
                                "持续时间",
                                1.0,
                                3600.0,
                                1.0,
                                move || SliderValue::Single(delay.get().into()),
                                move |v| delay.set(v.end() as u32),
                            )
                            .scale(nsh_base::SliderScale::Logarithmic)
                            .on_change_end(move |_: &SliderValue| {
                                store.change(|p| p.alert_seconds = delay.get())
                            })
                            .flex_1(),
                        )
                        .child(
                            text(move || format!("{} 秒", delay.get()))
                                .tabular_nums()
                                .text_right()
                                .w(px(87.0)),
                        ),
                )
        }))
}

pub fn page(store: Store) -> View {
    let appearance = ui::segments(
        &[("system", "跟随系统"), ("light", "浅色"), ("dark", "深色")],
        move || {
            store.prefs.with(|p| match p.appearance.as_str() {
                "light" => "light",
                "dark" => "dark",
                _ => "system",
            })
        },
        move |choice| store.change(|p| p.appearance = choice.into()),
    );
    let background = ui::group()
        .child(ui::heading("启动与托盘"))
        .child(startup(store))
        .child(ui::line())
        .child(ui::field(
            "关闭窗口时最小化到托盘",
            ui::toggle(
                "最小化到托盘",
                move || store.prefs.with(|p| p.tray) && !store.demo,
                move |value| store.change(|p| p.tray = value),
            )
            .disabled(move || store.demo),
        ))
        .child(ui::line())
        .child(ui::field(
            "托盘图标显示适配器功率",
            ui::toggle(
                "托盘功率",
                move || store.prefs.with(|p| p.adapter_badge),
                move |value| store.change(|p| p.adapter_badge = value),
            )
            .disabled(move || store.demo),
        ));
    let actions = ui::hint(match store.demo {
        true => "演示模式 · 不写入设备或本地设置",
        false => concat!("Neo Dell Control  ", env!("CARGO_PKG_VERSION")),
    });
    ui::page(
        "设置",
        actions,
        ui::stack()
            .child(ui::group().child(ui::field("外观", appearance)))
            .child(background)
            .child(alerts(store)),
    )
}
