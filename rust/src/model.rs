use crate::config::{Config, GuidPool, flag, name, number};
use serde_json::Value;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Core,
    Gpu,
    Slow,
    Io,
    Top,
    Ups,
    Disk,
    Space,
    Raid,
    Summary,
}

impl Source {
    pub fn period(self) -> u64 {
        match self {
            Self::Core | Self::Summary => 0,
            Self::Gpu => 4000,
            Self::Slow | Self::Io => 6000,
            Self::Top => 12000,
            Self::Ups => 30000,
            Self::Disk => 62000,
            Self::Space => 300000,
            Self::Raid => 600000,
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Core => "CPU, RAM, батарея",
            Self::Gpu => "NVML",
            Self::Slow => "CPU °C и вентиляторы",
            Self::Io => "Сеть и тома",
            Self::Top => "Процессы",
            Self::Ups => "ИБП",
            Self::Disk => "Диски",
            Self::Space => "Место",
            Self::Raid => "RAID",
            Self::Summary => "Сводка",
        }
    }
    pub fn max_age(self, tick: u64) -> u64 {
        self.period().max(tick) * 2 + 30000
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cpu,
    CpuTemp,
    Ram,
    Gpu,
    Vram,
    GpuTemp,
    GpuFan,
    Disk,
    Raid,
    Fan,
    Net,
    Volume,
    Free,
    Ups,
    Battery,
    Uptime,
    Worst,
}

use Kind::*;

pub const KINDS: [Kind; 17] = [
    Cpu, CpuTemp, Ram, Gpu, Vram, GpuTemp, GpuFan, Disk, Raid, Fan, Net, Volume, Free, Ups,
    Battery, Uptime, Worst,
];

type Pair = (f64, f64);
struct Metric(
    &'static str,
    &'static str,
    &'static str,
    u32,
    Pair,
    &'static [u8],
    Source,
);
impl Kind {
    fn metric(self) -> Metric {
        match self {
            Cpu => Metric("cpu", "CPU", "%", 0x8000ff, (70., 85.), &[1], Source::Core),
            CpuTemp => Metric(
                "cpu.temp",
                "Температура CPU",
                "°C",
                0x6030b0,
                (75., 85.),
                &[5],
                Source::Slow,
            ),
            Ram => Metric("ram", "RAM", "ГБ", 0x408080, (88., 95.), &[2], Source::Core),
            Gpu => Metric(
                "gpu",
                "GPU",
                "%",
                0x800000,
                (75., 90.),
                &[3, 0x71, 0x72, 0x73],
                Source::Gpu,
            ),
            Vram => Metric(
                "vram",
                "VRAM",
                "ГБ",
                0x008000,
                (75., 90.),
                &[4, 0x74, 0x75, 0x76],
                Source::Gpu,
            ),
            GpuTemp => Metric(
                "gpu.temp",
                "Температура GPU",
                "°C",
                0x0000ff,
                (80., 90.),
                &[6, 0x77, 0x78, 0x79],
                Source::Gpu,
            ),
            GpuFan => Metric(
                "fan.gpu",
                "Вентилятор GPU",
                "об/мин",
                0xb000b0,
                (50., 90.),
                &[7, 0x7a, 0x7b, 0x7c],
                Source::Gpu,
            ),
            Disk => Metric(
                "disk",
                "Диск",
                "°C",
                0xff8000,
                (60., 70.),
                &[0x11, 0x12, 0x13, 0x14],
                Source::Disk,
            ),
            Raid => Metric(
                "disk.raid",
                "Диск за RAID",
                "°C",
                0xff8000,
                (55., 65.),
                &[0x41, 0x42, 0x43, 0x44],
                Source::Raid,
            ),
            Fan => Metric(
                "fan",
                "Вентилятор",
                "об/мин",
                0xff00ff,
                (50., 90.),
                &[0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28],
                Source::Slow,
            ),
            Net => Metric(
                "net",
                "Сеть",
                "Мбит/с",
                0x0080c0,
                (70., 90.),
                &[8, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57],
                Source::Io,
            ),
            Volume => Metric(
                "vol",
                "Том",
                "МБ/с",
                0x804000,
                (0., 0.),
                &[0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38],
                Source::Io,
            ),
            Free => Metric(
                "free",
                "Свободно",
                "ГБ",
                0x606020,
                (85., 95.),
                &[0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68],
                Source::Space,
            ),
            Ups => Metric("ups", "ИБП", "%", 0x405468, (50., 75.), &[9], Source::Ups),
            Battery => Metric(
                "battery",
                "Батарея",
                "%",
                0x607440,
                (60., 85.),
                &[12],
                Source::Core,
            ),
            Uptime => Metric(
                "uptime",
                "Время работы",
                "ч",
                0x484858,
                (0., 0.),
                &[11],
                Source::Core,
            ),
            Worst => Metric(
                "worst",
                "Худшее состояние",
                "усл. ед.",
                0x006060,
                (78., 100.),
                &[10],
                Source::Summary,
            ),
        }
    }
    pub fn id(self) -> &'static str {
        self.metric().0
    }
    pub fn label(self) -> &'static str {
        self.metric().1
    }
    pub fn unit(self) -> &'static str {
        self.metric().2
    }
    pub fn color(self) -> u32 {
        self.metric().3
    }
    pub fn pool(self) -> &'static [u8] {
        self.metric().5
    }
    pub fn source(self) -> Source {
        self.metric().6
    }
    pub fn fan(self) -> bool {
        matches!(self, Fan | GpuFan)
    }
    pub fn inverted(self) -> bool {
        matches!(self, Ups | Battery)
    }
    pub fn ranked(self) -> bool {
        !matches!(self, Volume | Uptime | Worst)
    }
    pub fn notify(self) -> bool {
        matches!(self, Fan | GpuFan | Disk | Raid | Free | Ups)
    }
    pub fn split(id: &str) -> Option<(Self, &str)> {
        KINDS
            .iter()
            .copied()
            .filter_map(|k| {
                if k.pool().len() == 1 {
                    (k.id() == id).then_some((k, ""))
                } else {
                    id.strip_prefix(k.id())?
                        .strip_prefix('.')
                        .filter(|s| !s.is_empty())
                        .map(|key| (k, key))
                }
            })
            .max_by_key(|(k, _)| k.id().len())
    }
    pub fn icon_text(self, value: Option<f64>, duty: bool) -> String {
        let Some(v) = value else { return "—".into() };
        match self {
            Fan | GpuFan if !duty => format!("{:.1}", v / 1000.),
            Uptime if v / 24. >= 999.5 => "999+".into(),
            Uptime if v >= 99. => format!("{}д", (v / 24.).round()),
            Free if v > 0. && v < 1. => "<1".into(),
            Free if v >= 1000. => format!("{:.1}", v / 1024.),
            Net if v.round() >= 10000. => format!("{:.1}", v / 1000.),
            Volume if v.round() >= 10000. => format!("{:.1}", v / 1024.),
            _ => v.round().to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i8)]
