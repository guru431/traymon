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
    sensors: Value,
    driver: bool,
    provider: Provider,
    tools: Value,
    ups: UpsReader,
    ups_cfg: Value,
    top: Option<Query>,
    prior: u64,
}

struct ResultSet {
    source: Source,
    rows: Vec<Reading>,
    top: Vec<(String, f64)>,
    at: u64,
    elapsed: f64,
    started: u64,
    measured: String,
    cycles: u64,
    note: String,
    blocked: bool,
    answered: bool,
}

pub fn cycles() -> u64 {
    let mut value = 0;
    unsafe {
        windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime(
            GetCurrentThread(),
            &mut value,
        );
    }
    value
}

impl Background {
    fn new(source: Source, config: &Value) -> Self {
        let driver = flag(&config["Sensors"]["UseSensorDriver"], true)
            && folder().join("TrayMonR.Provider.dll").is_file();
        Self {
            source,
            sensors: config["Sensors"].clone(),
            driver,
            tools: config["Tools"].clone(),
            provider: Provider::default(),
            ups: UpsReader::new(),
            ups_cfg: config["Ups"].clone(),
            top: None,
            prior: 0,
        }
    }
    fn read(&mut self, refresh: bool, period: u64) -> ResultSet {
        let start = Instant::now();
        let started = now();
        let before = cycles();
        let mut top = vec![];
        let mut note = String::new();
        let mut blocked = false;
        let rows = match self.source {
            Slow if self.driver => {
                let rows = self.provider.slow(&self.sensors);
                note.clone_from(&self.provider.note);
                blocked = self.provider.driver_blocked;
                rows
            }
            Slow => {
                note = if folder().join("TrayMonR.Provider.dll").is_file() {
                    "Драйвер выключен в настройках"
                } else {
                    "Не установлен TrayMonR.Provider"
                }
                .into();
                vec![]
            }
            Space => hardware::space(),
            Disk => {
                let mut disks = hardware::disks();
                let mut library = Value::Null;
                if self.driver {
                    let models: Vec<_> = disks.iter().map(|d| &d.label).collect();
                    library = crate::provider::request(
                        json!({"action":"wear","models":models,"sensors":self.sensors}),
                    );
                }
                hardware::merge(&mut disks, &library);
                disks
            }
            Raid => {
                let path = folder().join(name(&self.tools["Smartctl"]).unwrap_or("smartctl.exe"));
                if path.is_file() {
                    let rows = self.provider.raid(refresh, &self.tools);
                    note = format!("{} · {}", path.display(), self.provider.note);
                    rows
                } else {
                    note = format!("smartctl не найден · {}", path.display());
                    vec![]
                }
            }
            Ups => {
                let row = self.ups.poll(&self.ups_cfg, refresh);
                note.clone_from(&self.ups.note);
                row.into_iter().collect()
            }
            Top => {
                if let Some(q) = &mut self.top {
                    if started.saturating_sub(self.prior) <= Top.period().max(period) * 2 {
                        top = q.top();
                    } else {
                        q.collect();
                    }
                } else {
                    self.top = Some(Query::process());
                }
                self.prior = started;
                vec![]
            }
            _ => vec![],
        };
        let answered = match self.source {
            Raid => !rows.is_empty() || self.provider.asleep > 0,
            Top => !top.is_empty(),
            Ups => !rows.is_empty(),
            _ => rows.iter().any(|r| r.value.is_some()),
        };
        ResultSet {
            answered,
            note,
            blocked,
            cycles: cycles().saturating_sub(before),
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
    Worker(mpsc::SyncSender<(bool, u64)>),
}

struct Task {
    source: Source,
    reader: Reader,
    busy: bool,
    due: u64,
    refresh: bool,
    failures: u32,
    retry: u64,
    attempted: u64,
}
impl Task {
    fn new(source: Source, dry: bool, cfg: &Value, send: mpsc::Sender<ResultSet>) -> Self {
        let reader = if dry {
            Reader::Here(Box::new(Background::new(source, cfg)))
        } else {
            let (tx, rx) = mpsc::sync_channel(1);
            let config = cfg.clone();
            thread::spawn(move || {
                if source != Slow {
                    unsafe {
                        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
                    }
                }
                let mut b = Background::new(source, &config);
                while let Ok((refresh, period)) = rx.recv() {
                    if send.send(b.read(refresh, period)).is_err() {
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
            failures: 0,
            retry: 0,
            attempted: 0,
        }
    }
}

#[derive(Default)]
pub struct Cost {
    pub warm: f64,
    pub total: f64,
    pub cycles: u64,
    pub success: u64,
    pub note: String,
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
        if self.count == 1 {
            self.warm = elapsed;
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
    pub smartctl: bool,
    pub started: u64,
    pub total: f64,
    pub driver_blocked: bool,
    pub driver_enabled: bool,
    pub csv: Arc<Mutex<crate::log::LogStatus>>,
    pub event_error: String,
    pub shell: (u64, u64, u64),
    pub monitor: Monitor,
    pub cfg: Config,
    pub tick: u64,
    pub resume: bool,
    pub counter: &'static str,
    pub costs: HashMap<Source, Cost>,
    pub ticks: u64,
    pub duration: f64,
    pub top: Vec<(String, f64)>,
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
    net: crate::perf::Network,
    period: u64,
}
impl Engine {
    pub fn new(dry: bool, measure: bool) -> Self {
        let path = folder().join("TrayMon.json");
        let cfg = if dry || measure {
            Config::open(path)
        } else {
            Config::startup(path)
        };
        let tick = tick_ms(&cfg.doc);
        let (cpu, counter) = Query::cpu();
        let (tx, results) = mpsc::channel();
        let tasks = [Slow, Disk, Space, Top, Ups, Raid]
            .into_iter()
            .map(|s| Task::new(s, dry, &cfg.doc, tx.clone()))
            .collect();
        let monitor = Monitor::default();
        let net = crate::perf::Network::new(&cfg.doc["Net"]);
        Self {
            smartctl: folder()
                .join(name(&cfg.doc["Tools"]["Smartctl"]).unwrap_or("smartctl.exe"))
                .is_file(),
            started: now(),
            total: 0.,
            driver_blocked: false,
            driver_enabled: flag(&cfg.doc["Sensors"]["UseSensorDriver"], true),
            csv: Default::default(),
            event_error: String::new(),
            shell: Default::default(),
            cpu,
            counter,
            io: Query::io(),
            gpu: GpuReader::default(),
            cfg,
            tick,
            resume: false,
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
            top: vec![],
            note: String::new(),
            errors: 0,
            period: tick,
        }
    }
    pub fn reload(&mut self, force: bool) -> bool {
        if self.dry || self.measure {
            return false;
        }
        match self.cfg.poll() {
            Ok(changed) => {
                if changed || force {
                    self.monitor.reload(&mut self.cfg);
                    self.monitor.required(&mut self.cfg, now());
                }
                self.note.clear();
                changed
            }
            Err(_) => {
                if force {
                    self.monitor.reload(&mut self.cfg);
                    self.monitor.required(&mut self.cfg, now());
                }
                self.note =
                    "Не удалось перечитать TrayMon.json. Сохранены прежние настройки.".into();
                false
            }
        }
    }
    pub fn refresh(&mut self) {
        crate::provider::refresh();
        for task in &mut self.tasks {
            task.refresh = true;
            task.retry = 0;
            task.failures = 0;
        }
        self.dispatch(now(), false);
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
            note,
            blocked,
            cycles,
            answered,
        } = result;
        if let Some(task) = self.tasks.iter_mut().find(|t| t.source == source) {
            task.busy = false;
        }
        if started < self.resumed {
            return;
        }
        if source == Slow {
            self.driver_blocked = blocked;
        }
        if matches!(source, Ups | Raid)
            && let Some(task) = self.tasks.iter_mut().find(|t| t.source == source)
        {
            if answered {
                task.failures = 0;
                task.retry = 0;
            } else {
                task.failures = task.failures.saturating_add(1);
                if task.failures >= 5 {
                    task.retry = at + 300000;
                }
            }
        }
        let n = if source == Top { top.len() } else { rows.len() };
        let cost = self.costs.entry(source).or_default();
        cost.record(elapsed, at, n);
        cost.cycles += cycles;
        cost.total += elapsed;
        if answered {
            cost.success = at;
        }
        if !answered && !note.is_empty() {
            self.monitor.failures.insert(source, note.clone());
        } else {
            self.monitor.failures.remove(&source);
        }
        cost.note = note;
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
        let resumed = std::mem::take(&mut self.resume);
        let woke = self.prior != 0
            && (gap > self.tick.max(30000) * 2 + 30000 || resumed && gap > 2 * self.period);
        if woke {
            self.monitor.sleep(gap, at);
            self.resumed = at;
            self.top.clear();
            for task in &mut self.tasks {
                task.due = 0;
                task.retry = 0;
            }
        }
        self.period = period;
        self.prior = at;
        self.ticks += 1;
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
            let before = cycles();
            let rows = match source {
                Core => hardware::core(&mut self.cpu, at),
                Gpu => self.gpu.poll(at),
                Io => self.io.traffic(&mut self.net),
                _ => unreachable!(),
            };
            if source == Io {
                self.monitor.no_link.clone_from(&self.io.no_link);
            }
            self.accept(ResultSet {
                cycles: cycles().saturating_sub(before),
                blocked: false,
                answered: rows.iter().any(|r| r.value.is_some()),
                note: if source == Gpu && rows.is_empty() {
                    "Нет карт NVIDIA или не удалось прочитать NVML".into()
                } else {
                    String::new()
                },
                source,
                rows,
                at,
                started: at,
                measured: stamp(),
                top: vec![],
                elapsed: ms(begin),
            });
        }
        self.dispatch(at, force);
        if self.ticks == 1 {
            self.monitor.required(&mut self.cfg, at);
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
        if self.ticks.is_multiple_of(15) || self.monitor.ensured.is_some() {
            let _ = self.flush();
        }
        self.duration = ms(start);
        self.total += self.duration;
    }
    pub fn flush(&mut self) -> std::io::Result<()> {
        if self.dry || self.measure || !self.cfg.dirty {
            return Ok(());
        }
        self.reload(false);
        self.cfg.save(false).inspect_err(|e| {
            self.note = format!("Не удалось сохранить TrayMon.json · {e}");
        })
    }
    fn dispatch(&mut self, at: u64, force: bool) {
        let volumes = self.monitor.slots.iter().filter(|s| s.kind == Kind::Volume);
        let busy_volumes = volumes.clone().any(|s| s.enabled(&self.cfg))
            && volumes.filter_map(|s| s.value()).sum::<f64>() > 0.5;
        let mut completed = vec![];
        for task in &mut self.tasks {
            if task.busy || (!task.refresh && (at < task.retry || !force && at < task.due)) {
                continue;
            }
            if task.source == Top && !self.dry && !busy_volumes {
                continue;
            }
            let refresh = std::mem::take(&mut task.refresh);
            task.attempted = at;
            task.due = at + task.source.period();
            match &mut task.reader {
                Reader::Here(b) => completed.push(b.read(refresh, self.period)),
                Reader::Worker(tx) => {
                    task.busy = tx.try_send((refresh, self.period)).is_ok();
                    if !task.busy {
                        self.errors += 1;
                    }
                }
            }
        }
        for r in completed {
            self.accept(r);
        }
    }
    pub fn tip(&self, s: &crate::model::Slot) -> String {
        let mut text = s.tip(&self.cfg, now());
        if s.kind == Kind::Volume && !self.top.is_empty() {
            text.push_str(&format!(
                "\nВвод-вывод процессов (диск + сеть)\n{}",
                self.top
                    .iter()
                    .map(|(name, v)| format!("{name} {v:.1}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if s.kind == Kind::Cpu
            && let Some(t) = self.monitor.slot("cpu.temp").and_then(|s| s.value())
        {
            let end = text.find("\n5 мин").unwrap_or(text.len());
            text.insert_str(end, &format!(" · температура {} °C", t.round()));
        }
        text
    }
    fn driver(&self) -> &'static str {
        if !self.driver_enabled {
            "выключен в настройках"
        } else if !folder().join("TrayMonR.Provider.dll").is_file() {
            "модуль не установлен"
        } else if self.driver_blocked {
            "заблокирован"
        } else if self.costs.get(&Slow).is_some_and(|c| c.answers == 0) {
            "нет ответа от модуля"
        } else if !crate::elevated() {
            "недостаточно прав"
        } else if !self.costs.contains_key(&Slow) {
            "ожидание опроса"
        } else {
            "загружен"
        }
    }
    fn timing(&self) -> String {
        let ticks = self.ticks.max(1) as f64;
        let background = self
            .tasks
            .iter()
            .filter_map(|t| self.costs.get(&t.source))
            .map(|c| c.total)
            .sum::<f64>();
        let mut text = format!(
            "Тиков {} · интервал {} мс (базовый {} мс) · ошибок {}\nДлительность тика {:.2} мс в среднем · последний {:.2} мс\nДлительность фоновых опросов {:.2} мс на тик, включая ожидание\n",
            self.ticks,
            self.period,
            self.tick,
            self.errors,
            self.total / ticks,
            self.duration,
            background / ticks
        );
        let mut parts: Vec<_> = SOURCES
            .iter()
            .filter_map(|src| self.costs.get(src).map(|c| (src.title(), c.cycles)))
            .collect();
        parts.push(("Отрисовка и трей", self.shell.2));
        let total = parts.iter().map(|p| p.1).sum::<u64>();
        if total > 0 {
            text.push_str(
                "Доля учтённых циклов приложения без Explorer, модуля и внешних программ\n",
            );
            parts.sort_by_key(|x| std::cmp::Reverse(x.1));
            for (name, n) in parts.into_iter().filter(|x| x.1 > 0) {
                text.push_str(&format!(
                    "  {name} · {:.1}%\n",
                    100. * n as f64 / total as f64
                ));
            }
        }
        text
    }
    fn settings_state(&self) -> &'static str {
        if self.cfg.error {
            "read error"
        } else if !self.cfg.notes.is_empty() {
            "corrected"
        } else if self.cfg.first {
            "defaults"
        } else {
            "loaded"
        }
    }
    fn legacy_ids(&self) -> impl Iterator<Item = &str> {
        self.cfg.doc["Icons"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .map(String::as_str)
            .filter(|id| {
                Kind::split(id)
                    .is_some_and(|(k, key)| matches!(k, Kind::Disk | Kind::Raid) && k.legacy(key))
                    && self.monitor.slot(id).is_none()
            })
    }
    pub fn diagnostics(&self) -> String {
        let mut s = format!(
            "TrayMonR {} · {}\nПапка установки · {}\nСчётчик CPU · {}\nДрайвер датчиков · {}\nНастройки · {} · {}\n{} {}\n",
            env!("CARGO_PKG_VERSION"),
            if crate::elevated() {
                "администратор"
            } else {
                "обычный пользователь"
            },
            folder().display(),
            self.counter,
            self.driver(),
            folder().join("TrayMon.json").display(),
            if self.cfg.error {
                "ошибка чтения"
            } else if self.cfg.first {
                "умолчания"
            } else {
                "прочитаны"
            },
            self.note,
            self.event_error
        );
        for note in &self.cfg.notes {
            s.push_str(&format!("  {note}\n"));
        }
        for id in self.legacy_ids() {
            s.push_str(&format!("{id} · старый ключ не применён, проверьте серийный номер и скопируйте локальный ключ из меню\n"));
            let prefix = format!("{}@", id.to_lowercase());
            for candidate in self
                .monitor
                .slots
                .iter()
                .filter(|s| s.live() && s.id.to_lowercase().starts_with(&prefix))
            {
                s.push_str(&format!("  Возможный владелец · {}\n", candidate.id));
            }
        }
        if folder().join("TrayMonR.Provider.dll").is_file() {
            let info = crate::provider::action("inspect");
            s.push_str(&format!(
                "Автозапуск · {}\nВладелец папки · {}\nПроверка установки · {}\n",
                crate::provider::task_description(&info["task"]),
                name(&info["owner"]).unwrap_or("неизвестен"),
                name(&info["reason"]).or(name(&info["error"])).unwrap_or(
                    if info["refused"] == false {
                        "защищена"
                    } else {
                        "нет подтверждения"
                    }
                )
            ));
            for (owner, files) in info["owners"].as_object().into_iter().flatten() {
                s.push_str(&format!("  Владелец файлов · {owner} · {files}\n"));
            }
        }
        s.push_str(&crate::log::diagnostics(self));
        s.push_str(&self.timing());
        let time = now();
        for src in SOURCES {
            let task = self.tasks.iter().find(|t| t.source == src);
            let cost = self.costs.get(&src);
            let age = |v: u64| {
                if v == 0 {
                    "ни разу".into()
                } else {
                    format!("{} с назад", time.saturating_sub(v) / 1000)
                }
            };
            let at = cost.map_or(0, |c| c.at);
            let success = cost.map_or(0, |c| c.success);
            let due = task.map_or(at + src.period(), |t| t.due.max(t.retry));
            let next = if task.is_some_and(|t| t.busy) {
                "идёт опрос".into()
            } else if due <= time {
                "на следующем тике".into()
            } else {
                format!("через {} с", (due - time).div_ceil(1000))
            };
            s.push_str(&format!(
                "\n{} · ответ {}{} · попытка {} · {}\n",
                src.title(),
                age(success),
                if success > 0 && time.saturating_sub(success) > src.max_age(self.period) {
                    " (устарел)"
                } else {
                    ""
                },
                age(task.map_or(at, |t| t.attempted)),
                next
            ));
            if let Some(c) = cost {
                s.push_str(&format!(
                    "  {:.2} мс · показаний {} · {}\n",
                    c.last, c.answers, c.note
                ));
            }
        }
        for kind in crate::model::KINDS
            .into_iter()
            .filter(|k| k.pool().len() > 1)
        {
            let rows = self.monitor.slots.iter().filter(|s| s.kind == kind);
            let used = rows.clone().filter(|s| s.suffix.is_some()).count();
            let missing = rows.count() - used;
            s.push_str(&format!(
                "{} · занято {}/{} · без значка {missing}\n",
                kind.label(),
                used,
                kind.pool().len()
            ));
        }
        s.replace("\r\n", "\n").replace('\n', "\r\n")
    }
}

// Public reports use only structural data. Keep local names, paths, errors and
// arbitrary provider text out of every CLI mode, including tick differences.
pub struct Redactor;
impl Redactor {
    pub const FOLDER_ERROR: &str = "Не удалось определить папку TrayMonR. Запуск отменён.\n";

    fn public_name(s: &crate::model::Slot) -> String {
        format!(
            "{} {} {}",
            s.suffix
                .map(|n| format!("{n:02x}"))
                .unwrap_or_else(|| "--".into()),
            s.kind.label(),
            s.number
        )
    }
    fn values(e: &Engine, icons: bool) -> String {
        let mut text = String::new();
        let at = now();
        for kind in crate::model::KINDS {
            for s in e.monitor.slots.iter().filter(|s| s.kind == kind) {
                let v = s
                    .value()
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| "—".into());
                let visibility = if !icons {
                    ""
                } else if s.enabled(&e.cfg) {
                    "on  "
                } else {
                    "off "
                };
                text.push_str(&format!(
                    "{visibility}{} · {v} {} · {}",
                    Self::public_name(s),
                    s.unit(),
                    s.status()
                ));
                if s.waiting {
                    text.push_str(" · ожидание после сна");
                } else if !s.live() {
                    text.push_str(" · ");
                    text.push_str(if matches!(kind, Kind::CpuTemp | Kind::Fan) {
                        e.driver()
                    } else if at.saturating_sub(s.seen) > kind.source().max_age(e.period) {
                        "снимок устарел"
                    } else {
                        "источник не ответил"
                    });
                }
                if !s.measured.is_empty() && kind.source().period() != 0 {
                    text.push_str(&format!(" · снимку {} с", at.saturating_sub(s.seen) / 1000));
                }
                if !icons && s.live() {
                    for (field, n) in &s.data.facts {
                        text.push_str(&format!(" · {field} {n:.2}"));
                    }
                    if let Some((w, c)) = s.data.limits {
                        text.push_str(&format!(" · порог {w}/{c} °C"));
                    }
                }
                text.push('\n');
            }
        }
        text
    }
    fn header(e: &Engine) -> String {
        let n = e
            .monitor
            .slots
            .iter()
            .filter(|s| s.kind == Kind::Gpu && s.live())
            .count();
        let ups = e.costs.get(&Ups).is_some_and(|c| c.answers != 0);
        format!(
            "TrayMonR {} · {}\nСнимок {}\ncounter in use: {}\nsettings file: {} · замечаний {} · старых ключей дисков {}\nsensor driver: {}\nGPU: {n} · ИБП {} · smartctl {}\n",
            env!("CARGO_PKG_VERSION"),
            if crate::elevated() {
                "elevated"
            } else {
                "unelevated"
            },
            stamp(),
            e.counter,
            e.settings_state(),
            e.cfg.notes.len(),
            e.legacy_ids().count(),
            e.driver(),
            if ups {
                "отвечает"
            } else {
                "нет ответа"
            },
            if e.smartctl {
                "найден"
            } else {
                "недоступен"
            }
        )
    }
    pub fn report(e: &Engine, icons: bool) -> String {
        let mut text = Self::header(e);
        text.push_str(&e.timing());
        text.push_str(&format!(
            "Отрисовок {} · вызовов в трей {}\n",
            e.shell.0, e.shell.1
        ));
        text.push_str(&Self::values(e, icons));
        text.push_str("Переходы тревог\n");
        for t in &e.monitor.history {
            text.push_str(&format!(
                "  {} с назад · {} {} · {} → {} · обязательный {}\n",
                now().saturating_sub(t.when) / 1000,
                t.kind.label(),
                t.number,
                t.before.label(),
                t.after.label(),
                if t.required { "да" } else { "нет" }
            ));
        }
        text
    }
    fn changes(
        e: &Engine,
        prior: &mut HashMap<(Kind, usize), (String, crate::model::Alarm)>,
    ) -> String {
        let mut text = String::new();
        for s in &e.monitor.slots {
            let next = (s.text(), s.level);
            if let Some(old) = prior.insert((s.kind, s.number), next.clone())
                && old != next
            {
                text.push_str(&format!(
                    "  tick {}: {} {}/{} → {}/{}\n",
                    e.ticks,
                    Self::public_name(s),
                    old.0,
                    old.1.label(),
                    next.0,
                    next.1.label()
                ));
            }
        }
        text
    }
    fn console(e: &Engine, icons: bool, changes: &str) -> String {
        let mut text = Self::header(e);
        if folder().join("TrayMonR.Provider.dll").is_file() {
            let info = crate::provider::action("inspect");
            let status = if !info["error"].is_null() {
                "unknown"
            } else {
                match info["refused"].as_bool() {
                    Some(false) => "protected",
                    Some(true) => "unsafe for autostart",
                    None => "unknown",
                }
            };
            text.push_str(&format!("install folder: {status}\n"));
        }
        text.push_str(&Self::values(e, false));
        for (index, (_, rate)) in e.top.iter().enumerate() {
            text.push_str(&format!(
                "top io · процесс {} · {rate:.2} МБ/с\n",
                index + 1
            ));
        }
        text.push_str("cost, ms (cold / warm):\n");
        for src in SOURCES {
            if let Some(c) = e.costs.get(&src) {
                text.push_str(&format!(
                    "  {:20} {:7.2} / {:7.2} · {}\n",
                    src.title(),
                    c.cold,
                    c.warm,
                    c.answers
                ));
            }
        }
        if icons {
            text.push_str(changes);
            text.push_str(&format!(
                "icons: {} shown of {} known   ticks: {}   errors: {}\n",
                e.monitor.slots.iter().filter(|s| s.enabled(&e.cfg)).count(),
                e.monitor.slots.len(),
                e.ticks,
                e.errors
            ));
            text.push_str(&Self::values(e, true));
            text.push_str(&format!("shell not touched in dry run · renders 0 · shell calls 0\ntick {:.2} ms (includes background reads)\n",e.duration));
        }
        text
    }
}

pub fn once(icons: bool, ticks: u64, report: bool) -> i32 {
    let mut e = Engine::new(true, false);
    if report {
        e.run_tick(e.tick, true, &[]);
        crate::output(&Redactor::report(&e, true));
        return i32::from(e.errors != 0);
    }
    e.run_tick(e.tick, true, &[]);
    thread::sleep(Duration::from_millis(150));
    e.ticks = 0;
    let mut prior = HashMap::new();
    let mut changes = String::new();
    for i in 0..if icons { ticks } else { 1 } {
        if i > 0 {
            thread::sleep(Duration::from_millis(e.tick));
        }
        e.run_tick(e.tick, i == 0, &[]);
        if icons {
            changes.push_str(&Redactor::changes(&e, &mut prior));
        }
    }
    crate::output(&Redactor::console(&e, icons, &changes));
    i32::from(e.errors != 0)
}
