use crate::{
    model::{Command, Thermal},
    store::{Page, Store},
    ui::{self, Icon, chart, compact, icon, row},
};
use nsh_base::{SelectItem, theme};
use nsh_core::{element::ImageSrc, prelude::*};
use std::{
    f32::consts::{FRAC_PI_2, TAU},
    sync::LazyLock,
};

static LAPTOP: LazyLock<ImageSrc> = LazyLock::new(|| {
    let pixels = ::image::load_from_memory(include_bytes!("../../assets/laptop.png"))
        .unwrap()
        .into_rgba8();
    ImageSrc::rgba(pixels.width(), pixels.height(), pixels.into_raw())
});

fn adjusted(normal: f32, narrow: f32) -> Points {
    px(match compact() {
        true => narrow,
        false => normal,
    })
}

fn title(value: &'static str) -> Text {
    text(value)
        .text_size(|| adjusted(22.0, 19.0))
        .font_weight(FontWeight::SEMIBOLD)
}

fn machine_header(store: Store) -> View {
    let has_battery = move || store.frame.with(|f| f.battery.is_some());
    row()
        .h(|| adjusted(65.0, 54.0))
        .px(px(5.0))
        .gap(px(16.0))
        .child(
            text(move || store.frame.with(|f| f.title()))
                .test_id("model")
                .flex_1()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(|| adjusted(26.0, 22.0)),
        )
        .child(when(has_battery, move || {
            row()
                .gap(px(11.0))
                .child(
                    when(
                        move || store.frame.with(|f| f.ac == Some(true)),
                        || icon(Icon::Charging, 25.0),
                    )
                    .otherwise(|| icon(Icon::Battery, 25.0)),
                )
                .child(
                    text(move || {
                        store.frame.with(|f| {
                            f.battery
                                .as_ref()
                                .and_then(|b| b.percent)
                                .map_or("—".into(), |pct| format!("{pct:.0}%"))
                        })
                    })
                    .tabular_nums()
                    .text_size(px(17.0)),
                )
                .child(ui::vertical().h(px(20.0)).ml(px(7.0)))
        }))
        .child(
            text(move || {
                store.frame.with(|f| match f.ac {
                    Some(true) => "已接通电源",
                    Some(false) => "电池供电",
                    None => "",
                })
            })
            .text_size(|| adjusted(16.0, 14.0))
            .mr(px(12.0)),
        )
}

fn temperature(store: Store, cpu: bool) -> View {
    row()
        .gap(|| adjusted(12.0, 8.0))
        .child(
            view()
                .size(px(13.0))
                .rounded(px(3.0))
                .bg(move || match cpu {
                    true => theme().chart_1,
                    false => theme().chart_2,
                }),
        )
        .child(
            text(match cpu {
                true => "CPU",
                false => "GPU",
            })
            .text_size(|| adjusted(17.0, 15.0)),
        )
        .child(
            text(move || {
                let reading = store.frame.with(|f| match cpu {
                    true => f.cpu_c(),
                    false => f.gpu_c,
                });
                reading.map_or("—".into(), |value| format!("{value:.0} °C"))
            })
            .test_id(match cpu {
                true => "cpu",
                false => "gpu",
            })
            .font_weight(FontWeight::MEDIUM)
            .text_size(|| adjusted(28.0, 23.0))
            .tabular_nums(),
        )
}

fn temperatures(store: Store) -> View {
    ui::pane()
        .flex_1()
        .px(|| adjusted(20.0, 14.0))
        .pt(|| adjusted(17.0, 11.0))
        .pb(|| adjusted(18.0, 12.0))
        .child(
            row()
                .gap(px(24.0))
                .child(title("温度"))
                .child(when(|| !dark(), || view().flex_1()))
                .child(
                    ui::combo(
                        "时间范围",
                        || {
                            ui::items(&[
                                ("60", "1 分钟"),
                                ("120", "2 分钟"),
                                ("300", "5 分钟"),
                                ("600", "10 分钟"),
                            ])
                        },
                        move || store.prefs.with(|p| p.period.to_string()),
                        move |value| store.change(|p| p.period = value.parse().unwrap()),
                    )
                    .w(px(111.0))
                    .test_id("period"),
                ),
        )
        .child(
            row()
                .mt(|| adjusted(11.0, 6.0))
                .mb(|| adjusted(20.0, 10.0))
                .gap(|| adjusted(26.0, 17.0))
                .child(temperature(store, true))
                .child(ui::vertical().h(px(26.0)))
                .child(temperature(store, false)),
        )
        .child(chart::history(store, false))
}

