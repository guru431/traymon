use crate::{
    engine::Engine,
    folder,
    log::{self, Logger},
    menu::{self, Action},
    model::{Alarm, Event},
    now, output,
    panel::{CLASS, Panel, View},
    provider, stamp, system_path,
    tray::{self, Tray},
    wide,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    process::Command,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*, Threading::*},
    UI::{
        HiDpi::*,
        Shell::{NIN_POPUPOPEN, NIN_SELECT},
        WindowsAndMessaging::*,
    },
};
const QUEUE: u32 = WM_APP + 20;
const SHELL: u32 = WM_APP + 21;
const SESSION: u32 = WM_APP + 22;
const DISPLAY: u32 = WM_APP + 23;
pub const COMMAND: u32 = WM_APP + 24;
const END: u32 = WM_APP + 25;
const LAYOUT: u32 = WM_APP + 26;
static TASKBAR: AtomicU32 = AtomicU32::new(u32::MAX);
// GetMessage can receive synchronous session shutdown messages before it returns.
// Park ownership only while waiting, so callbacks never alias an active &mut App.
thread_local! {static WAITING:std::cell::Cell<Option<Box<App>>>=const{std::cell::Cell::new(None)};}

// Windows may call this procedure synchronously during a shell or menu call.
// Queue application actions so no callback can re-enter a mutable App.
pub(crate) unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if matches!(
        msg,
        WM_ERASEBKGND
            | WM_CTLCOLORSTATIC
            | WM_CTLCOLOREDIT
            | WM_CTLCOLORLISTBOX
            | WM_CTLCOLORBTN
            | WM_DRAWITEM
            | WM_MEASUREITEM
    ) && let Some(result) = crate::theme::paint(hwnd, msg, w, l)
    {
        return result;
    }
    let route = match msg {
        WM_SIZE if w != SIZE_MINIMIZED as usize => LAYOUT,
        WM_DPICHANGED if l != 0 => {
            // The suggested rectangle belongs to this synchronous message only.
            unsafe {
                let r = *(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                PostMessageW(hwnd, LAYOUT, 0, 0);
                PostMessageW(hwnd, DISPLAY, 0, 0);
            }
            return 0;
        }
        tray::CALLBACK => QUEUE,
        WM_WTSSESSION_CHANGE => SESSION,
        WM_DPICHANGED | WM_SETTINGCHANGE | WM_DISPLAYCHANGE => DISPLAY,
        WM_COMMAND => COMMAND,
        WM_CLOSE => END,
        WM_QUERYENDSESSION | WM_ENDSESSION => {
            if let Some(mut app) = WAITING.with(|slot| slot.take()) {
                if app.hwnd == hwnd && !app.uninstalling {
                    if msg == WM_QUERYENDSESSION {
                        app.e.flush();
                        app.tray.clear();
                    } else if w != 0 {
                        app.stop();
                    } else {
                        unsafe {
                            PostMessageW(hwnd, DISPLAY, 0, 0);
                        }
                    }
                }
                WAITING.with(|slot| slot.set(Some(app)));
            }
            if msg == WM_QUERYENDSESSION {
                return 1;
            }
            if w != 0 {
                unsafe {
                    PostQuitMessage(0);
                }
            }
            return 0;
        }
        n if n == TASKBAR.load(Ordering::Relaxed) => SHELL,
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    };
    unsafe {
        PostMessageW(hwnd, route, w, l);
    }
    0
}

