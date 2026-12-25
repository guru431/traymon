use crate::{
    model::{Kind::*, Power, Reading},
    perf::Query,
    wide,
};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Power::*, SystemInformation::*},
};

pub const GB: f64 = 1073741824.;

pub fn core(query: &mut Query, now: u64) -> Vec<Reading> {
    let cpu = Reading::new(Cpu, "", query.load());
    let mut ram = Reading::new(Ram, "", None);
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        let used = m.ullTotalPhys.saturating_sub(m.ullAvailPhys) as f64 / GB;
        ram.value = Some(used);
        ram.severity = Some(m.dwMemoryLoad as f64);
        ram.facts = vec![
            ("всего", m.ullTotalPhys as f64 / GB),
            ("занято %", m.dwMemoryLoad as f64),
        ];
        ram.detail = format!(
            "{used:.1} / {:.1} ГБ · {}% · выделено {:.1} / {:.1} ГБ",
            m.ullTotalPhys as f64 / GB,
            m.dwMemoryLoad,
            m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile) as f64 / GB,
            m.ullTotalPageFile as f64 / GB
        );
    }
    let h = now as f64 / 3_600_000.;
    let mut up = Reading::new(Uptime, "", Some(h));
    up.severity = Some(0.);
    let hours = h.round() as u64;
    up.detail = if hours < 24 {
        format!("{h:.1} ч без перезагрузки")
    } else {
        format!(
            "{} сут {} ч без перезагрузки{}",
            hours / 24,
            hours % 24,
            if h >= 99. {
                " (на значке сутки)"
            } else {
                ""
            }
        )
    };
    let mut rows = vec![cpu, ram, up];
    let mut p = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut p) } != 0
        && p.BatteryFlag != 128
        && !(p.BatteryFlag == 255 && p.BatteryLifePercent > 100)
    {
        let charge = (p.BatteryLifePercent <= 100).then_some(p.BatteryLifePercent as f64);
        let mut bat = Reading::new(Battery, "", charge);
        let battery = match p.ACLineStatus {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        };
        let state = match battery {
            Some(true) => "от батареи",
            Some(false) => "от сети",
            None => "питание неизвестно",
        };
        bat.power = Some(Power {
            battery,
            ..Default::default()
        });
        if let Some(active) = battery {
            bat.facts.push(("от батареи", f64::from(active)));
        }
        bat.detail = format!(
            "{} · {state}",
            charge
                .map(|v| format!("{v}%"))
                .unwrap_or_else(|| "Заряд неизвестен".into())
        );
        if p.BatteryLifeTime != u32::MAX {
            bat.facts
                .push(("осталось мин", p.BatteryLifeTime as f64 / 60.));
            bat.detail.push_str(&format!(
                " · {} мин",
                (p.BatteryLifeTime as f64 / 60.).round()
            ));
        }
        rows.push(bat);
    }
    rows
}

pub fn space() -> Vec<Reading> {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SEM_FAILCRITICALERRORS, SetThreadErrorMode,
    };
    let mut previous = 0;
    let changed = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut previous) } != 0;
    let mask = unsafe { GetLogicalDrives() };
    let mut rows = vec![];
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let key = format!("{}:", char::from(b'A' + i));
        let path = wide(&format!("{key}\\"));
        // Removable, fixed and RAM disk. Empty readers must not prompt the user.
        if !matches!(unsafe { GetDriveTypeW(path.as_ptr()) }, 2 | 3 | 6) {
            continue;
        }
        let (mut free, mut total) = (0, 0);
        if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, null_mut()) } == 0
            || total == 0
        {
            continue;
        }
        let (free, total) = (free as f64 / GB, total as f64 / GB);
        let pct = 100. * (1. - free / total);
        let mut row = Reading::new(Free, &key, Some(free));
        row.severity = Some(pct);
        row.facts = vec![("всего", total), ("занято %", pct)];
        let amount = if free > 0. && free * 1024. < 0.1 {
            "<0,1 МБ".into()
        } else if free > 0. && free < 1. {
            format!("{:.1} МБ", free * 1024.)
        } else {
            format!("{free:.1} ГБ")
        };
        row.detail = format!("{amount} из {total:.1} ГБ · занято {}%", pct.round());
        rows.push(row);
    }
    if changed {
        unsafe {
            SetThreadErrorMode(previous, null_mut());
        }
    }
    rows
}

fn property(handle: HANDLE, id: u32, out: &mut [u8]) -> usize {
    let input = [id, 0, 0, 0];
    let mut len = 0;
    // STORAGE_PROPERTY_QUERY, PropertyStandardQuery. The handle has zero requested access.
    if unsafe {
        DeviceIoControl(
            handle,
            0x002d1400,
            input.as_ptr().cast(),
            16,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut len,
            null_mut(),
        )
    } == 0
    {
        0
    } else {
        (len as usize).min(out.len())
    }
}

