use crate::model::{Command, Frame, Reply};
use serde::Deserialize;
use wmi::WMIConnection;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Computer {
    manufacturer: String,
    model: String,
    total_physical_memory: Option<u64>,
}

#[derive(Deserialize)]
struct Name {
    #[serde(rename = "Name")]
    name: String,
}

#[derive(Deserialize)]
struct Bios {
    #[serde(rename = "SMBIOSBIOSVersion")]
    version: String,
}

pub struct Hardware {
    frame: Frame,
}

impl Hardware {
    pub fn new() -> Self {
        let mut frame = Frame::default();
        if let Ok(cim) = WMIConnection::new() {
            if let Some(computer) = cim
                .raw_query::<Computer>(
                    "SELECT Manufacturer, Model, TotalPhysicalMemory FROM Win32_ComputerSystem",
                )
                .unwrap_or_default()
                .into_iter()
                .next()
            {
                frame.device.maker = computer.manufacturer.trim().into();
                frame.layout.model = computer.model.trim().into();
                frame.device.memory_gib = computer
                    .total_physical_memory
                    .map(|bytes| bytes as f64 / 1073741824.0);
            }
            let names = |class: &str| {
                cim.raw_query::<Name>(format!("SELECT Name FROM {class}"))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|row| row.name.trim().to_string())
                    .collect::<Vec<_>>()
            };
            frame.device.processor = names("Win32_Processor").join(", ");
            frame.device.graphics = names("Win32_VideoController");
            frame.layout.bios = cim
                .raw_query::<Bios>("SELECT SMBIOSBIOSVersion FROM Win32_BIOS")
                .unwrap_or_default()
                .into_iter()
                .next()
                .map(|b| b.version)
                .unwrap_or_default();
        }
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
