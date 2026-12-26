#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

use nsh_app_neo_dell_control::{
    App,
    store::{appearance, is_demo, requested_theme},
};
use nsh_core::desktop::MainWindowOptions;

fn main() -> impl std::process::Termination {
    #[cfg(target_os = "windows")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--guard")
    {
        std::process::exit(nsh_app_neo_dell_control::guard_process(is_demo()));
    }
    env_logger::init();
    let project: serde_json::Value = serde_json::from_str(include_str!("../nsh.json")).unwrap();
    let window = MainWindowOptions::from_json(&project["window"]).unwrap();
    let tokens = nsh_base::tokens_of(Some(include_str!("../theme.json"))).unwrap();
    let app_id = project["id"].as_str().unwrap();
    let scheme = appearance(requested_theme().unwrap_or("system"));
    let root = platform::Root::of::<App>()
        .appearance(scheme)
        .tokens(tokens)
        .app_id(app_id)
        .main_window(window);
    platform::run_app(
        platform::AppSource::Rust(root),
        platform::AppOptions {
            title: project["name"].as_str().unwrap().to_owned(),
            app_id: app_id.to_owned(),
            size: (1024, 680),
            appearance: scheme,
            single_instance: !is_demo(),
            login_item: true,
            notifications: true,
            ..Default::default()
        },
    )
}
