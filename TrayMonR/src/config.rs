use serde_json::{Value, json};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::model::Kind;

pub const GUID_PREFIX: &str = "6f2a1c40-9d3b-4f7e-a1c2-7c9e5b0000";

// Only schema fields are case insensitive. Device keys and adapter names are data.
fn canonicalize(doc: &mut Value, names: &[&str]) {
    let Some(fields) = doc.as_object_mut() else {
        return;
    };
    for &canonical in names {
        if fields.contains_key(canonical) {
            continue;
        }
        if let Some(key) = fields
            .keys()
            .find(|k| k.eq_ignore_ascii_case(canonical))
            .cloned()
            && let Some(value) = fields.remove(&key)
        {
            fields.insert(canonical.to_string(), value);
        }
    }
}

fn parse(bytes: &[u8]) -> io::Result<(Value, Vec<String>, bool)> {
    let source = std::str::from_utf8(bytes)
        .map_err(io::Error::other)?
        .trim_start_matches('\u{feff}');
    let mut doc = jsonc_parser::parse_to_serde_value(
        source,
        &jsonc_parser::ParseOptions {
            allow_loose_object_property_names: false,
            ..Default::default()
        },
    )
    .map_err(io::Error::other)?
    .ok_or(io::ErrorKind::InvalidData)?;
    canonicalize(
        &mut doc,
        &[
            "TickMs", "Icons", "Slots", "Sensors", "Tools", "Net", "Log", "Ups", "Theme", "$schema",
        ],
    );
    let fields = doc.as_object_mut().ok_or(io::ErrorKind::InvalidData)?;
    for key in ["Icons", "Slots", "Sensors", "Tools", "Net", "Log", "Ups"] {
        if let Some(value) = fields.get(key)
            && !value.is_null()
            && !value.is_object()
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    for (field, keys) in [
        ("Sensors", &["UseSensorDriver"][..]),
        ("Tools", &["Smartctl", "SmartctlScan"]),
        ("Net", &["NotPhysical", "Include", "Bandwidth"]),
        ("Log", &["Enabled", "Path", "EverySeconds", "MaxMb"]),
        ("Ups", &["Host", "Port", "Community", "TimeoutMs"]),
    ] {
        if let Some(value) = fields.get_mut(field) {
            canonicalize(value, keys);
        }
    }
    for key in ["Icons", "Slots"] {
        if doc[key].is_null() {
            doc[key] = json!({});
        }
        let entries = doc[key].as_object_mut().unwrap();
        for value in entries.values_mut() {
            if value.is_null() {
                *value = json!({});
            }
        }
        if entries.values().any(|v| !v.is_object()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    for pool in doc["Slots"].as_object().unwrap().values() {
        if pool.as_object().unwrap().values().any(|v| !v.is_string()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    for v in [
        doc["Sensors"].get("UseSensorDriver"),
        doc["Log"].get("Enabled"),
    ]
    .into_iter()
    .flatten()
    {
        if !v.is_boolean() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    for v in [
        &doc["$schema"],
        &doc["Theme"],
        &doc["Log"]["Path"],
        &doc["Tools"]["Smartctl"],
        &doc["Tools"]["SmartctlScan"],
        &doc["Ups"]["Host"],
        &doc["Ups"]["Community"],
    ] {
        if !v.is_null() && !v.is_string() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    for value in [&doc["Log"]["Path"], &doc["Tools"]["Smartctl"]] {
        if let Some(raw) = value.as_str() {
            let path = Path::new(raw.trim());
            if raw.contains('\0')
                || (!path.is_absolute()
                    && (path.has_root()
                        || path
                            .components()
                            .any(|c| matches!(c, std::path::Component::Prefix(_)))))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
    }
    for field in ["NotPhysical", "Include"] {
        let filters = &doc["Net"][field];
        if !filters.is_null()
            && filters
                .as_array()
                .is_none_or(|a| a.iter().any(|v| !v.is_null() && !v.is_string()))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    let speeds = &doc["Net"]["Bandwidth"];
    if !speeds.is_null()
        && speeds
            .as_object()
            .is_none_or(|m| m.values().any(|v| !v.is_number()))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut notes = Vec::new();
    if !matches!(doc["Theme"].as_str(), None | Some("light" | "dark")) {
        notes.push("Theme".into());
        doc["Theme"] = Value::Null;
    }
    let mut dirty = false;
    for (id, settings) in doc["Icons"].as_object_mut().unwrap() {
        canonicalize(
            settings,
            &[
                "Enabled",
                "Label",
                "Color",
                "Ink",
                "Alerts",
                "Warn",
                "Crit",
                "WarnGb",
                "CritGb",
                "Required",
                "NotifyOnCritical",
                "Stall",
            ],
        );
        if settings["Warn"].as_f64() == Some(1e9) && settings["Crit"].as_f64() == Some(1e9) {
            if settings["Alerts"].is_null() {
                settings["Alerts"] = false.into();
            }
            settings.as_object_mut().unwrap().remove("Warn");
            settings.as_object_mut().unwrap().remove("Crit");
            dirty = true;
        }
        for field in ["Enabled", "Alerts", "Required", "NotifyOnCritical"] {
            if settings
                .get(field)
                .is_some_and(|v| !v.is_boolean() && (field == "Enabled" || !v.is_null()))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        for field in ["Label", "Color", "Ink", "Stall"] {
            if !settings[field].is_null() && !settings[field].is_string() {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        for field in ["Ink", "Stall", "Color"] {
            if let Some(v) = settings[field].as_str() {
                let valid = match field {
                    "Ink" => matches!(v, "light" | "dark"),
                    "Stall" => matches!(v, "off" | "alarm" | "zero-ok"),
                    _ => {
                        v.len() == 7
                            && v.starts_with('#')
                            && v.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                    }
                };
                if !valid {
                    notes.push(format!("{id}.{field}"));
                    settings[field] = Value::Null;
                }
            }
        }
        let kind = Kind::split(id).map(|p| p.0);
        for (a, b, gb) in [("Warn", "Crit", false), ("WarnGb", "CritGb", true)] {
            let max = if !gb && kind.is_some_and(Kind::inverted) {
                100.
            } else {
                1e6
            };
            let (w, c) = (number(&settings[a], max), number(&settings[b], max));
            let mut invalid = false;
            for f in [a, b] {
                if !settings[f].is_null() {
                    if !settings[f].is_number() {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    invalid |= number(&settings[f], max).is_none();
                }
            }
            if invalid
                || w.zip(c)
                    .is_some_and(|(w, c)| if gb { w <= c } else { w >= c })
            {
                clear_pair(id, settings, a, b, &mut notes);
            } else if !gb
                && let Some(k) = kind
                && k.ranked()
                && !k.fan()
                && k != Kind::Disk
            {
                check_order(id, settings, k.defaults(), &mut notes);
                if matches!(
                    k,
                    Kind::Cpu | Kind::Ram | Kind::Free | Kind::Gpu | Kind::Vram
                ) && [w, c].into_iter().flatten().any(|v| v > 100.)
                {
                    notes.push(format!("{id} · порог выше 100 % недостижим"));
                }
            }
        }
    }
    for (section, key, min, max, default) in [
        ("", "TickMs", 2000, 60000, 2000),
        ("Ups", "Port", 1, 65535, 161),
        ("Ups", "TimeoutMs", 200, 30000, 1500),
        ("Log", "EverySeconds", 30, i32::MAX as u64, 60),
        ("Log", "MaxMb", 1, 4096, 32),
    ] {
        let target = if section.is_empty() {
            &mut doc
        } else if doc[section].is_object() {
            &mut doc[section]
        } else {
            continue;
        };
        if let Some(v) = target.get_mut(key) {
            if v.as_i64().and_then(|n| i32::try_from(n).ok()).is_none() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if !v.as_u64().is_some_and(|v| (min..=max).contains(&v)) {
                notes.push(format!("{key} → {default}"));
                *v = json!(default);
            }
        }
    }
    if let Some(speed) = doc
        .get_mut("Net")
        .and_then(|v| v.get_mut("Bandwidth"))
        .and_then(Value::as_object_mut)
    {
        speed.retain(|key, value| {
            let ok = value.as_f64().is_some_and(|n| n > 0.) && !key.trim().is_empty();
            if !ok {
                notes.push(format!("Пропущена полоса сети · {key}"));
            }
            ok
        });
    }
    if let Some(scan) = name(&doc["Tools"]["SmartctlScan"])
        && !scan_allowed(scan)
    {
        doc["Tools"]["SmartctlScan"] = "--scan-open -d csmi".into();
        notes.push("Tools.SmartctlScan → --scan-open -d csmi".into());
        dirty = true;
    }
    Ok((doc, notes, dirty))
}

fn scan_allowed(args: &str) -> bool {
    let device = |s: &str| {
        s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b",+/._-".contains(&c))
    };
    let mut tokens = args.split_whitespace();
    let mut scan = false;
    while let Some(t) = tokens.next() {
        match t {
            "--scan" | "--scan-open" => scan = true,
            "-d" if tokens.next().is_some_and(device) => {}
            _ if t.strip_prefix("--device=").is_some_and(device) => {}
            _ => return false,
        }
    }
    scan
}
fn clear_pair(id: &str, s: &mut Value, a: &str, b: &str, notes: &mut Vec<String>) {
    if let Some(obj) = s.as_object_mut() {
        obj.remove(a);
        obj.remove(b);
    }
    notes.push(format!("{id} · пропущены неверные пороги {a}/{b}"));
}
fn check_order(id: &str, s: &mut Value, default: (f64, f64), notes: &mut Vec<String>) {
    if s["Warn"].as_f64().unwrap_or(default.0) >= s["Crit"].as_f64().unwrap_or(default.1) {
        clear_pair(id, s, "Warn", "Crit", notes);
    }
}
fn same_guid(a: &Value, b: &Value) -> bool {
    a.as_str()
        .zip(b.as_str())
        .is_some_and(|(x, y)| x.eq_ignore_ascii_case(y))
}

pub fn integer(field: &Value, min: u64, max: u64, fallback: u64) -> u64 {
    field
        .as_u64()
        .filter(|v| (min..=max).contains(v))
        .unwrap_or(fallback)
}

pub fn number(field: &Value, max: f64) -> Option<f64> {
    field.as_f64().filter(|v| (0.0..=max).contains(v))
}

pub fn flag(field: &Value, fallback: bool) -> bool {
    field.as_bool().unwrap_or(fallback)
}

pub fn name(field: &Value) -> Option<&str> {
    field
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0'))
}

pub fn tick_ms(doc: &Value) -> u64 {
    integer(&doc["TickMs"], 2000, 60000, 2000)
}

pub struct Config {
    pub doc: Value,
    pub first: bool,
    pub error: bool,
    pub notes: Vec<String>,
    pub moved_bad: bool,
    path: PathBuf,
    baseline: Option<Vec<u8>>,
    saved_slots: Value,
    pub dirty: bool,
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Config {
    pub fn open(path: PathBuf) -> Self {
        let bytes = read(&path);
        let parsed = match &bytes {
            Ok(Some(b)) => parse(b),
            Ok(None) => parse(b"{}"),
            Err(_) => Err(io::ErrorKind::InvalidData.into()),
        };
        let error = parsed.is_err();
        let baseline = bytes.unwrap_or_default();
        let (doc, notes, dirty) =
            parsed.unwrap_or_else(|_| (json!({"Icons": {}, "Slots": {}}), vec![], false));
        Self {
            first: baseline.is_none() || error,
            saved_slots: doc["Slots"].clone(),
            doc,
            error,
            path,
            baseline,
            dirty,
            notes,
            moved_bad: false,
        }
    }
    pub fn startup(path: PathBuf) -> Self {
        let mut cfg = Self::open(path);
        if cfg.error
            && cfg.baseline.is_some()
            && let Ok(_lock) = crate::atomic_file::lock(&cfg.path)
            && read(&cfg.path).ok().as_ref() == Some(&cfg.baseline)
            && crate::atomic_file::move_new(&cfg.path, &cfg.path.with_extension("json.bad")).is_ok()
        {
            cfg.baseline = None;
            cfg.moved_bad = true;
        }
        cfg
    }
    pub fn disk_limits(&mut self, id: &str, limits: Option<(f64, f64)>) {
        if let Some(s) = self.doc["Icons"].get_mut(id) {
            check_order(
                id,
                s,
                limits.unwrap_or(Kind::Disk.defaults()),
                &mut self.notes,
            );
        }
    }

    pub fn poll(&mut self) -> io::Result<bool> {
        let incoming = read(&self.path)?;
        if incoming == self.baseline && (!self.error || self.moved_bad) {
            return Ok(false);
        }
        let bytes = incoming.as_deref().unwrap_or(b"{}");
        let (mut next, notes, dirty) = parse(bytes)?;
        let baseline = next["Slots"].clone();
        // A release applies only to the same assignment we read. A concurrent
        // reassignment in another session must survive our reload.
        for (pool, previous) in self.saved_slots.as_object().unwrap() {
            for (key, guid) in previous.as_object().unwrap() {
                if self.doc["Slots"][pool][key].is_null()
                    && same_guid(&next["Slots"][pool][key], guid)
                    && let Some(slots) = next["Slots"][pool].as_object_mut()
                {
                    slots.remove(key);
                }
            }
        }
        // Keep only new local assignments. A restored file after a load error wins.
        for (pool, local) in self.doc["Slots"].as_object().unwrap() {
            for (key, guid) in local.as_object().unwrap() {
                if guid == &self.saved_slots[pool][key] || !next["Slots"][pool][key].is_null() {
                    continue;
                }
                if next["Slots"][pool]
                    .as_object()
                    .is_some_and(|p| p.values().any(|v| same_guid(v, guid)))
                {
                    continue;
                }
                next["Slots"][pool][key] = guid.clone();
            }
        }
        self.saved_slots = baseline;
        self.dirty = dirty || next["Slots"] != self.saved_slots;
        self.notes = notes;
        self.baseline = incoming;
        self.doc = next;
        self.first = false;
        self.error = false;
        Ok(true)
    }

    pub fn save(&mut self, force: bool) -> io::Result<()> {
        if !self.dirty && !force {
            return Ok(());
        }
        if self.error && !self.moved_bad {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let _lock = crate::atomic_file::lock(&self.path)?;
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = self.path.with_extension(format!(
            "json.{}.{}.{seq}.tmp",
            std::process::id(),
            crate::now()
        ));
        let mut file = fs::File::create_new(&tmp)?;
        let result = (|| {
            let bytes = serde_json::to_vec_pretty(&self.doc)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            // Never replace a file changed since the last successful read.
            if read(&self.path)? != self.baseline {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            crate::atomic_file::publish(&tmp, &self.path, self.baseline.as_deref(), &bytes)?;
            self.baseline = Some(bytes);
            self.first = false;
            self.error = false;
            self.saved_slots = self.doc["Slots"].clone();
            self.dirty = false;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    pub fn change(&mut self, id: &str, values: &[(&str, Value)]) -> io::Result<()> {
        self.commit(id, values, false)
    }
    pub fn commit(
        &mut self,
        id: &str,
        values: &[(&str, Value)],
        temporary: bool,
    ) -> io::Result<()> {
        self.commit_checked(id, values, temporary, None)
    }
    pub fn commit_checked(
        &mut self,
        id: &str,
        values: &[(&str, Value)],
        temporary: bool,
        default: Option<(f64, f64)>,
    ) -> io::Result<()> {
        for attempt in 0..2 {
            let read = self.poll();
            if read.is_err() && !temporary {
                return read.map(|_| ());
            }
            let old = self.doc.clone();
            for &(key, ref value) in values {
                if key != "Theme" && value.is_null() && self.doc["Icons"].get(id).is_none() {
                    continue;
                }
                let entry = if key == "Theme" {
                    &mut self.doc
                } else {
                    &mut self.doc["Icons"][id]
                };
                if value.is_null() {
                    if let Some(obj) = entry.as_object_mut() {
                        obj.remove(key);
                    }
                } else {
                    entry[key] = value.clone();
                }
            }
            let entry = &self.doc["Icons"][id];
            if default.is_some_and(|(w, c)| {
                entry["Warn"].as_f64().unwrap_or(w) >= entry["Crit"].as_f64().unwrap_or(c)
            }) || entry["WarnGb"]
                .as_f64()
                .zip(entry["CritGb"].as_f64())
                .is_some_and(|(w, c)| w <= c)
            {
                self.doc = old;
                return Err(io::Error::other(
                    "Пороги в файле изменились. Укажите новую пару порогов.",
                ));
            }
            if id != "cpu.temp"
                && self.doc["Icons"][id].as_object().is_some_and(|s| {
                    s.iter()
                        .all(|(key, v)| v.is_null() || key == "Enabled" && v == true)
                })
            {
                self.doc["Icons"].as_object_mut().unwrap().remove(id);
            }
            if let Err(e) = read.and_then(|_| self.save(true)) {
                if attempt == 0 && e.kind() == io::ErrorKind::WouldBlock {
                    self.doc = old;
                    continue;
                }
                if temporary {
                    self.dirty = true;
                } else {
                    self.doc = old;
                }
                return Err(e);
            }
            return Ok(());
        }
        unreachable!()
    }
    pub fn ensure_enabled(&mut self, id: &str) {
        self.doc["Icons"][id]["Enabled"] = true.into();
        self.dirty = true;
    }

    pub fn migrate(&mut self, old: &str, id: &str) {
        if old != id
            && self.doc["Icons"][id].is_null()
            && let Some(s) = self.doc["Icons"].as_object_mut().unwrap().remove(old)
        {
            self.doc["Icons"][id] = s;
            self.dirty = true;
        }
    }

    pub fn init_icon(&mut self, id: &str, suffix: Option<u8>) {
        if self.first && !matches!(suffix, Some(1..=4 | 10)) && self.doc["Icons"][id].is_null() {
            self.doc["Icons"][id] = json!({"Enabled":false});
            self.dirty = true;
        }
    }

    pub fn release(&mut self, kind: Kind, key: &str) {
        if let Some(map) = self.doc["Slots"][kind.id()].as_object_mut() {
            self.dirty |= map.remove(key).is_some();
            if map.is_empty() {
                self.doc["Slots"].as_object_mut().unwrap().remove(kind.id());
            }
        }
    }
}

#[derive(Default)]
pub struct GuidPool {
    taken: std::collections::HashMap<u8, String>,
}

impl GuidPool {
    pub fn remember(&mut self, cfg: &Config, kind: Kind, key: &str) -> Option<u8> {
        let pool = kind.pool();
        if pool.len() == 1 {
            return Some(pool[0]);
        }
        let guid = cfg.doc["Slots"][kind.id()][key].as_str()?;
        let suffix = pool
            .iter()
            .copied()
            .find(|i| guid.eq_ignore_ascii_case(&format!("{GUID_PREFIX}{i:02x}")))?;
        if self.taken.entry(suffix).or_insert_with(|| key.to_owned()) == key {
            Some(suffix)
        } else {
            None
        }
    }

    pub fn assign(&mut self, cfg: &mut Config, kind: Kind, key: &str) -> Option<u8> {
        self.allocate(cfg, kind, key, true)
    }

    pub fn allocate(
        &mut self,
        cfg: &mut Config,
        kind: Kind,
        key: &str,
        allow_displace: bool,
    ) -> Option<u8> {
        if let Some(i) = self.remember(cfg, kind, key) {
            return Some(i);
        }
        let map = &mut cfg.doc["Slots"][kind.id()];
        if map.is_null() {
            *map = json!({});
        }
        let map = map.as_object_mut()?;
        for displace in [false, true] {
            if displace && !allow_displace {
                break;
            }
            for &i in kind.pool() {
                if self.taken.contains_key(&i) {
                    continue;
                }
                let guid = format!("{GUID_PREFIX}{i:02x}");
                let owned = |s: &Value| s.as_str().is_some_and(|v| v.eq_ignore_ascii_case(&guid));
                if !displace && map.values().any(owned) {
                    continue;
                }
                map.retain(|_, v| !owned(v));
                map.insert(key.into(), Value::String(guid));
                cfg.dirty = true;
                self.taken.insert(i, key.into());
                return Some(i);
            }
        }
        None
    }

    pub fn release(&mut self, suffix: Option<u8>) {
        if let Some(i) = suffix {
            self.taken.remove(&i);
        }
    }
}
