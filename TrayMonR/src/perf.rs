use crate::{
    config::name,
    model::{Kind::*, Reading},
    wide,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Performance::*;

pub const HYPER: &str = r"\Hyper-V Hypervisor Logical Processor(_Total)\% Total Run Time";
pub const PLAIN: &str = r"\Processor Information(_Total)\% Processor Time";

pub struct Query {
    handle: PDH_HQUERY,
    counters: Vec<PDH_HCOUNTER>,
    buffer: Vec<u64>,
    pub no_link: std::collections::HashSet<String>,
}

impl Drop for Query {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                PdhCloseQuery(self.handle);
            }
        }
    }
}

impl Query {
    fn new(paths: &[&str]) -> Self {
        let mut handle = null_mut();
        unsafe {
            PdhOpenQueryW(null(), 0, &mut handle);
        }
        let mut q = Self {
            handle,
            counters: Vec::new(),
            buffer: Vec::new(),
            no_link: Default::default(),
        };
        for path in paths {
            q.add(path);
        }
        q.collect();
        q
    }
    fn add(&mut self, path: &str) {
        let mut counter = null_mut();
        if self.handle.is_null()
            || unsafe { PdhAddEnglishCounterW(self.handle, wide(path).as_ptr(), 0, &mut counter) }
                != 0
        {
            counter = null_mut();
        }
        self.counters.push(counter);
    }
    pub fn collect(&mut self) -> bool {
        !self.handle.is_null() && unsafe { PdhCollectQueryData(self.handle) } == 0
    }
    pub fn cpu() -> (Self, &'static str) {
        let mut q = Self::new(&[HYPER]);
        if q.counters[0].is_null() {
            q.counters.clear();
            q.add(PLAIN);
            q.collect();
            let name = if q.counters[0].is_null() {
                "none"
            } else {
                PLAIN
            };
            (q, name)
        } else {
            (q, HYPER)
        }
    }
    pub fn io() -> Self {
        Self::new(&[
            r"\Network Interface(*)\Bytes Received/sec",
            r"\Network Interface(*)\Bytes Sent/sec",
            r"\Network Interface(*)\Current Bandwidth",
            r"\LogicalDisk(*)\Disk Read Bytes/sec",
            r"\LogicalDisk(*)\Disk Write Bytes/sec",
        ])
    }
    pub fn process() -> Self {
        Self::new(&[r"\Process(*)\IO Data Bytes/sec"])
    }
    pub fn load(&mut self) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        if self.collect()
            && !self.counters[0].is_null()
            && unsafe {
                PdhGetFormattedCounterValue(self.counters[0], PDH_FMT_DOUBLE, null_mut(), &mut v)
            } == 0
        {
            return value(v).map(|v| v.clamp(0., 100.));
        }
        None
    }
    fn array(&mut self, i: usize) -> BTreeMap<String, Option<f64>> {
        let mut out = BTreeMap::new();
        let counter = self.counters[i];
        if counter.is_null() {
            return out;
        }
        let mut count = 0;
        for _ in 0..3 {
            let mut size = (self.buffer.len() * 8) as u32;
            let ptr = if size == 0 {
                null_mut()
            } else {
                self.buffer
                    .as_mut_ptr()
                    .cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()
            };
            let rc = unsafe {
                PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, ptr)
            };
            if rc == PDH_MORE_DATA && (1..=16_777_216).contains(&size) {
                self.buffer.resize(size as usize / 8 + 64, 0);
                continue;
            }
            if rc != 0
                || ptr.is_null()
                || count as usize > self.buffer.len() * 8 / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
            {
                break;
            }
            // PDH places the UTF-16 names behind the aligned array in this same buffer.
            let end = self.buffer.as_ptr() as usize + self.buffer.len() * 8;
            for item in unsafe { std::slice::from_raw_parts(ptr, count as usize) } {
                let start = item.szName as usize;
                if start < ptr as usize || start >= end || !start.is_multiple_of(2) {
                    continue;
                }
                let raw = unsafe { std::slice::from_raw_parts(item.szName, (end - start) / 2) };
                if let Some(len) = raw.iter().position(|v| *v == 0) {
                    out.insert(String::from_utf16_lossy(&raw[..len]), value(item.FmtValue));
                }
            }
            break;
        }
        out
    }
    pub fn traffic(&mut self, net: &mut Network) -> Vec<Reading> {
        self.no_link.clear();
        if !self.collect() {
            return vec![];
        }
        let mut rows = Vec::new();
        let input = self.array(0);
        let output = self.array(1);
        let bandwidth = self.array(2);
        let names: BTreeSet<_> = input
            .keys()
            .chain(output.keys())
            .chain(bandwidth.keys())
            .collect();
        for key in names {
            if !net.physical(key) {
                continue;
            }
            let rate = |m: &BTreeMap<String, Option<f64>>| {
                m.get(key).copied().flatten().map(|b| b / 125000.)
            };
            let link = bandwidth.get(key).copied().flatten().unwrap_or_default() / 1e6;
            if let (Some(rx), Some(tx)) = (rate(&input), rate(&output)) {
                if let Some(row) = network(&net.cfg, key, rx, tx, link) {
                    rows.push(row);
                } else {
                    self.no_link.insert(key.to_owned());
                }
            } else {
                let mut row = Reading::new(Net, key, None);
                row.detail = format!(
                    "Неполные счётчики PDH · ↓ {} / ↑ {} Мбит/с",
                    direction(rate(&input)),
                    direction(rate(&output))
                );
                rows.push(row);
            }
        }
        let read = self.array(3);
        let written = self.array(4);
        for key in read.keys().chain(written.keys()).collect::<BTreeSet<_>>() {
            if key.as_bytes().get(1) != Some(&b':') || !key.as_bytes()[0].is_ascii_alphabetic() {
                continue;
            }
            let mut row = Reading::new(Volume, key, None);
            if let (Some(Some(r)), Some(Some(w))) = (read.get(key), written.get(key)) {
                let (r, w) = (r / 1048576., w / 1048576.);
                row.value = Some(r + w);
                row.facts = vec![("чтение", r), ("запись", w)];
                row.severity = Some(0.);
                row.detail = format!("{:.1} МБ/с · чтение {r:.1} · запись {w:.1}", r + w);
            } else {
                let rate = |m: &BTreeMap<String, Option<f64>>| {
                    direction(m.get(key).copied().flatten().map(|n| n / 1048576.))
                };
                row.detail = format!(
                    "Неполные счётчики PDH · чтение {} / запись {} МБ/с",
                    rate(&read),
                    rate(&written)
                );
            }
            rows.push(row);
        }
        rows
    }
    pub fn top(&mut self) -> Vec<(String, f64)> {
        if !self.collect() {
            return vec![];
        }
        let mut sums = BTreeMap::new();
        for (key, value) in self.array(0) {
            if let Some(v) = value
                && v > 0.
                && key != "_Total"
                && key != "Idle"
            {
                let name = key.split('#').next().unwrap().to_lowercase();
                *sums.entry(name).or_insert(0.0_f64) += v / 1048576.;
            }
        }
        let mut procs: Vec<_> = sums.into_iter().collect();
        procs.sort_by(|a, b| b.1.total_cmp(&a.1));
        procs.truncate(3);
        procs
    }
}
pub fn direction(v: Option<f64>) -> String {
    v.map(|n| format!("{n:.1}")).unwrap_or_else(|| "—".into())
}
fn value(v: PDH_FMT_COUNTERVALUE) -> Option<f64> {
    if v.CStatus > 1 {
        return None;
    }
    let n = unsafe { v.Anonymous.doubleValue };
    (n.is_finite() && n >= 0.).then_some(n)
}

