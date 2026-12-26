pub mod chart;
mod icons;

pub use icons::{Icon, icon};
use nsh_base::{
    ButtonElement, SelectElement, SelectEntry, SelectItem, SliderElement, SliderValue,
    SwitchElement, alert_dialog, button, progress, select, slider, switch, tab, tabs, theme,
    tooltip,
};
use nsh_core::prelude::*;

pub fn tone(name: &str) -> AdaptiveColor {
    theme().color(name).expect("missing theme color")
}

pub fn duration() -> f32 {
    match reduce_motion() {
        true => 0.0,
        false => theme().number("motion-fast").unwrap(),
    }
}

pub fn compact() -> bool {
    window().width.0 < 935.0 || window().height.0 < 620.0
}

pub fn row() -> View {
    view().flex_row().items_center()
}

pub fn pane() -> View {
    view()
        .rounded(px(8.0))
        .bg(|| theme().card)
        .border_1()
        .border_color(|| theme().border)
        .overflow_hidden()
}

pub fn group() -> View {
    pane().p(px(18.0)).gap(px(14.0)).flex_shrink_0()
}

pub fn page(title: &'static str, actions: impl IntoElement, content: impl IntoElement) -> View {
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(
            row()
                .h(px(64.0))
                .px(px(22.0))
                .justify_between()
                .child(
                    text(title)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(25.0)),
                )
                .child(actions),
        )
        .child(
            scroll()
                .flex_1()
                .child(view().px(px(20.0)).pb(px(22.0)).child(content)),
        )
}

pub fn stack() -> View {
    view().gap(px(12.0))
}

pub fn heading(title: impl IntoReactive<SharedString>) -> Text {
    text(title)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(20.0))
}

pub fn hint(title: impl IntoReactive<SharedString>) -> Text {
    text(title)
        .text_size(px(13.0))
        .text_color(|| theme().muted_foreground)
}

pub fn line() -> View {
    view().h(px(1.0)).bg(|| tone("divider")).flex_shrink_0()
}

pub fn vertical() -> View {
    view().w(px(1.0)).bg(|| theme().input).flex_shrink_0()
}

pub fn field(title: impl IntoReactive<SharedString>, control: impl IntoElement) -> View {
    row()
        .gap(px(12.0))
        .justify_between()
        .child(text(title).flex_shrink(1.0))
        .child(control)
}

pub fn metric(
    title: impl IntoReactive<SharedString>,
    value: impl IntoReactive<SharedString>,
) -> View {
    view().gap(px(5.0)).flex_1().child(hint(title)).child(
        text(value)
            .tabular_nums()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(18.0)),
    )
}

fn surface() -> ButtonElement {
    button()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .min_h(px(34.0))
        .flex_shrink_0()
        .rounded(|| theme().radius)
        .transition_colors()
        .duration(duration)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
        .disabled_style(|s| s.opacity(0.48))
}

pub fn action(title: impl IntoReactive<SharedString>) -> ButtonElement {
    surface()
        .px(px(16.0))
        .border_1()
        .border_color(|| theme().input)
        .bg(|| theme().secondary)
        .hover(|s| s.bg(|| tone("hover-control")))
        .active(|s| s.bg(|| tone("control-pressed")))
        .child(text(title).text_size(px(15.0)))
}

pub fn primary(title: impl IntoReactive<SharedString>) -> ButtonElement {
    surface()
        .px(px(18.0))
        .bg(|| theme().primary)
        .text_color(|| theme().primary_foreground)
        .hover(|s| s.opacity(0.90))
        .active(|s| s.opacity(0.80))
        .child(text(title).font_weight(FontWeight::MEDIUM))
}

pub fn tool(title: &'static str) -> ButtonElement {
    surface()
        .min_w(px(34.0))
        .hover(|s| s.bg(|| theme().accent))
        .active(|s| s.bg(|| tone("control-pressed")))
        .accessibility_label(title)
        .tooltip(
            tooltip()
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_sm()
                .child(
                    text(title)
                        .text_color(|| theme().foreground)
                        .text_size(px(12.0)),
                ),
        )
}

pub fn icon_button(name: Icon, title: &'static str) -> ButtonElement {
    tool(title).child(icon(name, 17.0))
}

