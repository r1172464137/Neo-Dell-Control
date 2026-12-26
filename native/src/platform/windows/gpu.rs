use super::sensors::bytes;
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
};
use serde::Deserialize;
use std::{
    ffi::{CStr, c_void},
    mem::size_of_val,
    path::PathBuf,
    ptr,
    time::{Duration, Instant},
};
use windows::{
    Wdk::Graphics::Direct3D::{
        D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID,
        D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid,
        D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERPERFDATA,
    },
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::{
                CM_Get_DevNode_PropertyW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
            },
            Properties::{
                DEVPKEY_Device_Address, DEVPKEY_Device_BusNumber, DEVPKEY_Device_PowerData,
                DEVPROPTYPE,
            },
        },
        Foundation::{DEVPROPKEY, LUID},
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{GUID, HSTRING},
};
use wmi::WMIConnection;

#[derive(Default, Debug)]
pub(super) struct Sample {
    pub celsius: Option<f64>,
    pub watts: Option<f64>,
    pub state: &'static str,
}

#[derive(Deserialize)]
struct Adapter {
    #[serde(rename = "PNPDeviceID")]
    id: String,
    #[serde(rename = "Name")]
    name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl Adapter {
    fn vendor(&self) -> Vendor {
        match self.id.get(8..12) {
            Some("10DE") => Vendor::Nvidia,
            Some("1002") => Vendor::Amd,
            Some("8086") => Vendor::Intel,
            _ => Vendor::Other,
        }
    }
}

pub(super) struct Graphics {
    path: String,
    vendor: Vendor,
    unique: bool,
}

impl Graphics {
    pub fn detect(cim: &WMIConnection, names: &mut Vec<String>) -> Option<Self> {
        let mut adapters=cim.raw_query::<Adapter>("SELECT Name, PNPDeviceID FROM Win32_PnPEntity WHERE PNPClass='Display' AND Present=TRUE").ok()?;
        for device in &mut adapters {
            device.id.make_ascii_uppercase();
        }
        adapters.retain(|d| d.id.starts_with(r"PCI\VEN_") && !d.name.is_empty());
        adapters.sort_by_key(Adapter::vendor);
        *names = adapters.iter().map(|d| d.name.clone()).collect();
        let selected = adapters.first()?;
        let vendor = selected.vendor();
        Some(Self {
            path: selected.id.clone(),
            vendor,
            unique: adapters.iter().filter(|d| d.vendor() == vendor).count() == 1,
        })
    }

    pub fn interval(&self) -> Duration {
        Duration::from_millis(match self.vendor {
            Vendor::Nvidia => 3800,
            _ => 1800,
        })
    }

