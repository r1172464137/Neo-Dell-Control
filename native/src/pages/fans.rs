use super::home::rpm;
use crate::{
    fan::{Curve, Layout, Plan, Speed, Target},
    model::{Command, Thermal},
    store::{Page, Store},
    ui::{self, Icon, chart, icon, row},
};
use nsh_base::{
    SelectItem, SliderValue,
    plot::{AxisPlacement, Curve as Interpolation, TickFormat, grid, line, plot},
    theme,
};
use nsh_core::{
    element::{RowAccessor, Rows},
    prelude::*,
};
use std::collections::BTreeMap;

fn fixed(store: Store, id: u8) -> View {
    let levels = store.layout.with_untracked(|l| l.tables[&id].clone());
    let allow_rpm = store.layout.with_untracked(|l| l.continuous(id));
    let max = *levels.last().unwrap();
    let speed = move || {
        store.fixed.with(|p| match &p.targets[&id] {
            Target::Fixed(speed) => *speed,
            _ => unreachable!(),
        })
    };
    let update = move |speed| {
        store.fixed.update(|plan| {
            plan.targets.insert(id, Target::Fixed(speed));
        })
    };
    let label = format!("风扇 {id}");
    let control = ui::combo(
        "目标档位",
        move || {
            let mut entries: Vec<_> = levels
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != 0 || levels[0] < levels[1])
                .map(|(index, &value)| {
                    SelectItem::new(
                        index.to_string(),
                        format!("{index} 档   ·   {} RPM", rpm(Some(value))),
                    )
                })
                .collect();
            if allow_rpm {
                entries.push(SelectItem::new("rpm", "目标 RPM"));
            }
            entries
        },
        move || match speed() {
            Speed::Level(n) => n.to_string(),
            Speed::Rpm(_) => "rpm".into(),
        },
        move |key| match key {
            "rpm" => update(Speed::Rpm(
                store.layout.with(|l| speed().nominal(&l.tables[&id])),
            )),
            _ => update(Speed::Level(key.parse().unwrap())),
        },
    )
    .w(px(196.0))
    .test_id(&format!("stage-{id}"));
    view()
        .gap_2()
        .child(
            row()
                .gap_3()
                .min_h(px(44.0))
                .child(icon(Icon::Fan, 25.0))
                .child(
                    text(label.clone())
                        .w(px(72.0))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    text(move || {
                        store.frame.with(|f| {
                            let fan = f.fans.get(&id);
                            let value = rpm(fan.and_then(|f| f.rpm));
                            match fan.is_some_and(|f| f.limited) {
                                true => format!("{value} RPM   ·   已达固件下限"),
                                false => format!("{value} RPM"),
                            }
                        })
                    })
                    .tabular_nums()
                    .flex_1(),
                )
                .child(control),
        )
        .child(when(
            move || matches!(speed(), Speed::Rpm(_)),
            move || {
                let desired = move || match speed() {
                    Speed::Rpm(value) => value,
                    _ => 0,
                };
                row()
                    .gap_4()
                    .pl(px(37.0))
                    .child(
                        ui::rail(
                            label.clone(),
                            0.0,
                            max.into(),
                            10.0,
                            move || SliderValue::Single(desired().into()),
                            move |v| update(Speed::Rpm(v.end() as u16)),
                        )
                        .flex_1(),
                    )
                    .child(
                        text(move || format!("{} RPM", rpm(Some(desired()))))
                            .tabular_nums()
                            .text_right()
                            .w(px(112.0))
                            .text_color(|| theme().primary),
                    )
            },
        ))
}

#[derive(Clone, Copy)]
struct Editor {
    store: Store,
    id: u8,
    point: Signal<usize>,
    max: u16,
}

impl Editor {
    fn map(self) -> Curve {
        self.store
            .curves
            .with(|plan| match &plan.targets[&self.id] {
                Target::Curve(map) => map.clone(),
                _ => unreachable!(),
            })
    }

    fn replace(self, map: Curve) {
        self.store.curves.update(|plan| {
            plan.targets.insert(self.id, Target::Curve(map));
        });
    }

    fn default_map(self, continuous: bool) -> Curve {
        self.store
            .layout
            .with(|l| Curve::preset(&l.tables[&self.id], continuous))
    }

    fn change(self, index: usize, temp: i32, value: i32) {
        let mut map = self.map();
        self.store
            .layout
            .with(|l| map.move_point(&l.tables[&self.id], index, temp, value));
        self.replace(map);
    }