struct App {
    hwnd: HWND,
    e: Engine,
    tray: Tray,
    panel: Option<Panel>,
    visibility: Option<Panel>,
    uninstalling: bool,
    stopped: bool,
    pending: VecDeque<Event>,
    log: Logger,
    measure: bool,
    locked: bool,
    disconnected: bool,
    period: u64,
    limit: Option<u64>,
    summary: HANDLE,
    provider: bool,
    start: u64,
}
impl App {
    fn idle(&self) -> bool {
        self.locked || self.disconnected
    }
    fn timer(&mut self) {
        self.period = if self.idle() { 30000 } else { self.e.tick };
        unsafe {
            SetTimer(self.hwnd, 1, self.period as u32, None);
        }
    }
    fn show(&mut self, view: View) {
        if matches!(view, View::Visibility) {
            self.visibility = Panel::open(view, &self.e, &self.tray);
            return;
        }
        self.panel = Panel::open(view, &self.e, &self.tray);
    }
    fn update(&mut self) {
        if !self.idle() {
            self.tray.update(&self.e);
            self.e.shell = (self.tray.renders, self.tray.calls, self.tray.cycles);
        }
        if let Some(panel) = &self.panel {
            panel.update_theme(&self.e);
        }
        if let Some(panel) = &mut self.visibility {
            panel.update_theme(&self.e);
            panel.populate(&self.e);
        }
        if let Some(label) = self.e.monitor.ensured.take()
            && !self.measure
        {
            menu::info(
                self.hwnd,
                &format!("В файле отключены все значки. Для доступа к меню включён «{label}»."),
            );
        }
    }
    fn redraw(&mut self) {
        self.e.monitor.finish(
            now(),
            self.period,
            &stamp(),
            &mut self.e.cfg,
            &self.tray.carriers(),
        );
        self.update();
        self.notifications();
    }
    fn notifications(&mut self) {
        if self.measure {
            return;
        }
        let away = self.idle();
        for event in self.e.monitor.events.drain(..) {
            self.e.event_error = log::event(&event);
            if !away && self.pending.len() < 50 {
                self.pending.push_back(event);
            }
        }
        if !away {
            while let Some(event) = self.pending.front() {
                if !self.tray.notify(event) {
                    break;
                }
                self.pending.pop_front();
            }
        }
    }
    fn tick(&mut self, force: bool) {
        self.e.run_tick(self.period, force, &self.tray.carriers());
        self.update();
        if !self.measure {
            if self.e.ticks == 1 {
                self.e.event_error = log::event(&Event {
                    tag: "start",
                    level: Alarm::Normal,
                    text: format!(
                        "TrayMonR {} запущен, включено значков {}",
                        env!("CARGO_PKG_VERSION"),
                        self.e
                            .monitor
                            .slots
                            .iter()
                            .filter(|s| s.enabled(&self.e.cfg))
                            .count()
                    ),
                });
            }
            if self.e.ticks == 2 && self.e.cfg.first && !self.e.cfg.error && !self.idle() {
                self.pending.push_back(Event{tag:"welcome",level:Alarm::Normal,text:"TrayMonR работает. Щёлкните правой кнопкой по значку, чтобы настроить показатели, цвета и автозапуск.".into()});
            }
            self.log.poll(&mut self.e);
            let away = self.idle();
            let m = &mut self.e.monitor;
            if !away && m.missed + m.lost > 0 {
                let red = m
                    .slots
                    .iter()
                    .filter(|s| s.level == Alarm::Critical && s.id != "worst")
                    .count();
                self.pending.push_back(Event {
                    tag:"summary",
                    text: format!(
                        "Пока вас не было. Переходов в красное · {}. Пропадали обязательные источники · {}. Сейчас красных · {red}.",
                        m.missed,m.lost
                    ),
                    level: Alarm::Warning,
                });
                m.missed = 0;
                m.lost = 0;
            }
            self.notifications();
            if self.e.ticks == 2 && self.e.cfg.error {
                menu::info(
                    self.hwnd,
                    if self.e.cfg.moved_bad {
                        "Не удалось прочитать TrayMon.json. Файл сохранён как TrayMon.json.bad. Используются исходные настройки."
                    } else {
                        "Не удалось прочитать TrayMon.json. Используются исходные настройки. Файл сохранён без изменений."
                    },
                );
            }
        } else {
            self.e.monitor.events.clear();
            if self.limit.is_some_and(|max| self.e.ticks >= max) {
                output(&format!(
                    "ticks {} · accepted {} · renders {} · shell calls {} · errors {} · elapsed {} ms\n",
                    self.e.ticks,
                    self.tray.carriers().len(),
                    self.tray.renders,
                    self.tray.calls,
                    self.e.errors + self.tray.errors,
                    now() - self.start
                ));
                unsafe {
                    PostQuitMessage(i32::from(
                        self.tray.carriers().is_empty() || self.e.errors + self.tray.errors > 0,
                    ));
                }
            }
        }
    }

