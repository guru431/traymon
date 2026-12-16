use crate::{
    config::{Config, name},
    engine::Engine,
    model::{Alarm, Event, Slot},
    now, wide,
};
use std::{
    collections::BTreeMap,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
    core::GUID,
};

pub const CALLBACK: u32 = WM_APP + 10;

pub fn rgb(color: u32) -> u32 {
    color.swap_bytes() >> 8
}

pub fn auto_ink(bg: u32) -> u32 {
    let channel = |shift: u32| {
        let v = ((bg >> shift) & 255) as f64 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    if (luminance + 0.05).powi(2) > 0.0525 {
        0
    } else {
        0xffffff
    }
}

pub fn color(s: &Slot, cfg: &Config) -> u32 {
    name(&s.settings(cfg)["Color"])
        .and_then(|v| v.strip_prefix('#'))
        .filter(|s| s.len() == 6)
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .unwrap_or_else(|| s.kind.color())
}

#[derive(PartialEq, Eq)]
struct Face {
    text: String,
    level: Alarm,
    bg: u32,
    ink: Option<u32>,
    side: i32,
}

impl Face {
    fn new(s: &Slot, cfg: &Config, side: i32) -> Self {
        let bg = match s.level {
            Alarm::Normal => color(s, cfg),
            Alarm::Critical => 0xc43020,
            Alarm::Warning => 0xd6aa00,
            _ => 0x464646,
        };
        let ink = match name(&s.settings(cfg)["Ink"]) {
            Some("dark") => Some(0),
            Some("light") => Some(0xffffff),
            _ => None,
        };
        Self {
            text: s.text(),
            level: s.level,
            bg,
            ink,
            side,
        }
    }

    fn draw(&self) -> HICON {
        let n = self.side;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: n,
                biHeight: -n,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let ink = self.ink.unwrap_or_else(|| auto_ink(self.bg));
        let mut raw = null_mut();
        // A top-down 32-bit DIB gives GDI and the alpha pass the same row order.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return null_mut();
            }
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut raw, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return null_mut();
            }
            let previous = SelectObject(dc, bitmap);
            let len = (n * n) as usize;
            std::slice::from_raw_parts_mut(raw.cast::<u32>(), len).fill(self.bg);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, rgb(ink));
            let text = wide(&self.text);
            let family = wide("Segoe UI");
            let mut height = n * 9 / 10;
            loop {
                let font = CreateFontW(
                    -height,
                    0,
                    0,
                    0,
                    700,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    NONANTIALIASED_QUALITY as u32,
                    0,
                    family.as_ptr(),
                );
                let old = SelectObject(dc, font);
                let mut size = SIZE::default();
                GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32 - 1, &mut size);
                let fit = size.cx <= n || height <= n / 3;
                if fit {
                    let mut rect = RECT {
                        left: -n,
                        top: -n,
                        right: 2 * n,
                        bottom: 2 * n,
                    };
                    DrawTextW(
                        dc,
                        text.as_ptr(),
                        -1,
                        &mut rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
                SelectObject(dc, old);
                DeleteObject(font);
                if fit {
                    break;
                }
                height = (height * n / size.cx).min(height - 1).max(n / 3);
            }
            GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(raw.cast::<u32>(), len);
            for (i, pixel) in pixels.iter_mut().enumerate() {
                let (x, y) = (i as i32 % n, i as i32 / n);
                let corner = n / 4;
                if (self.level >= Alarm::Warning && n - 1 - x + y < corner)
                    || (self.level >= Alarm::Critical && x + n - 1 - y < corner)
                {
                    *pixel = ink;
                } else if x.min(n - 1 - x) + y.min(n - 1 - y) < n / 12 {
                    *pixel = 0;
                    continue;
                }
                *pixel |= 0xff000000;
            }
            SelectObject(dc, previous);
            let mask = CreateBitmap(n, n, 1, 1, null());
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                hbmColor: bitmap,
                hbmMask: mask,
                ..Default::default()
            });
            DeleteObject(mask);
            DeleteObject(bitmap);
            DeleteDC(dc);
            icon
        }
    }
}

fn copy<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut at = 0;
    for c in s.chars() {
        if at + c.len_utf16() >= N {
            break;
        }
        at += c.encode_utf16(&mut dst[at..]).len();
    }
    dst[at] = 0;
}

fn data(hwnd: HWND, id: u8, guid: bool) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: id.into(),
        uCallbackMessage: CALLBACK,
        ..Default::default()
    };
    if guid {
        d.uFlags = NIF_GUID;
        d.guidItem = GUID::from_u128(0x6f2a1c40_9d3b_4f7e_a1c2_7c9e5b000000 | id as u128);
    }
    d
}
fn rect(hwnd: HWND, id: u8, guid: bool) -> Option<RECT> {
    let d = data(hwnd, id, guid);
    let key = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: id.into(),
        guidItem: d.guidItem,
    };
    let mut r = RECT::default();
    (unsafe { Shell_NotifyIconGetRect(&key, &mut r) } == 0).then_some(r)
}
fn size(hwnd: HWND, id: u8, guid: bool) -> i32 {
    unsafe {
        let window = rect(hwnd, id, guid)
            .map(|r| {
                WindowFromPoint(POINT {
                    x: r.left + 1,
                    y: r.top + 1,
                })
            })
            .unwrap_or(hwnd);
        let dpi = GetDpiForWindow(window);
        GetSystemMetricsForDpi(SM_CXSMICON, dpi.max(96)).clamp(16, 128)
    }
}
#[derive(Default)]
struct Icon {
    face: Option<Face>,
    side: i32,
    sent: String,
    tip: String,
    hover: u64,
    retry: u64,
    failures: u64,
    guid: bool,
    added: bool,
}
pub struct Tray {
    hwnd: HWND,
    icons: BTreeMap<u8, Icon>,
    measure: bool,
    pub renders: u64,
    pub calls: u64,
    pub errors: usize,
}

