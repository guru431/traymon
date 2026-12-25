use crate::{
    config::{flag, integer, name},
    engine::Engine,
    folder,
    model::{Alarm, Event, Kind, Monitor},
    now, stamp, wide,
};
use serde_json::json;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{Arc, mpsc},
    thread,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION},
    System::EventLog::*,
};
const HEADER: &str = "time;id;value;unit;severity;status;measured_at;level";

fn register() -> Result<(), String> {
    use windows_sys::Win32::System::Registry::*;
    static READY: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if READY.get().is_some() {
        return Ok(());
    }
    let path = wide(r"SYSTEM\CurrentControlSet\Services\EventLog\Application\TrayMon");
    let file = wide("EventMessageFile");
    let types = wide("TypesSupported");
    let check = |rc: u32| {
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("Регистрация журнала Windows · код {rc}"))
        }
    };
    unsafe {
        let mut supported = 0u32;
        let mut len = 4;
        let mut size = 0;
        if RegGetValueW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            types.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut supported as *mut u32).cast(),
            &mut len,
        ) == 0
            && supported & 7 == 7
            && RegGetValueW(
                HKEY_LOCAL_MACHINE,
                path.as_ptr(),
                file.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                &mut size,
            ) == 0
            && size > 2
        {
            READY.set(()).ok();
            return Ok(());
        }
        let target = crate::system_path("EventCreate.exe").ok_or("Недоступна системная папка")?;
        let target = wide(&target.to_string_lossy());
        let mut h = null_mut();
        check(RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut h,
            null_mut(),
        ))?;
        let rc = RegSetValueExW(
            h,
            file.as_ptr(),
            0,
            REG_EXPAND_SZ,
            target.as_ptr().cast(),
            (target.len() * 2) as u32,
        );
        let rc2 = RegSetValueExW(
            h,
            types.as_ptr(),
            0,
            REG_DWORD,
            7u32.to_le_bytes().as_ptr(),
            4,
        );
        RegCloseKey(h);
        check(rc)?;
        check(rc2)?;
    }
    READY.set(()).ok();
    Ok(())
}
pub fn event(item: &Event) -> String {
    let mut error = register().err().unwrap_or_default();
    let kind = match item.level {
        Alarm::Critical => EVENTLOG_ERROR_TYPE,
        Alarm::Warning => EVENTLOG_WARNING_TYPE,
        _ => EVENTLOG_INFORMATION_TYPE,
    };
    let msg = wide(&format!("TrayMonR [{}] {}", item.tag, item.text));
    unsafe {
        let handle = RegisterEventSourceW(null(), wide("TrayMon").as_ptr());
        if handle.is_null()
            || ReportEventW(
                handle,
                kind,
                0,
                1000,
                null_mut(),
                1,
                0,
                &msg.as_ptr(),
                null(),
            ) == 0
        {
            error.push_str(&format!(" Журнал Windows · {}", io::Error::last_os_error()));
        }
        if !handle.is_null() {
            DeregisterEventSource(handle);
        }
    }
    error
}

