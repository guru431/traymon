use crate::{
    config::{Config, flag, name, tick_ms},
    folder,
    gpu::GpuReader,
    hardware,
    model::{Kind, Monitor, Reading, Source},
    now,
    perf::Query,
    provider::Provider,
    stamp,
    ups::UpsReader,
};
use Source::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};

struct Background {
    source: Source,
    hardware: Arc<Mutex<Provider>>,
    driver: bool,
    raid: Provider,
    has_raid: bool,
    ups: UpsReader,
    ups_cfg: Value,
    top: Option<Query>,
    prior: u64,
}

struct ResultSet {
    source: Source,
    rows: Vec<Reading>,
    top: String,
    at: u64,
    elapsed: f64,
    started: u64,
    measured: String,
}

impl Background {
    fn new(source: Source, hardware: Arc<Mutex<Provider>>, config: &Value) -> Self {
        let driver = flag(&config["Sensors"]["UseSensorDriver"], true)
            && folder().join("TrayMon.Provider.dll").is_file();
        let has_raid =
            name(&config["Tools"]["Smartctl"]).is_some() || folder().join("smartctl.exe").is_file();
        Self {
            source,
            hardware,
            driver,
            has_raid,
            raid: Provider::default(),
            ups: UpsReader::new(),
            ups_cfg: config["Ups"].clone(),
            top: None,
            prior: 0,
        }
    }
    fn read(&mut self, refresh: bool) -> ResultSet {
        let start = Instant::now();
        let started = now();
        let mut top = String::new();
        let rows = match self.source {
            Slow if self.driver => self.hardware.lock().unwrap().slow(),
            Space => hardware::space(),
            Disk => {
                let mut disks = hardware::disks();
                let mut library = Value::Null;
                if self.driver {
                    let models: Vec<_> = disks.iter().map(|d| &d.label).collect();
                    library = self
                        .hardware
                        .lock()
                        .unwrap()
                        .ask(json!({"action":"wear","models":models}));
                }
                hardware::merge(&mut disks, &library);
                disks
            }
            Raid if self.has_raid => self.raid.raid(refresh),
            Ups => self.ups.poll(&self.ups_cfg, refresh).into_iter().collect(),
            Top => {
                let procs = self.top.get_or_insert_with(Query::process).top();
                if self.prior == 0 || started.saturating_sub(self.prior) <= 60000 {
                    top = procs;
                }
                self.prior = started;
                vec![]
            }
            _ => vec![],
        };
        ResultSet {
            source: self.source,
            rows,
            top,
            at: now(),
            started,
            measured: stamp(),
            elapsed: ms(start),
        }
    }
}

enum Reader {
    Here(Box<Background>),
    Worker(mpsc::SyncSender<bool>),
}

struct Task {
    source: Source,
    reader: Reader,
    busy: bool,
    due: u64,
    refresh: bool,
}
impl Task {
    fn new(
        source: Source,
        dry: bool,
        hardware: Arc<Mutex<Provider>>,
        cfg: &Value,
        send: mpsc::Sender<ResultSet>,
    ) -> Self {
        let reader = if dry {
            Reader::Here(Box::new(Background::new(source, hardware, cfg)))
        } else {
            let (tx, rx) = mpsc::sync_channel(1);
            let config = cfg.clone();
            thread::spawn(move || {
                if source != Slow {
                    unsafe {
                        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
                    }
                }
                let mut b = Background::new(source, hardware, &config);
                while let Ok(refresh) = rx.recv() {
                    if send.send(b.read(refresh)).is_err() {
                        break;
                    }
                }
            });
            Reader::Worker(tx)
        };
        Self {
            source,
            reader,
            busy: false,
            due: 0,
            refresh: false,
        }
    }
}

#[derive(Default)]
pub struct Cost {
    pub cold: f64,
    pub last: f64,
    pub at: u64,
    pub count: u64,
    pub answers: usize,
}
impl Cost {
    fn record(&mut self, elapsed: f64, at: u64, n: usize) {
        if self.count == 0 {
            self.cold = elapsed;
        }
        self.last = elapsed;
        self.at = at;
        self.count += 1;
        self.answers = n;
    }
}

pub const SOURCES: [Source; 9] = [Core, Gpu, Io, Slow, Top, Disk, Space, Raid, Ups];
pub fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