pub fn temperature(buf: &[u8]) -> Option<(f64, Option<(f64, f64)>)> {
    if buf.len() < 40 {
        return None;
    }
    let size = u32::from_le_bytes(buf[4..8].try_into().ok()?) as usize;
    let int = |i: usize| i16::from_le_bytes([buf[i], buf[i + 1]]);
    if !(40..=buf.len()).contains(&size) || int(12) == 0 {
        return None;
    }
    let t = int(26);
    if !(-39..200).contains(&t) {
        return None;
    }
    let (w, c) = (int(10), int(8));
    let limits = (w >= 40 && w < c && c <= 125).then_some((w as f64, c as f64));
    Some((t as f64, limits))
}

fn field(buf: &[u8], index: usize) -> String {
    if buf.len() < 36 {
        return String::new();
    }
    let offset = u32::from_le_bytes(buf[index..index + 4].try_into().unwrap()) as usize;
    if offset == 0 || offset >= buf.len() {
        return String::new();
    }
    let raw = buf[offset..].split(|b| *b == 0).next().unwrap();
    String::from_utf8_lossy(raw).trim().to_owned()
}

pub fn disks() -> Vec<Reading> {
    let mut found = vec![];
    for i in 0..32 {
        let path = wide(&format!(r"\\.\PhysicalDrive{i}"));
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            continue;
        }
        let mut buf = [0u8; 1024];
        let n = property(h, 52, &mut buf);
        if let Some((temp, limits)) = temperature(&buf[..n]) {
            let n = property(h, 0, &mut buf);
            let d = &buf[..n];
            let model = format!("{} {}", field(d, 12), field(d, 16));
            let model = if model.trim().is_empty() {
                format!("Диск {i}")
            } else {
                model.trim().into()
            };
            let mut row = Reading::new(Disk, &field(d, 24).to_uppercase(), Some(temp));
            row.limits = limits;
            row.label = model;
            found.push(row);
        }
        unsafe {
            CloseHandle(h);
        }
    }
    found
}

// Attach wear only to a unique model match. A partially covered model uses the
// complete library set, otherwise two identical drives could exchange identities.
pub fn merge(disks: &mut Vec<Reading>, library: &serde_json::Value) {
    let normalize = |s: &str| {
        let lower = s.trim().to_lowercase();
        lower
            .strip_prefix("nvme ")
            .unwrap_or(&lower)
            .trim()
            .to_owned()
    };
    if let Some(all) = library.as_array() {
        let mut models = std::collections::BTreeMap::<String, Vec<_>>::new();
        for r in all {
            if let Some(s) = r["Name"].as_str() {
                models.entry(normalize(s)).or_default().push(r);
            }
        }
        for (model, items) in models {
            let count = disks
                .iter()
                .filter(|d| normalize(&d.label) == model)
                .count();
            if items.len() > count {
                disks.retain(|d| normalize(&d.label) != model);
                for r in &items {
                    if let Some(t) = r["Temp"].as_f64() {
                        let mut row = Reading::new(Disk, "", Some(t));
                        row.label = r["Name"].as_str().unwrap().into();
                        health(&mut row, r);
                        disks.push(row);
                    }
                }
            }
            if items.len() == 1
                && count == 1
                && let Some(d) = disks.iter_mut().find(|d| normalize(&d.label) == model)
            {
                health(d, items[0]);
            }
        }
    }
    let mut serials = std::collections::HashMap::new();
    for d in disks.iter_mut() {
        d.key = d.key.trim().to_uppercase();
        *serials.entry(d.key.clone()).or_insert(0) += 1;
    }
    let mut counts = std::collections::HashMap::new();
    for d in disks {
        if d.key.is_empty() || serials[&d.key] != 1 {
            let n = counts.entry(d.label.to_lowercase()).or_insert(0);
            *n += 1;
            d.key = format!("{}@unknown#{n}", d.label);
        } else {
            d.key = format!("{}@{}", d.label, d.key);
        }
    }
}
fn health(d: &mut Reading, row: &serde_json::Value) {
    if let Some(w) = row["WearPercent"].as_f64().filter(|v| *v >= 0.) {
        d.health[0] = Some(w >= 95.);
        d.facts.push(("износ %", w));
        d.detail.push_str(&format!(" · износ {w}%"));
    }
    if let Some(s) = row["SparePercent"].as_f64().filter(|v| *v >= 0.) {
        d.health[1] = Some(s < 10.);
        d.facts.push(("резерв %", s));
        d.detail.push_str(&format!(" · резерв {s}%"));
    }
}