fn field(text: &str) -> String {
    if text.contains([';', '"', '\r', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.into()
    }
}
pub fn rows(m: &Monitor, time: &str) -> String {
    let mut rows = String::new();
    for s in &m.slots {
        if s.measured.is_empty() {
            continue;
        }
        let status = if !s.live() {
            "dead"
        } else if s.waiting {
            "stale"
        } else {
            "ok"
        };
        let id = if s.kind == Kind::GpuFan && s.data.duty_only {
            format!("duty.{}", s.id)
        } else {
            s.id.clone()
        };
        let value = s.value().map(|n| format!("{n:.3}")).unwrap_or_default();
        let sev = s.severity.map(|n| format!("{n:.1}")).unwrap_or_default();
        rows.push_str(&format!(
            "{time};{};{value};{};{sev};{status};{};{}\n",
            field(&id),
            s.unit(),
            s.measured,
            s.level as i8
        ));
    }
    rows
}

struct Batch {
    path: PathBuf,
    max: u64,
    rows: String,
}

fn suffix(p: &Path, tail: &str) -> PathBuf {
    let mut name = p.as_os_str().to_os_string();
    name.push(tail);
    PathBuf::from(name)
}
fn regular(p: &Path) -> io::Result<u64> {
    match fs::symlink_metadata(p) {
        Ok(meta) if meta.is_file() => Ok(meta.len()),
        Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}
fn archive(path: &Path) -> io::Result<()> {
    let mut backup = suffix(path, ".old");
    let mut i = 0;
    loop {
        match crate::atomic_file::move_new(path, &backup) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && backup.is_file() => {
                i += 1;
                backup = suffix(path, &format!(".old.{i}"));
            }
            result => return result,
        }
    }
}
fn append(batch: Batch) -> io::Result<()> {
    let Batch { path, max, rows } = batch;
    let mut size = regular(&path)?;
    if size > 0 {
        let mut header = String::new();
        {
            use std::io::Read;
            BufReader::new(File::open(&path)?)
                .take(256)
                .read_line(&mut header)?;
        }
        if header.trim_start_matches('\u{feff}').trim_end() != HEADER {
            archive(&path)?;
            size = 0;
        } else if size + rows.len() as u64 > max {
            let older = suffix(&path, ".1");
            regular(&older)?;
            if let Err(e) = fs::rename(&path, &older) {
                // A reader holding .1 without delete sharing can cause either Windows error.
                if matches!(
                    e.raw_os_error().map(|n| n as u32),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                ) && older.is_file()
                {
                    archive(&path)?;
                } else {
                    return Err(e);
                }
            }
            size = 0;
        }
    }
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    if size == 0 {
        writeln!(f, "{HEADER}")?;
    }
    f.write_all(rows.as_bytes())
}

#[test]
fn log_keeps_old_formats_and_rotates_before_exceeding_limit() {
    let path = std::env::temp_dir().join(format!("traymon-rotation-{}.csv", std::process::id()));
    let old = suffix(&path, ".old");
    let rolled = suffix(&path, ".1");
    let batch = |max| Batch {
        path: path.clone(),
        max,
        rows: "sample\n".into(),
    };
    fs::write(&path, "old format\n").unwrap();
    append(batch(4096)).unwrap();
    assert_eq!(fs::read_to_string(&old).unwrap(), "old format\n");
    let first = fs::read_to_string(&path).unwrap();
    assert_eq!(first, format!("{HEADER}\nsample\n"));
    append(batch(first.len() as u64 + 1)).unwrap();
    assert_eq!(fs::read_to_string(&rolled).unwrap(), first);
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    let held = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&rolled)
        .unwrap();
    let extra = suffix(&path, ".old.1");
    let next = format!("{HEADER}\nnext\n");
    let result = append(Batch {
        rows: "next\n".into(),
        ..batch(first.len() as u64 + 1)
    });
    drop(held);
    let contents = [&path, &old, &rolled, &extra].map(fs::read_to_string);
    for f in [path, old, rolled, extra] {
        if f.exists() {
            fs::remove_file(f).unwrap();
        }
    }
    result.unwrap();
    let [current, legacy, previous, fallback] = contents.map(Result::unwrap);
    assert_eq!(current, next);
    assert_eq!(legacy, "old format\n");
    assert_eq!(previous, first);
    assert_eq!(fallback, first);
}

