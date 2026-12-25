use crate::{
    folder,
    model::{Kind::*, Reading},
    program_files,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{Arc, LazyLock, Mutex, mpsc},
    thread,
    time::Duration,
};

fn provider_command() -> Option<Command> {
    let assembly = folder().join("TrayMonR.Provider.dll");
    let apphost = folder().join("TrayMonR.Provider.exe");
    if !assembly.is_file() {
        return None;
    }
    let mut command = if apphost.is_file() {
        Command::new(apphost)
    } else {
        let mut command = Command::new(program_files()?.join(r"dotnet\dotnet.exe"));
        command.arg(assembly);
        command
    };
    // The provider inherits the admin token. CLR hooks and profilers must not come from the user environment.
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if ["DOTNET_", "CORECLR_", "COREHOST_", "COMPLUS_", "COR_"]
            .iter()
            .any(|prefix| upper.starts_with(prefix))
        {
            command.env_remove(name);
        }
    }
    command
        .env("DOTNET_EnableDiagnostics", "0")
        .env("PATH", crate::system_path("")?)
        .current_dir(folder())
        .creation_flags(0x08000000);
    Some(command)
}

pub fn setup(args: impl IntoIterator<Item = OsString>) -> i32 {
    provider_command()
        .and_then(|mut command| command.arg("--setup").args(args).status().ok())
        .and_then(|status| status.code())
        .unwrap_or(1)
}

type Pending = Arc<Mutex<HashMap<u64, (String, mpsc::Sender<Value>)>>>;

struct Channel {
    child: Child,
    input: mpsc::Sender<Value>,
    pending: Pending,
    reader: thread::JoinHandle<()>,
}
impl Channel {
    fn open() -> Option<Self> {
        let mut child = provider_command()?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let output = BufReader::new(child.stdout.take()?);
        let (input, requests) = mpsc::channel();
        let pending: Pending = Default::default();
        let replies = pending.clone();
        // Neither pipe can block the tray thread or hold the process lock.
        thread::spawn(move || {
            for request in requests {
                if writeln!(stdin, "{request}")
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        let reader = thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                let Ok(mut response) = serde_json::from_str::<Value>(&line) else {
                    break;
                };
                let Some(id) = response["id"].as_u64() else {
                    break;
                };
                if let Some((_, tx)) = replies.lock().unwrap().remove(&id) {
                    let _ = tx.send(response["result"].take());
                }
            }
            replies.lock().unwrap().clear();
        });
        Some(Self {
            child,
            input,
            pending,
            reader,
        })
    }

    fn send(&self, id: u64, request: Value) -> Option<mpsc::Receiver<Value>> {
        let (tx, rx) = mpsc::channel();
        let action = request["action"].as_str()?;
        let mut pending = self.pending.lock().unwrap();
        // Keep timed-out hardware requests outstanding until their real reply:
        // never pile up more work behind a stuck device.
        // A fresh scheduler check may overlap the menu's background snapshot.
        let limit = if action == "task" { 2 } else { 1 };
        if pending.values().filter(|(a, _)| a == action).count() >= limit {
            return None;
        }
        pending.insert(id, (action.into(), tx));
        if self
            .input
            .send(json!({"id":id, "request":request}))
            .is_err()
        {
            pending.remove(&id);
            return None;
        }
        Some(rx)
    }
}

#[derive(Default)]
struct Service {
    channel: Option<Channel>,
    serial: u64,
    failures: u8,
    retry: u64,
}

impl Service {
    fn failed(&mut self, now: u64) {
        self.failures = self.failures.saturating_add(1);
        if self.failures >= 5 {
            self.retry = now + 300000;
        }
    }
}

static SERVICE: LazyLock<Mutex<Service>> = LazyLock::new(Default::default);

pub fn refresh() {
    let mut service = SERVICE.lock().unwrap();
    service.retry = 0;
    service.failures = 0;
}

