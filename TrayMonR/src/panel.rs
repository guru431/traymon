use crate::{
    config::{name, number},
    engine::{Engine, Redactor},
    menu::{Action, Edit},
    model::{Kind, Slot},
    now, stamp,
    tray::{self, Tray},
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

pub const CLASS: &str = "TrayMonRWindow";
pub const TEXT: i32 = 100;
const SECOND: i32 = 101;
const COPY: usize = 11;
const PUBLIC: usize = 12;
const REFRESH: usize = 13;
pub const TEST: usize = 14;
pub const REMOVE: usize = 15;
pub const SETTINGS: i32 = 16;
const INK: i32 = 20;
const THEME: i32 = 21;
const COLOR: i32 = 22;
const RESET: i32 = 23;
const CONTRAST: i32 = 24;
const HINT: i32 = 25;
pub const OPTIONS: usize = 26;
const RANK: usize = 27;
const SAMPLE: i32 = 200;
const SIDES: [i32; 3] = [16, 24, 32];
const LABELS: [&str; 4] = ["85", "1200", "9999", "1.2"];

#[derive(Default)]
struct Draft {
    original: [Value; 3],
    background: Option<u32>,
    normal: u32,
}

pub enum View {
    Summary,
    Ranked,
    Visibility,
    Appearance(String),
    Uninstall,
    Diagnostics,
    Public(String),
    Change(String, Edit),
}
pub struct Panel {
    pub window: HWND,
    pub view: View,
    font: HFONT,
    scale: i32,
    draft: Draft,
    samples: Vec<HICON>,
    canvases: [Option<tray::Canvas>; SIDES.len()],
    ids: Vec<String>,
    inputs: [String; 2],
    report: String,
    controls: std::cell::RefCell<Vec<(HWND, [i32; 4])>>,
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
            for icon in self.samples.drain(..) {
                DestroyIcon(icon);
            }
            DeleteObject(self.font);
        }
    }
}

fn process_stats(started: u64) -> String {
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
        let cpu = (ticks(times[2]) + ticks(times[3])) as f64 / 1e7;
        let elapsed = (now().saturating_sub(started) as f64 / 1000.).max(1.);
        format!(
            "Время работы {:.1} мин · CPU {cpu:.2} с ({:.2} % ядра) · память {:.1} МБ",
            elapsed / 60.,
            100. * cpu / elapsed,
            mem.WorkingSetSize as f64 / 1048576.
        )
    }
}

