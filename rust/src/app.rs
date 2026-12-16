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
const COMMAND: u32 = WM_APP + 24;
const END: u32 = WM_APP + 25;
static TASKBAR: AtomicU32 = AtomicU32::new(u32::MAX);

// Windows may call this procedure synchronously during a shell or menu call.
// Queue application actions so no callback can re-enter a mutable App.
pub(crate) unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    let route = match msg {
        tray::CALLBACK => QUEUE,
        WM_WTSSESSION_CHANGE => SESSION,
        WM_DPICHANGED | WM_SETTINGCHANGE | WM_DISPLAYCHANGE => DISPLAY,
        WM_COMMAND => COMMAND,
        WM_CLOSE => END,
        WM_ENDSESSION if w != 0 => {
            unsafe {
                PostQuitMessage(0);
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
    log: Logger,
    measure: bool,
    locked: bool,
    disconnected: bool,
    period: u64,
    limit: Option<u64>,
    summary: HANDLE,
    provider: bool,
    auto: bool,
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
        self.panel = Panel::open(view, &self.e, &self.tray);
    }
    fn redraw(&mut self) {
        self.e.monitor.finish(
            now(),
            self.period,
            &stamp(),
            &mut self.e.cfg,
            &self.tray.carriers(),
        );
        if !self.idle() {
            self.tray.update(&self.e);
        }
    }
    fn tick(&mut self, force: bool) {
        self.e.run_tick(self.period, force, &self.tray.carriers());
        if !self.idle() {
            self.tray.update(&self.e);
        }
        if !self.measure {
            self.log.poll(&mut self.e);
            let away = self.idle();
            let m = &mut self.e.monitor;
            for ev in m.events.drain(..) {
                log::event(&ev);
                if away {
                    m.missed += 1;
                } else {
                    self.tray.notify(&ev);
                }
            }
            if !away && m.missed > 0 {
                let red = m
                    .slots
                    .iter()
                    .filter(|s| s.level == Alarm::Critical)
                    .count();
                self.tray.notify(&Event {
                    text: format!(
                        "Событий за время отсутствия · {}. Сейчас в красном · {red}.",
                        m.missed
                    ),
                    level: Alarm::Warning,
                });
                m.missed = 0;
            }
            if !self.summary.is_null()
                && unsafe { WaitForSingleObject(self.summary, 0) } == WAIT_OBJECT_0
            {
                self.show(View::Summary);
            }
            if self.e.ticks == 2 && self.e.cfg.error {
                menu::info(
                    self.hwnd,
                    "Не удалось прочитать TrayMon.json. Используются исходные настройки. Файл сохранён без изменений.",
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
            self.timer();
            if !self.idle() {
                self.tray.invalidate(false);
                self.tick(true);
            }
        }
    }

    fn change(&mut self, id: &str, values: &[(&str, Value)]) {
        if self.e.cfg.change(id, values).is_err() {
            menu::info(
                self.hwnd,
                "Не удалось сохранить TrayMon.json. Изменения не применены.",
            );
        }
        self.e.reload(true);
        self.redraw();
    }
    fn install(&mut self, what: &str) {
        let answer = provider::action(what);
        self.auto = provider::action("state") == true;
        menu::info(
            self.hwnd,
            answer.as_str().unwrap_or(
                "Не удалось выполнить действие. Проверьте модуль TrayMon.Provider и права.",
            ),
        );
    }
    fn act(&mut self, action: Action) {
        use Action::*;
        if self.measure && !matches!(action, Summary | Diagnostics | Refresh | About | Exit) {
            menu::info(
                self.hwnd,
                "В режиме замера настройки доступны только для чтения.",
            );
            return;
        }
        match action {
            Summary => self.show(View::Summary),
            Diagnostics => self.show(View::Diagnostics),
            About => menu::about(&self.e),
            Exit => unsafe {
                PostQuitMessage(0);
            },
            Refresh => self.e.refresh(),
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
            Set(id, field, value) => self.change(&id, &[(field, value)]),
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
            Autostart => self.install(if self.auto { "disable" } else { "enable" }),
            Shortcut => self.install("shortcut"),
            Uninstall => {
                if menu::confirm(
                    self.hwnd,
                    "Убрать автозапуск, ярлык и позиции значков этой установки и выйти? Файлы программы и настроек останутся.",
                ) {
                    self.install("uninstall");
                    unsafe {
                        PostQuitMessage(0);
                    }
                }
            }
        }
    }
    fn callback(&mut self, w: usize, l: isize) {
        let v4 = (l as u32 >> 16) != 0;
        let id = if v4 { (l >> 16) as u8 } else { w as u8 };
        let msg = (l as u32) & 0xffff;
        if msg == WM_MOUSEMOVE || msg == NIN_POPUPOPEN {
            self.tray.hover(id);
        } else if msg == NIN_SELECT || msg == NIN_SELECT + 1 || (!v4 && msg == WM_LBUTTONUP) {
            self.show(View::Summary);
        } else if msg == WM_CONTEXTMENU || (!v4 && msg == WM_RBUTTONUP) {
            let at = self.tray.anchor(id);
            let action = menu::popup(self.hwnd, at, id, &self.e, self.provider, self.auto);
            self.tray.focus(id);
            if let Some(action) = action {
                self.act(action);
            }
        }
    }
    fn messages(&mut self) -> i32 {
        self.timer();
        self.tick(true);
        let mut msg = MSG::default();
        loop {
            let r = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            if r <= 0 {
                return if r == 0 { msg.wParam as i32 } else { 1 };
            }
            let w = msg.wParam;
            let l = msg.lParam;
            let m = msg.message;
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
                    END => return 0,
                    _ => {}
                }
            }
            if let Some(panel) = &mut self.panel {
                if msg.hwnd == panel.window && m == END {
                    self.panel = None;
                    continue;
                }
                if msg.hwnd == panel.window && m == COMMAND {
                    if panel.command(w & 0xffff, &mut self.e, &self.tray) {
                        self.panel = None;
                        self.redraw();
                    }
                    continue;
                }
                if m == WM_KEYDOWN && w == 0x74 {
                    panel.refresh(&self.e, &self.tray);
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
                    "Не удалось проверить, запущена ли другая копия TrayMon.",
                );
                return 2;
            }
            summary = CreateEventW(null(), 0, 0, wide(r"Local\TrayMon.OpenSummary").as_ptr());
            if second {
                if menu::confirm(
                    null_mut(),
                    "TrayMon уже работает. Открыть сводку в работающей программе?",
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
            wide("TrayMon · Rust").as_ptr(),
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
        let provider = folder().join("TrayMon.Provider.dll").is_file() && !measure;
        let auto = provider && provider::action("state") == true;
        let e = Engine::new(false, measure);
        let mut app = App {
            hwnd,
            e,
            tray: Tray::new(hwnd, measure),
            panel: None,
            log: Logger::new(),
            measure,
            locked: false,
            disconnected: false,
            period: 0,
            limit,
            summary,
            provider,
            auto,
            start,
        };
        if !measure {
            log::event(&Event {
                text: "TrayMon Rust запущен".into(),
                level: Alarm::Normal,
            });
        }
        let code = app.messages();
        KillTimer(hwnd, 1);
        WTSUnRegisterSessionNotification(hwnd);
        drop(app);
        DestroyWindow(hwnd);
        if !summary.is_null() {
            CloseHandle(summary);
        }
        if !lock.is_null() {
            CloseHandle(lock);
        }
        if !measure {
            log::event(&Event {
                text: "TrayMon Rust завершён".into(),
                level: Alarm::Normal,
            });
        }
        code
    }
}
