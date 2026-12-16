use crate::{
    config::{flag, integer, name},
    engine::Engine,
    folder,
    model::{Alarm, Event, Kind, Monitor},
    now,
    provider::Provider,
    stamp, wide,
};
use serde_json::json;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use windows_sys::Win32::System::EventLog::*;
const HEADER: &str = "time;id;value;unit;severity;status;measured_at;level";

pub fn event(item: &Event) {
    let kind = match item.level {
        Alarm::Critical => EVENTLOG_ERROR_TYPE,
        Alarm::Warning => EVENTLOG_WARNING_TYPE,
        _ => EVENTLOG_INFORMATION_TYPE,
    };
    let msg = wide(&item.text);
    unsafe {
        let handle = RegisterEventSourceW(null(), wide("TrayMon").as_ptr());
        if !handle.is_null() {
            ReportEventW(
                handle,
                kind,
                0,
                1000,
                null_mut(),
                1,
                0,
                &msg.as_ptr(),
                null(),
            );
            DeregisterEventSource(handle);
        }
    }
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
            let mut backup = suffix(&path, ".old");
            let mut i = 0;
            while backup.try_exists()? {
                i += 1;
                backup = suffix(&path, &format!(".old.{i}"));
            }
            fs::rename(&path, backup)?;
            size = 0;
        } else if size + rows.len() as u64 > max {
            let older = suffix(&path, ".1");
            regular(&older)?;
            fs::rename(&path, older)?;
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
    for f in [path, old, rolled] {
        fs::remove_file(f).unwrap();
    }
}

pub struct Logger {
    at: u64,
    tx: Option<mpsc::SyncSender<Batch>>,
    dropped: Arc<AtomicUsize>,
}
impl Logger {
    pub fn new() -> Self {
        Self {
            at: 0,
            tx: None,
            dropped: Arc::default(),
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
            path: folder().join(name(&cfg["Path"]).unwrap_or("TrayMon.csv")),
            max: integer(&cfg["MaxMb"], 1, 4096, 32) * 1048576,
            rows: rows(&e.monitor, &stamp()),
        };
        let dropped = self.dropped.clone();
        let tx = self.tx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::sync_channel::<Batch>(4);
            thread::spawn(move || {
                let mut provider = Provider::default();
                while let Ok(batch) = rx.recv() {
                    let local = batch.path.parent() == Some(folder())
                        && batch.path.file_name().is_some_and(|s| s == "TrayMon.csv");
                    let allowed =
                        local || provider.ask(json!({"action":"log","path":batch.path})) == true;
                    if !allowed || append(batch).is_err() {
                        dropped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            tx
        });
        if tx.try_send(batch).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        let n = self.dropped.load(Ordering::Relaxed);
        if n > 0 {
            e.note = format!(
                "Пропущено записей CSV · {n}. Проверьте путь, права и наличие модуля для внешних путей."
            );
        }
    }
}