pub fn request(data: Value) -> Value {
    let timeout = match data["action"].as_str() {
        Some("task") => 1000,
        Some("inspect") => 2500,
        Some("slow" | "wear" | "raid") => 30000,
        _ => 10000,
    };
    let rx = {
        let mut service = SERVICE.lock().unwrap();
        let now = crate::now();
        if service.retry > now {
            return Value::Null;
        }
        if service
            .channel
            .as_mut()
            .is_some_and(|c| c.reader.is_finished() || !matches!(c.child.try_wait(), Ok(None)))
        {
            service.channel = None;
        }
        if service.channel.is_none() {
            service.channel = Channel::open();
        }
        service.serial += 1;
        service
            .channel
            .as_ref()
            .and_then(|c| c.send(service.serial, data))
    };
    let value = rx
        .and_then(|rx| rx.recv_timeout(Duration::from_millis(timeout)).ok())
        .unwrap_or_default();
    if value.is_null() {
        SERVICE.lock().unwrap().failed(crate::now());
    } else {
        refresh();
    }
    value
}

// Menu display can use a snapshot. Mutating actions always query the scheduler again.
pub fn task_snapshot() -> Value {
    static SNAPSHOT: Mutex<(Value, bool)> = Mutex::new((Value::Null, false));
    let mut slot = SNAPSHOT.lock().unwrap();
    if !slot.1 {
        slot.1 = true;
        thread::spawn(|| {
            let value = action("task");
            *SNAPSHOT.lock().unwrap() = (value, false);
        });
    }
    slot.0.clone()
}