    fn nudge(self, index: usize, key: &str) {
        let map = self.map();
        let temp = i32::from(map.temps[index]);
        let speed = i32::from(map.speeds[index]);
        let step = |up: bool| {
            if map.continuous {
                return match up {
                    true => speed + 10,
                    false => speed - 10,
                };
            }
            self.store.layout.with(|l| {
                let values = &l.tables[&self.id][1..];
                let next = match up {
                    true => values.iter().find(|&&v| i32::from(v) > speed),
                    false => values.iter().rev().find(|&&v| i32::from(v) < speed),
                };
                next.copied().map_or(speed, i32::from)
            })
        };
        match key {
            "ArrowLeft" => self.change(index, temp - 1, speed),
            "ArrowRight" => self.change(index, temp + 1, speed),
            "ArrowUp" => self.change(index, temp, step(true)),
            "ArrowDown" => self.change(index, temp, step(false)),
            _ => {}
        }
    }

    fn handle(self, index: usize, dimensions: Signal<Size<Points>>) -> View {
        let start = stored((0.0, 0.0));
        let chosen = move || self.point.get() == index;
        view()
            .absolute()
            .size(px(26.0))
            .ml(-px(13.0))
            .mt(-px(13.0))
            .test_id(&format!("point-{index}"))
            .left(move || relative((f32::from(self.map().temps[index]) - 20.0) / 70.0))
            .top(move || relative(1.0 - f32::from(self.map().speeds[index]) / f32::from(self.max)))
            .items_center()
            .justify_center()
            .focusable(true)
            .role(AccessibilityRole::Button)
            .label(move || {
                format!(
                    "{} °C，{} RPM",
                    self.map().temps[index],
                    self.map().speeds[index]
                )
            })
            .on_focus(move || self.point.set(index))
            .on_key_down(move |event: &KeyEvent| self.nudge(index, &event.key))
            .claim_touches(TouchClaim::on_start())
            .keep_touches(true)
            .on_responder_grant(move |_: &ResponderEvent| {
                self.point.set(index);
                let map = self.map();
                start.replace((f32::from(map.temps[index]), f32::from(map.speeds[index])));
            })
            .on_responder_move(move |event: &ResponderEvent| {
                let (t, rpm) = start.with(|s| *s);
                let size = dimensions.get();
                let new_t = t + event.gesture.delta.x.0 * 70.0 / size.width.0;
                let new_rpm = rpm - event.gesture.delta.y.0 * f32::from(self.max) / size.height.0;
                self.change(
                    index,
                    new_t.round() as i32,
                    (new_rpm / 10.0).round() as i32 * 10,
                );
            })
            .child(
                view()
                    .size(move || {
                        px(match chosen() {
                            true => 15.0,
                            false => 12.0,
                        })
                    })
                    .rounded_full()
                    .bg(move || match chosen() {
                        true => theme().primary,
                        false => theme().popover,
                    })
                    .border_2()
                    .border_color(|| theme().primary)
                    .shadow_sm()
                    .pointer_events(PointerEvents::None),
            )
    }

    fn graph(self) -> View {
        let size_signal = signal(size(px(0.0), px(0.0)));
        let source = move || {
            let curve = self.map();
            let mut x = vec![20.0];
            let mut y = vec![curve.speeds[0].into()];
            x.extend(curve.temps.map(f64::from));
            y.extend(curve.speeds.map(f64::from));
            x.push(90.0);
            y.push(f64::from(self.max));
            Rows::from_columns(x.len(), [("c".into(), x), ("rpm".into(), y)])
        };
        let x_ticks = vec![20., 30., 40., 50., 60., 70., 80., 90.];
        let y_ticks: Vec<_> = (0..=4)
            .map(|i| f64::from(self.max) * f64::from(i) / 4.0)
            .collect();
        let graph = plot()
            .absolute()
            .inset_0()
            .interactive(false)
            .accessibility_label("风扇目标曲线")
            .x(RowAccessor::key("c"))
            .y(RowAccessor::key("rpm"))
            .data(source)
            .x_scale(chart::linear(20.0, 90.0))
            .y_scale(chart::linear(0.0, self.max.into()))
            .child(
                grid()
                    .x(x_ticks.clone())
                    .y(y_ticks.clone())
                    .stroke_color(|| ui::tone("graph-grid")),
            )
            .child(
                chart::axis(AxisPlacement::Bottom)
                    .tick_values(x_ticks)
                    .format(TickFormat::from_fn(|t, _| format!("{t:.0} °C").into())),
            )
            .child(
                line()
                    .curve(move || match self.map().continuous {
                        true => Interpolation::Linear,
                        false => Interpolation::StepAfter,
                    })
                    .stroke_color(|| theme().primary)
                    .stroke_width(px(2.0)),
            );
        let peak = move || {
            self.store
                .frame
                .with(|frame| frame.peak().unwrap_or(20).clamp(20, 90))
        };
        view()
            .ml(px(45.0))
            .mr(px(14.0))
            .mt(px(13.0))
            .mb(px(30.0))
            .h(|| px((window().height.0 - 476.0).clamp(132.0, 315.0)))
            .on_layout(move |rect: &Bounds<Points>| size_signal.set(rect.size))
            .child(graph)
            .children(y_ticks.into_iter().enumerate().map(|(i, value)| {
                view()
                    .absolute()
                    .right(relative(1.0))
                    .pr(px(8.0))
                    .top(relative(1.0 - i as f32 / 4.0))
                    .mt(-px(9.0))
                    .h(px(18.0))
                    .w(px(48.0))
                    .justify_center()
                    .child(
                        ui::hint(format!("{value:.0}"))
                            .text_right()
                            .tabular_nums()
                            .text_size(px(12.0)),
                    )
            }))
            .child(when(
                move || self.store.frame.with(|f| f.peak().is_some()),
                move || {
                    view()
                        .absolute()
                        .w(px(1.0))
                        .h_full()
                        .bg(|| theme().muted_foreground)
                        .left(move || relative(f32::from(peak() - 20) / 70.0))
                },
            ))
            .children((0..7).map(move |i| self.handle(i, size_signal)))
    }