pub fn combo(
    label: &'static str,
    options: impl Fn() -> Vec<SelectItem> + 'static,
    current: impl Fn() -> String + Copy + 'static,
    change: impl Fn(&str) + 'static,
) -> SelectElement {
    let items = computed(options);
    let title = move || {
        let key = current();
        items.with(|items| {
            items
                .iter()
                .find(|item| item.value.as_ref() == key)
                .map(|item| item.title.clone())
                .unwrap_or_else(|| "—".into())
        })
    };
    select()
        .items(move || items.get())
        .value(move || Some(SharedString::from(current())))
        .on_change(move |value: &Option<SharedString>| {
            if let Some(value) = value {
                change(value);
            }
        })
        .accessibility_label(label)
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1().gap_1()
                .rounded(px(7.0))
                .bg(|| theme().popover)
                .text_color(|| theme().foreground)
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .item_class("rounded focus:bg-accent hover:bg-accent selected:bg-sidebar-accent disabled:opacity-50")
        .render_item(|entry: &SelectEntry| {
            row().min_h(px(32.0)).px_3().child(text(entry.title.clone()).text_size(px(14.0)))
        })
        .disabled_style(|s| s.opacity(0.54))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
        .trigger(
            row()
                .h(px(34.0))
                .rounded(|| theme().radius)
                .px(px(11.0))
                .gap(px(10.0))
                .justify_between()
                .bg(|| theme().secondary)
                .border_1()
                .border_color(|| theme().input)
                .transition_colors()
                .duration(duration)
                .hover(|s| s.bg(|| tone("hover-control")))
                .active(|s| s.bg(|| tone("control-pressed")))
                .child(text(title).text_size(px(15.0)).truncate().flex_shrink(1.0))
                .child(icon(Icon::Down, 16.0)),
        )
}

pub fn items(values: &[(&str, &str)]) -> Vec<SelectItem> {
    values
        .iter()
        .map(|&(key, label)| SelectItem::new(key.to_owned(), label.to_owned()))
        .collect()
}

pub fn toggle(
    label: &'static str,
    checked: impl Fn() -> bool + 'static,
    change: impl Fn(bool) + 'static,
) -> SwitchElement {
    switch()
        .accessibility_label(label)
        .checked(checked)
        .on_change(move |value: &bool| change(*value))
        .disabled_style(|s| s.opacity(0.5))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
        .track_style(|s| {
            s.w(px(42.0))
                .p(px(4.0))
                .border_1()
                .border_color(|| theme().muted_foreground)
                .rounded_full()
                .transition_colors()
                .duration(duration)
                .checked(|s| s.bg(|| theme().primary).border_color(|| theme().primary))
        })
        .thumb_style(|s| {
            s.size(px(12.0))
                .rounded_full()
                .bg(|| theme().muted_foreground)
                .transition_transform()
                .duration(duration)
                .checked(|s| s.translate_x(px(20.0)).bg(|| theme().primary_foreground))
        })
}

pub fn rail(
    label: impl Into<SharedString>,
    min: f64,
    max: f64,
    step: f64,
    current: impl Fn() -> SliderValue + 'static,
    change: impl Fn(SliderValue) + 'static,
) -> SliderElement {
    slider()
        .min(min)
        .max(max)
        .step(step)
        .accessibility_label(label.into())
        .value(current)
        .on_change(move |next: &SliderValue| change(*next))
        .h(px(30.0))
        .flex_row()
        .items_center()
        .disabled_style(|s| s.opacity(0.45))
        .track_style(|s| {
            s.flex_1()
                .h(px(4.0))
                .px(px(9.0))
                .rounded_full()
                .bg(|| theme().input)
        })
        .indicator_style(|s| s.h_full())
        .range_style(|s| s.rounded_full().bg(|| theme().primary))
        .thumb_style(|s| {
            s.size(px(18.0))
                .border(px(3.5))
                .border_color(|| theme().popover)
                .rounded_full()
                .shadow_sm()
                .bg(|| theme().primary)
        })
}

pub fn meter(label: &'static str, value: impl Fn() -> f32 + 'static) -> impl IntoElement {
    progress()
        .accessibility_label(label)
        .value(value)
        .track_style(|s| {
            s.h(px(5.0))
                .rounded_full()
                .overflow_hidden()
                .bg(|| tone("track"))
        })
        .indicator_style(|s| s.h_full().rounded_full().bg(|| theme().chart_1))
}

pub fn segments<T: Copy + PartialEq + 'static>(
    choices: &'static [(T, &'static str)],
    selected: impl Fn() -> T + Copy + 'static,
    change: impl Fn(T) + Copy + 'static,
) -> impl IntoElement {
    tabs()
        .flex_row()
        .self_start()
        .p(px(3.0))
        .rounded(px(6.0))
        .bg(|| theme().muted)
        .indicator_style(|s| {
            s.top(px(3.0))
                .bottom(px(3.0))
                .rounded(px(4.0))
                .bg(|| theme().secondary)
                .border_1()
                .border_color(|| theme().border)
        })
        .children(choices.iter().map(move |&(key, label)| {
            tab()
                .selected(move || key == selected())
                .on_press(move || change(key))
                .px(px(14.0))
                .py(px(6.0))
                .child(text(label).text_size(px(14.0)))
        }))
}

pub fn confirm(
    store: crate::store::Store,
    title: impl Into<SharedString>,
    details: impl Into<SharedString>,
    proceed: impl FnOnce() + 'static,
) {
    store.confirming.set(true);
    let dialog = alert_dialog()
        .title(title)
        .description(details)
        .cancel("cancel", "取消")
        .action("apply", "确认");
    spawn(async move {
        let reply = dialog.show().await;
        store.confirming.set(false);
        if matches!(reply, Ok(reply) if reply.action.as_deref() == Some("apply")) {
            proceed();
        }
    });
}