fn computer(store: Store) -> View {
    let picker = move || {
        ui::combo(
            "散热模式",
            move || {
                store.frame.with(|f| {
                    f.modes
                        .iter()
                        .map(|m| SelectItem::new(m.key(), m.name()))
                        .collect()
                })
            },
            move || {
                store
                    .frame
                    .with(|f| f.thermal.map_or("", Thermal::key).to_string())
            },
            move |key| {
                let mode = Thermal::parse(key).unwrap();
                if store.frame.with(|f| f.thermal != Some(mode)) {
                    ui::confirm(
                        store,
                        "更改散热模式？",
                        format!("「{}」会保存在 BIOS 中。", mode.name()),
                        move || store.send(Command::Thermal(mode)),
                    );
                }
            },
        )
        .disabled(move || {
            store.busy.get()
                || store
                    .frame
                    .with(|f| f.modes.is_empty() || f.session.restore_failed)
        })
        .test_id("thermal")
    };
    let label = || {
        text("散热模式")
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(|| adjusted(18.0, 16.0))
    };
    ui::pane()
        .w(relative(0.34))
        .bg(|| match dark() {
            true => theme().card,
            false => theme().secondary.opacity(0.55),
        })
        .px(|| adjusted(20.0, 15.0))
        .pt(|| adjusted(18.0, 13.0))
        .pb(|| match dark() {
            true => adjusted(50.0, 24.0),
            false => adjusted(39.0, 23.0),
        })
        .gap(|| adjusted(16.0, 9.0))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .items_center()
                .justify_center()
                .child(
                    image(LAPTOP.clone())
                        .object_fit(ResizeMode::Contain)
                        .w_full()
                        .h_full()
                        .max_w(px(410.0))
                        .max_h(px(280.0)),
                ),
        )
        .child(
            when(
                || dark() && !compact(),
                move || row().gap(px(15.0)).child(label()).child(picker().flex_1()),
            )
            .otherwise(move || {
                view()
                    .gap(px(8.0))
                    .mx(px(5.0))
                    .child(label())
                    .child(picker().w_full())
            }),
        )
}

pub fn rpm(speed: Option<u16>) -> String {
    match speed {
        Some(value) if value >= 1000 => format!("{},{:03}", value / 1000, value % 1000),
        Some(value) => value.to_string(),
        None => "—".into(),
    }
}

