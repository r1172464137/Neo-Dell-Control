use crate::{
    battery::{Battery, Charge, Limits},
    model::{Command, Frame},
    store::Store,
    ui::{self, Icon, chart, row},
};
use chrono::Local;
use nsh_base::{
    SelectItem, SliderValue,
    plot::{AxisPlacement, Curve, TickFormat, grid, line, plot},
    theme,
};
use nsh_core::{
    element::{RowAccessor, Rows},
    prelude::*,
};

fn read(
    store: Store,
    field: fn(&Battery) -> Option<f64>,
    unit: &'static str,
) -> impl Fn() -> String {
    move || {
        store.frame.with(|frame| {
            frame
                .battery
                .as_ref()
                .and_then(field)
                .map_or("—".into(), |value| format!("{value:.1} {unit}"))
        })
    }
}

fn summary(store: Store) -> View {
    let percent = move || {
        store
            .frame
            .with(|f| f.battery.as_ref().and_then(|b| b.percent))
    };
    let state = move || {
        store.frame.with(
            |frame| match (frame.ac, frame.battery.as_ref().and_then(|b| b.watts)) {
                (_, Some(w)) if w < 0.0 => "放电",
                (_, Some(w)) if w > 0.0 => "充电",
                (Some(true), _) => "已接通电源",
                _ => "电池",
            },
        )
    };
    ui::group().child(
        row()
            .gap_5()
            .child(
                view()
                    .w(relative(0.22))
                    .gap_3()
                    .child(
                        row().gap_2().child(ui::icon(Icon::Battery, 27.0)).child(
                            text(move || percent().map_or("—".into(), |p| format!("{p:.0}%")))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(27.0)),
                        ),
                    )
                    .child(ui::meter("电量", move || {
                        percent().unwrap_or_default() as f32
                    }))
                    .child(ui::hint(move || match store.runtime.get() {
                        Some(mins) => format!("预计剩余 {} 小时 {} 分钟", mins / 60, mins % 60),
                        None => state().into(),
                    })),
            )
            .child(ui::vertical().h(px(99.0)))
            .child(
                view()
                    .flex_1()
                    .gap_4()
                    .child(
                        row()
                            .child(ui::metric("健康度", read(store, Battery::health, "%")))
                            .child(ui::metric("满充容量", read(store, |b| b.full_wh, "Wh")))
                            .child(ui::metric("设计容量", read(store, |b| b.design_wh, "Wh")))
                            .child(ui::metric("循环次数", move || {
                                store.frame.with(|f| {
                                    f.battery
                                        .as_ref()
                                        .and_then(|b| b.cycles)
                                        .map_or("—".into(), |cycles| cycles.to_string())
                                })
                            })),
                    )
                    .child(
                        row()
                            .child(ui::metric("剩余电量", read(store, |b| b.now_wh, "Wh")))
                            .child(ui::metric("电池功率", read(store, |b| b.watts, "W")))
                            .child(ui::metric("电压", read(store, |b| b.volts, "V")))
                            .child(ui::metric("适配器额定功率", move || {
                                store.frame.with(|f| {
                                    f.adapter_w.map_or("—".into(), |w| format!("{w} W"))
                                })
                            })),
                    ),
            ),
    )
}

fn describe(charge: Charge) -> String {
    match charge {
        Charge::Custom(start, stop) => format!("低于 {start}% 开始充电，达到 {stop}% 停止"),
        Charge::Standard => "标准充电至 100%".into(),
        Charge::Express => "Dell 快速充电".into(),
    }
}

