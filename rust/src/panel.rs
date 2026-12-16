use crate::{
    config::{name, number},
    engine::{Engine, Redactor},
    menu::Edit,
    model::{Kind, Slot},
    now, stamp,
    tray::Tray,
    wide,
};
use serde_json::{Value, json};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, ProcessStatus::*, Threading::*},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

pub const CLASS: &str = "TrayMonRust";
const TEXT: i32 = 100;
const SECOND: i32 = 101;
const COPY: usize = 11;
const PUBLIC: usize = 12;
const REFRESH: usize = 13;

pub enum View {
    Summary,
    Diagnostics,
    Public,
    Change(String, Edit),
}
pub struct Panel {
    pub window: HWND,
    pub view: View,
    font: HFONT,
    scale: i32,
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
            DeleteObject(self.font);
        }
    }
}

fn process_stats() -> String {
    unsafe {
        let mut mem = PROCESS_MEMORY_COUNTERS::default();
        let process = GetCurrentProcess();
        K32GetProcessMemoryInfo(
            process,
            &mut mem,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
        let mut times = [FILETIME::default(); 4];
        let p = times.as_mut_ptr();
        GetProcessTimes(process, p, p.add(1), p.add(2), p.add(3));
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64;
        format!(
            "Процессорное время {:.2} с · память {:.1} МБ",
            (ticks(times[2]) + ticks(times[3])) as f64 / 1e7,
            mem.WorkingSetSize as f64 / 1048576.
        )
    }
}

fn summary(e: &Engine) -> String {
    let mut slots: Vec<_> = e.monitor.slots.iter().collect();
    slots.sort_by_key(|s| {
        std::cmp::Reverse(if s.kind == Kind::Worst {
            4
        } else if !s.live() && s.required(&e.cfg) {
            3
        } else {
            s.level as i8
        })
    });
    let mut text = format!("Состояние компьютера    ·    {}\r\n\r\n", stamp());
    for s in slots {
        let detail = e
            .tip(s)
            .split_once('\n')
            .map(|(_, d)| d.replace('\n', "   ·   "))
            .unwrap_or_default();
        text.push_str(&format!(
            "{}   ·   {}   ·   {}\r\n{}{}\r\n\r\n",
            s.label(&e.cfg),
            s.level.label(),
            s.measured,
            detail,
            if s.suffix.is_none() {
                "   ·   нет свободного значка"
            } else {
                ""
            }
        ));
    }
    text
}

fn diagnostic(e: &Engine, tray: &Tray) -> String {
    let mut text = format!(
        "{}\r\n{}\r\n{} значков в трее · {} отрисовок · {} вызовов ({:.2} на тик) · ошибок оболочки {}\r\n{}",
        stamp(),
        process_stats(),
        tray.carriers().len(),
        tray.renders,
        tray.calls,
        tray.calls as f64 / e.ticks.max(1) as f64,
        tray.errors,
        e.diagnostics()
    );
    text.push_str("\r\nИсточники\r\n");
    for s in &e.monitor.slots {
        text.push_str(&format!(
            "{} · {} · {} с назад\r\n",
            s.id,
            s.level.label(),
            now().saturating_sub(s.seen) / 1000
        ));
    }
    text.push_str("\r\nПоследние события\r\n");
    for row in &e.monitor.history {
        text.push_str(row);
        text.push_str("\r\n");
    }
    text
}

pub fn thresholds(kind: Kind, mode: Edit, a: &str, b: &str) -> Option<Vec<(&'static str, Value)>> {
    if mode == Edit::Label {
        return Some(vec![(
            "Label",
            if a.trim().is_empty() {
                Value::Null
            } else {
                json!(a.trim())
            },
        )]);
    }
    let gb = mode == Edit::Gigabytes;
    let parse = |text: &str| -> Option<Option<f64>> {
        if gb && text.trim().is_empty() {
            return Some(None);
        }
        let mut v = text.trim().replace(',', ".").parse::<f64>().ok()?;
        if !(0.0..=if kind.inverted() { 100. } else { 1e6 }).contains(&v) {
            return None;
        }
        if kind.inverted() {
            v = 100. - v;
        }
        Some(Some(v))
    };
    let (a, b) = (parse(a)?, parse(b)?);
    if let (Some(w), Some(c)) = (a, b)
        && (if gb { w <= c } else { w >= c })
    {
        return None;
    }
    Some(if gb {
        vec![("WarnGb", json!(a)), ("CritGb", json!(b))]
    } else {
        vec![
            ("Warn", json!(a)),
            ("Crit", json!(b)),
            ("Alerts", json!(true)),
        ]
    })
}

impl Panel {
    fn control(&self, class: &str, id: i32, title: &str, style: u32, rect: [i32; 4]) -> HWND {
        let [x, y, w, h] = rect.map(|i| i * self.scale / 96);
        unsafe {
            let child = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(title).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                w,
                h,
                self.window,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            SendMessageW(child, WM_SETFONT, self.font as usize, 1);
            child
        }
    }
    fn button(&self, id: i32, caption: &str, x: i32, y: i32, w: i32) {
        self.control(
            "BUTTON",
            id,
            caption,
            WS_TABSTOP
                | if id == IDOK {
                    BS_DEFPUSHBUTTON as u32
                } else {
                    0
                },
            [x, y, w, 30],
        );
    }
    pub fn open(view: View, e: &Engine, tray: &Tray) -> Option<Self> {
        let (title, w, h) = match &view {
            View::Summary => ("Сводка", 700, 510),
            View::Diagnostics => ("Диагностика", 700, 510),
            View::Public => ("Предпросмотр отчёта", 700, 510),
            View::Change(_, Edit::Label) => ("Подпись значка", 450, 164),
            View::Change(_, _) => ("Пороги тревоги", 450, 204),
        };
        let dpi = unsafe { GetDpiForSystem() }.max(96);
        let scale = dpi as i32;
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: w * scale / 96,
            bottom: h * scale / 96,
        };
        let window = unsafe {
            AdjustWindowRectExForDpi(&mut r, style, 0, 0, dpi);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            CreateWindowExW(
                0,
                wide(CLASS).as_ptr(),
                wide(&format!("TrayMon · {title}")).as_ptr(),
                style,
                ((GetSystemMetrics(SM_CXSCREEN) - w) / 2).max(0),
                ((GetSystemMetrics(SM_CYSCREEN) - h) / 2).max(0),
                w,
                h,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if window.is_null() {
            return None;
        }
        let font = unsafe {
            CreateFontW(
                -15 * scale / 96,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                0,
                0,
                wide("Segoe UI").as_ptr(),
            )
        };
        let panel = Self {
            window,
            view,
            font,
            scale,
        };
        if let View::Change(id, mode) = &panel.view {
            panel.editor(e.monitor.slot(id)?, *mode, e);
            panel.button(IDOK, "Применить", 196, h - 46, 120);
            panel.button(IDCANCEL, "Отмена", 326, h - 46, 108);
        } else {
            panel.control(
                "EDIT",
                TEXT,
                "",
                WS_TABSTOP
                    | WS_BORDER
                    | WS_VSCROLL
                    | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
                [14, 14, w - 28, h - 73],
            );
            panel.refresh(e, tray);
            panel.button(REFRESH as i32, "Обновить (F5)", 14, h - 46, 136);
            panel.button(COPY as i32, "Копировать", 160, h - 46, 128);
            if matches!(panel.view, View::Diagnostics) {
                panel.button(PUBLIC as i32, "Для отчёта…", 298, h - 46, 140);
            }
            panel.button(IDCANCEL, "Закрыть", w - 134, h - 46, 120);
        }
        if !cfg!(test) {
            unsafe {
                ShowWindow(window, SW_SHOW);
                SetForegroundWindow(window);
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(GetDlgItem(window, TEXT));
            }
        }
        Some(panel)
    }
    fn editor(&self, s: &Slot, mode: Edit, e: &Engine) {
        let cfg = &e.cfg;
        let settings = s.settings(cfg);
        let style = WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32;
        if mode == Edit::Label {
            self.control(
                "STATIC",
                0,
                "Подпись в подсказке. Пустое поле вернёт исходную.",
                0,
                [16, 16, 420, 42],
            );
            self.control(
                "EDIT",
                TEXT,
                name(&settings["Label"]).unwrap_or(""),
                style,
                [16, 65, 418, 28],
            );
        } else {
            let gb = mode == Edit::Gigabytes;
            let unit = if gb {
                "остаток в ГБ, пустые поля отключают порог"
            } else if s.kind.inverted() {
                "заряд в %, красный ниже жёлтого"
            } else if matches!(
                s.kind,
                Kind::CpuTemp | Kind::GpuTemp | Kind::Disk | Kind::Raid
            ) {
                "температура в °C"
            } else {
                "загрузка в %"
            };
            self.control(
                "STATIC",
                0,
                &format!("{} · {unit}", s.label(cfg)),
                0,
                [16, 14, 420, 56],
            );
            let (w, c) = s.limits(cfg);
            for (id, label, x, field, v) in [
                (TEXT, "Жёлтый", 16, "WarnGb", w),
                (SECOND, "Красный", 236, "CritGb", c),
            ] {
                let v = if gb {
                    number(&settings[field], 1e6)
                } else {
                    Some(if s.kind.inverted() { 100. - v } else { v })
                };
                self.control("STATIC", 0, label, 0, [x, 76, 182, 23]);
                self.control(
                    "EDIT",
                    id,
                    &v.map(|v| v.to_string()).unwrap_or_default(),
                    style,
                    [x, 102, 198, 28],
                );
            }
        }
    }
    fn text(&self, id: i32) -> String {
        let mut buf = [0; 512];
        let n = unsafe { GetDlgItemTextW(self.window, id, buf.as_mut_ptr(), 512) };
        String::from_utf16_lossy(&buf[..n as usize])
    }
    pub fn refresh(&self, e: &Engine, tray: &Tray) {
        let text = match self.view {
            View::Summary => summary(e),
            View::Diagnostics => diagnostic(e, tray),
            View::Public => Redactor::report(e, true).replace('\n', "\r\n"),
            View::Change(_, _) => return,
        };
        unsafe {
            SetWindowTextW(GetDlgItem(self.window, TEXT), wide(&text).as_ptr());
        }
    }
    pub fn command(&mut self, cmd: usize, e: &mut Engine, tray: &Tray) -> bool {
        match cmd {
            REFRESH => self.refresh(e, tray),
            COPY => unsafe {
                let edit = GetDlgItem(self.window, TEXT);
                SendMessageW(edit, 0xb1, 0, -1);
                SendMessageW(edit, WM_COPY, 0, 0);
            },
            PUBLIC => {
                if let Some(p) = Self::open(View::Public, e, tray) {
                    *self = p;
                }
            }
            2 => return true,
            1 => {
                if let View::Change(id, mode) = &self.view {
                    let Some(slot) = e.monitor.slot(id) else {
                        return true;
                    };
                    if let Some(values) =
                        thresholds(slot.kind, *mode, &self.text(TEXT), &self.text(SECOND))
                    {
                        if e.cfg.change(id, &values).is_ok() {
                            e.reload(true);
                            return true;
                        }
                        crate::menu::info(self.window, "Не удалось сохранить TrayMon.json.");
                    } else {
                        crate::menu::info(
                            self.window,
                            "Проверьте значения и порядок порогов. Красный соответствует более опасному состоянию.",
                        );
                    }
                }
            }
            _ => {}
        }
        false
    }
}
