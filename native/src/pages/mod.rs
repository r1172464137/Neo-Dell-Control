mod battery;
mod fans;
mod home;
mod profiles;

use crate::{
    store::{Page, Store},
    ui::{self, Icon, icon, row, tone},
};
use nsh_base::{theme, title_bar};
use nsh_core::prelude::*;

fn nav_icon(page: Page) -> Icon {
    match page {
        Page::Home => Icon::Home,
        Page::Fans if dark() => Icon::Wind,
        Page::Fans => Icon::Fan,
        Page::Battery => Icon::Battery,
        Page::Profiles => Icon::Layers,
        Page::Device => Icon::Laptop,
        Page::Settings | Page::Advanced => Icon::Settings,
    }
}

fn link(store: Store, page: Page) -> impl IntoElement {
    let selected = move || {
        let current = store.page.get();
        current == page || (current == Page::Advanced && page == Page::Device)
    };
    ui::tool(page.label())
        .test_id(&format!("nav-{page:?}"))
        .h(px(44.0))
        .w_full()
        .justify_start()
        .gap_0()
        .selected(selected)
        .bg(move || match selected() {
            true => theme().sidebar_accent,
            false => transparent_black().into(),
        })
        .on_press(move || store.open(page))
        .child(
            view()
                .h(px(32.0))
                .w(px(3.0))
                .rounded_full()
                .bg(|| theme().sidebar_primary)
                .opacity(move || match selected() {
                    true => 1.0_f32,
                    false => 0.0,
                }),
        )
        .child(
            row()
                .w(px(41.0))
                .pr(px(3.0))
                .justify_center()
                .child(dynamic(move || icon(nav_icon(page), 22.0))),
        )
        .child(when(
            move || store.expanded.get(),
            move || text(page.label()).ml_1(),
        ))
}

fn navigation(store: Store) -> View {
    view()
        .w(move || {
            px(match store.expanded.get() {
                true => 171.0,
                false => 56.0,
            })
        })
        .px(px(5.0))
        .pt(px(9.0))
        .pb(px(18.0))
        .gap(px(5.0))
        .border_r_1()
        .border_color(|| tone("divider"))
        .bg(|| theme().sidebar)
        .flex_shrink_0()
        .child(
            ui::tool("导航菜单")
                .test_id("expand")
                .h(px(43.0))
                .w_full()
                .justify_start()
                .gap_0()
                .mb(px(4.0))
                .on_press(move || store.expanded.update(|expanded| *expanded = !*expanded))
                .child(
                    row()
                        .w(px(44.0))
                        .justify_center()
                        .child(icon(Icon::Menu, 22.0)),
                )
                .child(when(move || store.expanded.get(), || text("菜单").ml_1())),
        )
        .children(Page::NAVIGATION.into_iter().map(|page| link(store, page)))
        .child(view().flex_1())
        .child(link(store, Page::Settings))
}

fn content(store: Store, page: Page) -> View {
    if page == Page::Profiles {
        return profiles::page(store);
    }
    if page == Page::Battery {
        return battery::page(store);
    }
    if page == Page::Fans {
        return fans::page(store);
    }
    if page == Page::Home {
        return home::home(store);
    }
    view()
        .flex_1()
        .p_5()
        .gap_4()
        .child(ui::heading(page.label()))
        .child(ui::field(
            "外观",
            ui::segments(
                &[("system", "跟随系统"), ("light", "浅色"), ("dark", "深色")],
                move || {
                    store.prefs.with(|p| match p.appearance.as_str() {
                        "light" => "light",
                        "dark" => "dark",
                        _ => "system",
                    })
                },
                move |choice| store.change(|p| p.appearance = choice.to_string()),
            ),
        ))
}

pub fn shell(store: Store) -> View {
    for (index, page) in Page::NAVIGATION
        .into_iter()
        .chain([Page::Settings, Page::Advanced])
        .enumerate()
    {
        on_key(&format!("ctrl+{}", index + 1), move |_| store.open(page));
    }
    view()
        .flex_1()
        .test_id("desktop")
        .bg(|| match cfg!(target_os = "windows") {
            true => tone("frost"),
            false => theme().background,
        })
        .text_size(px(14.0))
        .text_color(|| theme().foreground)
        .child(
            title_bar()
                .h(px(36.0))
                .flex_shrink_0()
                .border_b_1()
                .border_color(|| tone("divider"))
                .child(
                    row()
                        .pl(px(18.0))
                        .gap(px(13.0))
                        .child(icon(Icon::Logo, 21.0).text_color(|| theme().primary))
                        .child(
                            text("Neo Dell Control")
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .flex_1()
                .min_h(px(0.0))
                .child(navigation(store))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(when(
                            move || store.message.with(|s| !s.is_empty()),
                            move || {
                                row()
                                    .mx_4()
                                    .mt_2()
                                    .px_3()
                                    .gap_2()
                                    .bg(|| theme().card)
                                    .rounded(px(6.0))
                                    .child(icon(Icon::Info, 17.0).text_color(|| tone("warning")))
                                    .child(
                                        text(move || store.message.get())
                                            .flex_1()
                                            .text_size(px(13.0)),
                                    )
                                    .child(
                                        ui::icon_button(Icon::Close, "关闭提示")
                                            .on_press(move || store.message.set(String::new())),
                                    )
                            },
                        ))
                        .child(dynamic(move || {
                            let page = store.page.get();
                            untracked(move || content(store, page))
                        })),
                ),
        )
}