fn send(cmd: u32, d: &NOTIFYICONDATAW, calls: &mut u64) -> bool {
    *calls += 1;
    unsafe { Shell_NotifyIconW(cmd, d) != 0 }
}

impl Tray {
    pub fn new(hwnd: HWND, measure: bool) -> Self {
        Self {
            hwnd,
            measure,
            icons: BTreeMap::new(),
            renders: 0,
            calls: 0,
            errors: 0,
        }
    }
    pub fn carriers(&self) -> Vec<u8> {
        self.icons
            .iter()
            .filter_map(|(&k, v)| v.added.then_some(k))
            .collect()
    }
    pub fn invalidate(&mut self, explorer_restart: bool) {
        for icon in self.icons.values_mut() {
            icon.side = 0;
            icon.face = None;
            if explorer_restart {
                icon.added = false;
                icon.retry = 0;
                icon.guid = !self.measure;
            }
        }
    }
    pub fn update(&mut self, e: &Engine) {
        self.icons.retain(|&id, icon| {
            if e.monitor
                .slots
                .iter()
                .any(|s| s.suffix == Some(id) && s.enabled(&e.cfg))
            {
                return true;
            }
            if icon.added {
                send(NIM_DELETE, &data(self.hwnd, id, icon.guid), &mut self.calls);
            }
            false
        });
        let at = now();
        for s in e.monitor.slots.iter().filter(|s| s.enabled(&e.cfg)) {
            let id = s.suffix.unwrap();
            let icon = self.icons.entry(id).or_insert_with(|| Icon {
                guid: !self.measure,
                ..Default::default()
            });
            if at < icon.retry {
                continue;
            }
            if icon.side == 0 {
                icon.side = size(self.hwnd, id, icon.guid);
            }
            let face = Face::new(s, &e.cfg, icon.side);
            icon.tip = e.tip(s);
            if icon.added && icon.face.as_ref() == Some(&face) {
                if at.saturating_sub(icon.hover) < 4000 && icon.sent != icon.tip {
                    let mut d = data(self.hwnd, id, icon.guid);
                    d.uFlags |= NIF_TIP | NIF_SHOWTIP;
                    copy(&mut d.szTip, &icon.tip);
                    if send(NIM_MODIFY, &d, &mut self.calls) {
                        icon.sent.clone_from(&icon.tip);
                    }
                }
                continue;
            }
            let handle = face.draw();
            self.renders += 1;
            if handle.is_null() {
                self.errors += 1;
                continue;
            }
            let mut d = data(self.hwnd, id, icon.guid);
            d.hIcon = handle;
            d.uFlags |= NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
            copy(&mut d.szTip, &icon.tip);
            if icon.added && !send(NIM_MODIFY, &d, &mut self.calls) {
                icon.added = false;
            }
            if !icon.added {
                icon.added = send(NIM_ADD, &d, &mut self.calls);
                if !icon.added && icon.guid {
                    d.uFlags &= !NIF_GUID;
                    icon.added = send(NIM_ADD, &d, &mut self.calls);
                    if icon.added {
                        icon.guid = false;
                    }
                }
                if icon.added {
                    d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                    send(NIM_SETVERSION, &d, &mut self.calls);
                    icon.side = 0;
                }
            }
            unsafe {
                DestroyIcon(handle);
            }
            if icon.added {
                icon.face = Some(face);
                icon.sent.clone_from(&icon.tip);
                icon.failures = 0;
            } else {
                self.errors += 1;
                icon.failures += 1;
                icon.retry = at + (icon.failures * 2000).min(60000);
            }
        }
    }
    pub fn hover(&mut self, id: u8) {
        let Some(icon) = self.icons.get_mut(&id) else {
            return;
        };
        icon.hover = now();
        if icon.sent == icon.tip || !icon.added {
            return;
        }
        let mut d = data(self.hwnd, id, icon.guid);
        d.uFlags |= NIF_TIP | NIF_SHOWTIP;
        copy(&mut d.szTip, &icon.tip);
        if send(NIM_MODIFY, &d, &mut self.calls) {
            icon.sent.clone_from(&icon.tip);
        }
    }
    pub fn anchor(&self, id: u8) -> POINT {
        if let Some(icon) = self.icons.get(&id)
            && let Some(r) = rect(self.hwnd, id, icon.guid)
        {
            return POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
        }
        let mut pt = POINT::default();
        unsafe {
            GetCursorPos(&mut pt);
        }
        pt
    }
    pub fn focus(&mut self, id: u8) {
        if let Some(icon) = self.icons.get(&id) {
            send(
                NIM_SETFOCUS,
                &data(self.hwnd, id, icon.guid),
                &mut self.calls,
            );
        }
    }
    pub fn notify(&mut self, event: &Event) {
        if let Some((&id, icon)) = self.icons.iter().find(|(_, i)| i.added) {
            let mut d = data(self.hwnd, id, icon.guid);
            d.uFlags |= NIF_INFO;
            d.dwInfoFlags = match event.level {
                Alarm::Critical => NIIF_ERROR,
                Alarm::Warning => NIIF_WARNING,
                _ => NIIF_INFO,
            };
            copy(&mut d.szInfoTitle, "TrayMon");
            copy(&mut d.szInfo, &event.text);
            send(NIM_MODIFY, &d, &mut self.calls);
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        for (&id, icon) in &self.icons {
            if icon.added {
                send(NIM_DELETE, &data(self.hwnd, id, icon.guid), &mut self.calls);
            }
        }
    }
}
