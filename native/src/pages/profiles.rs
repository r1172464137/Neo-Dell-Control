use super::fans;
use crate::{
    fan::Plan,
    model::Thermal,
    profiles::Profile,
    store::{Page, Store},
    ui::{self, Icon, row},
};
use nsh_base::{SelectItem, input, theme};
use nsh_core::prelude::*;

fn describe(plan: &Plan) -> String {
    let kind = match plan.curves() {
        true => "温度曲线",
        false => "固定转速",
    };
    let time = match plan.seconds {
        0 => "不限时".into(),
        n if n % 60 == 0 => format!("{} 分钟", n / 60),
        n => format!("{n} 秒"),
    };
    format!("{kind}    ·    {time}")
}

fn save(store: Store) -> View {
    let save = move || {
        let name = store.selected_profile.get().trim().to_owned();
        let layout = store.layout.get();
        let exists = store.prefs.with(|p| p.profile(&name, &layout).is_some());
        let profile = Profile {
            name,
            layout,
            plan: store.draft().get(),
            thermal: store.thermal.get(),
        };
        let write = move || {
            store.selected_profile.set(profile.name.clone());
            store.change(move |prefs| prefs.save_profile(profile));
        };
        if exists {
            ui::confirm(
                store,
                "覆盖同名方案？",
                "若此方案已分配给电源，需重新开启自动切换。",
                write,
            );
            return;
        }
        write();
    };
    let name = input()
        .test_id("profile-name")
        .placeholder("方案名称")
        .label("方案名称")
        .value(store.selected_profile)
        .on_change(move |s: &str| store.selected_profile.set(s.to_string()))
        .max_length(48)
        .border_1()
        .rounded(px(5.0))
        .border_color(|| theme().input)
        .bg(|| theme().secondary)
        .h(px(35.0))
        .px_3()
        .text_size(px(15.0))
        .focus(|s| s.border_color(|| theme().primary))
        .flex_1();
    ui::group()
        .child(
            row()
                .gap_4()
                .child(ui::heading("保存当前设置"))
                .child(ui::hint(move || store.draft().with(describe)))
                .child(view().flex_1())
                .child(ui::action("编辑风扇").on_press(move || store.open(Page::Fans))),
        )
        .child(
            row()
                .gap_3()
                .child(name)
                .child(ui::hint("散热模式"))
                .child(
                    ui::combo(
                        "散热模式",
                        move || {
                            let mut options = vec![SelectItem::new("keep", "保持不变")];
                            store.frame.with(|f| {
                                options.extend(
                                    f.modes.iter().map(|m| SelectItem::new(m.key(), m.name())),
                                )
                            });
                            options
                        },
                        move || store.thermal.get().map_or("keep", Thermal::key).into(),
                        move |key| store.thermal.set(Thermal::parse(key)),
                    )
                    .w(px(144.0)),
                )
                .child(
                    ui::primary("保存")
                        .test_id("save-profile")
                        .disabled(move || store.selected_profile.with(|s| s.trim().is_empty()))
                        .on_press(save),
                ),
        )
}

fn entry(store: Store, name: String) -> View {
    let name = stored(name);
    let profile = move || {
        name.with(|s| {
            store
                .prefs
                .with(|p| p.profile(s, &store.layout.get()).cloned())
        })
    };
    let saved = profile().unwrap();
    let mode = saved.thermal.map_or("保持不变", Thermal::name);
    row()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .child(
                    text(saved.name)
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(ui::hint(format!(
                    "{}    ·    {mode}",
                    describe(&saved.plan)
                ))),
        )
        .child(ui::action("加载").on_press(move || {
            store.load(profile().unwrap());
            store.open(Page::Fans);
        }))
        .child(
            ui::action("应用")
                .disabled(move || {
                    store.busy.get() || store.frame.with(|f| f.session.restore_failed)
                })
                .on_press(move || {
                    let saved = profile().unwrap();
                    fans::apply(store, saved.plan.clone(), saved.thermal);
                    store.load(saved);
                }),
        )
        .child(ui::icon_button(Icon::Trash, "删除方案").on_press(move || {
            let name = name.with(|s| s.clone());
            let layout = store.layout.get();
            ui::confirm(
                store,
                "删除方案？",
                format!("将移除「{name}」及其电源分配。"),
                move || {
                    if store.selected_profile.get() == name {
                        store.selected_profile.set(String::new());
                    }
                    store.change(|prefs| prefs.remove(&name, &layout));
                },
            );
        }))
}

fn assign(store: Store, ac: bool) -> View {
    let title = match ac {
        true => "接通电源",
        false => "电池供电",
    };
    let menu = ui::combo(
        title,
        move || {
            let layout = store.layout.get();
            let mut options = vec![SelectItem::new("", "不切换")];
            store.prefs.with(|p| {
                options.extend(
                    p.profiles
                        .iter()
                        .filter(|profile| profile.layout == layout)
                        .map(|profile| SelectItem::new(profile.name.clone(), profile.name.clone())),
                )
            });
            options
        },
        move || {
            store.prefs.with(|p| {
                p.assigned(ac, &store.layout.get())
                    .map(|profile| profile.name.clone())
                    .unwrap_or_default()
            })
        },
        move |name| store.change(|p| p.assign(ac, store.layout.get(), name)),
    )
    .w(px(176.0));
    ui::field(title, menu).flex_1()
}

fn automatic(store: Store) -> View {
    let enabled = move || {
        store
            .prefs
            .with(|p| p.auto_switch && p.assigned_layout.as_ref() == Some(&store.layout.get()))
    };
    let toggle = ui::toggle("自动切换", enabled, move |enable| {
        if !enable {
            store.change(|p| p.auto_switch = false);
            return;
        }
        ui::confirm(
            store,
            "开启自动切换？",
            "插拔电源后将自动应用对应方案，可能开始或替换手动风扇控制，并更改 BIOS 散热模式。",
            move || store.change(|p| p.auto_switch = true),
        );
    })
    .disabled(move || {
        store.prefs.with(|p| {
            [true, false]
                .iter()
                .all(|&ac| p.assigned(ac, &store.layout.get()).is_none())
        })
    });
    ui::group()
        .child(
            row()
                .justify_between()
                .child(ui::heading("自动切换"))
                .child(toggle),
        )
        .child(
            row()
                .gap_5()
                .child(assign(store, true))
                .child(ui::vertical().h(px(24.0)))
                .child(assign(store, false)),
        )
}

pub fn page(store: Store) -> View {
    let list = computed(move || {
        store.prefs.with(|p| {
            p.profiles
                .iter()
                .filter(|p| p.layout == store.layout.get())
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let body =
        when(
            move || store.layout.with(|l| l.controllable()),
            move || {
                ui::stack().child(save(store)).child(when(
                    move || list.with(|v| !v.is_empty()),
                    move || {
                        ui::stack()
                            .child(ui::group().child(ui::heading("已保存")).child(dynamic(
                                move || {
                                    let items = list.get();
                                    untracked(move || {
                                        ui::stack().children(
                                            items.into_iter().map(|p| entry(store, p.name)),
                                        )
                                    })
                                },
                            )))
                            .child(automatic(store))
                    },
                ))
            },
        )
        .otherwise(move || {
            ui::group()
                .child(ui::hint("检测到可控风扇后，可保存本机的方案。"))
                .child(
                    ui::action("前往风扇控制")
                        .self_start()
                        .on_press(move || store.open(Page::Fans)),
                )
        });
    ui::page(
        "方案",
        ui::hint(move || store.frame.with(|f| f.session.status())),
        body,
    )
}
