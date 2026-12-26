use crate::model::{Command, Frame, Reply};
use std::fs;

fn dmi(key: &str) -> String {
    fs::read_to_string(format!("/sys/class/dmi/id/{key}"))
        .unwrap_or_default()
        .trim()
        .into()
}

pub struct Hardware {
    frame: Frame,
}

impl Hardware {
    pub fn new() -> Self {
        let mut frame = Frame::default();
        frame.layout.model = dmi("product_name");
        frame.layout.bios = dmi("bios_version");
        frame.device.maker = dmi("sys_vendor");
        frame.unavailable = "未检测到可控制的 Dell 风扇".into();
        Self { frame }
    }

    pub fn handle(&mut self, command: Command) -> Result<Reply, String> {
        match command {
            Command::Poll | Command::Probe | Command::Exit => {
                Ok(Reply::Frame(Box::new(self.frame.clone())))
            }
            Command::Charge(None) => Ok(Reply::Charge(None)),
            Command::Attributes(None) => Ok(Reply::Attributes(Default::default())),
            _ => Err(self.frame.unavailable.clone()),
        }
    }
}
