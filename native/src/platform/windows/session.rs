use super::{
    bios::Bios,
    identity,
    port::{Gate, Port},
    power_source,
};
use crate::{
    fan::{Layout, Plan, Reading},
    guard::Guard,
    model::{Frame, Session, Thermal},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, PowerRegisterSuspendResumeNotification,
        PowerUnregisterSuspendResumeNotification,
    },
    UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND},
};

#[derive(Serialize, Deserialize)]
pub(super) enum Request {
    Start(Layout, Plan, Option<Thermal>),
    Apply(Plan, Option<Thermal>),
    Mode(Thermal),
    Poll,
    Stop,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Report {
    pub session: Session,
    pub fans: BTreeMap<u8, Reading>,
    pub temps: BTreeMap<u8, u8>,
    pub adapter_w: Option<u16>,
    pub thermal: Option<Thermal>,
    pub trace: String,
}

pub(super) struct Client {
    input: ChildStdin,
    reports: Receiver<Report>,
}

impl Client {
    pub fn launch() -> io::Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--guard")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (tx, reports) = mpsc::sync_channel(1);
        thread::spawn(move || {
            for report in
                serde_json::Deserializer::from_reader(BufReader::new(output)).into_iter::<Report>()
            {
                match report {
                    Ok(msg) => {
                        if tx.send(msg).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = child.wait();
        });
        Ok(Self { input, reports })
    }

    pub fn exchange(&mut self, request: Request) -> Report {
        let mut line = serde_json::to_vec(&request).unwrap();
        line.push(b'\n');
        // A timeout or a thermal stop can leave a final report in the pipe after the child exits.
        let _ = self.input.write_all(&line);
        self.reports
            .recv_timeout(Duration::from_secs(12))
            .unwrap_or_else(|_| Report {
                session: Session {
                    restore_failed: true,
                    message: "保护进程失去响应，未能确认 BIOS 已接管风扇".into(),
                    ..Default::default()
                },
                ..Default::default()
            })
    }
}

static DISCONNECTED: AtomicBool = AtomicBool::new(false);
static SUSPENDING: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn power_event(_: *const c_void, event: u32, _: *const c_void) -> u32 {
    if matches!(event, PBT_APMSUSPEND | PBT_APMRESUMEAUTOMATIC) {
        SUSPENDING.store(true, Ordering::Release);
    }
    0
}

struct Control {
    port: Option<Port>,
    frame: Frame,
    guard: Guard,
    taken: bool,
    last_beat: Instant,
    next_adapter: Instant,
}

impl Drop for Control {
    fn drop(&mut self) {
        if self.taken
            && let Some(port) = &mut self.port
        {
            port.restore();
        }
    }
}

impl Control {
    fn ready(&self) -> Result<(), String> {
        if DISCONNECTED.load(Ordering::Acquire) {
            return Err("主窗口已断开".into());
        }
        if SUSPENDING.load(Ordering::Acquire) {
            return Err("系统睡眠，已结束手动控制".into());
        }
        let now = Instant::now();
        if now.duration_since(self.last_beat) >= Duration::from_secs(5) {
            return Err("主窗口 5 秒未响应".into());
        }
        if self.guard.remaining(now) == Some(0) {
            return Err("计时结束".into());
        }
        Ok(())
    }

    fn mode(&mut self, mode: Thermal) -> Result<(), String> {
        self.ready()?;
        if self.port.is_some() {
            let bios = Bios::open().map_err(|e| e.to_string())?;
            bios.thermal(Some(mode)).map_err(|e| e.to_string())?;
        }
        self.frame.thermal = Some(mode);
        Ok(())
    }

    fn sample(&mut self, reassert: bool) -> Result<(), String> {
        self.ready()?;
        if let Some(port) = &self.port {
            port.sample(&mut self.frame)?;
        }
        let now = Instant::now();
        let f = &mut self.frame;
        let writes = self
            .guard
            .tick(now, &f.layout, &f.temps, &mut f.fans, reassert)?;
        f.session.full = f.fans.iter().all(|(id, fan)| {
            let table = &f.layout.tables[id];
            fan.target
                .is_some_and(|speed| Some(&speed.nominal(table)) == table.last())
        });
        if !self.taken || reassert {
            self.ready()?;
            self.taken = true;
            if let Some(port) = &mut self.port {
                port.take()?;
            }
        }
        for (id, speed) in writes {
            self.ready()?;
            match &mut self.port {
                Some(port) => port.set(id, speed)?,
                None => {
                    let reading = self.frame.fans.get_mut(&id).unwrap();
                    reading.rpm = Some(speed.nominal(&self.frame.layout.tables[&id]));
                    if let crate::fan::Speed::Level(level) = speed {
                        reading.level = Some(level);
                    }
                }
            }
        }
        self.ready()?;
        if let Some(port) = &self.port {
            let source = power_source().0;
            if source != self.frame.ac || now >= self.next_adapter {
                self.frame.ac = source;
                self.frame.adapter_w = port.adapter();
                let seconds = match (source, self.frame.adapter_w) {
                    (Some(true), None) => 2,
                    _ => 10,
                };
                self.next_adapter = now + Duration::from_secs(seconds);
            }
        }
        self.frame.session.active = true;
        Ok(())
    }

    fn report(&self) -> Report {
        Report {
            session: self.frame.session.clone(),
            fans: self.frame.fans.clone(),
            temps: self.frame.temps.clone(),
            adapter_w: self.frame.adapter_w,
            thermal: self.frame.thermal,
            trace: self
                .port
                .as_ref()
                .map(|port| port.trace.clone())
                .unwrap_or_default(),
        }
    }

    fn run(&mut self, commands: Receiver<Request>, mode: Option<Thermal>) -> Result<(), String> {
        if let Some(mode) = mode {
            self.mode(mode)?;
        }
        self.sample(false)?;
        self.publish()?;
        let mut next = Instant::now() + Duration::from_secs(1);
        loop {
            self.ready()?;
            let wait = next
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(200));
            let command = match commands.recv_timeout(wait) {
                Err(RecvTimeoutError::Disconnected) | Ok(Request::Stop) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    if Instant::now() >= next {
                        self.sample(false)?;
                        next = Instant::now() + Duration::from_secs(1);
                    }
                    continue;
                }
                Ok(command) => command,
            };
            self.ready()?;
            self.last_beat = Instant::now();
            let requested = match command {
                Request::Poll if Instant::now() < next => {
                    self.publish()?;
                    continue;
                }
                Request::Poll => None,
                Request::Mode(mode) => Some(mode),
                Request::Apply(plan, mode) => {
                    if !plan.valid_for(&self.frame.layout) {
                        return Err("方案与当前风扇配置不匹配".into());
                    }
                    self.guard.apply(self.last_beat, plan);
                    mode
                }
                _ => return Err("控制请求无效".into()),
            };
            let reassert = requested.is_some_and(|m| Some(m) != self.frame.thermal);
            if let Some(mode) = requested
                && reassert
            {
                self.mode(mode)?;
            }
            self.sample(reassert)?;
            next = Instant::now() + Duration::from_secs(1);
            self.publish()?;
        }
    }