    pub fn monitor(self) -> impl FnMut() -> Sample {
        let id = HSTRING::from(&self.path);
        let mut intel = None;
        let mut hub = None;
        let mut next_hub = Instant::now();
        move || {
            let mut node = 0;
            let mut sample = Sample::default();
            if unsafe { CM_Locate_DevNodeW(&mut node, &id, CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS
            {
                sample.state = "Unavailable";
                return sample;
            }
            let integrated = self.vendor == Vendor::Intel
                && property(node, &DEVPKEY_Device_BusNumber, 0) == Some(0)
                && property(node, &DEVPKEY_Device_Address, 0) == Some(0x20000);
            if !integrated {
                match property(node, &DEVPKEY_Device_PowerData, 4) {
                    Some(1) => {}
                    Some(2..=4) => {
                        sample.state = "Sleeping";
                        return sample;
                    }
                    _ => {
                        sample.state = "Unknown power state";
                        return sample;
                    }
                }
            }
            if self.unique {
                match self.vendor {
                    Vendor::Nvidia => {
                        nvidia(&mut sample);
                    }
                    Vendor::Intel => {
                        if intel.is_none() {
                            intel = Intel::open();
                        }
                        if let Some(device) = &mut intel
                            && device.sample(&mut sample).is_none()
                        {
                            intel = None;
                        }
                    }
                    _ => {}
                }
            }
            if integrated && sample.celsius.is_none() && Instant::now() >= next_hub {
                if hub.is_none() {
                    hub = TechHub::open();
                }
                sample.celsius = hub.as_ref().and_then(TechHub::temperature);
                if sample.celsius.is_none() {
                    hub = None;
                    next_hub = Instant::now() + Duration::from_secs(60);
                }
            }
            if sample.celsius.is_none() {
                sample.celsius = windows_temperature(node);
            }
            sample.state = match (sample.watts, sample.celsius) {
                (None, None) => "No data",
                _ => "Active",
            };
            sample
        }
    }
}

fn property(node: u32, key: &DEVPROPKEY, offset: usize) -> Option<u32> {
    let mut data = [0u8; 128];
    let mut size = data.len() as u32;
    let mut kind = DEVPROPTYPE::default();
    let result = unsafe {
        CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(data.as_mut_ptr()), &mut size, 0)
    };
    if result != CR_SUCCESS {
        return None;
    }
    Some(u32::from_le_bytes(bytes(&data[..size as usize], offset)?))
}

fn degrees(value: f64) -> Option<f64> {
    (value > 0.0 && value <= 150.0).then_some(value)
}
fn power(value: f64) -> Option<f64> {
    (0.0..2000.0).contains(&value).then_some(value)
}

fn windows_temperature(node: u32) -> Option<f64> {
    let key = DEVPROPKEY {
        fmtid: GUID::from_u128(0x60b193cb_5276_4d0f_96fc_f173abad3ec6),
        pid: 2,
    };
    let luid = LUID {
        LowPart: property(node, &key, 0)?,
        HighPart: property(node, &key, 4)? as i32,
    };
    let mut adapter = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: luid,
        hAdapter: 0,
    };
    unsafe {
        D3DKMTOpenAdapterFromLuid(&mut adapter).ok().ok()?;
        let mut data = D3DKMT_ADAPTER_PERFDATA::default();
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: adapter.hAdapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: ptr::from_mut(&mut data).cast(),
            PrivateDriverDataSize: size_of_val(&data) as u32,
        };
        let status = D3DKMTQueryAdapterInfo(&mut query);
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: adapter.hAdapter,
        });
        status.ok().ok()?;
        degrees(f64::from(data.Temperature) / 10.0)
    }
}

type Handle = *mut c_void;

fn nvidia(sample: &mut Sample) -> Option<()> {
    type Init = unsafe extern "C" fn() -> i32;
    type Device = unsafe extern "C" fn(u32, *mut Handle) -> i32;
    type Power = unsafe extern "C" fn(Handle, *mut u32) -> i32;
    type Temperature = unsafe extern "C" fn(Handle, u32, *mut u32) -> i32;
    unsafe {
        let lib = Library::load_with_flags("nvml.dll", LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let init = lib.get::<Init>(b"nvmlInit_v2").ok()?;
        let close = lib.get::<Init>(b"nvmlShutdown").ok()?;
        let find = lib.get::<Device>(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
        let watts = lib.get::<Power>(b"nvmlDeviceGetPowerUsage").ok()?;
        let thermal = lib.get::<Temperature>(b"nvmlDeviceGetTemperature").ok()?;
        if init() != 0 {
            return None;
        }
        let mut gpu = ptr::null_mut();
        if find(0, &mut gpu) == 0 {
            let mut value = 0;
            if watts(gpu, &mut value) == 0 {
                sample.watts = power(f64::from(value) / 1000.0);
            }
            if thermal(gpu, 0, &mut value) == 0 {
                sample.celsius = degrees(f64::from(value));
            }
        }
        close();
    }
    Some(())
}

type IntelClose = unsafe extern "C" fn(Handle) -> i32;
type Telemetry = unsafe extern "C" fn(Handle, *mut u64) -> i32;

struct Intel {
    _library: Library,
    api: Handle,
    device: Handle,
    close: IntelClose,
    read: Telemetry,
    previous: Option<(f64, f64)>,
}

impl Drop for Intel {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.api);
        }
    }
}

