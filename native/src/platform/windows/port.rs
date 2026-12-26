use crate::{
    fan::{Layout, Reading, Speed},
    model::Frame,
};
use std::{thread, time::Duration};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
    core::w,
};
use wmi::{IWbemClassWrapper, Variant, WMIConnection, WMIError, WMIResult};

pub(super) struct Gate(HANDLE);

impl Gate {
    pub fn lock() -> Result<Self, String> {
        // The original Windows controller and this process share the firmware port.
        unsafe {
            let gate = CreateMutexW(None, false, w!(r"Global\Dell_Control_FanSession_v1"))
                .map_err(|e| e.to_string())?;
            match WaitForSingleObject(gate, 0) {
                WAIT_ABANDONED | WAIT_OBJECT_0 => Ok(Self(gate)),
                _ => {
                    let _ = CloseHandle(gate);
                    Err("其他程序正在控制风扇".into())
                }
            }
        }
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

pub(super) struct Method {
    connection: WMIConnection,
    path: String,
    class: IWbemClassWrapper,
    method: &'static str,
}

impl Method {
    pub fn new(connection: &WMIConnection, class: &str, method: &'static str) -> WMIResult<Self> {
        let path = connection
            .exec_query(format!("SELECT * FROM {class}"))?
            .next()
            .ok_or(WMIError::ResultEmpty)??
            .path()?;
        let class = connection
            .get_object(class)?
            .get_method(method)?
            .ok_or(WMIError::ResultEmpty)?;
        Ok(Self {
            connection: connection.clone(),
            path,
            class,
            method,
        })
    }

    pub fn invoke(
        &self,
        fill: impl FnOnce(&IWbemClassWrapper) -> WMIResult<()>,
    ) -> WMIResult<IWbemClassWrapper> {
        let args = self.class.spawn_instance()?;
        fill(&args)?;
        self.connection
            .exec_method(&self.path, self.method, Some(&args))?
            .ok_or(WMIError::ResultEmpty)
    }
}

struct Registers {
    ax: u32,
    bx: Option<u16>,
    dx: u32,
}

pub(super) struct Port {
    execute: Method,
    pub layout: Layout,
    pub trace: String,
}

fn decode(command: u32, ax: u32) -> Option<u16> {
    if ax == command || ax as u16 == u16::MAX {
        return None;
    }
    Some(match command {
        0x00a3 | 0x10a3 => u16::from(ax as u8),
        _ => ax as u16,
    })
}

impl Port {
    pub fn open(identity: &Layout) -> Result<Self, String> {
        let diag = WMIConnection::with_namespace_path(r"ROOT\dcim\sysman\diagnostics")
            .map_err(|e| e.to_string())?;
        let execute = Method::new(&diag, "LegacyDiags", "Execute").map_err(|e| e.to_string())?;
        let mut port = Self {
            execute,
            layout: Layout {
                model: identity.model.clone(),
                bios: identity.bios.clone(),
                ..Default::default()
            },
            trace: String::new(),
        };
        if ![0xfea3, 0xffa3].into_iter().any(|cmd| {
            port.query(cmd, 0, 0)
                .is_ok_and(|r| r.ax == 0x44494147 && r.dx == 0x44454c4c)
        }) {
            return Err("未检测到 Dell 风扇控制接口".into());
        }
        let mut empty = 0;
        for i in 0..16 {
            let state = port.get(0x00a3, i)?;
            let rpm = port.get(0x02a3, i)?.unwrap_or_default();
            let mut levels = Vec::new();
            if state.is_some() {
                for level in 0..=6 {
                    let nominal = match port.get(0x04a3, i | (level << 8))? {
                        Some(value) if levels.last().is_none_or(|previous| *previous < value) => {
                            value
                        }
                        _ => break,
                    };
                    levels.push(nominal);
                }
            }
            if state.is_none() || (i >= 4 && rpm == 0 && !levels.iter().any(|&v| v > 0)) {
                if i >= 4 {
                    empty += 1;
                }
                if empty >= 3 {
                    break;
                }
                continue;
            }
            empty = 0;
            port.layout.tables.insert(i as u8 + 1, levels);
        }
        for id in 1..=10 {
            if port.temperature(id)?.is_some() {
                port.layout.probes.push(id);
            }
        }
        Ok(port)
    }

    pub fn verified(&self) -> bool {
        let layout = &self.layout;
        let xps = layout.model.to_ascii_uppercase().contains("DA16260");
        layout.controllable()
            && (!xps
                || (1..=2).all(|id| layout.tables.contains_key(&id))
                    && (1..=8).all(|id| layout.probes.contains(&id)))
    }

    fn query(&self, cmd: u32, arg: u32, cx: u32) -> Result<Registers, String> {
        let out = self
            .execute
            .invoke(|args| {
                for (reg, value) in [("Eax", cmd), ("Ebx", arg), ("Ecx", cx), ("Edx", 0)] {
                    args.put_property(&format!("{reg}Len"), 4u32)?;
                    args.put_property(
                        &format!("{reg}Val"),
                        Variant::Array(value.to_le_bytes().into_iter().map(Variant::UI1).collect()),
                    )?;
                }
                Ok(())
            })
            .map_err(|e| format!("LegacyDiags · {e}"))?;
        let bytes = |key| {
            out.get_property(key)
                .and_then(Vec::<u8>::try_from)
                .map_err(|e| e.to_string())
        };
        let register = |key| -> Result<u32, String> {
            let bytes = bytes(key)?;
            let slice = bytes.get(..4).ok_or("固件返回的寄存器不完整")?;
            Ok(u32::from_le_bytes(slice.try_into().unwrap()))
        };
        let bx = match (cmd, arg) {
            (0x24a3, 0x600) => bytes("EbxVal")
                .ok()
                .and_then(|b| Some(u16::from_le_bytes(b.get(..2)?.try_into().unwrap()))),
            _ => None,
        };
        Ok(Registers {
            ax: register("EaxVal")?,
            dx: register("EdxVal")?,
            bx,
        })
    }

    fn get(&self, cmd: u32, arg: u32) -> Result<Option<u16>, String> {
        Ok(decode(cmd, self.query(cmd, arg, 0)?.ax))
    }

    fn temperature(&self, id: u8) -> Result<Option<u8>, String> {
        let index = u32::from(id - 1);
        let mut t = self.get(0x10a3, index)?;
        if t == Some(153) {
            thread::sleep(Duration::from_millis(100));
            t = self.get(0x10a3, index)?;
        }
        Ok(t.filter(|t| (1..=127).contains(t)).map(|t| t as u8))
    }

    pub fn sample(&self, frame: &mut Frame) -> Result<(), String> {
        frame.temps.clear();
        frame.fans.clear();
        for &id in &self.layout.probes {
            if let Some(t) = self.temperature(id)? {
                frame.temps.insert(id, t);
            }
        }
        for &id in self.layout.tables.keys() {
            let index = u32::from(id - 1);
            let rpm = self.get(0x02a3, index)?.filter(|&n| n <= 30000);
            let level = self.get(0x00a3, index)?.map(|n| n as u8);
            frame.fans.insert(
                id,
                Reading {
                    rpm,
                    level,
                    ..Default::default()
                },
            );
        }
        Ok(())
    }

    pub fn adapter(&self) -> Option<u16> {
        let current = self.query(0x24a3, 0x300, 0).ok().map(|r| r.ax as u16);
        let rated = self.query(0x24a3, 0x600, 0).ok();
        if let Some(r) = &rated
            && r.ax as u16 <= 1000
            && r.bx
                .is_some_and(|flags| flags != 0xffff && flags != 0x600 && flags & 1 == 0)
        {
            return None;
        }
        current.filter(|n| (1..=1000).contains(n)).or_else(|| {
            rated
                .map(|r| r.ax as u16)
                .filter(|n| (1..=1000).contains(n))
        })
    }

    fn write(&mut self, cmd: u32, arg: u32, cx: u32) -> Result<u32, String> {
        use std::fmt::Write;
        let reply = self.query(cmd, arg, cx)?;
        if self.trace.len() > 3230 {
            let cut = 800 + self.trace[800..].find('\n').unwrap_or_default();
            self.trace.drain(..=cut);
        }
        let _ = writeln!(
            self.trace,
            "0x{cmd:04X} EBX=0x{arg:04X} ECX={cx} EAX=0x{:08X} EDX=0x{:08X}",
            reply.ax, reply.dx
        );
        Ok(reply.ax)
    }

    fn ownership(&mut self, commands: [u32; 2]) -> Result<(), String> {
        for cmd in commands {
            let ax = self.write(cmd, 0, 0)?;
            if ax <= i32::MAX as u32 && decode(cmd, ax).is_some() {
                return Ok(());
            }
        }
        Err("固件未确认风扇控制权变更".into())
    }

    pub fn take(&mut self) -> Result<(), String> {
        self.ownership([0x30a3, 0x34a3])
    }

    pub fn set(&mut self, id: u8, speed: Speed) -> Result<(), String> {
        let index = u32::from(id - 1);
        match speed {
            Speed::Rpm(value) => {
                let ack = self.write(0x01a3, 0x8300 | index, value.into())?;
                if ack != 0 {
                    return Err(format!("风扇 {id} 未确认 {value} RPM（0x{ack:08X}）"));
                }
            }
            Speed::Level(level) => {
                let ack = self.write(0x01a3, index | (u32::from(level) << 8), 0)?;
                if decode(0x01a3, ack).is_none() {
                    return Err(format!(
                        "固件拒绝风扇 {id} 的 {level} 档请求（0x{ack:08X}）"
                    ));
                }
                if ack > i32::MAX as u32 && self.get(0x00a3, index)? != Some(level.into()) {
                    thread::sleep(Duration::from_millis(100));
                    if self.get(0x00a3, index)? != Some(level.into()) {
                        return Err(format!("无法确认风扇 {id} 已切换到 {level} 档"));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn restore(&mut self) -> bool {
        for _ in 0..3 {
            if self.ownership([0x31a3, 0x35a3]).is_ok() {
                return true;
            }
            thread::sleep(Duration::from_millis(250));
        }
        let maximum = self
            .layout
            .tables
            .iter()
            .map(|(&id, t)| (id, Speed::Level((t.len() - 1) as u8)))
            .collect::<Vec<_>>();
        for (id, speed) in maximum {
            let _ = self.set(id, speed);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_echo_and_error_before_masking_legacy_diagnostics() {
        assert_eq!(decode(0x10a3, 0x10a3), None);
        assert_eq!(decode(0x00a3, 0xffff_ffff), None);
        assert_eq!(decode(0x10a3, 0x1003f), Some(63));
        assert_eq!(decode(0x02a3, 0x8000_0ae6), Some(2790));
    }
}