#[derive(Default)]
pub struct LogStatus {
    queued: usize,
    writing: bool,
    dropped: usize,
    failed: usize,
    rejected: usize,
    last: Option<(String, PathBuf)>,
    error: String,
}
pub fn log_path(e: &Engine) -> PathBuf {
    folder().join(name(&e.cfg.doc["Log"]["Path"]).unwrap_or("TrayMon.csv"))
}
pub fn diagnostics(e: &Engine) -> String {
    let status = e.csv.lock().unwrap();
    let path = log_path(e);
    let enabled = flag(&e.cfg.doc["Log"]["Enabled"], false);
    let mut text = format!(
        "CSV {} · {}\r\nОчередь {} · запись {} · пропуски очереди {} · ошибки {} · отказы пути {}\r\n",
        if enabled {
            "включён"
        } else {
            "выключен"
        },
        path.display(),
        status.queued,
        if status.writing {
            "идёт"
        } else {
            "завершена"
        },
        status.dropped,
        status.failed,
        status.rejected
    );
    if let Some((at, last)) = &status.last {
        text.push_str(&format!("Последняя запись · {at} · {}\r\n", last.display()));
    }
    if enabled && status.last.as_ref().is_none_or(|(_, last)| path != *last) {
        text.push_str("Запись по текущему пути ещё не подтверждена\r\n");
    }
    if !status.error.is_empty() {
        text.push_str(&format!("Последняя ошибка CSV · {}\r\n", status.error));
    }
    text
}
pub struct Logger {
    at: u64,
    tx: Option<mpsc::SyncSender<Batch>>,
    done: Option<mpsc::Receiver<()>>,
}
impl Logger {
    pub fn new() -> Self {
        Self {
            at: 0,
            tx: None,
            done: None,
        }
    }
    pub fn poll(&mut self, e: &mut Engine) {
        let cfg = &e.cfg.doc["Log"];
        let current = now();
        if !flag(&cfg["Enabled"], false)
            || current < self.at + 1000 * integer(&cfg["EverySeconds"], 30, 2147483647, 60)
        {
            return;
        }
        self.at = current;
        let batch = Batch {
            path: log_path(e),
            max: integer(&cfg["MaxMb"], 1, 4096, 32) * 1048576,
            rows: rows(&e.monitor, &stamp()),
        };
        let stats = Arc::clone(&e.csv);
        let tx = self.tx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::sync_channel::<Batch>(4);
            let (done, wait) = mpsc::channel();
            self.done = Some(wait);
            thread::spawn(move || {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
                };
                unsafe {
                    SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
                }
                let mut approved: Option<PathBuf> = None;
                while let Ok(batch) = rx.recv() {
                    {
                        let mut status = stats.lock().unwrap();
                        status.queued -= 1;
                        status.writing = true;
                    }
                    let local = batch.path.parent() == Some(folder())
                        && batch.path.file_name().is_some_and(|s| s == "TrayMon.csv");
                    let path = batch.path.clone();
                    let permission = if !path.is_absolute() {
                        json!("Ожидался полный путь журнала.")
                    } else if approved.as_ref() == Some(&path)
                        || local && !folder().join("TrayMonR.Provider.dll").is_file()
                    {
                        json!(true)
                    } else {
                        approved = None;
                        let check = crate::provider::request(json!({"action":"log","path":path}));
                        if check["clean"] == true {
                            approved = Some(path.clone());
                        }
                        check["permission"].clone()
                    };
                    let result = (permission == true).then(|| append(batch));
                    let mut status = stats.lock().unwrap();
                    status.writing = false;
                    match result {
                        None => {
                            status.rejected += 1;
                            status.error = format!(
                                "{} · {}",
                                stamp(),
                                permission.as_str().unwrap_or(
                                    "Не удалось проверить права на путь через TrayMonR.Provider."
                                )
                            );
                        }
                        Some(Err(err)) => {
                            status.failed += 1;
                            status.error = format!("{} · {err}", stamp());
                        }
                        Some(Ok(())) => status.last = Some((stamp(), path)),
                    }
                }
                let _ = done.send(());
            });
            tx
        });
        let mut status = e.csv.lock().unwrap();
        if tx.try_send(batch).is_err() {
            status.dropped += 1;
        } else {
            status.queued += 1;
        }
    }
}
impl Drop for Logger {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(done) = self.done.take() {
            let _ = done.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}
