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

fn parse(bytes: &[u8]) -> io::Result<Value> {
    let source = std::str::from_utf8(bytes)
        .map_err(io::Error::other)?
        .trim_start_matches('\u{feff}');
    let mut doc = jsonc_parser::parse_to_serde_value(source, &Default::default())
        .map_err(io::Error::other)?
        .ok_or(io::ErrorKind::InvalidData)?;
    canonicalize(
        &mut doc,
        &[
            "TickMs", "Icons", "Slots", "Sensors", "Tools", "Net", "Log", "Ups", "Theme",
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
        entries.retain(|_, v| !v.is_null());
        if entries.values().any(|v| !v.is_object()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    for settings in doc["Icons"].as_object_mut().unwrap().values_mut() {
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
            settings["Alerts"] = false.into();
            settings.as_object_mut().unwrap().remove("Warn");
            settings.as_object_mut().unwrap().remove("Crit");
        }
    }
    Ok(doc)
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
    path: PathBuf,
    baseline: Option<Vec<u8>>,
    saved_slots: Value,
    dirty: bool,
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
        let doc = parsed.unwrap_or_else(|_| json!({"Icons": {}, "Slots": {}}));
        Self {
            first: baseline.is_none() || error,
            saved_slots: doc["Slots"].clone(),
            doc,
            error,
            path,
            baseline,
            dirty: false,
        }
    }

    pub fn poll(&mut self) -> io::Result<bool> {
        let incoming = read(&self.path)?;
        if incoming == self.baseline && !self.error {
            return Ok(false);
        }
        let bytes = incoming.as_deref().ok_or(io::ErrorKind::NotFound)?;
        let mut next = parse(bytes)?;
        let baseline = next["Slots"].clone();
        // A release applies only to the same assignment we read. A concurrent
        // reassignment in another session must survive our reload.
        for (pool, previous) in self.saved_slots.as_object().unwrap() {
            for (key, guid) in previous.as_object().unwrap() {
                if self.doc["Slots"][pool][key].is_null()
                    && &next["Slots"][pool][key] == guid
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
                    .is_some_and(|p| p.values().any(|v| v == guid))
                {
                    continue;
                }
                next["Slots"][pool][key] = guid.clone();
            }
        }
        self.saved_slots = baseline;
        self.dirty = next["Slots"] != self.saved_slots;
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
        if self.error {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let tmp = self
            .path
            .with_extension(format!("json.{}.tmp", std::process::id()));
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
            fs::rename(&tmp, &self.path)?;
            self.baseline = Some(bytes);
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
        self.poll()?;
        let old = self.doc.clone();
        let entry = &mut self.doc["Icons"][id];
        for (key, value) in values {
            if value.is_null() {
                if let Some(obj) = entry.as_object_mut() {
                    obj.remove(*key);
                }
            } else {
                entry[*key] = value.clone();
            }
        }
        if let Err(e) = self.save(true) {
            self.doc = old;
            return Err(e);
        }
        Ok(())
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
        if let Some(i) = self.remember(cfg, kind, key) {
            return Some(i);
        }
        let map = &mut cfg.doc["Slots"][kind.id()];
        if map.is_null() {
            *map = json!({});
        }
        let map = map.as_object_mut()?;
        for displace in [false, true] {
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