pub struct Network {
    cfg: Value,
    include: Vec<String>,
    exclude: Vec<String>,
    cache: std::collections::HashMap<String, bool>,
}
impl Network {
    pub fn new(cfg: &Value) -> Self {
        let patterns = |key: &str| {
            cfg[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(name)
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
        };
        let mut exclude = patterns("NotPhysical");
        if exclude.is_empty() {
            exclude = [
                "Loopback",
                "isatap",
                "Teredo",
                "vEthernet",
                "Virtual",
                "Pseudo",
                "Npcap",
                "WAN Miniport",
                "Bluetooth",
                "QoS",
                "Filter",
            ]
            .into_iter()
            .map(str::to_lowercase)
            .collect();
        }
        Self {
            cfg: cfg.clone(),
            include: patterns("Include"),
            exclude,
            cache: Default::default(),
        }
    }

    pub fn physical(&mut self, adapter: &str) -> bool {
        if let Some(result) = self.cache.get(adapter) {
            return *result;
        }
        let lower = adapter.to_lowercase();
        let matches = |pattern: &String| lower.contains(pattern);
        let result = self.include.iter().any(matches) || !self.exclude.iter().any(matches);
        if self.cache.len() >= 256 {
            self.cache.clear();
        }
        self.cache.insert(adapter.into(), result);
        result
    }
}

pub fn network(cfg: &Value, key: &str, rx: f64, tx: f64, link: f64) -> Option<Reading> {
    if link <= 0. && rx <= 0. && tx <= 0. {
        return None;
    }
    let mut adapter = None;
    let link = cfg["Bandwidth"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| {
            let speed = v.as_f64()?;
            (!k.trim().is_empty()
                && speed > 0.
                && adapter
                    .get_or_insert_with(|| key.to_lowercase())
                    .contains(&k.to_lowercase()))
            .then_some((k.len(), speed))
        })
        .max_by_key(|p| p.0)
        .map(|p| p.1)
        .unwrap_or(link);
    let mut row = Reading::new(Net, key, Some(rx + tx));
    row.facts = vec![("↓", rx), ("↑", tx)];
    if link > 0. {
        row.facts.push(("линк", link));
    }
    row.severity = (link > 0.).then(|| 100. * rx.max(tx) / link);
    let utilization = row
        .severity
        .map(|u| format!("{}% от {} Мбит/с", u.round(), link.round()))
        .unwrap_or_else(|| "скорость линка неизвестна".into());
    row.label = key.to_string();
    row.detail = format!(
        "↓ {rx:.1} / ↑ {tx:.1} Мбит/с · {utilization}\n{:.1} / {:.1} МБ/с",
        rx / 8.,
        tx / 8.
    );
    Some(row)
}
