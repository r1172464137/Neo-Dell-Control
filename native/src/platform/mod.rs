use crate::{
    demo::Demo,
    model::{Command, Reply},
};
use std::sync::mpsc::Receiver;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::Hardware;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows::Hardware;
#[cfg(target_os = "windows")]
pub use windows::session::guard_process;

pub fn run(demo: bool, requests: Receiver<Command>, replies: async_channel::Sender<Reply>) {
    let mut handle: Box<dyn FnMut(Command) -> Result<Reply, String>> = match demo {
        true => {
            let mut device = Demo::new();
            Box::new(move |command| device.handle(command))
        }
        false => {
            let mut device = Hardware::new();
            Box::new(move |command| device.handle(command))
        }
    };
    for command in requests {
        if matches!(command, Command::Exit) {
            let _ = handle(command);
            break;
        }
        let response = handle(command).unwrap_or_else(Reply::Error);
        if replies.send_blocking(response).is_err() || replies.send_blocking(Reply::Done).is_err() {
            break;
        }
    }
}
