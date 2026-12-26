use super::{hint, row, tone};
use crate::{model::Point, store::Store};
use nsh_base::{
    plot::{AreaY0, AxisPlacement, Scale, TickFormat, area, grid, line, plot, plot_axis},
    theme,
};
use nsh_core::{
    element::{RowAccessor, Rows},
    prelude::*,
};

pub fn linear(low: f64, high: f64) -> Scale {
    Scale::Linear {
        domain: Some([low, high]),
        reverse: false,
    }
}

pub fn axis(place: AxisPlacement) -> nsh_base::plot::PlotAxisElement {
    plot_axis()
        .placement(place)
        .label_class("text-xs text-muted-foreground")
        .tick_class("stroke-input")
        .line_class("stroke-input")
}

pub fn popup(content: impl IntoElement) -> View {
    row()
        .px_2()
        .py_1()
        .gap_3()
        .border_1()
        .border_color(|| theme().input)
        .bg(|| theme().popover)
        .text_color(|| theme().foreground)
        .rounded(px(5.0))
        .child(content)
}

fn channels(sample: &Point, power: bool) -> (Option<f64>, Option<f64>) {
    match power {
        true => (sample.cpu_w, sample.gpu_w),
        false => (sample.cpu, sample.gpu),
    }
}

pub fn history(store: Store, power: bool) -> View {
    let span = move || f64::from(store.prefs.with(|p| p.period));
    let visible = computed(move || {
        let period = span();
        store.samples.with(|points| {
            let end = points.back().map_or(0.0, |p| p.at);
            points
                .iter()
                .filter(|p| end - p.at <= period)
                .copied()
                .collect::<Vec<_>>()
        })
    });
    let bounds = computed(move || {
        let (low, high) = visible.with(|points| {
            points
                .iter()
                .flat_map(|sample| {
                    let (cpu, gpu) = channels(sample, power);
                    [cpu, gpu].into_iter().flatten()
                })
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), value| {
                    (min.min(value), max.max(value))
                })
        });
        if !high.is_finite() {
            return match power {
                true => (0.0, 60.0),
                false => (30.0, 80.0),
            };
        }
        if power {
            return (0.0, (high / 10.0).ceil().max(2.0) * 10.0);
        }
        let bottom = ((low - 1.0) / 10.0).floor().max(0.0) * 10.0;
        let top = (((high + 2.0) / 10.0).ceil() * 10.0).max(bottom + 30.0);
        (bottom, top)
    });
    let y_ticks = move || {
        let (low, high) = bounds.get();
        let step = match (high - low, dark()) {
            (range, _) if range > 70.0 => (range / 50.0).ceil() * 10.0,
            (range, true) if range <= 40.0 && !super::compact() => 5.0,
            (range, _) if range < 25.0 => 5.0,
            _ => 10.0,
        };
        (0..=((high - low) / step) as usize)
            .map(|i| low + i as f64 * step)
            .collect::<Vec<_>>()
    };
    let x_ticks = move || {
        let count = match (dark(), super::compact()) {
            (true, false) => 6,
            (true, true) => 4,
            _ => 1,
        };
        (0..=count)
            .map(|i| span() * f64::from(i) / f64::from(count))
            .collect::<Vec<_>>()
    };
    let rows = computed(move || {
        visible.with(|samples| {
            let end = samples.last().map_or(0.0, |p| p.at);
            let start = end - span();
            let mut times = Vec::with_capacity(samples.len());
            let mut cpu = Vec::with_capacity(samples.len());
            let mut gpu = Vec::with_capacity(samples.len());
            for sample in samples {
                let (c, g) = channels(sample, power);
                times.push(sample.at - start);
                cpu.push(c.unwrap_or(f64::NAN));
                gpu.push(g.unwrap_or(f64::NAN));
            }
            Rows::from_columns(
                samples.len(),
                [
                    ("time".into(), times),
                    ("cpu".into(), cpu),
                    ("gpu".into(), gpu),
                ],
            )
        })
    });
    let unit = match power {
        true => "W",
        false => "°C",
    };
    let selected = signal(None::<u32>);
    let tooltip_text = move || {
        let point = selected
            .get()
            .and_then(|index| visible.with(|samples| samples.get(index as usize).copied()));
        point
            .map(|point| {
                let (c, g) = channels(&point, power);
                [("CPU", c), ("GPU", g)]
                    .into_iter()
                    .filter_map(|(name, value)| value.map(|v| format!("{name}  {v:.0} {unit}")))
                    .collect::<Vec<_>>()
                    .join("    ")
            })
            .unwrap_or_default()
    };
    let blank = move || {
        visible.with(|samples| {
            !samples.iter().any(|p| {
                let (cpu, gpu) = channels(p, power);
                cpu.is_some() || gpu.is_some()
            })
        })
    };
    let chart = plot()
        .data(move || rows.get())
        .flex_1()
        .interactive(true)
        .accessibility_label(match power {
            true => "处理器和显卡功耗",
            false => "处理器和显卡温度",
        })
        .x(RowAccessor::key("time"))
        .x_scale(move || linear(0.0, span()))
        .y_scale(move || {
            let (low, high) = bounds.get();
            linear(low, high)
        })
        .on_hover_change(move |index: &Option<u32>| selected.set(*index))
        .tooltip_content(popup(text(tooltip_text).text_size(px(13.0)).tabular_nums()))
        .cross_line_style(|s| s.w(px(1.0)).bg(|| theme().muted_foreground.opacity(0.65)))
        .dot_style(|s| {
            s.size(px(9.0))
                .rounded_full()
                .border_1()
                .border_color(|| theme().popover)
        })
        .child(
            grid()
                .x(move || match dark() {
                    true => x_ticks(),
                    false => Vec::new(),
                })
                .y(y_ticks)
                .stroke_width(px(0.8))
                .stroke_color(|| tone("graph-grid")),
        )
        .child(
            axis(AxisPlacement::Left)
                .tick_values(y_ticks)
                .format(TickFormat::from_fn(move |v, _| {
                    format!("{v:.0} {unit}").into()
                })),
        )
        .child(
            axis(AxisPlacement::Bottom)
                .tick_values(x_ticks)
                .format(move || {
                    let seconds = span();
                    let detailed = dark();
                    TickFormat::from_fn(move |v, _| {
                        let left = (seconds - v).round() as u32;
                        match (detailed, left) {
                            (true, _) => format!("{}:{:02}", left / 60, left % 60).into(),
                            (_, 0) => "现在".into(),
                            _ => format!("{} 分钟前", left / 60).into(),
                        }
                    })
                }),
        )
        .child(
            area()
                .y1(RowAccessor::key("cpu"))
                .y0(move || AreaY0::Value(bounds.get().0))
                .fill_color(|| theme().chart_1.opacity(0.105)),
        )
        .child(
            area()
                .y1(RowAccessor::key("gpu"))
                .y0(move || AreaY0::Value(bounds.get().0))
                .fill_color(|| theme().chart_2.opacity(0.115)),
        )
        .child(
            line()
                .y(RowAccessor::key("cpu"))
                .stroke_color(|| theme().chart_1)
                .stroke_width(px(1.8)),
        )
        .child(
            line()
                .y(RowAccessor::key("gpu"))
                .stroke_color(|| theme().chart_2)
                .stroke_width(px(1.75)),
        );
    view()
        .flex_1()
        .min_h(px(0.0))
        .ml(px(40.0))
        .mr(px(3.0))
        .mb(px(17.0))
        .child(chart)
        .child(when(blank, move || {
            view()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .child(popup(hint(match power {
                    true => "暂无功耗读数",
                    false => "暂无温度读数",
                })))
        }))
}
