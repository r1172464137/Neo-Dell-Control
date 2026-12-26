pub mod battery;
pub mod demo;
mod desktop;
pub mod fan;
pub mod guard;
pub mod model;
mod platform;
#[cfg(target_os = "windows")]
pub use platform::guard_process;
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
    let mut attributes = nsh_core::desktop::WindowAttributes::default();
    attributes.close_on_press = Some(false);
    app_window().id("main").attributes(attributes).content(|| {
        let store = Store::new();
        desktop::attach(store);
        pages::shell(store)
    })
}