    fn session(&mut self, code: u32) {
        let before = self.idle();
        match code {
            WTS_SESSION_LOCK => self.locked = true,
            WTS_SESSION_UNLOCK => self.locked = false,
            WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => self.disconnected = true,
            WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => self.disconnected = false,
            _ => return,
        }
        if before != self.idle() {
            self.e.monitor.idle = self.idle();
            self.timer();
            if !self.idle() {
                self.tray.invalidate(false);
                self.tick(true);
            }
        }
    }

    fn change(&mut self, id: &str, values: &[(&str, Value)]) {
        if self.e.cfg.commit(id, values, true).is_err() {
            menu::info(
                self.hwnd,
                "Не удалось сохранить TrayMon.json. Изменения действуют в памяти.",
            );
        }
        self.e.reload(true);
        self.redraw();
    }
    fn install(&mut self, request: Value) {
        let answer = provider::Provider::default().ask(request);
        menu::info(
            self.hwnd,
            answer.as_str().unwrap_or(
                "Не удалось выполнить действие. Проверьте модуль TrayMonR.Provider и права.",
            ),
        );
    }
    fn autostart(&mut self) {
        let task = provider::action("task");
        let request = match task["state"].as_str() {
            Some("Ours") => json!({"action":"disable"}),
            Some("Foreign") => {
                let Some(command) = task["command"].as_str() else {
                    menu::info(self.hwnd, "Не удалось проверить действие чужой задачи.");
                    return;
                };
                if !menu::confirm(
                    self.hwnd,
                    &format!(
                        "Задача автозапуска принадлежит другой установке или учётной записи.\n{command}\n\nПерезаписать её?"
                    ),
                ) {
                    return;
                }
                json!({"action":"enable","replace":command})
            }
            Some("Disabled" | "None" | "Broken") => json!({"action":"enable"}),
            _ => {
                menu::info(self.hwnd, &provider::task_description(&task));
                return;
            }
        };
        self.install(request);
    }
    fn uninstall(&mut self, settings: bool) {
        if self.measure || !self.provider {
            return;
        }
        self.uninstalling = true;
        unsafe {
            KillTimer(self.hwnd, 1);
        }
        self.panel = None;
        self.visibility = None;
        self.tray = Tray::new(self.hwnd, false);
        let response =
            provider::Provider::default().ask(json!({"action":"uninstall","settings":settings}));
        let message = response
            .as_str()
            .unwrap_or("Не удалось подтвердить удаление. Проверьте модуль TrayMonR.Provider.");
        menu::info(
            self.hwnd,
            &format!(
                "{message}\n\nНастройки · {}\nЖурналы сохранены · {}\nСкопируйте нужные данные перед удалением папки программы.",
                folder().join("TrayMon.json").display(),
                log::log_path(&self.e).display()
            ),
        );
        unsafe {
            PostQuitMessage(0);
        }
    }
    fn act(&mut self, action: Action) {
        use Action::*;
        if self.measure
            && !matches!(
                action,
                Summary | Diagnostics | Refresh | About | Exit | Visibility | CopyKey(_)
            )
        {
            menu::info(
                self.hwnd,
                "В режиме замера настройки доступны только для чтения.",
            );
            return;
        }
        match action {
            Summary => self.show(View::Summary),
            Visibility => self.show(View::Visibility),
            Appearance(id) => self.show(View::Appearance(id)),
            CopyKey(id) => menu::info(
                self.hwnd,
                if menu::copy_text(self.hwnd, &id) {
                    "Локальный ключ скопирован."
                } else {
                    "Буфер обмена недоступен."
                },
            ),
            Diagnostics => self.show(View::Diagnostics),
            About => menu::about(&self.e),
            Exit => unsafe {
                PostQuitMessage(0);
            },
            Refresh => {
                self.e.refresh();
                menu::info(
                    self.hwnd,
                    "Запрошен опрос фоновых датчиков. Показания появятся на ближайшем тике после ответа.",
                );
            }
            Toggle(id) => {
                self.e.reload(false);
                let Some(slot) = self.e.monitor.slot(&id) else {
                    return;
                };
                let carriers = self.tray.carriers();
                if slot.suffix.is_none() {
                    menu::info(self.hwnd, "Все значки этого семейства уже заняты.");
                } else if slot.enabled(&self.e.cfg)
                    && !carriers.iter().any(|&i| Some(i) != slot.suffix)
                {
                    menu::info(
                        self.hwnd,
                        "Последний значок несёт меню. Сначала включите другой значок.",
                    );
                } else {
                    self.change(&id, &[("Enabled", json!(!slot.enabled(&self.e.cfg)))]);
                }
            }
            Set(id, field, value) => {
                if field == "Alerts"
                    && value == false
                    && !menu::confirm(
                        self.hwnd,
                        "Отключить цвет и уведомления по порогам? Оповещения об обязательных данных и смене состояния ИБП сохранятся.",
                    )
                {
                    return;
                }
                if field == "Stall" {
                    let alerts = if value == "off" {
                        json!(false)
                    } else {
                        Value::Null
                    };
                    self.change(
                        &id,
                        &[
                            (field, if value == "alarm" { Value::Null } else { value }),
                            ("Alerts", alerts),
                        ],
                    );
                } else {
                    self.change(&id, &[(field, value)])
                }
            }
            Reset(id, limits) => {
                let (a, b) = if limits {
                    ("Warn", "Crit")
                } else {
                    ("Ink", "Color")
                };
                self.change(&id, &[(a, Value::Null), (b, Value::Null)]);
            }
            Color(id) => {
                if let Some(s) = self.e.monitor.slot(&id)
                    && let Some(c) = menu::choose(self.hwnd, tray::color(s, &self.e.cfg))
                {
                    self.change(&id, &[("Color", json!(format!("#{c:06X}")))]);
                }
            }
            Edit(id, mode) => self.show(View::Change(id, mode)),
            Reload => {
                self.e.reload(true);
                self.redraw();
                if !self.e.note.is_empty() {
                    menu::info(self.hwnd, &self.e.note);
                } else {
                    menu::info(
                        self.hwnd,
                        &format!(
                            "Настройки перечитаны. Интервал, адрес ИБП, фильтры сети и параметры датчиков применяются после перезапуска.\n{}",
                            self.e.cfg.notes.join("\n")
                        ),
                    );
                }
            }
            Open => {
                let path = folder().join("TrayMon.json");
                if !path.exists() && self.e.cfg.save(true).is_err() {
                    menu::info(self.hwnd, "Не удалось создать TrayMon.json.");
                    return;
                }
                if system_path("notepad.exe")
                    .and_then(|p| Command::new(p).arg(path).spawn().ok())
                    .is_none()
                {
                    menu::info(self.hwnd, "Не удалось запустить Блокнот.");
                }
            }
            Autostart => self.autostart(),
            Shortcut => self.install(json!({"action":"shortcut"})),
            Uninstall => self.show(View::Uninstall),
        }
    }
    fn callback(&mut self, w: usize, l: isize) {
        let v4 = (l as u32 >> 16) != 0;
        let id = if v4 { (l >> 16) as u8 } else { w as u8 };
        let msg = (l as u32) & 0xffff;
        if msg == WM_MOUSEMOVE || msg == NIN_POPUPOPEN {
            self.tray.hover(id);
        } else if msg == NIN_SELECT || msg == NIN_SELECT + 1 || (!v4 && msg == WM_LBUTTONUP) {
            self.show(if id == 10 {
                View::Ranked
            } else {
                View::Summary
            });
        } else if msg == WM_CONTEXTMENU || (!v4 && msg == WM_RBUTTONUP) {
            let at = self.tray.anchor(id);
            let task = if self.provider {
                provider::action("task")
            } else {
                Value::Null
            };
            let action = menu::popup(self.hwnd, at, id, &self.e, self.provider, &task);
            self.tray.focus(id);
            if let Some(action) = action {
                self.act(action);
            }
        }
    }
    fn stop(&mut self) {
        if self.measure || self.stopped {
            return;
        }
        self.stopped = true;
        log::event(&Event {
            tag: "stop",
            text: "TrayMonR остановлен".into(),
            level: Alarm::Normal,
        });
    }
    fn messages(mut self: Box<Self>) -> (Box<Self>, i32) {
        self.timer();
        self.tick(true);
        if !self.measure {
            let first_run = folder().join("ChooseSensorsOnFirstRun");
            if first_run.is_file() {
                self.show(View::Visibility);
                if self.visibility.is_some() {
                    let _ = std::fs::remove_file(first_run);
                }
            }
        }
        let mut msg = MSG::default();
        loop {
            // A second instance can ask for the summary even on a 60-second tick.
            let summary = self.summary;
            WAITING.with(|slot| slot.set(Some(self)));
            let ready = if summary.is_null() {
                WAIT_OBJECT_0 + 1
            } else {
                unsafe {
                    MsgWaitForMultipleObjectsEx(
                        1,
                        &summary,
                        INFINITE,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    )
                }
            };
            let r = if ready == WAIT_OBJECT_0 + 1 {
                unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) }
            } else {
                -1
            };
            self = WAITING.with(|slot| slot.take().unwrap());
            if ready == WAIT_OBJECT_0 {
                self.show(View::Summary);
                continue;
            }
            if r <= 0 {
                return (self, if r == 0 { msg.wParam as i32 } else { 1 });
            }
            let w = msg.wParam;
            let l = msg.lParam;
            let m = msg.message;
            if m == LAYOUT {
                for p in [&mut self.panel, &mut self.visibility]
                    .into_iter()
                    .flatten()
                {
                    if msg.hwnd == p.window {
                        p.layout();
                    }
                }
                continue;
            }
            if msg.hwnd == self.hwnd {
                match m {
                    WM_TIMER => {
                        self.tick(false);
                        continue;
                    }
                    QUEUE => {
                        self.callback(w, l);
                        continue;
                    }
                    SESSION => {
                        self.session(w as u32);
                        continue;
                    }
                    SHELL | DISPLAY => {
                        self.tray.invalidate(m == SHELL);
                        self.redraw();
                        continue;
                    }
                    END => return (self, 0),
                    _ => {}
                }
            }
            if let Some(p) = &mut self.visibility {
                if msg.hwnd == p.window
                    && (m == END || m == COMMAND && w & 0xffff == IDCANCEL as usize)
                {
                    self.visibility = None;
                    continue;
                }
                if let Some(action) = p.visibility_input(&msg, &self.e) {
                    if let Some(action) = action {
                        self.act(action);
                    }
                    continue;
                }
                if unsafe { IsDialogMessageW(p.window, &msg) } != 0 {
                    continue;
                }
            }
            if let Some(panel) = &mut self.panel {
                let key = m == WM_KEYDOWN
                    && (msg.hwnd == panel.window
                        || unsafe { IsChild(panel.window, msg.hwnd) } != 0);
                if key && w == 13 && matches!(panel.view, View::Uninstall) {
                    self.panel = None;
                    continue;
                }
                if msg.hwnd == panel.window && m == END {
                    self.panel = None;
                    continue;
                }
                if msg.hwnd == panel.window && m == COMMAND {
                    if w & 0xffff == crate::panel::TEST && matches!(panel.view, View::Diagnostics) {
                        let ok = !self.measure
                            && self.tray.notify(&Event {
                                tag: "test",
                                level: Alarm::Normal,
                                text: "Проверка уведомлений TrayMonR. Это тестовое сообщение."
                                    .into(),
                            });
                        menu::info(
                            panel.window,
                            if ok {
                                "Уведомление передано Windows. Проверьте настройки показа уведомлений."
                            } else {
                                "Не удалось отправить уведомление. Проверьте значки и режим замера."
                            },
                        );
                        continue;
                    }
                    if w == crate::panel::REMOVE && matches!(panel.view, View::Uninstall) {
                        let settings = panel.send(crate::panel::SETTINGS, BM_GETCHECK, 0, 0) == 1;
                        self.uninstall(settings);
                        continue;
                    }
                    if matches!(w & 0xffff, 20 | 21) && w >> 16 != CBN_SELCHANGE as usize {
                        continue;
                    }
                    if panel.command(w & 0xffff, &mut self.e, &self.tray) {
                        self.panel = None;
                        self.redraw();
                    }
                    continue;
                }
                if key && w == 0x74 {
                    panel.refresh(&self.e, &self.tray);
                    continue;
                }
                if key && (w == 13 || w == 27) {
                    let code = if w == 27 {
                        IDCANCEL
                    } else {
                        unsafe { GetDlgCtrlID(msg.hwnd) }
                    };
                    let code = if code == crate::panel::TEXT || code == 101 {
                        if matches!(panel.view, View::Change(..)) {
                            IDOK
                        } else {
                            IDCANCEL
                        }
                    } else {
                        code
                    };
                    unsafe {
                        PostMessageW(panel.window, COMMAND, code as usize, 0);
                    }
                    continue;
                }
                if unsafe { IsDialogMessageW(panel.window, &msg) } != 0 {
                    continue;
                }
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

pub fn run(measure: bool, limit: Option<u64>) -> i32 {
    let start = now();
    let mut lock = null_mut();
    let mut summary = null_mut();
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if !measure {
            lock = CreateMutexW(null(), 1, wide(r"Local\TrayMon.SingleInstance").as_ptr());
            let second = GetLastError() == ERROR_ALREADY_EXISTS;
            if lock.is_null() {
                menu::info(
                    null_mut(),
                    "Не удалось проверить, запущена ли другая копия монитора.",
                );
                return 2;
            }
            summary = CreateEventW(null(), 0, 0, wide(r"Local\TrayMon.OpenSummary").as_ptr());
            if second {
                if menu::confirm(
                    null_mut(),
                    "Монитор уже работает. Открыть сводку в работающей программе?",
                ) && !summary.is_null()
                {
                    SetEvent(summary);
                }
                CloseHandle(lock);
                if !summary.is_null() {
                    CloseHandle(summary);
                }
                return 2;
            }
        }
        let class = wide(CLASS);
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hIcon: LoadIconW(instance, 1usize as _),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return 1;
        }
        TASKBAR.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::Relaxed,
        );
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("TrayMonR").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return 1;
        }
        WTSRegisterSessionNotification(hwnd, 0);
        let provider = folder().join("TrayMonR.Provider.dll").is_file() && !measure;
        let e = Engine::new(false, measure);
        let app = App {
            hwnd,
            e,
            tray: Tray::new(hwnd, measure),
            panel: None,
            visibility: None,
            uninstalling: false,
            stopped: false,
            pending: VecDeque::new(),
            log: Logger::new(),
            measure,
            locked: false,
            disconnected: false,
            period: 0,
            limit,
            summary,
            provider,
            start,
        };
        let (mut app, code) = Box::new(app).messages();
        KillTimer(hwnd, 1);
        if !app.uninstalling {
            app.e.flush();
        }
        WTSUnRegisterSessionNotification(hwnd);
        app.stop();
        drop(app);
        DestroyWindow(hwnd);
        if !summary.is_null() {
            CloseHandle(summary);
        }
        if !lock.is_null() {
            CloseHandle(lock);
        }
        code
    }
}
