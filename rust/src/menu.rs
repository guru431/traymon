use crate::{
    config::{name, tick_ms},
    engine::Engine,
    model::{KINDS, Kind, Slot},
    tray, wide,
};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Controls::Dialogs::*, WindowsAndMessaging::*},
};

pub enum Action {
    Toggle(String),
    Set(String, &'static str, serde_json::Value),
    Reset(String, bool),
    Color(String),
    Edit(String, Edit),
    Summary,
    Diagnostics,
    Refresh,
    Reload,
    Open,
    Autostart,
    Shortcut,
    Uninstall,
    About,
    Exit,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Label,
    Limits,
    Gigabytes,
}
use Action::*;
use serde_json::json;

struct Menu {
    items: Vec<Action>,
}
fn caption(s: &str) -> Vec<u16> {
    wide(&s.replace('&', "&&"))
}

impl Menu {
    fn item(&mut self, menu: HMENU, title: &str, checked: bool, action: Action) {
        self.items.push(action);
        let flags = MF_STRING | if checked { MF_CHECKED } else { 0 };
        unsafe {
            AppendMenuW(menu, flags, self.items.len(), caption(title).as_ptr());
        }
    }
    fn sub(&self, menu: HMENU, title: &str) -> HMENU {
        unsafe {
            let child = CreatePopupMenu();
            AppendMenuW(menu, MF_POPUP, child as usize, caption(title).as_ptr());
            child
        }
    }
    fn sep(&self, menu: HMENU) {
        unsafe {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }
    }
    fn options(&mut self, m: HMENU, e: &Engine, s: &Slot) {
        let cfg = &e.cfg;
        let v = s.settings(cfg);
        let id = &s.id;
        let k = s.kind;
        self.item(m, "Цвет плашки…", false, Color(id.clone()));
        let digits = self.sub(m, "Цвет цифр");
        for (title, value) in [
            ("Авто", None),
            ("Светлые", Some("light")),
            ("Тёмные", Some("dark")),
        ] {
            self.item(
                digits,
                title,
                name(&v["Ink"]) == value,
                Set(id.clone(), "Ink", json!(value)),
            );
        }
        self.item(m, "Вернуть исходные цвета", false, Reset(id.clone(), false));
        self.item(m, "Переименовать…", false, Edit(id.clone(), Edit::Label));
        self.sep(m);
        if k.ranked() {
            if k.fan() {
                let mode = self.sub(m, "При остановке");
                for (title, value) in [
                    ("Любая остановка", "alarm"),
                    ("Разрешить штатную остановку", "zero-ok"),
                    ("Только наблюдение", "off"),
                ] {
                    self.item(
                        mode,
                        title,
                        name(&v["Stall"]).unwrap_or("alarm") == value,
                        Set(id.clone(), "Stall", json!(value)),
                    );
                }
            } else {
                self.item(m, "Пороги…", false, Edit(id.clone(), Edit::Limits));
                self.item(
                    m,
                    if k == Kind::Disk {
                        "Использовать пороги накопителя"
                    } else {
                        "Вернуть встроенные пороги"
                    },
                    false,
                    Reset(id.clone(), true),
                );
                if k == Kind::Free {
                    self.item(
                        m,
                        "Порог по остатку в ГБ…",
                        false,
                        Edit(id.clone(), Edit::Gigabytes),
                    );
                }
            }
            let enabled = v["Alerts"].as_bool().unwrap_or(true);
            self.item(
                m,
                "Пороговые тревоги",
                enabled,
                Set(id.clone(), "Alerts", json!(!enabled)),
            );
        }
        if k.ranked() || k == Kind::Worst {
            self.item(
                m,
                "Уведомлять при переходе в красный",
                s.notify(cfg),
                Set(id.clone(), "NotifyOnCritical", json!(!s.notify(cfg))),
            );
        }
        if k != Kind::Worst {
            self.item(
                m,
                "Источник обязателен",
                s.required(cfg),
                Set(id.clone(), "Required", json!(!s.required(cfg))),
            );
        }
    }
}

pub fn popup(
    hwnd: HWND,
    pt: POINT,
    id: u8,
    e: &Engine,
    provider: bool,
    autostart: bool,
) -> Option<Action> {
    let s = e.monitor.slots.iter().find(|s| s.suffix == Some(id))?;
    let mut m = Menu { items: vec![] };
    let root = unsafe { CreatePopupMenu() };
    if root.is_null() {
        return None;
    }
    let current = m.sub(root, &format!("Настроить · {}", s.label(&e.cfg)));
    m.options(current, e, s);
    m.item(root, "Скрыть этот значок", false, Toggle(s.id.clone()));
    let icons = m.sub(root, "Показывать значки");
    let settings = m.sub(root, "Настройки всех значков");
    for kind in KINDS {
        for slot in e.monitor.slots.iter().filter(|s| s.kind == kind) {
            let item = format!(
                "{}   ·   {} {}",
                slot.label(&e.cfg),
                slot.text(),
                slot.unit()
            );
            m.item(icons, &item, slot.enabled(&e.cfg), Toggle(slot.id.clone()));
            let sub = m.sub(settings, &item);
            m.options(sub, e, slot);
        }
    }
    m.sep(root);
    m.item(root, "Сводка…", false, Summary);
    m.item(root, "Опросить фоновые датчики сейчас", false, Refresh);
    let program = m.sub(root, "Программа");
    if provider {
        m.item(
            program,
            "Запускать при входе в Windows",
            autostart,
            Autostart,
        );
        m.item(program, "Создать ярлык на рабочем столе", false, Shortcut);
        m.sep(program);
    }
    m.item(program, "Настройки в файле…", false, Open);
    m.item(program, "Перечитать настройки", false, Reload);
    m.item(program, "Диагностика…", false, Diagnostics);
    m.item(program, "О программе…", false, About);
    if provider {
        m.item(program, "Удалить регистрацию TrayMon…", false, Uninstall);
    }
    m.sep(root);
    m.item(root, "Выход", false, Exit);
    let choice = unsafe {
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            root,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(root);
        command
    };
    if choice <= 0 {
        None
    } else {
        m.items.into_iter().nth(choice as usize - 1)
    }
}

pub fn choose(hwnd: HWND, color: u32) -> Option<u32> {
    let mut palette = [0u32; 16];
    for (p, k) in palette.iter_mut().zip(KINDS) {
        *p = tray::rgb(k.color());
    }
    let mut dlg = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: tray::rgb(color),
        lpCustColors: palette.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    (unsafe { ChooseColorW(&mut dlg) } != 0).then(|| tray::rgb(dlg.rgbResult))
}

pub fn info(hwnd: HWND, body: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(body).as_ptr(),
            wide("TrayMon · Rust").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
pub fn confirm(hwnd: HWND, body: &str) -> bool {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(body).as_ptr(),
            wide("TrayMon · Rust").as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
    }
}
pub fn about(e: &Engine) {
    info(
        null_mut(),
        &format!(
            "TrayMon · Rust {}\nМонитор показателей компьютера в области уведомлений.\n\nИнтервал опроса {} мс. Показаны {} значка из {}.\nЛицензия MIT.",
            env!("CARGO_PKG_VERSION"),
            tick_ms(&e.cfg.doc),
            e.monitor.slots.iter().filter(|s| s.enabled(&e.cfg)).count(),
            e.monitor.slots.len()
        ),
    );
}
