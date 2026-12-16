use crate::{
    hardware::GB,
    model::{Kind::*, Reading},
    program_files, system_path, wide,
};
use std::{
    ffi::{CStr, c_void},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    },
};

// NVML has a C ABI. Query optional entry points separately, so a driver with
// no tachometer API can still supply utilization, temperature and memory.
type Device = *mut c_void;
type Init = unsafe extern "C" fn() -> i32;
type Count = unsafe extern "C" fn(*mut u32) -> i32;
type DeviceAt = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Text = unsafe extern "C" fn(Device, *mut u8, u32) -> i32;
type Number = unsafe extern "C" fn(Device, *mut u32) -> i32;
type Indexed = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Memory = unsafe extern "C" fn(Device, *mut u64) -> i32;

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

struct Nvml {
    _library: Library,
    stop: Init,
    count: Count,
    device: DeviceAt,
    name: Option<Text>,
    uuid: Option<Text>,
    load: Option<Number>,
    mem: Option<Memory>,
    temp: Option<Indexed>,
    fans: Option<Number>,
    duty: Option<Indexed>,
    rpm: Option<Number>,
}
impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            (self.stop)();
        }
    }
}

impl Nvml {
    fn open() -> Option<Self> {
        let paths = [
            system_path("nvml.dll"),
            program_files().map(|p| p.join(r"NVIDIA Corporation\NVSMI\nvml.dll")),
        ];
        let lib = paths.into_iter().flatten().find_map(|p| {
            let h = unsafe {
                LoadLibraryExW(
                    wide(&p.to_string_lossy()).as_ptr(),
                    null_mut(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            (!h.is_null()).then(|| Library(h))
        })?;
        macro_rules! function {
            ($name:literal,$ty:ty) => {
                unsafe {
                    GetProcAddress(lib.0, concat!($name, "\0").as_ptr()).map(|p| {
                        std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
                    })
                }
            };
        }
        let start = function!("nvmlInit_v2", Init)?;
        let stop = function!("nvmlShutdown", Init)?;
        let count = function!("nvmlDeviceGetCount_v2", Count)?;
        let device = function!("nvmlDeviceGetHandleByIndex_v2", DeviceAt)?;
        if unsafe { start() } != 0 {
            return None;
        }
        Some(Self {
            stop,
            count,
            device,
            name: function!("nvmlDeviceGetName", Text),
            uuid: function!("nvmlDeviceGetUUID", Text),
            load: function!("nvmlDeviceGetUtilizationRates", Number),
            mem: function!("nvmlDeviceGetMemoryInfo", Memory),
            temp: function!("nvmlDeviceGetTemperature", Indexed),
            fans: function!("nvmlDeviceGetNumFans", Number),
            duty: function!("nvmlDeviceGetFanSpeed_v2", Indexed),
            rpm: function!("nvmlDeviceGetFanSpeedRPM", Number),
            _library: lib,
        })
    }

    fn poll(&self) -> Vec<Reading> {
        let mut count = 0;
        if unsafe { (self.count)(&mut count) } != 0 {
            return vec![];
        }
        let mut rows = Vec::new();
        for index in 0..count.min(32) {
            let mut handle = null_mut();
            if unsafe { (self.device)(index, &mut handle) } != 0 || handle.is_null() {
                continue;
            }
            let text = |f: Option<Text>| -> Option<String> {
                let mut buf = [0; 96];
                if unsafe { f?(handle, buf.as_mut_ptr(), 96) } != 0 {
                    return None;
                }
                let s = CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok()?.trim();
                (!s.is_empty()).then(|| s.to_owned())
            };
            let old = index.to_string();
            let key = text(self.uuid)
                .and_then(|s| s.get(s.len().checked_sub(8)?..).map(str::to_owned))
                .unwrap_or_else(|| old.clone());
            let model = text(self.name).unwrap_or_else(|| format!("№{}", index + 1));
            let reading = |kind: crate::model::Kind, value| {
                let mut r = Reading::new(kind, &key, value);
                r.old_key = Some(old.clone());
                r.label = format!("{} · {model}", kind.label());
                r
            };
            let mut util = [0u32; 2];
            let has_load = self
                .load
                .is_some_and(|f| unsafe { f(handle, util.as_mut_ptr()) == 0 });
            rows.push(reading(Gpu, has_load.then_some(util[0] as f64)));
            let mut mem = [0u64; 3];
            let has_mem = self
                .mem
                .is_some_and(|f| unsafe { f(handle, mem.as_mut_ptr()) == 0 })
                && mem[0] > 0;
            let mut vram = reading(Vram, has_mem.then_some(mem[2] as f64 / GB));
            if has_mem {
                let pct = 100. * mem[2] as f64 / mem[0] as f64;
                vram.severity = Some(pct);
                vram.detail = format!(
                    "{:.1} / {:.1} ГБ · {:.0}%",
                    mem[2] as f64 / GB,
                    mem[0] as f64 / GB,
                    pct
                );
            }
            rows.push(vram);
            let mut temp = 0;
            let has_temp = self
                .temp
                .is_some_and(|f| unsafe { f(handle, 0, &mut temp) == 0 });
            rows.push(reading(GpuTemp, has_temp.then_some(temp as f64)));
            let mut n = 1;
            if self.fans.is_some_and(|f| unsafe { f(handle, &mut n) != 0 }) {
                n = 1;
            }
            let mut channels = Vec::new();
            for fan in 0..n.min(32) {
                let mut info = [(1 << 24) | 12, fan, 0];
                let rpm = self
                    .rpm
                    .is_some_and(|f| unsafe { f(handle, info.as_mut_ptr()) == 0 })
                    .then_some(info[2]);
                let mut value = 0;
                let duty = self
                    .duty
                    .is_some_and(|f| unsafe { f(handle, fan, &mut value) == 0 })
                    .then_some(value);
                if rpm.is_some() || duty.is_some() {
                    channels.push((rpm, duty));
                }
            }
            if let Some(&(rpm, duty)) = channels
                .iter()
                .min_by_key(|(r, d)| (r.unwrap_or(u32::MAX), d.unwrap_or(u32::MAX)))
            {
                let mut row = reading(GpuFan, rpm.or(duty).map(f64::from));
                row.duty_only = rpm.is_none();
                row.stalled_driven = channels
                    .iter()
                    .any(|&(r, d)| r == Some(0) && d.is_some_and(|n| n > 0));
                if row.duty_only {
                    row.detail = "Обороты недоступны".into();
                }
                if let Some(d) = duty {
                    row.detail.push_str(&format!(" · задание {d}%"));
                }
                rows.push(row);
            }
        }
        rows
    }
}

#[derive(Default)]
pub struct GpuReader {
    nvml: Option<Nvml>,
    retry: u64,
    failures: u8,
}
impl GpuReader {
    pub fn poll(&mut self, now: u64) -> Vec<Reading> {
        if self.nvml.is_none() && now >= self.retry {
            self.retry = now + 60000;
            self.nvml = Nvml::open();
        }
        let Some(nvml) = &self.nvml else {
            return vec![];
        };
        let rows = nvml.poll();
        if rows.iter().any(|r| r.value.is_some()) {
            self.failures = 0;
        } else {
            self.failures = self.failures.saturating_add(1);
            if self.failures >= 3 && now >= self.retry {
                self.nvml = None;
            }
        }
        rows
    }
}
