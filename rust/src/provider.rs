use crate::{
    folder,
    model::{Kind::*, Reading},
    program_files,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, ChildStdout, Command, Stdio},
};

struct Channel {
    child: Child,
    output: BufReader<ChildStdout>,
}
impl Channel {
    fn open() -> Option<Self> {
        let assembly = folder().join("TrayMon.Provider.dll");
        if !assembly.is_file() {
            return None;
        }
        let host = program_files()?.join(r"dotnet\dotnet.exe");
        let mut child = Command::new(host)
            .arg(assembly)
            .current_dir(folder())
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let output = BufReader::new(child.stdout.take()?);
        Some(Self { child, output })
    }
    fn ask(&mut self, request: Value) -> Option<Value> {
        let stdin = self.child.stdin.as_mut()?;
        writeln!(stdin, "{request}").ok()?;
        stdin.flush().ok()?;
        let mut answer = String::new();
        self.output.read_line(&mut answer).ok()?;
        serde_json::from_str(&answer).ok()
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.child.stdin.take();
        // EOF asks the provider to close its driver. Never wait for hardware on the window thread.
    }
}

#[derive(Default)]
pub struct Provider {
    channel: Option<Channel>,
}
impl Provider {
    pub fn ask(&mut self, request: Value) -> Value {
        if self.channel.is_none() {
            self.channel = Channel::open();
        }
        let reply = self.channel.as_mut().and_then(|c| c.ask(request));
        if reply.is_none() {
            self.channel = None;
        }
        reply.unwrap_or_default()
    }

    pub fn slow(&mut self) -> Vec<Reading> {
        let response = self.ask(json!({"action":"slow"}));
        let mut rows = vec![];
        if response["Available"] == true {
            let mut r = Reading::new(CpuTemp, "", response["CpuTemp"].as_f64());
            if r.value.is_none() {
                r.detail = if response["DriverBlocked"] == true {
                    "Драйвер не отвечает"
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
            r.label = format!("{name} · {chip}");
            if let Some(d) = f["Duty"].as_f64() {
                r.stalled_driven = d > 0. && r.value == Some(0.);
                r.detail.push_str(&format!(" · задание {d:.0}%"));
            }
            rows.push(r);
        }
        rows
    }

    pub fn raid(&mut self, refresh: bool) -> Vec<Reading> {
        let response = self.ask(json!({"action":"raid","refresh":refresh}));
        let mut rows = vec![];
        for d in response.as_array().into_iter().flatten() {
            let Some(key) = d["SourceKey"].as_str() else {
                continue;
            };
            let mut r = Reading::new(Raid, key, d["Temp"].as_f64());
            r.label = format!("{} · {key}", d["Name"].as_str().unwrap_or("RAID"));
            r.health[0] = d["Failed"].as_bool();
            if r.health[0] == Some(false) && r.value.is_none() {
                r.severity = Some(0.);
            }
            if d["Asleep"] == true {
                r.detail.push_str(" · диск спит");
            }
            if let Some(h) = d["Health"].as_str() {
                r.detail.push_str(&format!(" · SMART {h}"));
            }
            rows.push(r);
        }
        rows
    }
}
pub fn action(what: &str) -> Value {
    Provider::default().ask(json!({"action":what}))
}