pub enum Alarm {
    Unknown = -2,
    Dead = -1,
    Normal = 0,
    Warning = 1,
    Critical = 2,
}
use Alarm::*;

impl Alarm {
    pub fn level_of(self, value: Option<f64>, (warn, crit): Pair, alerts: bool) -> Self {
        let Some(v) = value else { return Dead };
        if !alerts || warn >= crit {
            return Normal;
        }
        let release = |threshold: f64| threshold - (0.03 * crit).max(0.5).min(threshold / 2.);
        if v >= crit || self == Critical && v >= release(crit) {
            Critical
        } else if v >= warn || self >= Warning && v >= release(warn) {
            Warning
        } else {
            Normal
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Unknown => "ожидание",
            Dead => "серый",
            Normal => "норма",
            Warning => "жёлтый",
            Critical => "красный",
        }
    }
    fn score(v: f64, (warn, crit): Pair) -> f64 {
        if v < 0. {
            0.
        } else if v < warn {
            78. * v / warn
        } else {
            (78. + 22. * (v - warn) / (crit - warn)).min(999.)
        }
    }
    fn space(self, gb: f64, settings: &Value) -> Self {
        let hit = |field: &str, level| {
            number(&settings[field], 1e6).is_some_and(|t| {
                gb <= t + if self >= level {
                    (t * 0.03).max(1.)
                } else {
                    0.
                }
            })
        };
        if hit("CritGb", Critical) {
            Critical
        } else if hit("WarnGb", Warning) {
            Warning
        } else {
            Normal
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Power {
    pub battery: Option<bool>,
    pub bypass: Option<bool>,
    pub replace: Option<bool>,
    pub degraded: bool,
    pub minutes: Option<f64>,
}

#[derive(Debug)]
pub struct Reading {
    pub kind: Kind,
    pub key: String,
    pub old_key: Option<String>,
    pub label: String,
    pub value: Option<f64>,
    pub severity: Option<f64>,
    pub detail: String,
    pub limits: Option<Pair>,
    pub duty_only: bool,
    pub stalled_driven: bool,
    pub power: Option<Power>,
    pub health: [Option<bool>; 2],
}

impl Reading {
    pub fn new(kind: Kind, key: &str, value: Option<f64>) -> Self {
        let label = if key.is_empty() {
            kind.label().into()
        } else {
            format!("{} {}", kind.label(), key)
        };
        Self {
            kind,
            key: key.into(),
            label,
            value,
            severity: value,
            old_key: None,
            detail: value
                .map(|v| format!("{v:.1} {}", kind.unit()))
                .unwrap_or_default(),
            limits: None,
            duty_only: false,
            stalled_driven: false,
            power: None,
            health: [None; 2],
        }
    }
    pub fn id(&self) -> String {
        if self.key.is_empty() {
            self.kind.id().into()
        } else {
            format!("{}.{}", self.kind.id(), self.key)
        }
    }
}

pub struct Event {
    pub text: String,
    pub level: Alarm,
}

pub struct Slot {
    pub id: String,
    pub suffix: Option<u8>,
    pub kind: Kind,
    pub data: Reading,
    pub level: Alarm,
    pub severity: Option<f64>,
    pub measured: String,
    pub seen: u64,
    pub waiting: bool,
    pub reason: String,
    pub previous: String,
    pub stats: VecDeque<(u64, f64)>,
    percent: Alarm,
    space: Alarm,
    answered: bool,
    previous_alarm: Alarm,
    has_rpm: bool,
    health: [bool; 2],
    power: Power,
    short: bool,
}

impl Slot {
    fn new(data: Reading, suffix: Option<u8>, now: u64) -> Self {
        Self {
            id: data.id(),
            kind: data.kind,
            suffix,
            data,
            level: Unknown,
            severity: None,
            measured: String::new(),
            seen: now,
            waiting: false,
            reason: String::new(),
            previous: String::new(),
            stats: VecDeque::new(),
            percent: Unknown,
            space: Normal,
            answered: false,
            previous_alarm: Unknown,
            has_rpm: false,
            health: [false; 2],
            power: Power::default(),
            short: false,
        }
    }
    pub fn settings<'a>(&self, cfg: &'a Config) -> &'a Value {
        &cfg.doc["Icons"][&self.id]
    }
    pub fn enabled(&self, cfg: &Config) -> bool {
        self.suffix.is_some() && flag(&self.settings(cfg)["Enabled"], true)
    }
    pub fn label<'a>(&'a self, cfg: &'a Config) -> &'a str {
        name(&self.settings(cfg)["Label"]).unwrap_or(&self.data.label)
    }
    pub fn unit(&self) -> &'static str {
        if self.data.duty_only {
            "%"
        } else {
            self.kind.unit()
        }
    }
    pub fn live(&self) -> bool {
        self.level >= Normal
    }
    pub fn value(&self) -> Option<f64> {
        self.data.value.filter(|_| self.live())
    }
    pub fn text(&self) -> String {
        self.kind.icon_text(self.value(), self.data.duty_only)
    }
    pub fn tip(&self, cfg: &Config, now: u64) -> String {
        let suffix = match (self.kind, self.value()) {
            (Free, Some(v)) if v >= 1000. => " (ТБ)",
            (Net, Some(v)) if v.round() >= 10000. => " (Гбит/с)",
            (Volume, Some(v)) if v.round() >= 10000. => " (ГБ/с)",
            _ if self.data.duty_only => " (%)",
            _ => "",
        };
        let mut tip = format!("{}{}\n", self.label(cfg), suffix);
        if self.waiting {
            tip.push_str("Ожидание опроса. ");
        }
        if !self.live() {
            tip.push_str(&self.reason);
            if !self.previous.is_empty() {
                tip.push_str(&format!(
                    "\nПоследнее {} · {}",
                    self.previous, self.measured
                ));
            }
            return tip;
        }
        tip.push_str(&self.data.detail);
        if self.space >= Warning {
            tip.push_str(" · порог остатка в ГБ");
        }
        if self.health.contains(&true) {
            tip.push_str(" · ресурс или SMART в критическом состоянии");
        }
        let samples = self
            .stats
            .iter()
            .filter(|(at, _)| now.saturating_sub(*at) <= 300000);
        let (mut n, mut min, mut sum, mut max) = (0, f64::INFINITY, 0., f64::NEG_INFINITY);
        for &(_, v) in samples {
            n += 1;
            min = min.min(v);
            sum += v;
            max = max.max(v)
        }
        if n > 1 {
            tip.push_str(&format!(
                "\n5 мин · {min:.1} / {:.1} / {max:.1} {}",
                sum / n as f64,
                self.unit()
            ));
        }
        tip
    }
    pub fn limits(&self, cfg: &Config) -> Pair {
        let default = self.data.limits.unwrap_or(self.kind.metric().4);
        if self.kind.fan() || !self.kind.ranked() {
            return default;
        }
        let s = self.settings(cfg);
        let max = if self.kind.inverted() { 100. } else { 1e6 };
        let warn = number(&s["Warn"], max).unwrap_or(default.0);
        let crit = number(&s["Crit"], max).unwrap_or(default.1);
        if warn < crit { (warn, crit) } else { default }
    }
    pub fn alerts(&self, cfg: &Config) -> bool {
        let s = self.settings(cfg);
        self.kind.ranked()
            && flag(&s["Alerts"], true)
            && !(self.kind.fan() && name(&s["Stall"]) == Some("off"))
    }
    pub fn notify(&self, cfg: &Config) -> bool {
        flag(&self.settings(cfg)["NotifyOnCritical"], self.kind.notify())
    }
    pub fn required(&self, cfg: &Config) -> bool {
        flag(&self.settings(cfg)["Required"], false)
    }
    fn score(&self, cfg: &Config) -> Option<f64> {
        if !self.live()
            || !self.alerts(cfg)
            || self.data.duty_only
            || (self.kind == Battery && self.power.battery == Some(false))
        {
            return None;
        }
        self.severity.map(|s| Alarm::score(s, self.limits(cfg)))
    }

