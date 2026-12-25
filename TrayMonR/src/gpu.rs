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

struct Card {
    key: String,
    model: String,
    fans: u32,
    unsupported: u8,
}

struct Nvml {
    cards: std::collections::HashMap<Device, Card>,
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
            cards: Default::default(),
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

    fn poll(&mut self) -> Vec<Reading> {
        let mut count = 0;
        if unsafe { (self.count)(&mut count) } != 0 {
            return vec![];
        }
        let mut rows = Vec::new();
        let mut present = Vec::new();
        for index in 0..count.min(32) {
            let mut handle = null_mut();
            if unsafe { (self.device)(index, &mut handle) } != 0 || handle.is_null() {
                continue;
            }
            present.push(handle);
            let old = index.to_string();
            let card = self.cards.entry(handle).or_insert_with(|| {
                let text = |f: Option<Text>| -> Option<String> {
                    let mut buf = [0; 96];
                    if unsafe { f?(handle, buf.as_mut_ptr(), 96) } != 0 {
                        return None;
                    }
                    let s = CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok()?.trim();
                    (!s.is_empty()).then(|| s.to_owned())
                };
                let key = text(self.uuid)
                    .and_then(|s| s.get(s.len().checked_sub(8)?..).map(str::to_owned))
                    .unwrap_or_else(|| old.clone());
                let model = text(self.name).unwrap_or_else(|| format!("№{}", index + 1));
                let mut fans = 1;
                if self
                    .fans
                    .is_some_and(|f| unsafe { f(handle, &mut fans) != 0 })
                {
                    fans = 1;
                }
                Card {
                    key,
                    model,
                    fans: fans.min(8),
                    unsupported: 0,
                }
            });
            let model = &card.model;
            let reading = |kind: crate::model::Kind, value| {
                let mut r = Reading::new(kind, &card.key, value);
                r.old_key = Some(old.clone());
                r.label = format!(
                    "{}{} · {model}",
                    kind.label(),
                    if count > 1 {
                        format!(" {}", index + 1)
                    } else {
                        String::new()
                    }
                );
                r
            };
            let mut util = [0u32; 2];
            let has_load = self
                .load
                .is_some_and(|f| unsafe { f(handle, util.as_mut_ptr()) == 0 });
            let mut load = reading(Gpu, has_load.then_some(util[0] as f64));
            let mut mem = [0u64; 3];
            let has_mem = self
                .mem
                .is_some_and(|f| unsafe { f(handle, mem.as_mut_ptr()) == 0 })
                && mem[0] > 0;
            let mut vram = reading(Vram, has_mem.then_some(mem[2] as f64 / GB));
            if has_mem {
                let pct = 100. * mem[2] as f64 / mem[0] as f64;
                vram.severity = Some(pct);
                vram.facts = vec![("всего", mem[0] as f64 / GB), ("занято %", pct)];
                vram.detail = format!(
                    "{:.1} / {:.1} ГБ · {:.0}%",
                    mem[2] as f64 / GB,
                    mem[0] as f64 / GB,
                    pct
                );
            }
            let mut temp = 0;
            let has_temp = self
                .temp
                .is_some_and(|f| unsafe { f(handle, 0, &mut temp) == 0 });
            let mut temperature = reading(GpuTemp, has_temp.then_some(temp as f64));
            if has_temp && has_load {
                load.detail.push_str(&format!(" · температура {temp} °C"));
                temperature
                    .detail
                    .push_str(&format!(" · загрузка {}%", util[0]));
            }
            for mut row in [load, vram, temperature] {
                if row.value.is_none() {
                    row.detail = format!("NVML не сообщает показания · {}", row.kind.label());
                }
                rows.push(row);
            }
            let mut channels = Vec::new();
            for fan in 0..card.fans {
                let mut info = [(1 << 24) | 12, fan, 0];
                let rpm = self
                    .rpm
                    .filter(|_| card.unsupported & (1 << fan) == 0)
                    .and_then(|f| match unsafe { f(handle, info.as_mut_ptr()) } {
                        0 => Some(info[2]),
                        3 | 13 => {
                            card.unsupported |= 1 << fan;
                            None
                        }
                        _ => None,
                    });
                let mut value = 0;
                let duty = self
                    .duty
                    .is_some_and(|f| unsafe { f(handle, fan, &mut value) == 0 })
                    .then_some(value);
                channels.push((rpm, duty));
            }
            let (rpm, duty, stopped) = fan_summary(&channels);
            if rpm.is_some() || duty.is_some() {
                let mut row = reading(GpuFan, rpm.or(duty).map(f64::from));
                row.duty_only = rpm.is_none();
                row.stalled_driven = stopped;
                if row.duty_only {
                    row.detail = "Драйвер не сообщает обороты, остановку не видно".into();
                }
                if let Some(d) = duty {
                    row.facts.push(("задание %", d as f64));
                    row.detail.push_str(&format!(" · макс. задание {d}%"));
                }
                for (i, (r, d)) in channels.iter().enumerate() {
                    let show =
                        |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_else(|| "—".into());
                    row.detail.push_str(&format!(
                        "\n№{} · {} об/мин · задание {}%",
                        i + 1,
                        show(*r),
                        show(*d)
                    ));
                }
                rows.push(row);
            }
        }
        self.cards.retain(|device, _| present.contains(device));
        rows
    }
}

pub fn fan_summary(channels: &[(Option<u32>, Option<u32>)]) -> (Option<u32>, Option<u32>, bool) {
    (
        channels.iter().filter_map(|c| c.0).min(),
        channels.iter().filter_map(|c| c.1).max(),
        channels
            .iter()
            .any(|&(rpm, duty)| rpm == Some(0) && duty.is_some_and(|n| n > 0)),
    )
}

#[derive(Default)]
pub struct GpuReader {
    nvml: Option<Nvml>,
    retry: u64,
    failures: u8,
    known: std::collections::HashSet<String>,
}
impl GpuReader {
    pub fn needs_restart(&mut self, rows: &[Reading], now: u64) -> bool {
        let mut identified = 0;
        let mut lost = rows.is_empty();
        for card in rows.iter().filter(|r| r.kind == Gpu) {
            if card.key.len() == 8 {
                identified += 1;
                if !self.known.contains(&card.key) {
                    self.known.insert(card.key.clone());
                }
            }
            if !rows.iter().any(|r| {
                r.key == card.key && matches!(r.kind, Gpu | GpuTemp | Vram) && r.value.is_some()
            }) {
                lost = true;
            }
        }
        self.failures = if lost {
            self.failures.saturating_add(1)
        } else {
            0
        };
        if now < self.retry {
            return false;
        }
        if identified < self.known.len() {
            // Retry discovery once per change. poll() enumerates devices on every
            // read, so a returning card is still visible without repeated restarts.
            self.known
                .retain(|key| rows.iter().any(|card| card.kind == Gpu && card.key == *key));
            return true;
        }
        self.failures >= 3
    }
    pub fn poll(&mut self, now: u64) -> Vec<Reading> {
        if self.nvml.is_none() && now >= self.retry {
            self.retry = now + 60000;
            self.nvml = Nvml::open();
        }
        let Some(nvml) = &mut self.nvml else {
            return vec![];
        };
        let rows = nvml.poll();
        if self.needs_restart(&rows, now) {
            self.nvml = None;
            self.retry = now + 60000;
            self.nvml = Nvml::open();
        }
        rows
    }
}