pub struct Engine {
    pub monitor: Monitor,
    pub cfg: Config,
    pub tick: u64,
    pub counter: &'static str,
    pub costs: HashMap<Source, Cost>,
    pub ticks: u64,
    pub duration: f64,
    pub top: String,
    pub note: String,
    pub errors: usize,
    cpu: Query,
    io: Query,
    gpu: GpuReader,
    tasks: Vec<Task>,
    results: mpsc::Receiver<ResultSet>,
    resumed: u64,
    prior: u64,
    dry: bool,
    measure: bool,
    net: Value,
    period: u64,
}
impl Engine {
    pub fn new(dry: bool, measure: bool) -> Self {
        let mut cfg = Config::open(folder().join("TrayMon.json"));
        let tick = tick_ms(&cfg.doc);
        let (cpu, counter) = Query::cpu();
        let provider = Arc::new(Mutex::new(Provider::default()));
        let (tx, results) = mpsc::channel();
        let tasks = [Slow, Disk, Space, Top, Ups, Raid]
            .into_iter()
            .map(|s| Task::new(s, dry, provider.clone(), &cfg.doc, tx.clone()))
            .collect();
        let mut monitor = Monitor::default();
        monitor.required(&mut cfg, now());
        let net = cfg.doc["Net"].clone();
        Self {
            cpu,
            counter,
            io: Query::io(),
            gpu: GpuReader::default(),
            cfg,
            tick,
            tasks,
            results,
            dry,
            measure,
            net,
            monitor,
            prior: 0,
            resumed: 0,
            costs: HashMap::new(),
            ticks: 0,
            duration: 0.,
            top: String::new(),
            note: String::new(),
            errors: 0,
            period: tick,
        }
    }
    pub fn reload(&mut self, force: bool) {
        if self.dry || self.measure {
            return;
        }
        match self.cfg.poll() {
            Ok(changed) => {
                if changed || force {
                    self.monitor.reload(&mut self.cfg);
                    self.monitor.required(&mut self.cfg, now());
                    self.note.clear();
                }
            }
            Err(_) => {
                self.note =
                    "Не удалось перечитать TrayMon.json. Сохранены прежние настройки.".into()
            }
        }
    }
    pub fn refresh(&mut self) {
        for task in &mut self.tasks {
            task.refresh = true;
        }
    }
    fn accept(&mut self, result: ResultSet) {
        let ResultSet {
            source,
            rows,
            at,
            elapsed,
            started,
            measured,
            top,
        } = result;
        if let Some(task) = self.tasks.iter_mut().find(|t| t.source == source) {
            task.busy = false;
        }
        if started < self.resumed {
            return;
        }
        let n = if source == Top {
            usize::from(!top.is_empty())
        } else {
            rows.len()
        };
        self.costs.entry(source).or_default().record(elapsed, at, n);
        if source == Top {
            self.top = top;
        } else {
            self.monitor
                .apply(source, rows, at, &measured, &mut self.cfg);
        }
    }

    pub fn run_tick(&mut self, period: u64, force: bool, carriers: &[u8]) {
        let start = Instant::now();
        let at = now();
        let gap = at.saturating_sub(self.prior);
        let woke = self.prior != 0 && gap > self.period.max(period) * 2 + 30000;
        if woke {
            self.monitor.sleep(gap);
            self.resumed = at;
            self.refresh();
        }
        self.period = period;
        self.prior = at;
        self.ticks += 1;
        self.reload(false);
        while let Ok(result) = self.results.try_recv() {
            self.accept(result);
        }
        for source in [Core, Gpu, Io] {
            if !force
                && !woke
                && self
                    .costs
                    .get(&source)
                    .is_some_and(|c| at < c.at + source.period())
            {
                continue;
            }
            let begin = Instant::now();
            let rows = match source {
                Core => hardware::core(&mut self.cpu, at),
                Gpu => self.gpu.poll(at),
                Io => self.io.traffic(&self.net),
                _ => unreachable!(),
            };
            self.accept(ResultSet {
                source,
                rows,
                at,
                started: at,
                measured: stamp(),
                top: String::new(),
                elapsed: ms(begin),
            });
        }
        let busy_volumes = self.monitor.slots.iter().any(|s| {
            s.kind == Kind::Volume && s.enabled(&self.cfg) && s.value().is_some_and(|v| v > 0.)
        });
        let mut completed = vec![];
        for task in &mut self.tasks {
            if task.busy || (!force && !task.refresh && at < task.due) {
                continue;
            }
            if task.source == Top && !self.dry && !busy_volumes {
                continue;
            }
            let refresh = std::mem::take(&mut task.refresh);
            task.due = at + task.source.period();
            match &mut task.reader {
                Reader::Here(b) => completed.push(b.read(refresh)),
                Reader::Worker(tx) => {
                    task.busy = tx.try_send(refresh).is_ok();
                    if !task.busy {
                        self.errors += 1;
                    }
                }
            }
        }
        for r in completed {
            self.accept(r);
        }
        if self
            .costs
            .get(&Top)
            .is_some_and(|c| at > c.at + Top.max_age(period))
        {
            self.top.clear();
        }
        self.monitor
            .finish(now(), period, &stamp(), &mut self.cfg, carriers);
        if !self.dry && !self.measure && self.cfg.save(false).is_err() {
            self.note = "Не удалось сохранить назначения значков в TrayMon.json.".into();
        }
        self.duration = ms(start);
    }
    pub fn tip(&self, s: &crate::model::Slot) -> String {
        let mut text = s.tip(&self.cfg, now());
        if s.kind == Kind::Volume && !self.top.is_empty() {
            text.push_str(&format!("\n{}", self.top));
        }
        if s.kind == Kind::Cpu
            && let Some(t) = self.monitor.slot("cpu.temp").and_then(|s| s.value())
        {
            text.push_str(&format!(" · {} °C", t.round()));
        }
        text
    }
    pub fn diagnostics(&self) -> String {
        let mut s = format!(
            "Счётчик CPU · {}\r\nТиков {} · последний {:.2} мс · ошибок {}\r\n{}\r\n",
            self.counter, self.ticks, self.duration, self.errors, self.note
        );
        let provider = if !folder().join("TrayMon.Provider.dll").is_file() {
            "автономная сборка. Температура CPU, вентиляторы платы, износ NVMe и RAID недоступны"
        } else if !flag(&self.cfg.doc["Sensors"]["UseSensorDriver"], true) {
            "драйвер датчиков выключен в настройках"
        } else if !crate::elevated() {
            "нет прав администратора для чтения датчиков платы"
        } else if self.costs.get(&Slow).is_some_and(|c| c.answers == 0) {
            "нет ответа. Проверьте установку .NET и доступ к драйверу"
        } else {
            "установлен"
        };
        s.push_str(&format!("Модуль датчиков · {provider}\r\n"));
        let time = now();
        for src in SOURCES {
            let busy = self.tasks.iter().any(|t| t.source == src && t.busy);
            if let Some(c) = self.costs.get(&src) {
                s.push_str(&format!(
                    "{} · {:.2} мс · {} ответов · {} с назад{}\r\n",
                    src.title(),
                    c.last,
                    c.answers,
                    time.saturating_sub(c.at) / 1000,
                    if busy { " · идёт опрос" } else { "" }
                ));
            } else {
                s.push_str(&format!(
                    "{} · {}\r\n",
                    src.title(),
                    if busy {
                        "идёт опрос"
                    } else {
                        "нет замеров"
                    }
                ));
            }
        }
        s
    }
}