impl Intel {
    fn open() -> Option<Self> {
        type Init = unsafe extern "C" fn(*mut u32, *mut Handle) -> i32;
        type Enumerate = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> i32;
        unsafe {
            let library =
                Library::load_with_flags("ControlLib.dll", LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let start = library.get::<Init>(b"ctlInit").ok()?;
            let enumerate = library.get::<Enumerate>(b"ctlEnumerateDevices").ok()?;
            let close = *library.get::<IntelClose>(b"ctlClose").ok()?;
            let read = *library.get::<Telemetry>(b"ctlPowerTelemetryGet").ok()?;
            let mut options = [36u32, 0, 0x10001, 1, 0, 0, 0, 0, 0];
            let mut api = ptr::null_mut();
            if start(options.as_mut_ptr(), &mut api) != 0 {
                return None;
            }
            let mut adapter = Self {
                _library: library,
                api,
                device: ptr::null_mut(),
                close,
                read,
                previous: None,
            };
            let mut count = 0;
            if enumerate(api, &mut count, ptr::null_mut()) != 0
                || count != 1
                || enumerate(api, &mut count, &mut adapter.device) != 0
                || count != 1
                || adapter.device.is_null()
            {
                return None;
            }
            Some(adapter)
        }
    }

    fn sample(&mut self, sample: &mut Sample) -> Option<()> {
        // IGCL v0 telemetry is an aligned buffer of typed 24-byte items.
        let mut data = [0u64; 128];
        data[0] = 1024;
        if unsafe { (self.read)(self.device, data.as_mut_ptr()) } != 0 {
            return None;
        }
        let field = |word: usize, units: u32| {
            if data[word] as u8 != 1 || (data[word] >> 32) as u32 != units {
                return None;
            }
            let raw = data[word + 2];
            match data[word + 1] as u32 {
                9 => Some(f64::from_bits(raw)),
                8 => Some(f64::from(f32::from_bits(raw as u32))),
                _ => None,
            }
        };
        sample.celsius = field(13, 5).and_then(degrees);
        if let (Some(t), Some(energy)) = (field(1, 7), field(4, 6))
            && let Some((at, previous)) = self.previous.replace((t, energy))
            && (0.1..=6.5).contains(&(t - at))
        {
            sample.watts = power((energy - previous) / (t - at));
        }
        Some(())
    }
}

type ReadNode = unsafe extern "system" fn(*const i8, Handle, *mut u8, i32, *mut u8, i32) -> u8;
type Destroy = unsafe extern "system" fn(Handle, *mut u8, i32) -> u8;

struct TechHub {
    _library: Library,
    client: Handle,
    get: ReadNode,
    destroy: Destroy,
}

impl Drop for TechHub {
    fn drop(&mut self) {
        let mut error = [0u8; 4096];
        unsafe {
            (self.destroy)(self.client, error.as_mut_ptr(), 4096);
        }
    }
}

impl TechHub {
    fn open() -> Option<Self> {
        type Create = unsafe extern "system" fn(*mut Handle, *mut u8, i32) -> u8;
        unsafe {
            let folder =
                SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
            let path = folder.to_string().ok();
            CoTaskMemFree(Some(folder.as_ptr().cast()));
            let path = PathBuf::from(path?)
                .join(r"Dell\DTP\InstrumentationSubAgent\Dell.TechHub.NativeLibraryWrapper.dll");
            let library = Library::load_with_flags(
                path,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .ok()?;
            let create = library.get::<Create>(b"CreateClient").ok()?;
            let get = *library.get::<ReadNode>(b"GetNode").ok()?;
            let destroy = *library.get::<Destroy>(b"DestroyClient").ok()?;
            let mut client = ptr::null_mut();
            let mut error = [0u8; 4096];
            if create(&mut client, error.as_mut_ptr(), 4096) == 0 || client.is_null() {
                return None;
            }
            Some(Self {
                _library: library,
                client,
                get,
                destroy,
            })
        }
    }

    fn temperature(&self) -> Option<f64> {
        let mut text = [0u8; 4096];
        let mut error = [0u8; 4096];
        let path = c"Platform.SOC.Thermal.CurrentTemperature.GT.Max";
        if unsafe {
            (self.get)(
                path.as_ptr(),
                self.client,
                text.as_mut_ptr(),
                4096,
                error.as_mut_ptr(),
                4096,
            )
        } == 0
        {
            return None;
        }
        degrees(
            CStr::from_bytes_until_nul(&text)
                .ok()?
                .to_str()
                .ok()?
                .trim()
                .parse()
                .ok()?,
        )
    }
}