    fn set_power(&mut self, cfg: &Config, events: &mut Vec<Event>) -> bool {
        let Some(p) = &self.data.power else {
            return false;
        };
        let mut reported = false;
        if self.kind == Battery {
            self.power = p.clone();
            return false;
        }
        if self.notify(cfg) {
            for (prev, next, on, off, level) in [
                (
                    self.power.battery,
                    p.battery,
                    "ИБП перешёл на батарею",
                    "Питание ИБП восстановлено",
                    Critical,
                ),
                (
                    self.power.bypass,
                    p.bypass,
                    "ИБП работает через байпас",
                    "ИБП вышел из байпаса",
                    Warning,
                ),
                (
                    self.power.replace,
                    p.replace,
                    "ИБП просит заменить батарею",
                    "Замена батареи ИБП больше не требуется",
                    Warning,
                ),
            ] {
                if let Some(active) = next
                    && (active && prev != Some(true) || !active && prev == Some(true))
                {
                    reported |= active && level == Critical;
                    events.push(Event {
                        text: if active { on } else { off }.into(),
                        level: if active { level } else { Normal },
                    });
                }
            }
        }
        if let Some(m) = p.minutes {
            self.short = m < 5. || self.short && m < 5.5;
        }
        self.power = Power {
            battery: p.battery.or(self.power.battery),
            bypass: p.bypass.or(self.power.bypass),
            replace: p.replace.or(self.power.replace),
            minutes: p.minutes.or(self.power.minutes),
            degraded: p.degraded,
        };
        reported
    }

