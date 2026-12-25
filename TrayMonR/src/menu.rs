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
    Appearance(String),
    CopyKey(String),
    Visibility,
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
    themed: bool,
}
fn caption(s: &str) -> Vec<u16> {
    wide(&s.replace('&', "&&"))
}

impl Menu {
    fn item(&mut self, menu: HMENU, title: &str, checked: bool, action: Action) {
        let flags = MF_STRING | if checked { MF_CHECKED } else { 0 };
        unsafe {
            if AppendMenuW(menu, flags, self.items.len() + 1, caption(title).as_ptr()) == 0 {
                return;
            }
            self.items.push(action);
            if self.themed {
                crate::theme::item(menu, title, checked, false);
            }
        }
    }
    fn sub(&self, menu: HMENU, title: &str) -> HMENU {
        unsafe {
            let child = CreatePopupMenu();
            if child.is_null() {
                return child;
            }
            if AppendMenuW(menu, MF_POPUP, child as usize, caption(title).as_ptr()) == 0 {
                DestroyMenu(child);
                return null_mut();
            }
            if self.themed {
                crate::theme::item(menu, title, false, true);
            }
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
        self.item(m, "Оформление…", false, Appearance(id.clone()));
        self.item(m, "Переименовать…", false, Edit(id.clone(), Edit::Label));
        self.item(
            m,
            "Копировать локальный ключ TrayMon.json",
            false,
            CopyKey(id.clone()),
        );
        let colors = self.sub(m, "Быстрый выбор цвета");
        self.item(colors, "Цвет плашки…", false, Color(id.clone()));
        let digits = self.sub(colors, "Цвет цифр");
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
        self.item(
            colors,
            "Вернуть исходные цвета",
            false,
            Reset(id.clone(), false),
        );
        self.sep(m);
        if k.ranked() || k == Kind::Worst {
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
                        (if v["Alerts"] == false {
                            "off"
                        } else {
                            name(&v["Stall"]).unwrap_or("alarm")
                        }) == value,
                        Set(id.clone(), "Stall", json!(value)),
                    );
                }
            } else if k != Kind::Worst {
                let (w, c) = s.limits(cfg);
                let hint = if k.inverted() {
                    format!("заряд {} / {} %", 100. - w, 100. - c)
                } else {
                    format!("{w} / {c} {}", if k.unit() == "°C" { "°C" } else { "%" })
                };
                self.item(
                    m,
                    &format!("Пороги… ({hint})"),
                    false,
                    Edit(id.clone(), Edit::Limits),
                );
                let (w, c) = s.data.limits.unwrap_or(k.defaults());
                let reset = if k == Kind::Disk {
                    format!(
                        "{} ({w}/{c} °C)",
                        if s.data.limits.is_some() {
                            "Использовать пороги накопителя"
                        } else {
                            "Вернуть встроенные пороги"
                        }
                    )
                } else {
                    "Вернуть встроенные пороги".into()
                };
                self.item(
                    m,
                    &reset,
                    v["Warn"].is_null() && v["Crit"].is_null(),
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
            if !k.fan() {
                let enabled = v["Alerts"].as_bool().unwrap_or(true);
                self.item(
                    m,
                    if k == Kind::Battery
                        && s.data
                            .power
                            .as_ref()
                            .is_some_and(|p| p.battery == Some(false))
                    {
                        "Пороговые тревоги (при питании от сети приостановлены)"
                    } else {
                        "Пороговые тревоги"
                    },
                    enabled,
                    Set(
                        id.clone(),
                        "Alerts",
                        if enabled {
                            json!(false)
                        } else {
                            serde_json::Value::Null
                        },
                    ),
                );
            }
        }
        if k.ranked() || k == Kind::Worst {
            self.item(
                m,
                if v["Alerts"] == false || v["Stall"] == "off" {
                    "Уведомлять при переходе в красный (порог выключен)"
                } else {
                    "Уведомлять при переходе в красный"
                },
                s.notify(cfg),
                Set(
                    id.clone(),
                    "NotifyOnCritical",
                    if s.notify(cfg) != k.notify() {
                        serde_json::Value::Null
                    } else {
                        json!(!s.notify(cfg))
                    },
                ),
            );
        }
        self.item(
            m,
            "Источник обязателен",
            s.required(cfg),
            Set(
                id.clone(),
                "Required",
                if s.required(cfg) {
                    serde_json::Value::Null
                } else {
                    json!(true)
                },
            ),
        );
    }
}

