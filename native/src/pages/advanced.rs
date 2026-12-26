use crate::{
    model::{ATTRIBUTES, Attributes, Command, Frame, SettingWrite},
    store::{Page, Store},
    ui::{self, Icon, row},
};
use nsh_base::{SelectItem, SliderValue};
use nsh_core::prelude::*;

fn apply(store: Store, key: &'static str, label: &'static str, value: String, display: String) {
    let current = store.attributes.with(|map| map[key].current.clone());
    if current == value {
        return;
    }
    let message = format!("将{label}改为「{display}」。设置会保存在 BIOS 中，部分更改需要重启。");
    ui::confirm(store, "写入设备设置？", message, move || {
        store.send(Command::Attributes(Some(SettingWrite {
            key: key.into(),
            value,
            expected: current,
        })));
    });
}

fn title(value: &str) -> &str {
    match value {
        "Enabled" => "启用",
        "Disabled" => "禁用",
        "Bright" => "明亮",
        "Dim" => "昏暗",
        "Auto" => "自动",
        "Off" => "关闭",
        "Never" => "从不",
        "On" => "开启",
        "EnableSecondary" => "多媒体键优先",
        "DisableStandard" => "功能键优先",
        _ => value,
    }
}

fn field(store: Store, key: &'static str, label: &'static str, map: &Attributes) -> View {
    let item = &map[key];
    let locked = item.locked;
    let disabled = move || locked || store.busy.get() || !store.frame.with(Frame::idle);
    let label_text = match locked {
        true => format!("{label}  ·  只读"),
        false => label.into(),
    };
    if !item.options.is_empty() {
        let options = item
            .options
            .iter()
            .map(|v| SelectItem::new(v.clone(), title(v).to_string()))
            .collect::<Vec<_>>();
        let current = stored(item.current.clone());
        let combo = ui::combo(
            label,
            move || options.clone(),
            move || current.with(|s| s.clone()),
            move |v| apply(store, key, label, v.to_string(), title(v).into()),
        )
        .test_id(&format!("attr-{key}"))
        .w(px(220.0))
        .disabled(disabled);
        return ui::field(label_text, combo);
    }
    let (min, max, step, scale) = (item.min, item.max, item.step, item.scale);
    let other = map[match key {
        "pl1" => "pl2",
        _ => "pl1",
    }]
    .current
    .parse::<i32>()
    .unwrap();
    let (low, high) = match key {
        "pl1" => (min, min + (max.min(other) - min) / step * step),
        _ => (min + (other.max(min) - min + step - 1) / step * step, max),
    };
    let number = item.current.parse::<i32>().unwrap();
    let desired = signal(number);
    let watts = move || format!("{} W", f64::from(desired.get()) / f64::from(scale));
    row()
        .gap_3()
        .child(text(label_text).w(px(163.0)))
        .child(
            ui::rail(
                label,
                low.into(),
                high.into(),
                step.into(),
                move || SliderValue::Single(desired.get().into()),
                move |v| desired.set(v.end() as i32),
            )
            .disabled(move || disabled() || low >= high)
            .flex_1(),
        )
        .child(text(watts).tabular_nums().w(px(75.0)))
        .child(
            ui::action("应用")
                .disabled(move || disabled() || desired.get() == number)
                .on_press(move || apply(store, key, label, desired.get().to_string(), watts())),
        )
}

fn routing(map: &Attributes) -> View {
    let line = |label, value| {
        row()
            .gap_3()
            .child(ui::hint(label).w(px(135.0)))
            .child(text(value))
    };
    let mode = map.get("graphics").or_else(|| map.get("switchable"));
    let hybrid = mode.is_some_and(|m| matches!(m.current.as_str(), "Enabled" | "Hybrid"));
    let direct = map.get("direct").is_some_and(|d| d.current == "Enabled");
    let status = match (mode, hybrid, direct) {
        (None, _, _) => "未读取到主显卡模式",
        (_, false, _) => "多显示适配器",
        (_, true, true) => "混合显卡，外接直连",
        _ => "混合显卡",
    };
    view()
        .gap_2()
        .child(ui::line())
        .child(text(format!("显示连接    ·    {status}")))
        .child(line(
            "混合显卡",
            "内屏混合，雷电 4 和 5 接集显，HDMI 接独显",
        ))
        .child(line(
            "外接直连",
            "内屏混合，雷电 4 接集显，雷电 5 和 HDMI 接独显",
        ))
        .child(line("多显示适配器", "雷电 4 接集显，其余端口与内屏接独显"))
}

fn settings(store: Store, map: Attributes) -> View {
    if map.is_empty() {
        return ui::group().child(ui::hint(move || match store.busy.get() {
            true => "正在读取 BIOS 设置…",
            false => "设备未提供可用的 Dell BIOS 设置",
        }));
    }
    let mut body = ui::stack();
    let (keyboard, hardware) = ATTRIBUTES.split_at(7);
    if keyboard.iter().any(|(key, _, _)| map.contains_key(*key)) {
        let mut section = ui::group().child(ui::heading("键盘"));
        for &(key, _, label) in keyboard {
            if map.contains_key(key) {
                section = section.child(field(store, key, label, &map));
            }
        }
        body = body.child(section);
    }
    if hardware.iter().any(|(key, _, _)| map.contains_key(*key)) {
        let open = move || store.unlocked.get();
        let acknowledged = signal(false);
        let panel=ui::group()
            .child(row().justify_between().child(ui::heading("电源与显卡"))
                .child(when(open,move || ui::action("锁定").on_press(move || {
                    store.unlocked.set(false);
                    acknowledged.set(false);
                }))))
            .child(when(open,move || {
                let mut fields = ui::stack();
                for &(key,_,label) in hardware {
                    if map.contains_key(key) {fields=fields.child(field(store,key,label,&map));}
                }
                if store.layout.with_untracked(|l|l.model.to_ascii_uppercase().contains("MB16250")) {
                    fields = fields.child(routing(&map));
                }
                fields
            }).otherwise(move || {
                ui::stack()
                    .child(text("更改供电和显卡设置可能导致黑屏、过热或无法启动。更改会保留在 BIOS 中。"))
                    .child(row().gap_3()
                        .child(ui::toggle("了解风险",move ||acknowledged.get(),move |v|acknowledged.set(v)))
                        .child(text("我已了解风险").flex_1())
                        .child(ui::action("同意并显示").disabled(move ||!acknowledged.get())
                            .on_press(move ||store.unlocked.set(true))))
            }));
        body = body.child(panel);
    }
    body
}

pub fn page(store: Store) -> View {
    let actions = row()
        .gap_3()
        .child(
            ui::icon_button(Icon::Refresh, "重新读取")
                .disabled(move || store.busy.get())
                .on_press(move || store.send(Command::Attributes(None))),
        )
        .child(ui::action("返回设备").on_press(move || store.open(Page::Device)));
    ui::page(
        "高级设置",
        actions,
        ui::stack()
            .child(when(
                move || !store.frame.with(Frame::idle),
                move || ui::hint("将风扇交还 BIOS 后，才能更改设备设置。"),
            ))
            .child(dynamic(move || {
                let map = store.attributes.get();
                untracked(move || settings(store, map))
            })),
    )
}