pub fn ordered(e: &Engine) -> Vec<&Slot> {
    crate::model::KINDS
        .into_iter()
        .flat_map(|k| e.monitor.slots.iter().filter(move |s| s.kind == k))
        .collect()
}
fn summary(e: &Engine, ranked: bool) -> String {
    let mut slots = ordered(e);
    let mut text = format!("Состояние компьютера    ·    {}\r\n\r\n", stamp());
    let mut attention = false;
    for s in &slots {
        let overflow = s.suffix.is_none() && s.required(&e.cfg) && s.live();
        if s.kind == Kind::Worst
            || !(overflow
                || ranked
                    && (s.level >= crate::model::Alarm::Warning || !s.live() && s.required(&e.cfg)))
        {
            continue;
        }
        if !attention {
            text.push_str("Требуют внимания\r\n");
            attention = true;
        }
        text.push_str(&format!(
            "  {} · {} · {}{}\r\n",
            s.label(&e.cfg),
            s.status(),
            if overflow {
                "без значка, все позиции заняты · "
            } else {
                ""
            },
            if s.live() { &s.data.detail } else { &s.reason }
        ));
    }
    if ranked {
        text.push_str("\r\nПо остроте состояния · 78 — жёлтый порог, 100 — красный\r\n\r\n");
        slots.sort_by(|a, b| {
            b.level.cmp(&a.level).then_with(|| {
                b.score(&e.cfg)
                    .unwrap_or(-1.)
                    .total_cmp(&a.score(&e.cfg).unwrap_or(-1.))
            })
        });
    }
    let mut group = "";
    let mut missing = 0;
    for s in slots {
        let required = s.required(&e.cfg);
        if required && !s.live() && !s.waiting {
            missing += 1;
        }
        if !ranked && group != s.kind.group() {
            group = s.kind.group();
            text.push_str(&format!("{group}\r\n"));
        }
        let rank = if ranked {
            s.score(&e.cfg)
                .map(|v| format!("{} · ", v.round()))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let value = s.reading_text();
        let detail = e
            .tip(s)
            .split_once('\n')
            .map(|(_, d)| d.replace('\n', "   ·   "))
            .unwrap_or_default();
        text.push_str(&format!(
            "  {rank}{} · {} · {value} · {}{}\r\n    {}{}{}\r\n\r\n",
            s.label(&e.cfg),
            s.status(),
            s.measured,
            if required {
                " [обязательный]"
            } else {
                ""
            },
            detail,
            s.release_hint(&e.cfg),
            if s.suffix.is_none() {
                "   ·   нет свободного значка"
            } else {
                ""
            }
        ));
    }
    text.push_str(&format!(
        "Тик {} · без данных {} · обязательных без данных {missing} · ошибок {}",
        e.ticks,
        e.monitor.slots.iter().filter(|s| !s.live()).count(),
        e.errors
    ));
    text
}

fn diagnostic(e: &Engine, tray: &Tray) -> String {
    let mut text = format!(
        "{}\r\n{}\r\n{} значков в трее · {} отрисовок · {} вызовов ({:.2} на тик) · ошибок оболочки {}\r\n{}",
        stamp(),
        process_stats(e.started),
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
            "{} · {} · {} с назад · {}\r\n",
            s.id,
            s.status(),
            now().saturating_sub(s.seen) / 1000,
            e.tip(s).replace('\n', " · ")
        ));
    }
    text.push_str("\r\nПоследние события\r\n");
    for row in &e.monitor.history {
        text.push_str(&row.local);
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
        vec![("Warn", json!(a)), ("Crit", json!(b))]
    })
}