fn charge_editor(store: Store, limits: Limits) -> View {
    let current = limits.current();
    let bounds = limits.custom;
    let presets = limits.presets();
    let mode = signal(current);
    let thresholds = signal(bounds.map(|c| (c.start, c.stop)));
    let custom = move || thresholds.get().map(|(a, b)| Charge::Custom(a, b));
    let options = presets.clone();
    let mut choices: Vec<_> = options
        .iter()
        .map(|&(label, _)| SelectItem::new(label, label))
        .collect();
    if bounds.is_some() {
        choices.push(SelectItem::new("自定义", "自定义"));
    }
    let key = move |value| {
        options
            .iter()
            .find(|(_, v)| Some(*v) == value)
            .map(|p| p.0)
            .unwrap_or(match value {
                Some(Charge::Custom(..)) => "自定义",
                _ => "",
            })
    };
    let preset = signal(key(current));
    let apply = ui::primary("应用")
        .test_id("apply-charge")
        .disabled(move || {
            mode.get().is_none()
                || mode.get() == current
                || store.busy.get()
                || !store.frame.with(Frame::idle)
        })
        .on_press(move || {
            let target = mode.get().unwrap();
            ui::confirm(
                store,
                "更改充电设置？",
                format!("{}。退出程序后仍会生效。", describe(target)),
                move || store.send(Command::Charge(Some(target))),
            );
        });
    let selector = ui::combo(
        "充电预设",
        move || choices.clone(),
        move || preset.get().to_string(),
        move |label| {
            let choice = presets.iter().find(|(key, _)| *key == label);
            let key = choice.map_or("自定义", |p| p.0);
            let selected = choice.map(|p| p.1).or_else(custom);
            preset.set(key);
            mode.set(selected);
            if let Some(Charge::Custom(start, stop)) = selected {
                thresholds.set(Some((start, stop)));
            }
        },
    )
    .test_id("charge-preset")
    .w(px(145.0));
    let status = current.map(describe).unwrap_or(limits.mode);
    let header = row()
        .gap_3()
        .child(ui::heading("充电设置"))
        .child(ui::hint(format!("当前  {status}")).flex_1())
        .child(selector)
        .child(apply);
    let body = ui::group().child(header);
    let bounds = match bounds {
        Some(bounds) => bounds,
        None => return body,
    };
    body.child(when(
        move || matches!(mode.get(), Some(Charge::Custom(..))),
        move || {
            let pair = move || thresholds.get().unwrap();
            row()
                .gap_4()
                .child(
                    text(move || format!("开始  {}%", pair().0))
                        .tabular_nums()
                        .w(px(85.0)),
                )
                .child(
                    ui::rail(
                        "开始和停止充电百分比",
                        bounds.min_start.into(),
                        bounds.max_stop.into(),
                        1.0,
                        move || SliderValue::Range(pair().0.into(), pair().1.into()),
                        move |value| {
                            let (a, b) = pair();
                            let start = value.start() as u8;
                            let stop = value.end() as u8;
                            let (start, stop) = match start != a {
                                true => (
                                    start.clamp(bounds.min_start, bounds.max_start.min(b - 5)),
                                    b,
                                ),
                                false => {
                                    (a, stop.clamp(bounds.min_stop.max(a + 5), bounds.max_stop))
                                }
                            };
                            thresholds.set(Some((start, stop)));
                            mode.set(custom());
                            preset.set("自定义");
                        },
                    )
                    .flex_1()
                    .test_id("thresholds"),
                )
                .child(
                    text(move || format!("停止  {}%", pair().1))
                        .tabular_nums()
                        .text_right()
                        .w(px(88.0)),
                )
        },
    ))
}

fn charge(store: Store) -> impl IntoElement {
    let idle = computed(move || store.frame.with(Frame::idle));
    dynamic(move || {
        let idle = idle.get();
        let limits = store.limits.get();
        untracked(move || match (idle, limits) {
            (true, Some(limits)) => charge_editor(store, limits),
            (ready, _) => ui::group().child(
                row()
                    .gap_4()
                    .child(ui::heading("充电设置"))
                    .child(
                        ui::hint(move || match (ready, store.busy.get()) {
                            (false, _) => "先将风扇交还 BIOS，再更改充电设置",
                            (_, true) => "正在读取…",
                            _ => "设备未提供可用的充电选项",
                        })
                        .flex_1(),
                    )
                    .child(
                        ui::action("重新读取")
                            .disabled(move || !ready || store.busy.get())
                            .on_press(move || store.send(Command::Charge(None))),
                    ),
            ),
        })
    })
}