pub fn popup(hwnd: HWND, pt: POINT, id: u8, e: &Engine, provider: bool, task: &serde_json::Value) {
    let Some(s) = e.monitor.slots.iter().find(|s| s.suffix == Some(id)) else {
        return;
    };
    let mut m = Menu {
        items: vec![],
        themed: crate::theme::begin_menu(hwnd, name(&e.cfg.doc["Theme"])),
    };
    let root = unsafe { CreatePopupMenu() };
    if root.is_null() {
        return;
    }
    let current = m.sub(root, &format!("Настроить · {}", s.label(&e.cfg)));
    m.options(current, e, s);
    m.item(root, "Скрыть этот значок", false, Toggle(s.id.clone()));
    m.item(root, "Показывать значки…", false, Visibility);
    let settings = m.sub(root, "Настройки всех значков");
    for kind in KINDS {
        for slot in e.monitor.slots.iter().filter(|s| s.kind == kind) {
            let item = format!("{}   ·   {}", slot.label(&e.cfg), slot.reading_text());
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
            match task["state"].as_str() {
                Some("Foreign") => "Запускать при входе (задача другой установки)…",
                Some("Broken" | "Unreadable") => "Запускать при входе (проверьте диагностику)…",
                Some("Disabled") => "Запускать при входе (задача выключена)",
                _ => "Запускать при входе в Windows",
            },
            task["state"] == "Ours",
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
        m.item(program, "Удалить регистрацию…", false, Uninstall);
    }
    m.sep(root);
    m.item(root, "Выход", false, Exit);
    crate::app::modal(
        move || select(hwnd, pt, root, m),
        move |app, action| app.selected(Some(id), action),
    );
}
pub fn options(hwnd: HWND, pt: POINT, id: &str, e: &Engine) {
    let Some(slot) = e.monitor.slot(id) else {
        return;
    };
    let root = unsafe { CreatePopupMenu() };
    if root.is_null() {
        return;
    }
    let mut menu = Menu {
        items: vec![],
        themed: crate::theme::begin_menu(hwnd, name(&e.cfg.doc["Theme"])),
    };
    menu.options(root, e, slot);
    crate::app::modal(
        move || select(hwnd, pt, root, menu),
        |app, action| app.selected(None, action),
    );
}
fn select(hwnd: HWND, pt: POINT, root: HMENU, m: Menu) -> Option<Action> {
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

pub fn info(_hwnd: HWND, body: &str) {
    let text = body.to_owned();
    std::thread::spawn(move || notice(null_mut(), &text));
}

pub fn notice(hwnd: HWND, body: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(body).as_ptr(),
            wide("TrayMonR").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
pub fn copy_text(hwnd: HWND, id: &str) -> bool {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    let data = wide(id);
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        if h.is_null() {
            return false;
        }
        let dest = GlobalLock(h);
        if dest.is_null() {
            GlobalFree(h);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest.cast(), data.len());
        GlobalUnlock(h);
        if OpenClipboard(hwnd) == 0 {
            GlobalFree(h);
            return false;
        }
        // CF_UNICODETEXT. Ownership transfers to the clipboard only on success.
        let ok = EmptyClipboard() != 0 && !SetClipboardData(13, h).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(h);
        }
        ok
    }
}
pub fn confirm(hwnd: HWND, body: &str) -> bool {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(body).as_ptr(),
            wide("TrayMonR").as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
    }
}
pub fn about(e: &Engine) {
    info(
        null_mut(),
        &format!(
            "TrayMonR {}\nМонитор показателей компьютера в области уведомлений.\n\nИнтервал опроса {} мс. Показаны {} значка из {}.\nЛицензия MIT.",
            env!("CARGO_PKG_VERSION"),
            tick_ms(&e.cfg.doc),
            e.monitor.slots.iter().filter(|s| s.enabled(&e.cfg)).count(),
            e.monitor.slots.len()
        ),
    );
}