    fn view(self, alternatives: Stored<BTreeMap<u8, Curve>>) -> View {
        let node = move || self.point.get();
        let temp = move || self.map().temps[node()];
        let speed = move || self.map().speeds[node()];
        let can_rpm = self.store.layout.with_untracked(|l| l.continuous(self.id));
        let change_kind = move |smooth| {
            let current = self.map();
            if current.continuous != smooth {
                let alternate = alternatives.with(|cache| cache.insert(self.id, current));
                self.replace(
                    alternate
                        .filter(|curve| curve.continuous == smooth)
                        .unwrap_or_else(|| self.default_map(smooth)),
                );
            }
        };
        view()
            .gap_3()
            .child(
                row()
                    .gap_3()
                    .child(when(
                        move || can_rpm,
                        move || {
                            ui::segments(
                                &[(false, "按档位"), (true, "按转速")],
                                move || self.map().continuous,
                                change_kind,
                            )
                        },
                    ))
                    .child(view().flex_1())
                    .child(ui::hint(move || {
                        self.store.frame.with(|frame| {
                            let actual = rpm(frame.fans.get(&self.id).and_then(|f| f.rpm));
                            let peak = frame.peak().map_or("—".into(), |t| format!("{t} °C"));
                            format!("最高温度 {peak}      实测 {actual} RPM")
                        })
                    }))
                    .child(
                        ui::icon_button(Icon::Refresh, "重置曲线").on_press(move || {
                            self.replace(self.default_map(self.map().continuous))
                        }),
                    ),
            )
            .child(self.graph())
            .child(
                row()
                    .gap_3()
                    .child(
                        ui::icon_button(Icon::Left, "上一个点")
                            .disabled(move || node() == 0)
                            .on_press(move || self.point.set(node() - 1)),
                    )
                    .child(text(move || format!("{} / 7", node() + 1)).tabular_nums())
                    .child(
                        ui::icon_button(Icon::Right, "下一个点")
                            .disabled(move || node() == 6)
                            .on_press(move || self.point.set(node() + 1)),
                    )
                    .child(
                        ui::rail(
                            "温度",
                            20.0,
                            90.0,
                            1.0,
                            move || SliderValue::Single(temp().into()),
                            move |next| self.change(node(), next.end() as i32, speed().into()),
                        )
                        .flex_1(),
                    )
                    .child(
                        text(move || format!("{} °C", temp()))
                            .w(px(52.0))
                            .tabular_nums(),
                    )
                    .child(
                        ui::rail(
                            "目标转速",
                            0.0,
                            self.max.into(),
                            10.0,
                            move || SliderValue::Single(speed().into()),
                            move |next| self.change(node(), temp().into(), next.end() as i32),
                        )
                        .flex_1()
                        .disabled(move || node() == 6),
                    )
                    .child(
                        text(move || format!("{} RPM", rpm(Some(speed()))))
                            .w(px(90.0))
                            .tabular_nums()
                            .text_right(),
                    ),
            )
    }
}

fn curves(store: Store, layout: &Layout) -> View {
    let choices = layout
        .tables
        .keys()
        .map(|id| SelectItem::new(id.to_string(), format!("风扇 {id}")))
        .collect::<Vec<_>>();
    let fan = signal(*layout.tables.keys().next().unwrap());
    let alternatives = stored(BTreeMap::new());
    ui::group()
        .child(
            row()
                .gap_4()
                .child(
                    ui::combo(
                        "编辑风扇",
                        move || choices.clone(),
                        move || fan.get().to_string(),
                        move |key| fan.set(key.parse().unwrap()),
                    )
                    .w(px(126.0)),
                )
                .child(ui::hint("拖动控制点，或选中后用方向键调整")),
        )
        .child(dynamic(move || {
            let id = fan.get();
            untracked(move || {
                let max = store
                    .layout
                    .with_untracked(|l| *l.tables[&id].last().unwrap());
                Editor {
                    store,
                    id,
                    max,
                    point: signal(3),
                }
                .view(alternatives)
            })
        }))
}

