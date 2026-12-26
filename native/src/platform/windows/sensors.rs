use std::{
    ffi::OsString,
    fs::File,
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::{
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
            CM_Get_Device_Interface_ListW, CR_SUCCESS,
        },
        Foundation::HANDLE,
        System::IO::DeviceIoControl,
    },
    core::{GUID, PCWSTR},
};

// Each provider keeps its own thread and COM objects. A slow sensor must not delay fan heartbeats.
pub(super) struct Sensor<T> {
    tx: SyncSender<()>,
    readings: Receiver<(Instant, T)>,
    latest: Option<(Instant, T)>,
    next: Instant,
    period: Duration,
}

impl<T: Send + 'static> Sensor<T> {
    pub fn start<F: FnMut() -> T>(
        period: Duration,
        initialize: impl FnOnce() -> F + Send + 'static,
    ) -> Self {
        let (tx, requests) = mpsc::sync_channel(1);
        let (output, readings) = mpsc::channel();
        thread::spawn(move || {
            let mut sample = initialize();
            for () in requests {
                let time = Instant::now();
                if output.send((time, sample())).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            readings,
            latest: None,
            next: Instant::now(),
            period,
        }
    }

    pub fn read(&mut self) -> Option<&T> {
        let now = Instant::now();
        if now >= self.next {
            let _ = self.tx.try_send(());
            self.next = now + self.period;
        }
        for value in self.readings.try_iter() {
            self.latest = Some(value);
        }
        self.latest
            .as_ref()
            .filter(|(time, _)| time.elapsed() <= Duration::from_millis(6500))
            .map(|(_, sample)| sample)
    }
}

pub(super) fn devices(guid: GUID) -> Vec<OsString> {
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let mut size = 0;
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut size, &guid, PCWSTR::null(), flags) != CR_SUCCESS
            || !(2..=65536).contains(&size)
        {
            return Vec::new();
        }
        let mut paths = vec![0; size as usize];
        if CM_Get_Device_Interface_ListW(&guid, PCWSTR::null(), &mut paths, flags) != CR_SUCCESS {
            return Vec::new();
        }
        paths
            .split(|&ch| ch == 0)
            .take_while(|s| !s.is_empty())
            .map(OsString::from_wide)
            .collect()
    }
}

pub(super) fn query(device: &File, code: u32, args: &[u32], capacity: usize) -> Option<Vec<u8>> {
    let mut size = 0;
    let mut output = vec![0u8; capacity];
    unsafe {
        DeviceIoControl(
            HANDLE(device.as_raw_handle()),
            code,
            (!args.is_empty()).then_some(args.as_ptr().cast()),
            std::mem::size_of_val(args) as u32,
            Some(output.as_mut_ptr().cast()),
            capacity as u32,
            Some(&mut size),
            None,
        )
        .ok()?;
    }
    output.truncate(size as usize);
    Some(output)
}

pub(super) fn bytes<const N: usize>(data: &[u8], offset: usize) -> Option<[u8; N]> {
    data.get(offset..offset + N)?.try_into().ok()
}