impl Panel {
    pub fn send(&self, id: i32, msg: u32, w: usize, l: isize) -> isize {
        unsafe { SendDlgItemMessageW(self.window, id, msg, w, l) }
    }
    fn set(&self, id: i32, value: &str) {
        unsafe {
            SetDlgItemTextW(self.window, id, wide(value).as_ptr());
        }
    }
    fn combo(&self, id: i32, x: i32, items: [&str; 3], value: &Value) {
        self.control(
            "COMBOBOX",
            id,
            "",
            WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            [x, 42, 162, 165],
        );
        for item in items {
            self.send(id, CB_ADDSTRING, 0, wide(item).as_ptr() as isize);
        }
        let index = match name(value) {
            Some("light") => 1,
            Some("dark") => 2,
            _ => 0,
        };
        self.send(id, CB_SETCURSEL, index, 0);
    }
    fn choice(&self, id: i32) -> Option<&'static str> {
        match self.send(id, CB_GETCURSEL, 0, 0) {
            1 => Some("light"),
            2 => Some("dark"),
            _ => None,
        }
    }
    fn appearance(&mut self, s: &Slot, e: &Engine) {
        let settings = s.settings(&e.cfg);
        let color = name(&settings["Color"]).map(|_| tray::color(s, &e.cfg));
        self.draft.normal = s.kind.color();
        self.draft.background = color;
        self.control("STATIC", 0, "Обычный фон", 0, [18, 16, 155, 22]);
        self.button(COLOR, "Фон…", 18, 40, 158);
        self.control("STATIC", 0, "Цвет цифр", 0, [202, 16, 150, 22]);
        self.combo(INK, 202, ["Авто", "Светлые", "Тёмные"], &settings["Ink"]);
        self.control("STATIC", 0, "Окна и меню", 0, [404, 16, 162, 22]);
        self.combo(
            THEME,
            404,
            ["Системная", "Светлая", "Тёмная"],
            &e.cfg.doc["Theme"],
        );
        self.draft.original = self.values();
        self.control(
            "STATIC",
            0,
            "Во время тревоги её цвет временно заменяет обычный фон.",
            0,
            [18, 83, 590, 26],
        );
        for (i, title) in ["16 px", "24 px", "32 px"].iter().enumerate() {
            self.control("STATIC", 0, title, 1, [128 + i as i32 * 156, 114, 144, 24]);
        }
        for (i, title) in ["Норма", "Жёлтый", "Красный", "Нет данных"]
            .iter()
            .enumerate()
        {
            let y = 142 + i as i32 * 45;
            self.control("STATIC", 0, title, 0, [18, y + 6, 108, 24]);
            for col in 0..12 {
                // SS_ICON | SS_REALSIZEIMAGE | SS_CENTERIMAGE. Keep pixels independent of dialog DPI.
                self.control(
                    "STATIC",
                    SAMPLE + i as i32 * 12 + col,
                    "",
                    0x803 | 0x200,
                    [128 + (col / 4) * 156 + (col % 4) * 36, y, 36, 36],
                );
            }
        }
        self.control("STATIC", CONTRAST, "", 0, [18, 332, 592, 56]);
        self.button(RESET, "По умолчанию", 18, 402, 158);
        self.button(IDOK, "Применить", 348, 402, 126);
        self.button(IDCANCEL, "Отмена", 486, 402, 124);
        self.preview();
    }
    fn values(&self) -> [Value; 3] {
        [
            json!(self.draft.background.map(|c| format!("#{c:06X}"))),
            json!(self.choice(INK)),
            json!(self.choice(THEME)),
        ]
    }
    fn edits(&self) -> Vec<(&'static str, Value)> {
        ["Color", "Ink", "Theme"]
            .into_iter()
            .zip(self.values())
            .zip(&self.draft.original)
            .filter_map(|((key, v), before)| (&v != before).then_some((key, v)))
            .collect()
    }
    fn preview(&mut self) {
        use crate::model::Alarm::*;
        let color = self.draft.background.unwrap_or(self.draft.normal);
        let ink = tray::ink_color(self.choice(INK));
        crate::theme::apply(self.window, self.choice(THEME));
        self.set(COLOR, &format!("Фон…   #{color:06X}"));
        let mut ratios = vec![];
        let mut icons = vec![];
        let mut low = false;
        for state in [Normal, Warning, Critical, Dead] {
            let ratio = tray::contrast(tray::plate(state, color), ink);
            low |= ratio < 4.5;
            ratios.push(format!("{ratio:.2}:1"));
            for (index, side) in SIDES.into_iter().enumerate() {
                for label in LABELS {
                    let icon = tray::sample(
                        &mut self.canvases[index],
                        if state == Dead { "—" } else { label },
                        state,
                        color,
                        ink,
                        side,
                    );
                    self.send(SAMPLE + icons.len() as i32, STM_SETICON, icon as usize, 0);
                    icons.push(icon);
                }
            }
        }
        for icon in self.samples.drain(..) {
            unsafe {
                DestroyIcon(icon);
            }
        }
        self.samples = icons;
        self.set(
            CONTRAST,
            &format!(
                "Контраст по строкам сверху вниз · {}{}",
                ratios.join(" / "),
                if low {
                    "\r\nМелкие цифры могут читаться плохо. Попробуйте «Авто»."
                } else {
                    ""
                }
            ),
        );
    }
    fn selection(&self) -> Option<&str> {
        self.ids
            .get(self.send(TEXT, LB_GETCURSEL, 0, 0) as usize)
            .map(String::as_str)
    }
    pub fn populate(&mut self, e: &Engine) {
        let old = self.selection().map(str::to_owned);
        let top = self.send(TEXT, LB_GETTOPINDEX, 0, 0);
        self.send(TEXT, WM_SETREDRAW, 0, 0);
        self.send(TEXT, LB_RESETCONTENT, 0, 0);
        self.ids.clear();
        for s in ordered(e) {
            let check = if s.enabled(&e.cfg) { "☑" } else { "☐" };
            let caption = format!(
                "{check}  {}    ·    {}    {}",
                s.kind.group(),
                s.label(&e.cfg),
                s.reading_text()
            );
            self.send(TEXT, LB_ADDSTRING, 0, wide(&caption).as_ptr() as isize);
            self.ids.push(s.id.clone());
        }
        let index = self
            .ids
            .iter()
            .position(|v| Some(v) == old.as_ref())
            .unwrap_or_default();
        self.send(TEXT, LB_SETCURSEL, index, 0);
        self.send(TEXT, LB_SETTOPINDEX, top.max(0) as usize, 0);
        self.send(TEXT, WM_SETREDRAW, 1, 0);
        unsafe {
            InvalidateRect(GetDlgItem(self.window, TEXT), null(), 1);
        }
        self.hint(e, index);
    }
    fn hint(&self, e: &Engine, index: usize) {
        if let Some(slot) = self.ids.get(index).and_then(|id| e.monitor.slot(id)) {
            self.set(
                HINT,
                &format!(
                    "{} · {}{}\r\n{}",
                    slot.id,
                    slot.status(),
                    if slot.suffix.is_none() {
                        " · нет свободной позиции"
                    } else {
                        ""
                    },
                    e.tip(slot).replace('\n', " · ")
                ),
            );
        }
    }
    pub fn visibility_input(&mut self, msg: &MSG, e: &Engine) -> Option<Option<Action>> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let list = unsafe { GetDlgItem(self.window, TEXT) };
        let mut pt = msg.pt;
        let context;
        let mut keyboard = false;
        if msg.hwnd == list {
            match msg.message {
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                    let hit = self.send(TEXT, LB_ITEMFROMPOINT, 0, msg.lParam) as usize;
                    if hit >> 16 != 0 || hit >= self.ids.len() {
                        return None;
                    }
                    if msg.message == WM_MOUSEMOVE {
                        self.hint(e, hit);
                        return None;
                    }
                    unsafe {
                        SetFocus(list);
                    }
                    self.send(TEXT, LB_SETCURSEL, hit, 0);
                    self.hint(e, hit);
                    context = msg.message == WM_RBUTTONDOWN;
                }
                WM_KEYDOWN => {
                    let key = msg.wParam as u16;
                    let down = |k| unsafe { GetKeyState(k as i32) < 0 };
                    context = key == VK_APPS
                        || key == VK_F10 && down(VK_SHIFT)
                        || key == VK_RETURN && down(VK_CONTROL);
                    if !context && key != VK_SPACE && key != VK_RETURN {
                        return None;
                    }
                    if msg.lParam & (1 << 30) != 0 {
                        return Some(None);
                    }
                    keyboard = true;
                }
                _ => return None,
            }
        } else if msg.hwnd == self.window && msg.message == crate::app::COMMAND {
            if msg.wParam & 0xffff == TEXT as usize {
                self.hint(e, self.send(TEXT, LB_GETCURSEL, 0, 0) as usize);
                return Some(None);
            }
            if msg.wParam & 0xffff != OPTIONS {
                return None;
            }
            context = true;
            keyboard = true;
        } else {
            return None;
        }
        let id = self.selection()?;
        if !context {
            return Some(Some(Action::Toggle(id.to_owned())));
        }
        if keyboard {
            let mut r = RECT::default();
            self.send(
                TEXT,
                LB_GETITEMRECT,
                self.send(TEXT, LB_GETCURSEL, 0, 0) as usize,
                (&mut r as *mut RECT) as isize,
            );
            pt = POINT {
                x: r.left + 24,
                y: r.bottom,
            };
            unsafe {
                ClientToScreen(list, &mut pt);
            }
        }
        crate::menu::options(self.window, pt, id, e);
        Some(None)
    }
    pub fn update_theme(&self, e: &Engine) {
        let theme = if matches!(self.view, View::Appearance(_)) {
            self.choice(THEME)
        } else {
            name(&e.cfg.doc["Theme"])
        };
        crate::theme::apply(self.window, theme);
    }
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
            self.controls.borrow_mut().push((child, rect));
            child
        }
    }
    pub fn layout(&mut self) {
        let reader = matches!(
            self.view,
            View::Summary | View::Ranked | View::Diagnostics | View::Public(_)
        );
        unsafe {
            let scale = GetDpiForWindow(self.window).max(96) as i32;
            let changed = scale != self.scale;
            if !reader && !changed {
                return;
            }
            let mut r = RECT::default();
            GetClientRect(self.window, &mut r);
            let width = r.right * 96 / scale;
            let height = r.bottom * 96 / scale;
            let mut old = null_mut();
            if changed {
                old = std::mem::replace(&mut self.font, Self::ui_font(scale));
                self.scale = scale;
            }
            let mut next = 14;
            let mut row = 0;
            let mut controls = self.controls.borrow().clone();
            if reader {
                for (_, rect) in controls.iter_mut().skip(1) {
                    if next > 14 && next + rect[2] > width - 12 {
                        row += 1;
                        next = 14;
                    }
                    rect[0] = next;
                    rect[1] = row * 37;
                    next += rect[2] + 7;
                }
                let bottom = height - 46 - row * 37;
                controls[0].1 = [14, 14, (width - 28).max(1), (bottom - 25).max(1)];
                for (_, rect) in controls.iter_mut().skip(1) {
                    rect[1] += bottom;
                }
            }
            for (child, rect) in controls {
                if changed {
                    SendMessageW(child, WM_SETFONT, self.font as usize, 1);
                }
                let [x, y, w, h] = rect.map(|v| v * scale / 96);
                MoveWindow(child, x, y, w, h, 1);
            }
            if !old.is_null() {
                DeleteObject(old);
            }
        }
    }
    fn ui_font(scale: i32) -> HFONT {
        unsafe {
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
            View::Summary | View::Ranked => ("Сводка", 780, 530),
            View::Diagnostics => ("Диагностика", 780, 530),
            View::Public(_) => ("Предпросмотр отчёта", 780, 530),
            View::Appearance(_) => ("Оформление", 628, 452),
            View::Visibility => ("Показывать значки", 660, 492),
            View::Uninstall => ("Удаление", 540, 284),
            View::Change(_, Edit::Label) => ("Подпись значка", 450, 164),
            View::Change(_, _) => ("Пороги тревоги", 450, 204),
        };
        let dpi = unsafe { GetDpiForSystem() }.max(96);
        let scale = dpi as i32;
        let reader = matches!(
            view,
            View::Summary | View::Ranked | View::Diagnostics | View::Public(_)
        );
        let style = if reader {
            WS_OVERLAPPEDWINDOW
        } else {
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX
        };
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
                wide(&format!("TrayMonR · {title}")).as_ptr(),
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
        let font = Self::ui_font(scale);
        let mut panel = Self {
            window,
            view,
            font,
            scale,
            draft: Default::default(),
            samples: vec![],
            canvases: Default::default(),
            ids: vec![],
            inputs: Default::default(),
            report: String::new(),
            controls: Default::default(),
        };
        let mut focus = TEXT;
        if let View::Change(id, mode) = &panel.view {
            panel.editor(e.monitor.slot(id)?, *mode, e);
            panel.inputs = [panel.text(TEXT), panel.text(SECOND)];
            panel.button(IDOK, "Применить", 196, h - 46, 120);
            panel.button(IDCANCEL, "Отмена", 326, h - 46, 108);
        } else if let View::Appearance(id) = &panel.view {
            let s = e.monitor.slot(id)?;
            panel.appearance(s, e);
            focus = COLOR;
        } else if matches!(panel.view, View::Uninstall) {
            panel.control("STATIC",0,"Будут удалены объекты этой установки\r\n\r\n• Задача автозапуска\r\n• Ярлык на рабочем столе\r\n• Сохранённые позиции значков в Windows 11\r\n\r\nФайлы программы и журналы останутся на диске.",0,[18,16,500,165]);
            panel.control(
                "BUTTON",
                SETTINGS,
                "Удалить и файл настроек TrayMon.json",
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                [18, 185, 500, 28],
            );
            panel.button(REMOVE as i32, "Удалить", 260, 232, 120);
            panel.button(IDCANCEL, "Отмена", 392, 232, 128);
            focus = IDCANCEL;
        } else if matches!(panel.view, View::Visibility) {
            panel.control("STATIC",0,"Отметьте показатели, которые хотите видеть рядом с часами. ПКМ или Shift+F10 открывает настройки.",0,[16,12,630,42]);
            panel.control(
                "LISTBOX",
                TEXT,
                "",
                WS_TABSTOP
                    | WS_BORDER
                    | WS_VSCROLL
                    | LBS_NOINTEGRALHEIGHT as u32
                    | LBS_NOTIFY as u32,
                [16, 56, 628, 304],
            );
            panel.control("STATIC", HINT, "", 0x80, [16, 368, 628, 64]);
            panel.button(OPTIONS as i32, "Настроить выбранный…", 16, 446, 215);
            panel.button(IDCANCEL, "Закрыть", 524, 446, 120);
            panel.populate(e);
        } else {
            panel.control(
                "EDIT",
                TEXT,
                "",
                WS_TABSTOP
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_HSCROLL
                    | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL) as u32,
                [14, 14, w - 28, h - 73],
            );
            panel.refresh(e, tray);
            if !matches!(panel.view, View::Public(_)) {
                panel.button(REFRESH as i32, "Обновить (F5)", 14, h - 46, 136);
            }
            panel.button(
                COPY as i32,
                if matches!(panel.view, View::Diagnostics) {
                    "Копировать полностью"
                } else {
                    "Копировать"
                },
                if matches!(panel.view, View::Public(_)) {
                    14
                } else {
                    158
                },
                h - 46,
                186,
            );
            if matches!(panel.view, View::Diagnostics) {
                panel.button(PUBLIC as i32, "Для отчёта…", 351, h - 46, 114);
                panel.button(TEST as i32, "Проверить уведомление", 472, h - 46, 170);
            }
            if matches!(panel.view, View::Summary | View::Ranked) {
                panel.button(
                    RANK as i32,
                    if matches!(panel.view, View::Ranked) {
                        "По группам"
                    } else {
                        "По остроте состояния"
                    },
                    351,
                    h - 46,
                    200,
                );
            }
            panel.button(IDCANCEL, "Закрыть", w - 134, h - 46, 120);
        }
        panel.layout();
        crate::theme::apply(window, name(&e.cfg.doc["Theme"]));
        if !cfg!(test) {
            unsafe {
                ShowWindow(window, SW_SHOW);
                SetForegroundWindow(window);
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(GetDlgItem(
                    window, focus,
                ));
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
                match s.kind {
                    Kind::Net => "% полосы в более загруженном направлении",
                    Kind::Free => "% занятого места",
                    Kind::Ram | Kind::Vram => "% объёма памяти",
                    _ => "загрузка в %",
                }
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
        let len = unsafe { GetWindowTextLengthW(GetDlgItem(self.window, id)) } + 1;
        let mut buf = vec![0; len as usize];
        let n = unsafe { GetDlgItemTextW(self.window, id, buf.as_mut_ptr(), len) };
        String::from_utf16_lossy(&buf[..n as usize])
    }
    pub fn refresh(&mut self, e: &Engine, tray: &Tray) {
        let text = match &self.view {
            View::Summary | View::Ranked => summary(e, matches!(self.view, View::Ranked)),
            View::Diagnostics => {
                self.report = format!(
                    "{}\r\n{}",
                    process_stats(e.started),
                    Redactor::report(e, true).replace('\n', "\r\n")
                );
                diagnostic(e, tray)
            }
            View::Public(text) => text.clone(),
            _ => return,
        };
        unsafe {
            SetWindowTextW(GetDlgItem(self.window, TEXT), wide(&text).as_ptr());
        }
    }
    pub fn command(&mut self, cmd: usize, e: &mut Engine, tray: &Tray) -> bool {
        const SAVE_CONFIRMED: usize = 0x10000;
        match cmd {
            REFRESH => self.refresh(e, tray),
            RANK => {
                self.view = if matches!(self.view, View::Summary) {
                    View::Ranked
                } else {
                    View::Summary
                };
                self.refresh(e, tray);
                self.set(
                    RANK as i32,
                    if matches!(self.view, View::Ranked) {
                        "По группам"
                    } else {
                        "По остроте состояния"
                    },
                );
            }
            20..=23 if matches!(self.view, View::Appearance(_)) => {
                if cmd == COLOR as usize {
                    let hwnd = self.window;
                    let current = self.draft.background.unwrap_or(self.draft.normal);
                    crate::app::modal(
                        move || crate::menu::choose(hwnd, current),
                        move |app, result| {
                            if let Some(panel) = app.panel.as_mut().filter(|p| p.window == hwnd)
                                && let Some(color) = result
                            {
                                panel.draft.background = Some(color);
                                panel.preview();
                            }
                        },
                    );
                    return false;
                } else if cmd == RESET as usize {
                    self.draft.background = None;
                    self.send(INK, CB_SETCURSEL, 0, 0);
                }
                self.preview();
            }
            COPY => {
                let ok = crate::menu::copy_text(self.window, &self.text(TEXT));
                self.set(
                    COPY as i32,
                    if ok {
                        "Скопировано"
                    } else {
                        "Буфер занят, повторите"
                    },
                );
            }
            PUBLIC if matches!(self.view, View::Diagnostics) => {
                if let Some(p) = Self::open(View::Public(self.report.clone()), e, tray) {
                    *self = p;
                }
            }
            2 => return true,
            1 | SAVE_CONFIRMED => {
                if let View::Appearance(id) = &self.view {
                    let values = self.edits();
                    if values.is_empty() {
                        return true;
                    }
                    if e.cfg.change(id, &values).is_ok() {
                        e.reload(true);
                        return true;
                    }
                    crate::menu::info(
                        self.window,
                        "Не удалось сохранить TrayMon.json. Черновик оставлен открытым.",
                    );
                }
                if let View::Change(id, mode) = &self.view {
                    let Some(slot) = e.monitor.slot(id) else {
                        return true;
                    };
                    let inputs = [self.text(TEXT), self.text(SECOND)];
                    if let Some(values) = thresholds(slot.kind, *mode, &inputs[0], &inputs[1]) {
                        // Only replay the edited fields onto the latest file. Unedited thresholds
                        // remain automatic, even while the drive changes its own limits.
                        let edits: Vec<_> = values
                            .into_iter()
                            .enumerate()
                            .filter_map(|(i, v)| (inputs[i].trim() != self.inputs[i]).then_some(v))
                            .collect();
                        if edits.is_empty() {
                            return true;
                        }
                        let limits = *mode == Edit::Limits;
                        if limits
                            && matches!(
                                slot.kind,
                                Kind::Cpu | Kind::Ram | Kind::Vram | Kind::Gpu | Kind::Free
                            )
                            && edits
                                .iter()
                                .any(|(_, v)| v.as_f64().is_some_and(|n| n > 100.))
                            && cmd != SAVE_CONFIRMED
                        {
                            let hwnd = self.window;
                            crate::app::modal(
                                move || {
                                    crate::menu::confirm(
                                        hwnd,
                                        "Порог выше 100 % недостижим. Сохранить его?",
                                    )
                                },
                                move |app, yes| {
                                    if yes {
                                        app.panel_command(hwnd, SAVE_CONFIRMED);
                                    }
                                },
                            );
                            return false;
                        }
                        let default =
                            limits.then(|| slot.data.limits.unwrap_or(slot.kind.defaults()));
                        if let Err(err) =
                            e.cfg
                                .commit_checked(id, &edits, *mode == Edit::Label, default)
                        {
                            if limits || *mode == Edit::Gigabytes {
                                crate::menu::info(
                                    self.window,
                                    &format!("Пороги не сохранены. {err}"),
                                );
                                return false;
                            }
                            crate::menu::info(
                                self.window,
                                "Не удалось сохранить TrayMon.json. Изменения действуют в памяти.",
                            );
                        }
                        e.reload(true);
                        return true;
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