fn group(store: Store, id: u8) -> View {
    let value = move || store.frame.with(|f| f.fans.get(&id).and_then(|r| r.rpm));
    let fraction = move || {
        let max = store.layout.with(|l| l.tables.get(&id)?.last().copied())?;
        (max > 0).then_some((f32::from(value()?) / f32::from(max)).min(1.0))
    };
    let fan_ring = move || {
        let side = || adjusted(84.0, 60.0);
        row()
            .size(side)
            .justify_center()
            .flex_shrink_0()
            .child(
                canvas(move || {
                    let center = side().0 / 2.0;
                    let radius = center - 2.5;
                    let painter = Painter::new()
                        .line_width(3.6)
                        .stroke_color(color(ui::tone("track")))
                        .begin_path()
                        .arc(center, center, radius, 0.0, TAU)
                        .stroke();
                    match fraction() {
                        Some(percent) if percent > 0.0 => painter
                            .stroke_color(color(theme().chart_1))
                            .begin_path()
                            .arc_counterclockwise(
                                center,
                                center,
                                radius,
                                -FRAC_PI_2,
                                -FRAC_PI_2 - percent * TAU,
                            )
                            .stroke(),
                        _ => painter,
                    }
                })
                .absolute()
                .size(side),
            )
            .child(icon(Icon::Fan, 34.0).text_color(|| theme().foreground.opacity(0.9)))
    };
    row()
        .flex_1()
        .px(|| adjusted(15.0, 7.0))
        .gap(|| adjusted(17.0, 10.0))
        .justify_center()
        .child(
            when(dark, || {
                icon(Icon::Fan, 50.0).text_color(|| theme().foreground.opacity(0.88))
            })
            .otherwise(fan_ring),
        )
        .child(
            view()
                .gap(px(5.0))
                .child(text(format!("风扇 {id}")).text_size(|| adjusted(16.0, 14.0)))
                .child(
                    row()
                        .items_baseline()
                        .gap(px(6.0))
                        .child(
                            text(move || rpm(value()))
                                .test_id(&format!("rpm-{id}"))
                                .text_size(|| adjusted(27.0, 21.0))
                                .tabular_nums()
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .child(text("RPM").text_size(|| adjusted(19.0, 14.0))),
                )
                .child(when(
                    move || dark() && fraction().is_some(),
                    move || {
                        view()
                            .mt(px(8.0))
                            .w(|| adjusted(157.0, 112.0))
                            .child(ui::meter("转速占比", move || {
                                100.0 * fraction().unwrap_or_default()
                            }))
                    },
                )),
        )
}

fn fans(store: Store) -> View {
    let ids = computed(move || {
        store
            .frame
            .with(|f| f.fans.keys().copied().collect::<Vec<_>>())
    });
    let page = move || {
        let first = store.bank.get() * 3;
        ids.with(|all| all.iter().skip(first).take(3).copied().collect::<Vec<_>>())
    };
    ui::pane()
        .h(|| {
            relative(match compact() {
                true => 0.30,
                false => 0.345,
            })
        })
        .pt(|| adjusted(15.0, 10.0))
        .pb(|| adjusted(20.0, 10.0))
        .px(|| adjusted(18.0, 10.0))
        .child(
            row()
                .gap(px(16.0))
                .px(px(4.0))
                .child(title("风扇"))
                .child(when(
                    move || ids.with(|list| list.len() > 3),
                    move || {
                        row()
                            .gap_1()
                            .child(
                                ui::icon_button(Icon::Left, "上一组")
                                    .disabled(move || store.bank.get() == 0)
                                    .on_press(move || store.bank.update(|bank| *bank -= 1)),
                            )
                            .child(ui::hint(move || {
                                format!(
                                    "{} / {}",
                                    store.bank.get() + 1,
                                    ids.with(|list| list.len().div_ceil(3))
                                )
                            }))
                            .child(
                                ui::icon_button(Icon::Right, "下一组")
                                    .disabled(move || {
                                        (store.bank.get() + 1) * 3 >= ids.with(Vec::len)
                                    })
                                    .on_press(move || store.bank.update(|bank| *bank += 1)),
                            )
                    },
                ))
                .child(view().flex_1())
                .child(
                    text(move || store.frame.with(|f| f.control_status()))
                        .text_size(|| adjusted(16.0, 14.0))
                        .text_color(|| theme().foreground.opacity(0.86)),
                )
                .child(
                    ui::action("调整风扇")
                        .test_id("edit-fans")
                        .disabled(move || {
                            store
                                .frame
                                .with(|f| f.idle() && !f.dell() && f.fans.is_empty())
                        })
                        .on_press(move || store.open(Page::Fans)),
                ),
        )
        .child(
            when(
                move || ids.with(Vec::is_empty),
                move || {
                    row().flex_1().justify_center().child(ui::hint(move || {
                        store.frame.with(|f| match f.unavailable.is_empty() {
                            true => "正在读取风扇…".into(),
                            false => f.unavailable.clone(),
                        })
                    }))
                },
            )
            .otherwise(move || {
                row()
                    .flex_1()
                    .items_stretch()
                    .pt(|| adjusted(18.0, 8.0))
                    .pb(|| adjusted(8.0, 2.0))
                    .child(each(
                        page,
                        |id| *id,
                        move |id, index| {
                            row()
                                .flex_1()
                                .child(when(move || index.get() > 0, || ui::vertical().h_full()))
                                .child(group(store, id.get_untracked()))
                        },
                    ))
            }),
        )
}

pub fn home(store: Store) -> View {
    view()
        .flex_1()
        .px(|| adjusted(14.0, 10.0))
        .pb(|| adjusted(14.0, 10.0))
        .child(machine_header(store))
        .child(
            view()
                .flex_1()
                .flex_row()
                .gap(px(9.0))
                .mb(px(10.0))
                .child(temperatures(store))
                .child(computer(store)),
        )
        .child(fans(store))
}