    fn evaluate(&mut self, cfg: &Config) -> Alarm {
        let data = &self.data;
        let s = self.settings(cfg);
        let (warn, crit) = self.limits(cfg);
        let alerts = self.alerts(cfg);
        let mut sev = data.severity;
        if self.kind.fan() {
            let stalled = data.value == Some(0.)
                && !data.duty_only
                && (name(&s["Stall"]) != Some("zero-ok") || data.stalled_driven);
            sev = data.value.map(|_| if stalled { 100. } else { 0. });
        }
        if self.kind.inverted() {
            sev = data.value.map(|v| 100. - v);
        }
        if self.kind == Battery && self.power.battery == Some(false) {
            sev = data.value.map(|_| 0.);
        }
        let mut extra = Normal;
        if self.kind == Free
            && let Some(gb) = data.value
        {
            self.space = self.space.space(gb, s);
            extra = self.space;
        }
        if self.kind == Ups {
            if self.power.battery == Some(true) || self.short {
                extra = Critical;
            } else if self.power.degraded
                || self.power.bypass == Some(true)
                || self.power.replace == Some(true)
            {
                extra = Warning;
            }
            if self.power.battery.is_some()
                || self
                    .data
                    .power
                    .as_ref()
                    .is_some_and(|p| p.minutes.is_some() || p.replace.is_some())
            {
                sev = sev.or(Some(0.));
            }
        }
        if self.health.contains(&true) {
            sev = Some(1e9);
        }
        self.percent = self.percent.level_of(sev, (warn, crit), alerts);
        if extra >= Warning {
            sev = Some(
                sev.unwrap_or_default()
                    .max(if extra == Critical { crit } else { warn }),
            );
        }
        self.severity = sev;
        if sev.is_none() && data.value.is_none() {
            return Dead;
        }
        if !alerts || self.kind == Battery && self.power.battery == Some(false) || data.duty_only {
            return Normal;
        }
        self.percent.max(extra)
    }