pub fn apply(store: Store, plan: Plan, mode: Option<Thermal>) {
    let layout = store.layout.get();
    let stop = plan.has_stop();
    let unverified = plan.targets.iter().any(|(&id, target)| {
        let continuous = match target {
            Target::Fixed(speed) => matches!(speed, Speed::Rpm(_)),
            Target::Curve(curve) => curve.continuous,
        };
        continuous && !layout.measured(id)
    });
    let submit = move || store.send(Command::Apply(Box::new(layout), plan, mode));
    if store.frame.with(|f| f.session.active) && !stop && !unverified && mode.is_none() {
        submit();
        return;
    }
    let mut details = String::from("退出、到时或读数异常时将交还 BIOS。");
    if unverified {
        details.push_str("这款机型的连续调速未经实测，请留意实际转速。");
    }
    if stop {
        details.push_str("当前设置允许风扇停转。");
    }
    if mode.is_some() {
        details.push_str("散热模式会保存在 BIOS 中。");
    }
    ui::confirm(store, "应用风扇设置？", details, submit);
}

fn controls(store: Store, layout: Layout) -> View {
    let selected = move || store.curve_mode.get();
    let mode = ui::segments(
        &[(false, "固定转速"), (true, "温度曲线")],
        selected,
        move |curves| {
            let seconds = store.draft().with(|p| p.seconds);
            store.curve_mode.set(curves);
            store.draft().update(|p| p.seconds = seconds);
        },
    );
    let duration = ui::combo(
        "控制时长",
        || {
            ui::items(&[
                ("0", "不限时"),
                ("30", "30 秒"),
                ("60", "1 分钟"),
                ("300", "5 分钟"),
                ("600", "10 分钟"),
                ("1800", "30 分钟"),
                ("3600", "1 小时"),
            ])
        },
        move || store.draft().with(|p| p.seconds.to_string()),
        move |value| store.draft().update(|p| p.seconds = value.parse().unwrap()),
    )
    .w(px(114.0));
    let fixed_layout = layout.clone();
    ui::stack()
        .child(
            row()
                .gap_3()
                .child(mode)
                .child(view().flex_1())
                .child(ui::hint("控制时长"))
                .child(duration),
        )
        .child(
            when(selected, move || curves(store, &layout)).otherwise(move || {
                ui::group().children(fixed_layout.tables.keys().enumerate().map(|(index, &id)| {
                    view()
                        .gap_2()
                        .child(when(move || index > 0, ui::line))
                        .child(fixed(store, id))
                }))
            }),
        )
        .child(
            row()
                .gap_3()
                .child(
                    ui::hint(move || {
                        match store.draft().with(|p| p.fixed_max(&store.layout.get())) {
                            true => "所有风扇将固定在最高转速",
                            false => "任一 Dell 温度达到 90 °C 时交还 BIOS",
                        }
                    })
                    .flex_1(),
                )
                .child(ui::action("保存为方案").on_press(move || store.open(Page::Profiles)))
                .child(
                    ui::primary(move || match store.frame.with(|f| f.session.active) {
                        true => "应用更改",
                        false => "开始控制",
                    })
                    .test_id("apply-fans")
                    .disabled(move || {
                        store.busy.get() || store.frame.with(|f| f.session.restore_failed)
                    })
                    .on_press(move || apply(store, store.draft().get(), None)),
                ),
        )
}

pub fn page(store: Store) -> View {
    let restore = ui::action("交还 BIOS")
        .test_id("restore")
        .disabled(move || {
            store.busy.get() || store.frame.with(|f| f.idle() && !f.layout.controllable())
        })
        .on_press(move || store.send(Command::Restore));
    let body = dynamic(move || {
        let layout = store.layout.get();
        untracked(move || {
            if layout.controllable() {
                return controls(store, layout);
            }
            ui::group()
                .child(text(move || store.frame.with(|f| f.unavailable.clone())))
                .child(
                    ui::action("检测风扇")
                        .self_start()
                        .disabled(move || store.busy.get())
                        .on_press(move || store.send(Command::Probe)),
                )
        })
    });
    ui::page(
        "风扇控制",
        row()
            .gap_4()
            .child(text(move || store.frame.with(|f| f.control_status())).tabular_nums())
            .child(restore),
        body,
    )
}