// Public reports are a whitelist. No paths, hardware keys, adapter descriptions,
// process names, user labels, arbitrary error text or raw provider output.
pub struct Redactor;
impl Redactor {
    pub fn report(e: &Engine, icons: bool) -> String {
        let mut text = format!(
            "TrayMon Rust {} · {}\ncounter in use: {}\nsettings file: {}\n",
            env!("CARGO_PKG_VERSION"),
            if crate::elevated() {
                "elevated"
            } else {
                "unelevated"
            },
            e.counter,
            if e.cfg.error {
                "read error"
            } else if e.cfg.first {
                "defaults"
            } else {
                "loaded"
            }
        );
        for kind in crate::model::KINDS {
            for (i, s) in e
                .monitor
                .slots
                .iter()
                .filter(|s| s.kind == kind)
                .enumerate()
            {
                let v = s
                    .value()
                    .map(|n| format!("{n:.2}"))
                    .unwrap_or_else(|| "—".into());
                let prefix = if icons {
                    format!(
                        "{} {} ",
                        if s.enabled(&e.cfg) { "on " } else { "off" },
                        s.suffix
                            .map(|n| format!("{n:02x}"))
                            .unwrap_or_else(|| "--".into())
                    )
                } else {
                    String::new()
                };
                text.push_str(&format!(
                    "{prefix}{} {} · {v} {} · {}\n",
                    kind.label(),
                    i + 1,
                    s.unit(),
                    s.level.label()
                ));
            }
        }
        text.push_str("cost, ms (cold / warm):\n");
        for src in SOURCES {
            if let Some(c) = e.costs.get(&src) {
                text.push_str(&format!(
                    "  {:20} {:7.2} / {:7.2} · {}\n",
                    src.title(),
                    c.cold,
                    c.last,
                    c.answers
                ));
            }
        }
        if icons {
            text.push_str(&format!(
                "icons: {} shown of {} known   ticks: {}   errors: {}\n",
                e.monitor.slots.iter().filter(|s| s.enabled(&e.cfg)).count(),
                e.monitor.slots.len(),
                e.ticks,
                e.errors
            ));
            if e.dry {
                text.push_str("shell not touched in dry run · renders 0 · shell calls 0\n");
            }
        }
        text
    }
}

pub fn once(icons: bool, ticks: u64) -> i32 {
    let mut e = Engine::new(true, false);
    e.run_tick(e.tick, true, &[]);
    thread::sleep(Duration::from_millis(150));
    e.ticks = 0;
    for i in 0..if icons { ticks } else { 1 } {
        if i > 0 {
            thread::sleep(Duration::from_millis(e.tick));
        }
        e.run_tick(e.tick, i == 0, &[]);
    }
    crate::output(&Redactor::report(&e, icons));
    i32::from(e.errors != 0)
}