#[derive(Default)]
pub struct Provider {
    pub note: String,
    pub driver_blocked: bool,
    pub asleep: usize,
}
impl Provider {
    pub fn slow(&mut self, sensors: &Value) -> Vec<Reading> {
        let response = request(json!({"action":"slow","sensors":sensors}));
        self.board_readings(&response)
    }
    fn board_readings(&mut self, response: &Value) -> Vec<Reading> {
        self.driver_blocked = response["DriverBlocked"] == true;
        self.note = if response.is_null() {
            "Нет ответа TrayMonR.Provider".into()
        } else {
            ["LastError", "Ring0Note"]
                .into_iter()
                .filter_map(|f| response[f].as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let mut rows = vec![];
        if response["Available"] == true {
            let mut r = Reading::new(CpuTemp, "", response["CpuTemp"].as_f64());
            if let Some(t) = r.value {
                r.detail = format!("Пакет {} °C", t.round());
                if let Some(p) = response["CpuPackage"].as_str() {
                    r.detail.push_str(&format!(" · CPU №{p}"));
                }
            } else {
                r.detail = if response["DriverBlocked"] == true {
                    "Драйвер не отвечает"
                } else if !crate::elevated() {
                    "Нужен запуск от администратора"
                } else {
                    "Нет доступа к температуре CPU"
                }
                .into();
            }
            rows.push(r);
        }
        let fans = response["Fans"].as_array();
        for f in fans.into_iter().flatten() {
            let (Some(chip), Some(name)) = (f["Chip"].as_str(), f["Name"].as_str()) else {
                continue;
            };
            let mut r = Reading::new(Fan, &format!("{chip}/{name}"), f["Rpm"].as_f64());
            if fans
                .into_iter()
                .flatten()
                .filter(|v| v["Name"] == name)
                .count()
                == 1
            {
                r.old_key = Some(name.into());
            }
            r.label = if name == "Fan #1" {
                format!("Вентилятор CPU ({name}) · {chip}")
            } else {
                format!("{name} · {chip}")
            };
            if let Some(d) = f["Duty"].as_f64() {
                r.facts.push(("задание %", d));
                r.stalled_driven = d > 0. && r.value == Some(0.);
                r.detail.push_str(&format!(" · задание {d:.0}%"));
            }
            rows.push(r);
        }
        rows
    }

    pub fn raid(&mut self, refresh: bool, tools: &Value) -> Vec<Reading> {
        let response = request(json!({"action":"raid","refresh":refresh,"tools":tools}));
        self.raid_readings(&response)
    }
    fn raid_readings(&mut self, response: &Value) -> Vec<Reading> {
        self.asleep = response["AsleepUnseen"].as_u64().unwrap_or_default() as usize;
        self.note = if response.is_null() {
            "Нет ответа TrayMonR.Provider".into()
        } else {
            ["LastError", "Note"]
                .into_iter()
                .filter_map(|f| response[f].as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        };
        if self.asleep > 0 {
            self.note.push_str(&format!(
                " Спят с запуска, ещё не опознаны · {}",
                self.asleep
            ));
        }
        let mut rows = vec![];
        for d in response["disks"]
            .as_array()
            .or_else(|| response.as_array())
            .into_iter()
            .flatten()
        {
            let Some(key) = d["SourceKey"].as_str() else {
                continue;
            };
            let mut r = Reading::new(Raid, key, d["Temp"].as_f64());
            r.label = format!("{} · {key}", d["Name"].as_str().unwrap_or("RAID"));
            r.health[0] = d["Failed"].as_bool();
            if let Some(failed) = r.health[0] {
                r.facts.push(("SMART отказ", f64::from(failed)));
            }
            r.severity = Some(r.value.unwrap_or_default());
            if d["Asleep"] == true {
                r.detail = "Диск спит (standby)".into();
            } else if r.value.is_none() {
                r.detail = "Прошивка не сообщает температуру".into();
            }
            if let Some(h) = d["Health"].as_str() {
                r.detail.push_str(&format!(" · SMART {h}"));
                if d["PreviousHealth"] == true
                    && let Some(at) = d["HealthAt"].as_str()
                {
                    r.detail.push_str(&format!(" (данные {at})"));
                }
            }
            rows.push(r);
        }
        rows
    }
}
pub fn action(what: &str) -> Value {
    request(json!({"action":what}))
}
#[test]
fn failed_launches_pause_the_provider() {
    let mut service = Service::default();
    for at in 1..5 {
        service.failed(at);
        assert_eq!(service.retry, 0);
    }
    service.failed(5);
    assert_eq!(service.retry, 300005);
}

#[test]
fn provider_preserves_package_fan_identity_sleep_and_prior_health() {
    let mut provider = Provider::default();
    let rows = provider.board_readings(
        &json!({"Available":true,"CpuTemp":72,"CpuPackage":"2","Fans":[
            {"Name":"Fan #1","Chip":"Alpha","Rpm":854,"Duty":30},
            {"Name":"Fan #1","Chip":"Beta","Rpm":0,"Duty":20}
        ]}),
    );
    assert!(rows[0].detail.contains("№2"));
    assert_ne!(rows[1].key, rows[2].key);
    assert!(rows[1].old_key.is_none());
    assert!(rows[2].stalled_driven);
    let rows=provider.raid_readings(&json!({"AsleepUnseen":2,"disks":[
        {"SourceKey":"disk1","Asleep":true,"PreviousHealth":true,"Health":"FAILED","Failed":true,"HealthAt":"12.12.2026 10:25"},
        {"SourceKey":"disk2","Asleep":false,"Failed":false}
    ]}));
    assert_eq!(provider.asleep, 2);
    assert_eq!(rows[0].health[0], Some(true));
    assert!(rows[0].detail.contains("спит") && rows[0].detail.contains("12.12.2026"));
    assert!(rows[1].value.is_none());
    assert_eq!(rows[1].severity, Some(0.));
}
pub fn task_description(info: &Value) -> String {
    let status = match info["state"].as_str() {
        Some("Ours") => "включён",
        Some("None") => "задачи нет",
        Some("Disabled") => "задача выключена",
        Some("Foreign") => "другая установка или учётная запись",
        Some("Broken") => "неверные параметры задачи",
        _ => "не удалось проверить задачу",
    };
    format!(
        "{status} {} {}",
        info["note"].as_str().unwrap_or_default(),
        info["command"].as_str().unwrap_or_default()
    )
}