    fn publish(&mut self) -> Result<(), String> {
        self.ready()?;
        self.frame.session.remaining = self.guard.remaining(Instant::now());
        send(self.report()).map_err(|e| e.to_string())
    }

    fn finish(mut self, message: String) -> Report {
        let failed = self.taken && self.port.as_mut().is_some_and(|p| !p.restore());
        self.taken = false;
        self.frame.session = Session {
            message: match failed {
                true => format!("{message}  未能确认 BIOS 接管，已尝试最高档。请重试恢复。"),
                false => message,
            },
            restore_failed: failed,
            ..Default::default()
        };
        for reading in self.frame.fans.values_mut() {
            reading.target = None;
            reading.limited = false;
        }
        self.report()
    }
}

fn send(report: Report) -> io::Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &report)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn supervise(demo: bool) -> Result<Report, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let mut line = Vec::new();
            if input
                .by_ref()
                .take(16384)
                .read_until(b'\n', &mut line)
                .is_err()
                || !line.ends_with(b"\n")
            {
                break;
            }
            let request = match serde_json::from_slice(&line) {
                Ok(request) => request,
                Err(_) => break,
            };
            if tx.send(request).is_err() {
                return;
            }
        }
        DISCONNECTED.store(true, Ordering::Release);
    });
    let (layout, plan, mode) = match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Request::Start(layout, plan, mode)) => (layout, plan, mode),
        _ => return Err("无法启动风扇保护进程".into()),
    };
    let last_beat = Instant::now();
    let _gate;
    let (frame, port) = match demo {
        true => (crate::demo::frame(), None),
        false => {
            let mut machine = identity()?;
            super::authorize(&machine)?;
            _gate = Gate::lock()?;
            let port = Port::open(&machine.layout)?;
            if !port.verified() {
                return Err("风扇或温度传感器未识别完整".into());
            }
            machine.layout = port.layout.clone();
            (machine, Some(port))
        }
    };
    if layout != frame.layout || !plan.valid_for(&layout) {
        return Err("设备配置发生变化，请重新检测风扇".into());
    }
    let now = Instant::now();
    let mut control = Control {
        frame,
        port,
        guard: Guard::start(now, plan),
        last_beat,
        next_adapter: now,
        taken: false,
    };
    let message = control.run(rx, mode).err().unwrap_or_default();
    Ok(control.finish(message))
}

pub fn guard_process(demo: bool) -> i32 {
    let callback = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(power_event),
        Context: std::ptr::null_mut(),
    };
    let mut token = std::ptr::null_mut();
    let registered = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            HANDLE(std::ptr::from_ref(&callback).cast_mut().cast()),
            &mut token,
        )
    }
    .is_ok();
    let (report, code) = match supervise(demo) {
        Ok(report) if report.session.restore_failed => (report, 2),
        Ok(report) => (report, 0),
        Err(message) => (
            Report {
                session: Session {
                    message,
                    ..Default::default()
                },
                ..Default::default()
            },
            4,
        ),
    };
    if registered {
        let _ = unsafe { PowerUnregisterSuspendResumeNotification(HPOWERNOTIFY(token as isize)) };
    }
    let _ = send(report);
    code
}