fn history(store: Store) -> View {
    let days = signal(90_u32);
    let data = computed(move || {
        let now = Local::now().date_naive();
        let first = now - chrono::Days::new(u64::from(days.get()) - 1);
        store.history.with(|records| {
            records
                .range(first..=now)
                .map(|(&d, &wh)| (d, wh))
                .collect::<Vec<_>>()
        })
    });
    let graph = move || {
        let records = data.get();
        if records.len() < 2 {
            return view()
                .h(px(75.0))
                .items_center()
                .justify_center()
                .child(ui::hint("每天记录一次满充容量，累计两天后显示趋势"));
        }
        let first = records[0].0;
        let (last, full) = records[records.len() - 1];
        let change = full - records[0].1;
        let count = records.len();
        let (x, y): (Vec<_>, Vec<_>) = records
            .iter()
            .map(|(d, wh)| ((*d - first).num_days() as f64, *wh))
            .unzip();
        let end = *x.last().unwrap();
        let step = (end / 5.0).ceil();
        let ticks = (0..=(end / step) as u32)
            .map(|i| f64::from(i) * step)
            .collect::<Vec<_>>();
        let low = y.iter().copied().fold(f64::INFINITY, f64::min).floor() - 0.5;
        let high = y.iter().copied().fold(0.0, f64::max).ceil() + 0.5;
        let y_ticks = (0..=3)
            .map(|i| low + (high - low) * f64::from(i) / 3.0)
            .collect::<Vec<_>>();
        let rows = Rows::from_columns(count, [("day".into(), x), ("wh".into(), y)]);
        let current = signal(count - 1);
        let label = move || {
            let (date, value) = records[current.get()];
            format!("{}    {value:.2} Wh", date.format("%Y/%m/%d"))
        };
        view()
            .gap_2()
            .child(
                row()
                    .justify_between()
                    .child(ui::hint(format!(
                        "{} – {}      {change:+.2} Wh",
                        first.format("%m/%d"),
                        last.format("%m/%d")
                    )))
                    .child(text(label).tabular_nums()),
            )
            .child(
                view()
                    .ml(px(53.0))
                    .mb(px(23.0))
                    .mr(px(4.0))
                    .h(px(148.0))
                    .focusable(true)
                    .test_id("capacity")
                    .on_key_down(move |e: &KeyEvent| match e.key.as_ref() {
                        "ArrowLeft" => current.update(|i| *i = i.saturating_sub(1)),
                        "ArrowRight" => current.update(|i| *i = (*i + 1).min(count - 1)),
                        _ => {}
                    })
                    .child(
                        plot()
                            .data(rows)
                            .flex_1()
                            .x(RowAccessor::key("day"))
                            .x_scale(chart::linear(0.0, end))
                            .y(RowAccessor::key("wh"))
                            .y_scale(chart::linear(low, high))
                            .interactive(true)
                            .accessibility_label("每日满充容量")
                            .on_hover_change(move |index: &Option<u32>| {
                                if let Some(i) = index {
                                    current.set(*i as usize);
                                }
                            })
                            .cross_line_style(|s| s.w(px(1.0)).bg(|| theme().muted_foreground))
                            .dot_style(|s| s.size(px(8.0)).rounded_full())
                            .child(
                                grid()
                                    .y(y_ticks.clone())
                                    .stroke_color(|| ui::tone("graph-grid")),
                            )
                            .child(
                                chart::axis(AxisPlacement::Left)
                                    .tick_values(y_ticks)
                                    .format(TickFormat::from_fn(|v, _| {
                                        format!("{v:.1} Wh  ").into()
                                    })),
                            )
                            .child(
                                chart::axis(AxisPlacement::Bottom)
                                    .tick_values(ticks)
                                    .format(TickFormat::from_fn(move |v, _| {
                                        let date = first + chrono::Days::new(v as u64);
                                        date.format("%m/%d").to_string().into()
                                    })),
                            )
                            .child(
                                line()
                                    .curve(Curve::Linear)
                                    .stroke_color(|| theme().chart_1)
                                    .stroke_width(px(2.0)),
                            ),
                    ),
            )
    };
    ui::group()
        .child(
            row()
                .justify_between()
                .child(ui::heading("满充容量"))
                .child(ui::segments(
                    &[(30, "30 天"), (90, "90 天"), (365, "365 天")],
                    move || days.get(),
                    move |n| days.set(n),
                )),
        )
        .child(dynamic(graph))
}

pub fn page(store: Store) -> View {
    let has_battery = computed(move || store.frame.with(|f| f.battery.is_some()));
    let power = ui::group()
        .child(
            row()
                .gap_5()
                .child(ui::heading("功耗"))
                .child(view().flex_1())
                .children(["CPU", "GPU"].into_iter().map(|name| {
                    let cpu = name == "CPU";
                    row()
                        .gap_2()
                        .child(
                            view()
                                .size(px(10.0))
                                .rounded(px(2.0))
                                .bg(move || match cpu {
                                    true => theme().chart_1,
                                    false => theme().chart_2,
                                }),
                        )
                        .child(
                            text(move || {
                                store.frame.with(|f| {
                                    let watts = match cpu {
                                        true => f.cpu_w,
                                        false => f.gpu_w,
                                    };
                                    watts.map_or(format!("{name}  —"), |w| {
                                        format!("{name}  {w:.1} W")
                                    })
                                })
                            })
                            .tabular_nums(),
                        )
                })),
        )
        .child(view().h(px(176.0)).child(chart::history(store, true)))
        .child(when(
            move || store.frame.with(|f| f.rails.iter().any(Option::is_some)),
            move || {
                row().children(
                    ["处理器核心", "非核心", "内存"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, label)| {
                            ui::metric(label, move || {
                                store.frame.with(|f| {
                                    f.rails[i].map_or("—".into(), |watts| format!("{watts:.1} W"))
                                })
                            })
                        }),
                )
            },
        ));
    ui::page(
        "电源和电池",
        ui::hint(move || {
            store.frame.with(|f| match f.ac {
                Some(true) => "已接通电源",
                Some(false) => "电池供电",
                None => "",
            })
        }),
        ui::stack()
            .child(
                when(
                    move || has_battery.get(),
                    move || ui::stack().child(summary(store)).child(charge(store)),
                )
                .otherwise(|| ui::group().child(ui::hint("未检测到电池"))),
            )
            .child(power)
            .child(when(move || has_battery.get(), move || history(store))),
    )
}