    fn record(
        &mut self,
        data: Reading,
        now: u64,
        stamp: &str,
        cfg: &Config,
        events: &mut Vec<Event>,
    ) {
        self.waiting = false;
        if data.kind == GpuFan {
            if data.duty_only && self.has_rpm {
                self.fade("Тахометр перестал отвечать", cfg, events);
                return;
            }
            if !data.duty_only && data.value.is_some() {
                self.has_rpm = true;
            }
        }
        if data.duty_only != self.data.duty_only {
            self.stats.clear();
        }
        for (old, new) in self.health.iter_mut().zip(data.health) {
            if let Some(v) = new {
                *old = v;
            } else if data.kind == Disk && data.key.contains("@unknown#") {
                *old = false;
            }
        }
        self.data = data;
        let reported = self.set_power(cfg, events);
        let level = self.evaluate(cfg);
        if level == Dead {
            let why = if self.data.detail.is_empty() {
                "Нет показаний"
            } else {
                &self.data.detail
            }
            .to_owned();
            self.fade(&why, cfg, events);
            return;
        }
        if self.level == Dead && self.answered && self.required(cfg) {
            events.push(Event {
                text: format!("{} · данные снова есть", self.label(cfg)),
                level: Normal,
            });
        }
        self.level = level;
        if level == Critical && self.previous_alarm != Critical && !reported && self.notify(cfg) {
            events.push(Event {
                text: format!("{} · {}", self.label(cfg), self.data.detail),
                level,
            });
        }
        if self.severity.is_some() {
            self.previous_alarm = level;
        }
        self.answered = true;
        self.seen = now;
        self.measured = stamp.into();
        self.previous = match self.value() {
            Some(v) => format!("{v:.1} {}", self.unit()),
            None => level.label().into(),
        };
        if let Some(v) = self.value()
            && !matches!(self.kind, Volume | Ups | Uptime | Worst)
        {
            while self
                .stats
                .front()
                .is_some_and(|(at, _)| now.saturating_sub(*at) > 300000)
            {
                self.stats.pop_front();
            }
            self.stats.push_back((now, v));
        }
    }
    fn fade(&mut self, why: &str, cfg: &Config, events: &mut Vec<Event>) {
        if self.live() && self.required(cfg) {
            events.push(Event {
                text: format!("{} · данные пропали. {why}", self.label(cfg)),
                level: Warning,
            });
        }
        self.level = Dead;
        self.waiting = false;
        self.reason = why.into();
        self.severity = None;
    }
}

