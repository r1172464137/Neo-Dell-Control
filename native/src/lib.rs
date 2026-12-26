pub mod battery;
pub mod demo;
pub mod fan;
pub mod guard;
pub mod model;
mod platform;
pub mod profiles;
pub mod store;
pub mod ui;

mod pages;

use nsh_core::{element::desktop::window as app_window, prelude::*};
use store::Store;

#[native_module("neo-dell-control/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    app_window()
        .id("main")
        .content(|| pages::shell(Store::new()))
}
