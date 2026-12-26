use crate::{
    model::{Command, Frame},
    store::{Page, Store},
    ui::{self, Icon, row},
};
use nsh_core::{file_dialog::SaveDialog, prelude::*};

fn detail(store: Store, label: &'static str, value: fn(&Frame) -> String) -> View {
    row()
        .gap_3()
        .items_start()
        .child(ui::hint(label).w(px(116.0)))
        .child(
            text(move || {
                store.frame.with(|f| {
                    let value = value(f);
                    if value.is_empty() {
                        return "—".to_string();
                    }
                    value
                })
            })
            .flex_1()
            .selectable(true),
        )
}

fn diagnostics(store: Store) -> View {
    let export = move || {
        let data = store.diagnostics.get();
        spawn(async move {
            let target = pick_save_path(
                SaveDialog::new()
                    .file_name("Neo-Dell-Control.txt")
                    .title("保存诊断报告"),
            )
            .await;
            match target {
                Ok(Some(path)) => {
                    if let Err(error) = std::fs::write(path, data) {
                        store.message.set(error.to_string());
                    }
                }
                Err(reason) => store.message.set(reason),
                _ => {}
            }
        });
    };
    ui::group()
        .child(
            row()
                .gap_3()
                .child(ui::heading("诊断报告"))
                .child(ui::hint("不包含服务标签").flex_1())
                .child(when(
                    move || store.diagnostics.with(|s| !s.is_empty()),
                    move || ui::action("保存到文件").on_press(export),
                ))
                .child(
                    ui::action("读取诊断")
                        .test_id("diagnostics")
                        .disabled(move || store.busy.get() || !store.frame.with(Frame::idle))
                        .on_press(move || store.send(Command::Diagnostics)),
                ),
        )
        .child(when(
            move || store.diagnostics.with(|s| !s.is_empty()),
            move || {
                text(move || store.diagnostics.get())
                    .text_size(px(13.0))
                    .selectable(true)
            },
        ))
}

pub fn page(store: Store) -> View {
    let masked = move || store.tag.with(|s| s.is_empty());
    let details = ui::group()
        .child(
            row()
                .gap_3()
                .child(
                    ui::heading(move || store.frame.with(Frame::title))
                        .truncate()
                        .flex_1(),
                )
                .child(when(
                    move || store.frame.with(Frame::dell),
                    move || {
                        row()
                            .gap_3()
                            .child(ui::hint("服务标签"))
                            .child(
                                ui::action(move || match masked() {
                                    true => "•••••••".into(),
                                    false => store.tag.get(),
                                })
                                .test_id("tag")
                                .disabled(move || store.busy.get())
                                .on_press(move || {
                                    if masked() {
                                        store.send(Command::ServiceTag);
                                        return;
                                    }
                                    store.tag.set(String::new());
                                }),
                            )
                            .child(
                                ui::icon_button(Icon::Copy, "复制服务标签")
                                    .disabled(masked)
                                    .on_press(move || {
                                        let _ = set_clipboard_text(store.tag.get());
                                    }),
                            )
                    },
                )),
        )
        .child(ui::line())
        .child(detail(store, "制造商", |f| f.device.maker.clone()))
        .child(when(
            move || {
                store
                    .frame
                    .with(|f| f.title() != f.layout.model && !f.layout.model.is_empty())
            },
            move || detail(store, "机型", |f| f.layout.model.clone()),
        ))
        .child(detail(store, "处理器", |f| f.device.processor.clone()))
        .child(detail(store, "内存", |f| {
            f.device
                .memory_gib
                .map_or(String::new(), |v| format!("{v:.1} GiB"))
        }))
        .child(detail(store, "显示适配器", |f| {
            f.device.graphics.join("\n")
        }))
        .child(detail(store, "显示连接", |f| {
            f.device.displays.join("\n")
        }))
        .child(detail(store, "主板", |f| f.device.board.clone()))
        .child(when(
            move || store.frame.with(|f| !f.device.sku.is_empty()),
            move || detail(store, "系统 SKU", |f| f.device.sku.clone()),
        ))
        .child(detail(store, "BIOS", |f| f.layout.bios.clone()))
        .child(detail(store, "硬件接口", |f| f.device.driver.clone()));
    let actions = row().gap_3().child(ui::hint("Ctrl + 7")).child(
        ui::action("高级设置")
            .test_id("advanced")
            .on_press(move || store.open(Page::Advanced)),
    );
    ui::page(
        "设备与支持",
        actions,
        ui::stack().child(details).child(diagnostics(store)),
    )
}
