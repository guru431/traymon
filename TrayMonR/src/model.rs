use crate::config::{Config, GuidPool, flag, name, number};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};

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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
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
    pub fn defaults(self) -> Pair {
        self.metric().4
    }
    pub fn group(self) -> &'static str {
        match self {
            Cpu | CpuTemp => "Процессор",
            Ram => "Память",
            Gpu | Vram | GpuTemp | GpuFan => "Видеокарта",
            Disk | Raid => "Диски",
            Fan => "Вентиляторы",
            Net => "Сеть",
            Volume | Free => "Тома",
            Ups | Battery => "Питание",
            Uptime | Worst => "Прочее",
        }
    }
    pub fn legacy(self, key: &str) -> bool {
        let digits = key.bytes().all(|c| c.is_ascii_digit());
        match self {
            Disk => !key.contains('@'),
            Raid => digits && key.parse::<i32>().is_ok(),
            Fan => !key.contains('/'),
            Gpu | Vram | GpuTemp | GpuFan => digits && key.len() != 8,
            _ => false,
        }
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
            Fan | GpuFan if !duty => format!("{:.1}", (v / 100.).round() / 10.),
            Uptime if v / 24. >= 999.5 => "999+".into(),
            Uptime if v >= 99. => format!("{}д", (v / 24.).round()),
            Free if v > 0. && v < 1. => "<1".into(),
            Net if v.round() >= 10000. => format!("{:.1}", (v / 100.).round() / 10.),
            Free | Volume if v >= 1000. && (self == Free || v.round() >= 10000.) => {
                format!("{:.1}", (v * 10. / 1024.).round() / 10.)
            }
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

fn compact(text: &str, max: usize) -> String {
    if text.encode_utf16().count() <= max {
        return text.into();
    }
    let mut left = max.saturating_sub(1);
    let mut out: String = text
        .chars()
        .take_while(|c| {
            if c.len_utf16() > left {
                return false;
            }
            left -= c.len_utf16();
            true
        })
        .collect();
    out.push('…');
    out
}

impl Alarm {
    fn release(threshold: f64, crit: f64) -> f64 {
        threshold - (0.03 * crit).max(0.5).min(threshold / 2.)
    }
    pub fn level_of(self, value: Option<f64>, (warn, crit): Pair, alerts: bool) -> Self {
        let Some(v) = value else { return Dead };
        if !alerts || warn >= crit {
            return Normal;
        }
        let release = |threshold: f64| Self::release(threshold, crit);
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
    pub(crate) fn score(v: f64, (warn, crit): Pair) -> f64 {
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
    pub facts: Vec<(&'static str, f64)>,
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
            facts: vec![],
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
    pub tag: &'static str,
    pub text: String,
    pub level: Alarm,
}

pub struct Transition {
    pub when: u64,
    pub kind: Kind,
    pub number: usize,
    pub before: Alarm,
    pub after: Alarm,
    pub required: bool,
    pub local: String,
}

pub struct Slot {
    pub number: usize,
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
    state_message: String,
    unknown_bandwidth: bool,
    uncertain: bool,
    confirmed_at: [String; 2],
    alarm_at: [String; 2],
    has_rpm: bool,
    health: [bool; 2],
    power: Power,
    short: bool,
}

impl Slot {
    fn new(data: Reading, suffix: Option<u8>, now: u64, number: usize) -> Self {
        Self {
            number,
            state_message: String::new(),
            unknown_bandwidth: false,
            uncertain: false,
            confirmed_at: Default::default(),
            alarm_at: Default::default(),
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
    pub fn status(&self) -> &'static str {
        if self.unknown_bandwidth {
            "скорость линка неизвестна"
        } else {
            self.level.label()
        }
    }

    pub fn live(&self) -> bool {
        self.level >= Normal || self.unknown_bandwidth
    }
    pub fn value(&self) -> Option<f64> {
        self.data.value.filter(|_| self.live())
    }
    pub fn reading_text(&self) -> String {
        self.value()
            .map(|value| format!("{value:.2} {}", self.unit()))
            .unwrap_or_else(|| "—".into())
    }
    pub fn text(&self) -> String {
        if self.kind == Worst && self.level == Normal && self.value().is_some_and(|v| v < 78.) {
            return if self.uncertain { "?" } else { "ок" }.into();
        }
        self.kind.icon_text(self.value(), self.data.duty_only)
    }
    pub fn release_hint(&self, cfg: &Config) -> String {
        if self.level < Warning || self.kind == Worst {
            return String::new();
        }
        let red = self.level == Critical;
        if self.kind == Free && self.space == self.level {
            let key = if red { "CritGb" } else { "WarnGb" };
            if let Some(t) = self.settings(cfg)[key].as_f64()
                && self.value().is_some_and(|v| v > t)
            {
                return format!(
                    " · порог {t} ГБ, тревога снимется выше {} ГБ",
                    t + (0.03 * t).max(1.)
                );
            }
        }
        let (w, c) = self.limits(cfg);
        let t = if red { c } else { w };
        if self.severity.is_none_or(|v| v >= t) {
            return String::new();
        }
        let release = Alarm::release(t, c);
        if self.kind.inverted() {
            format!(" · тревога снимется выше {:.2} % заряда", 100. - release)
        } else {
            format!(
                " · тревога снимется ниже {release:.2} {}",
                if self.kind.unit() == "°C" {
                    "°C"
                } else {
                    "%"
                }
            )
        }
    }
    pub fn tip(&self, cfg: &Config, now: u64) -> String {
        let suffix = match (self.kind, self.value()) {
            (Free, Some(v)) if v >= 1000. => " (ТБ)",
            (Net, Some(v)) if v.round() >= 10000. => " (Гбит/с)",
            (Volume, Some(v)) if v.round() >= 10000. => " (ГБ/с)",
            _ if self.data.duty_only => " (%)",
            _ => "",
        };
        let numbers = if self.live() {
            &self.data.detail
        } else {
            &self.reason
        };
        let budget = 124usize
            .saturating_sub(numbers.encode_utf16().count())
            .clamp(8, 42);
        let caption = compact(
            self.label(cfg),
            budget.saturating_sub(suffix.encode_utf16().count()).max(4),
        );
        let mut tip = format!("{caption}{suffix}\n");
        if self.waiting {
            tip.push_str("Ожидание опроса. ");
        }
        if !self.live() {
            if !self.answered && self.required(cfg) {
                tip.push_str("Ожидание первого ответа. ");
            }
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
        if self.kind.fan() {
            match name(&self.settings(cfg)["Stall"]) {
                Some("zero-ok") => tip.push_str(" · остановка при нулевом задании разрешена"),
                Some("off") => tip.push_str(" · тревога по остановке выключена"),
                _ => {}
            }
        }
        if let Some((w, c)) = self.data.limits {
            tip.push_str(&format!(" · порог накопителя {w}/{c} °C"));
        }
        if self.space >= Warning && self.severity > self.data.severity {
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
    pub fn score(&self, cfg: &Config) -> Option<f64> {
        if !self.live()
            || self.waiting && self.level < Warning
            || !self.alerts(cfg)
            || self.data.duty_only
            || (self.kind == Battery && self.power.battery == Some(false))
        {
            return None;
        }
        self.severity.map(|s| Alarm::score(s, self.limits(cfg)))
    }

    fn set_power(&mut self, stamp: &str) {
        let Some(p) = &self.data.power else { return };
        if self.kind == Battery {
            self.power = p.clone();
            return;
        }
        let mut changes = vec![];
        for (prev, next, on, off) in [
            (
                self.power.battery,
                p.battery,
                "ИБП работает от батареи",
                "Питание ИБП восстановлено",
            ),
            (
                self.power.bypass,
                p.bypass,
                "ИБП работает через байпас",
                "ИБП вышел из байпаса",
            ),
            (
                self.power.replace,
                p.replace,
                "ИБП просит заменить батарею",
                "Замена батареи ИБП больше не требуется",
            ),
        ] {
            if next == Some(true) && prev != Some(true) {
                changes.push(on);
            }
            if next == Some(false) && prev == Some(true) {
                changes.push(off);
            }
        }
        if p.battery.is_none() && self.power.battery == Some(true) {
            self.data.detail.push_str(" · возврат сети не подтверждён");
        }
        for (i, (prev, next, label)) in [
            (self.power.bypass, p.bypass, "байпас"),
            (self.power.replace, p.replace, "замена батареи"),
        ]
        .into_iter()
        .enumerate()
        {
            if next.is_some() {
                self.confirmed_at[i] = stamp.to_owned();
            } else if prev == Some(true) {
                self.data
                    .detail
                    .push_str(&format!(" · {label} по данным {}", self.confirmed_at[i]));
            }
        }
        if let Some(m) = p.minutes {
            self.short = m < 5. || self.short && m < 5.5;
            if self.short {
                self.data.detail.push_str(if m < 5. {
                    " · запас меньше 5 мин"
                } else {
                    " · тревога до 5,5 мин"
                });
            }
        } else if self.short {
            self.data
                .detail
                .push_str(" · запас неизвестен, восстановление не подтверждено");
        }
        self.power = Power {
            battery: p.battery.or(self.power.battery),
            bypass: p.bypass.or(self.power.bypass),
            replace: p.replace.or(self.power.replace),
            minutes: p.minutes.or(self.power.minutes),
            degraded: p.degraded,
        };
        self.state_message = changes.join(". ");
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
                && name(&s["Stall"]) != Some("off")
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
        }
        if self.health.contains(&true) {
            sev = Some(1e9);
        }
        self.unknown_bandwidth = self.kind == Net && sev.is_none() && data.value.is_some();
        if self.unknown_bandwidth {
            self.severity = None;
            return Unknown;
        }
        self.percent = self.percent.level_of(sev, (warn, crit), alerts);
        if self.kind == Ups && self.power.battery == Some(true) {
            sev = Some(100.);
        }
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

    fn record(&mut self, mut data: Reading, now: u64, stamp: &str, cfg: &Config) {
        self.waiting = false;
        if data.kind == GpuFan {
            if data.duty_only && self.has_rpm {
                self.fade(&format!(
                    "Пропали обороты, контроль остановки недоступен. {}",
                    data.detail
                ));
                return;
            }
            if !data.duty_only && data.value.is_some() {
                self.has_rpm = true;
            }
        }
        if data.duty_only != self.data.duty_only {
            self.stats.clear();
        }
        for (i, new) in data.health.iter().enumerate() {
            if let Some(active) = new {
                self.health[i] = *active;
                self.alarm_at[i] = stamp.to_owned();
            } else if data.kind == Disk && data.key.contains("@unknown#") {
                self.health[i] = false;
            } else if self.health[i] {
                let what = if data.kind == Raid {
                    "SMART"
                } else if i == 0 {
                    "износ ≥95%"
                } else {
                    "резерв <10%"
                };
                data.detail
                    .push_str(&format!(" · {what} по данным {}", self.alarm_at[i]));
            }
        }
        self.data = data;
        self.set_power(stamp);
        let level = self.evaluate(cfg);
        if level == Dead {
            let why = if self.data.detail.is_empty() {
                "Нет показаний".into()
            } else {
                self.data.detail.clone()
            };
            self.fade(&why);
            return;
        }
        self.level = level;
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
    fn fade(&mut self, why: &str) {
        self.level = Dead;
        self.percent = Dead;
        self.space = Normal;
        self.unknown_bandwidth = false;
        self.waiting = false;
        self.reason = why.into();
        self.severity = None;
    }
    // Preserve the last assessed level through gaps in link speed. An unknown
    // percentage with valid traffic is neither a loss nor a fresh alarm.
    fn transition(
        &mut self,
        cfg: &Config,
        now: u64,
        stamp: &str,
        history: &mut VecDeque<Transition>,
        events: &mut Vec<Event>,
        dedup: bool,
    ) -> bool {
        let before = self.previous_alarm;
        let after = self.level;
        let state = std::mem::take(&mut self.state_message);
        // A live link with no bandwidth still answers. Keep its threshold
        // history while the denominator is unknown, but record a real outage.
        if after == Unknown && (!self.live() || before != Dead) || !self.answered && after == Dead {
            return false;
        }
        self.previous_alarm = after;
        let required = self.required(cfg);
        if before != after && (before != Unknown || after >= Warning || after == Dead) {
            history.push_front(Transition {
                when: now,
                kind: self.kind,
                number: self.number,
                before,
                after,
                required,
                local: format!(
                    "{stamp} · {} · {} → {} ({})",
                    self.label(cfg),
                    before.label(),
                    self.status(),
                    self.text()
                ),
            });
            history.truncate(50);
        }
        let red = after == Critical && before != Critical;
        let (tag, message) = if required && before != Dead && after == Dead {
            ("source-lost", format!("данные пропали. {}", self.reason))
        } else if required && before == Dead && self.live() {
            (
                "source-returned",
                format!("данные снова есть. {state} {}", self.data.detail),
            )
        } else if !self.notify(cfg) || dedup {
            return false;
        } else if !state.is_empty() {
            ("ups-state", format!("{state}. {}", self.data.detail))
        } else if red {
            ("critical", self.data.detail.clone())
        } else {
            return false;
        };
        let caption = compact(self.label(cfg), 54);
        let critical = after == Critical
            || tag == "ups-state"
                && self
                    .data
                    .power
                    .as_ref()
                    .is_some_and(|p| p.battery == Some(true));
        events.push(Event {
            tag,
            text: compact(&format!("{caption} · {message}"), 255),
            level: if critical { Critical } else { Warning },
        });
        true
    }
}

#[derive(Default)]
pub struct Monitor {
    pub slots: Vec<Slot>,
    pub events: Vec<Event>,
    pub history: VecDeque<Transition>,
    pub missed: usize,
    pub lost: usize,
    pub idle: bool,
    pub ensured: Option<String>,
    resumed: u64,
    numbers: HashMap<Kind, usize>,
    spinning: HashSet<String>,
    pub no_link: HashSet<String>,
    pub failures: HashMap<Source, String>,
    pool: GuidPool,
    sampled: HashSet<Source>,
}

impl Monitor {
    pub fn slot(&self, id: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.id == id)
    }
    fn ensure(
        &mut self,
        cfg: &mut Config,
        kind: Kind,
        key: &str,
        now: u64,
        placeholder: bool,
    ) -> usize {
        let data = Reading::new(kind, key, None);
        let id = data.id();
        if let Some(i) = self.slots.iter().position(|s| s.id == id) {
            return i;
        }
        let suffix =
            if placeholder && kind.pool().len() > 1 && !self.sampled.contains(&kind.source()) {
                None
            } else {
                self.pool.allocate(cfg, kind, key, !placeholder)
            };
        cfg.init_icon(&id, suffix);
        let number = self.numbers.entry(kind).or_default();
        *number += 1;
        self.slots.push(Slot::new(data, suffix, now, *number));
        self.slots.len() - 1
    }
    pub fn reload(&mut self, cfg: &mut Config) {
        self.pool = GuidPool::default();
        for s in &self.slots {
            if let Some(old) = &s.data.old_key {
                cfg.migrate(&format!("{}.{}", s.kind.id(), old), &s.id);
            }
        }
        for s in &self.slots {
            if s.suffix.is_some() || s.live() {
                self.pool.remember(cfg, s.kind, &s.data.key);
            }
        }
        for s in &mut self.slots {
            if s.suffix.is_none() && !s.live() {
                continue;
            }
            if s.kind == Disk && s.answered {
                cfg.disk_limits(&s.id, s.data.limits);
            }
            s.suffix = self.pool.allocate(cfg, s.kind, &s.data.key, s.live());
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
                if kind.legacy(key) {
                    continue;
                }
                let i = self.ensure(cfg, kind, key, now, true);
                if self.slots[i].level == Unknown && !self.slots[i].live() {
                    self.slots[i].reason = "Ожидание первого ответа".into();
                }
            }
        }
    }
    pub fn apply(
        &mut self,
        source: Source,
        mut rows: Vec<Reading>,
        now: u64,
        stamp: &str,
        cfg: &mut Config,
    ) {
        if source == Source::Space && rows.len() > Free.pool().len() {
            rows.sort_by_key(|r| !flag(&cfg.doc["Icons"][r.id()]["Required"], false));
        }
        let first = self.sampled.insert(source);
        rows.retain(|row| {
            if let Some(old) = &row.old_key {
                cfg.migrate(&format!("{}.{}", row.kind.id(), old), &row.id());
            }
            if row.kind != Fan {
                return true;
            }
            if row.value.is_some_and(|rpm| rpm > 0.) {
                self.spinning.insert(row.key.clone());
            }
            self.spinning.contains(&row.key) || flag(&cfg.doc["Icons"][row.id()]["Required"], false)
        });
        for row in &rows {
            self.pool.remember(cfg, row.kind, &row.key);
        }
        let mut seen = Vec::new();
        for row in rows {
            if row.kind == Disk {
                cfg.disk_limits(&row.id(), row.limits);
            }
            let i = self.ensure(cfg, row.kind, &row.key, now, false);
            let slot = &mut self.slots[i];
            if slot.suffix.is_none() {
                slot.suffix = self.pool.assign(cfg, row.kind, &row.key);
            }
            slot.record(row, now, stamp, cfg);
            seen.push(i);
        }
        if source == Source::Disk {
            let labels: Vec<_> = seen
                .iter()
                .map(|&i| self.slots[i].data.label.to_lowercase())
                .collect();
            for (&i, label) in seen.iter().zip(&labels) {
                if labels.iter().filter(|other| *other == label).count() > 1 {
                    let slot = &mut self.slots[i];
                    let which = slot
                        .suffix
                        .map_or_else(|| "без значка".into(), |n| format!("диск №{}", n - 0x10));
                    slot.data.label.push_str(&format!(" · {which}"));
                }
            }
        }
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.kind.source() == source && !seen.contains(&i) {
                if first && s.suffix.is_none() && s.required(cfg) {
                    s.suffix = self.pool.allocate(cfg, s.kind, &s.data.key, false);
                }
                let reason = match s.kind {
                    Net if self.no_link.contains(&s.data.key) => "Нет линка, проверьте подключение",
                    Net => "Адаптер пропал из системы",
                    Volume => "Том отсутствует в счётчиках PDH",
                    Battery => "Батарея не обнаружена",
                    _ => self
                        .failures
                        .get(&source)
                        .map(String::as_str)
                        .unwrap_or(match s.kind {
                            Ups => "Нет ответа от ИБП",
                            CpuTemp | Fan => "Датчик недоступен, проверьте драйвер и права",
                            Disk => "Диск не отдал температуру",
                            Raid => "Диск за RAID не отвечает",
                            GpuFan => "Нет показаний вентилятора GPU",
                            _ => "Источник не ответил",
                        }),
                };
                s.fade(reason);
            }
        }
    }
    pub fn sleep(&mut self, gap: u64, now: u64) {
        self.resumed = now;
        for s in &mut self.slots {
            s.seen += gap;
            if s.live() && s.kind.source().period() != 0 {
                s.waiting = true;
            }
        }
    }
    pub fn finish(&mut self, now: u64, tick: u64, stamp: &str, cfg: &mut Config, carriers: &[u8]) {
        for s in &mut self.slots {
            if s.kind != Worst
                && (s.level != Dead || s.waiting)
                && now.saturating_sub(if s.waiting { self.resumed } else { s.seen })
                    > s.kind.source().max_age(tick)
            {
                s.fade(&format!(
                    "Опрос не завершён, данные устарели на {} с",
                    now.saturating_sub(s.seen) / 1000
                ));
            }
        }
        let mut remaining = carriers.len();
        let mut enabled = self.slots.iter().filter(|s| s.enabled(cfg)).count();
        self.slots.retain_mut(|s| {
            if s.level != Dead || s.kind.pool().len() == 1 || now.saturating_sub(s.seen) < 86400000
            {
                return true;
            }
            if let Some(i) = s.suffix {
                if s.enabled(cfg) && enabled <= 1 {
                    return true;
                }
                if carriers.contains(&i) {
                    if remaining <= 1 {
                        return true;
                    }
                    remaining -= 1;
                }
                enabled -= usize::from(s.enabled(cfg));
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
        let mut alarms = 0;
        let mut uncertain = missing > 0;
        let mut top = None;
        let mut best_level = Dead;
        let mut best_score = -1.;
        let mut dedup = false;
        for s in &mut self.slots {
            if s.kind == Worst {
                continue;
            }
            let was = s.previous_alarm;
            if self.idle && s.level != was {
                self.missed += usize::from(s.level == Critical);
                self.lost +=
                    usize::from(s.level == Dead && s.answered && was != Dead && s.required(cfg));
            }
            let notified =
                s.transition(cfg, now, stamp, &mut self.history, &mut self.events, false);
            if s.unknown_bandwidth && s.alerts(cfg) {
                uncertain = true;
            }
            let Some(v) = s.score(cfg) else { continue };
            if s.level >= Warning {
                alarms += 1;
            }
            if s.level > best_level || s.level == best_level && v > best_score {
                best_level = s.level;
                best_score = v;
                dedup = notified || was == Critical;
                top = Some(&*s);
            }
        }
        let (level, score, mut detail) = match top {
            Some(s) => {
                let caption = compact(s.label(cfg), 36);
                let mut title = format!(
                    "{caption} · {:.0} усл. ед. · {}",
                    best_score.round(),
                    s.level.label()
                );
                if s.kind == Ups
                    && s.data.power.as_ref().is_some_and(|p| {
                        s.power.battery == Some(true) && p.battery.is_none()
                            || s.short && p.minutes.is_none()
                    })
                {
                    title.push_str(" · ИБП дал неполный ответ");
                }
                (s.level, Some(best_score), title)
            }
            None => (Dead, None, "Нет оценённых источников".into()),
        };
        let cause = if level == Critical && !dedup {
            top.map(|s| s.data.detail.clone())
        } else {
            None
        };
        if alarms > 1 {
            detail.push_str(&format!(" · ещё тревог {}", alarms - 1));
        }
        if self
            .slots
            .iter()
            .any(|s| s.unknown_bandwidth && s.alerts(cfg))
        {
            detail.push_str(" · полоса неизвестна");
        }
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
        let i = self.ensure(cfg, Worst, "", now, false);
        let worst = &mut self.slots[i];
        worst.uncertain = uncertain;
        let level = if level >= Normal && !flag(&worst.settings(cfg)["Alerts"], true) {
            Normal
        } else {
            level
        };
        if level >= Normal {
            worst.data = Reading::new(Worst, "", score);
            worst.waiting = waiting;
            worst.data.detail = format!("{detail}\n78 · предупреждение, 100 · тревога");
            worst.severity = score;
            worst.level = level;
            worst.answered = true;
            worst.seen = now;
            worst.measured = stamp.into();
        } else {
            worst.fade(&detail);
        }
        if worst.transition(cfg, now, stamp, &mut self.history, &mut self.events, dedup)
            && let Some(cause) = cause
            && let Some(event) = self.events.last_mut()
        {
            event.text = compact(&format!("{} · {cause}", event.text), 255);
        }
        if !self.slots.iter().any(|s| s.enabled(cfg))
            && let Some(first) = self
                .slots
                .iter()
                .find(|s| s.suffix.is_some_and(|id| carriers.contains(&id)))
                .or_else(|| self.slots.iter().find(|s| s.suffix.is_some()))
        {
            cfg.ensure_enabled(&first.id);
            self.ensured = Some(first.label(cfg).to_owned());
        }
    }
}