#[derive(Default)]
pub struct Monitor {
    pub slots: Vec<Slot>,
    pub events: Vec<Event>,
    pub history: VecDeque<String>,
    pub missed: usize,
    pool: GuidPool,
}

impl Monitor {
    pub fn slot(&self, id: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.id == id)
    }
    fn ensure(&mut self, cfg: &mut Config, kind: Kind, key: &str, now: u64) -> usize {
        let data = Reading::new(kind, key, None);
        let id = data.id();
        if let Some(i) = self.slots.iter().position(|s| s.id == id) {
            return i;
        }
        let suffix = self.pool.assign(cfg, kind, key);
        cfg.init_icon(&id, suffix);
        self.slots.push(Slot::new(data, suffix, now));
        self.slots.len() - 1
    }
    pub fn reload(&mut self, cfg: &mut Config) {
        self.pool = GuidPool::default();
        for s in &self.slots {
            self.pool.remember(cfg, s.kind, &s.data.key);
        }
        for s in &mut self.slots {
            s.suffix = self.pool.assign(cfg, s.kind, &s.data.key);
            if s.live() && s.kind != Worst {
                s.level = s.evaluate(cfg);
            }
        }
    }
    pub fn required(&mut self, cfg: &mut Config, now: u64) {
        let required: Vec<_> = cfg.doc["Icons"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(id, s)| {
                flag(&s["Required"], false) || *id == "cpu.temp" && flag(&s["Enabled"], true)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in required {
            if let Some((kind, key)) = Kind::split(&id) {
                let i = self.ensure(cfg, kind, key, now);
                if self.slots[i].level == Unknown {
                    self.slots[i].reason = "Ожидание первого ответа".into();
                }
            }
        }
    }
    pub fn apply(
        &mut self,
        source: Source,
        rows: Vec<Reading>,
        now: u64,
        stamp: &str,
        cfg: &mut Config,
    ) {
        for row in &rows {
            self.pool.remember(cfg, row.kind, &row.key);
        }
        let mut seen = Vec::new();
        for row in rows {
            if let Some(old) = &row.old_key {
                cfg.migrate(&format!("{}.{}", row.kind.id(), old), &row.id());
            }
            let i = self.ensure(cfg, row.kind, &row.key, now);
            let slot = &mut self.slots[i];
            if slot.suffix.is_none() {
                slot.suffix = self.pool.assign(cfg, row.kind, &row.key);
            }
            let prior = slot.level;
            slot.record(row, now, stamp, cfg, &mut self.events);
            if slot.level != prior && (prior != Unknown || slot.level >= Warning) {
                self.history.push_front(format!(
                    "{stamp} · {} · {} → {}",
                    slot.label(cfg),
                    prior.label(),
                    slot.level.label()
                ));
                self.history.truncate(50);
            }
            seen.push(i);
        }
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.kind.source() == source && !seen.contains(&i) {
                if s.live() {
                    self.history
                        .push_front(format!("{stamp} · {} · нет данных", s.label(cfg)));
                    self.history.truncate(50);
                }
                s.fade(
                    match s.kind {
                        Ups => "Нет ответа от ИБП",
                        Net => "Адаптер недоступен или нет линка",
                        CpuTemp | Fan => "Датчик недоступен, проверьте драйвер и права",
                        _ => "Источник не ответил",
                    },
                    cfg,
                    &mut self.events,
                );
            }
        }
    }
    pub fn sleep(&mut self, gap: u64) {
        for s in &mut self.slots {
            s.seen += gap;
            if s.kind.source().period() != 0 {
                s.waiting = true;
            }
        }
    }
    pub fn finish(&mut self, now: u64, tick: u64, stamp: &str, cfg: &mut Config, carriers: &[u8]) {
        for s in &mut self.slots {
            if s.kind != Worst
                && (s.level != Dead || s.waiting)
                && now.saturating_sub(s.seen) > s.kind.source().max_age(tick)
            {
                s.fade("Данные устарели, опрос не завершён", cfg, &mut self.events);
            }
        }
        let mut remaining = carriers.len();
        self.slots.retain_mut(|s| {
            if s.level != Dead || s.kind.pool().len() == 1 || now.saturating_sub(s.seen) < 86400000
            {
                return true;
            }
            if let Some(i) = s.suffix {
                if carriers.contains(&i) {
                    if remaining <= 1 {
                        return true;
                    }
                    remaining -= 1;
                }
                self.pool.release(s.suffix);
                cfg.release(s.kind, &s.data.key);
                s.suffix = None;
            }
            s.required(cfg)
        });
        let missing = self
            .slots
            .iter()
            .filter(|s| s.kind != Worst && s.required(cfg) && !s.live() && !s.waiting)
            .count();
        let top = self
            .slots
            .iter()
            .filter_map(|s| s.score(cfg).map(|score| (s, score)))
            .max_by(|(a, x), (b, y)| a.level.cmp(&b.level).then(x.total_cmp(y)));
        let (level, score, mut detail) = match top {
            Some((s, v)) => (
                s.level,
                Some(v),
                format!(
                    "{} · {} {} · {}",
                    s.label(cfg),
                    s.value()
                        .map(|n| format!("{n:.1}"))
                        .unwrap_or_else(|| "—".into()),
                    s.unit(),
                    s.level.label()
                ),
            ),
            None => (Dead, None, "Нет оценённых источников".into()),
        };
        let waiting = self
            .slots
            .iter()
            .any(|s| s.kind != Worst && s.waiting && s.level >= Warning);
        if waiting {
            detail.push_str("\nОжидание опроса после сна");
        }
        if missing > 0 {
            detail.push_str(&format!("\nНет данных · {missing}"));
        }
        let i = self.ensure(cfg, Worst, "", now);
        let worst = &mut self.slots[i];
        if level == Critical
            && worst.previous_alarm != Critical
            && worst.notify(cfg)
            && !self.events.iter().any(|e| e.level == Critical)
        {
            self.events.push(Event {
                level,
                text: detail.clone(),
            });
        }
        if level >= Normal {
            worst.data = Reading::new(Worst, "", score);
            worst.waiting = waiting;
            worst.data.detail = format!("{detail}\n78 · предупреждение, 100 · тревога");
            worst.severity = score;
            worst.level = level;
            worst.previous_alarm = level;
            worst.seen = now;
            worst.measured = stamp.into();
        } else {
            worst.fade(&detail, cfg, &mut self.events);
        }
        if !self.slots.iter().any(|s| s.enabled(cfg)) {
            cfg.doc["Icons"]["worst"]["Enabled"] = true.into();
        }
    }
}
