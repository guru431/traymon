//! All UI runs on the message thread. Keep WM_DRAWITEM independent of App borrows.
use crate::{tray::rgb, wide};
use std::cell::RefCell;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Accessibility::*, Controls::*, HiDpi::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    fg: u32,
    selected: u32,
    border: u32,
}
fn palette(hwnd: HWND) -> Option<Palette> {
    match unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } {
        1 => Some(Palette {
            bg: 0xffffff,
            fg: 0,
            selected: rgb(0xd7e8fa),
            border: 0xc0c0c0,
        }),
        2 => Some(Palette {
            bg: 0x202020,
            fg: 0xf5f5f5,
            selected: rgb(0x3c4b5f),
            border: 0x808080,
        }),
        _ => None,
    }
}
pub fn apply(hwnd: HWND, theme: Option<&str>) {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        let system = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        ) == 0
            || hc.dwFlags & HCF_HIGHCONTRASTON != 0;
        let mode = if system {
            0
        } else {
            match theme {
                Some("light") => 1,
                Some("dark") => 2,
                _ => 0,
            }
        };
        if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != mode {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, mode);
            let mut child = GetWindow(hwnd, GW_CHILD);
            while !child.is_null() {
                let mut class = [0; 32];
                let n = GetClassNameW(child, class.as_mut_ptr(), 32);
                if String::from_utf16_lossy(&class[..n as usize]).eq_ignore_ascii_case("button") {
                    let style = GetWindowLongPtrW(child, GWL_STYLE) as i32 & BS_TYPEMASK;
                    if matches!(style, BS_PUSHBUTTON | BS_DEFPUSHBUTTON | BS_OWNERDRAW) {
                        let new = if mode != 0 {
                            BS_OWNERDRAW
                        } else if GetDlgCtrlID(child) == IDOK {
                            BS_DEFPUSHBUTTON
                        } else {
                            BS_PUSHBUTTON
                        };
                        SendMessageW(child, BM_SETSTYLE, new as usize, 1);
                    }
                }
                child = GetWindow(child, GW_HWNDNEXT);
            }
            RedrawWindow(
                hwnd,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }
}

struct Caption {
    label: Vec<u16>,
    checked: bool,
    submenu: bool,
}
thread_local! {static CAPTIONS:RefCell<Vec<Caption>>=const{RefCell::new(Vec::new())};}

pub fn begin_menu(hwnd: HWND, theme: Option<&str>) -> bool {
    apply(hwnd, theme);
    CAPTIONS.with_borrow_mut(Vec::clear);
    palette(hwnd).is_some()
}
pub fn item(menu: HMENU, title: &str, checked: bool, submenu: bool) {
    let count = unsafe { GetMenuItemCount(menu) };
    if count <= 0 {
        return;
    }
    let index = CAPTIONS.with_borrow_mut(|v| {
        v.push(Caption {
            label: wide(title),
            checked,
            submenu,
        });
        v.len()
    });
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_DATA | MIIM_FTYPE,
        fType: MFT_OWNERDRAW,
        dwItemData: index,
        ..Default::default()
    };
    if unsafe { SetMenuItemInfoW(menu, (count - 1) as u32, 1, &info) } == 0 {
        CAPTIONS.with_borrow_mut(Vec::pop);
    }
}

fn brush(dc: HDC, color: u32) -> HBRUSH {
    unsafe {
        SetDCBrushColor(dc, color);
        GetStockObject(DC_BRUSH) as HBRUSH
    }
}

pub fn paint(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let p = palette(hwnd)?;
    unsafe {
        match msg {
            WM_ERASEBKGND => {
                let mut area = RECT::default();
                GetClientRect(hwnd, &mut area);
                FillRect(w as HDC, &area, brush(w as HDC, p.bg));
                Some(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
                let dc = w as HDC;
                SetTextColor(dc, p.fg);
                SetBkColor(dc, p.bg);
                Some(brush(dc, p.bg) as isize)
            }
            WM_MEASUREITEM if l != 0 && w == 0 => {
                let item = &mut *(l as *mut MEASUREITEMSTRUCT);
                CAPTIONS.with_borrow(|items| {
                    let caption = items.get(item.itemData.checked_sub(1)?)?;
                    let dc = GetDC(hwnd);
                    let mut size = SIZE::default();
                    GetTextExtentPoint32W(
                        dc,
                        caption.label.as_ptr(),
                        caption.label.len() as i32 - 1,
                        &mut size,
                    );
                    ReleaseDC(hwnd, dc);
                    let dpi = GetDpiForWindow(hwnd).max(96);
                    item.itemWidth = ((size.cx as u32 + 64) * dpi / 96)
                        .min(GetSystemMetrics(SM_CXSCREEN) as u32 * 3 / 4);
                    item.itemHeight = 28 * dpi / 96;
                    Some(1)
                })
            }
            WM_DRAWITEM if l != 0 => {
                let item = &*(l as *const DRAWITEMSTRUCT);
                let dc = item.hDC;
                let mut r = item.rcItem;
                let back = if item.itemState & ODS_SELECTED != 0 {
                    p.selected
                } else {
                    p.bg
                };
                let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
                if !matches!(item.CtlType, ODT_MENU | ODT_BUTTON) {
                    return None;
                }
                FillRect(dc, &r, brush(dc, back));
                SetTextColor(dc, p.fg);
                SetBkMode(dc, TRANSPARENT as i32);
                if item.CtlType == ODT_BUTTON {
                    FrameRect(dc, &r, brush(dc, p.border));
                    let mut b = [0; 160];
                    GetWindowTextW(item.hwndItem, b.as_mut_ptr(), 160);
                    DrawTextW(dc, b.as_ptr(), -1, &mut r, flags | DT_CENTER);
                    if item.itemState & ODS_FOCUS != 0 {
                        InflateRect(&mut r, -3, -3);
                        DrawFocusRect(dc, &r);
                    }
                    return Some(1);
                }
                CAPTIONS.with_borrow(|items| {
                    let c = items.get(item.itemData.checked_sub(1)?)?;
                    let side = r.bottom - r.top;
                    if c.checked {
                        let mut mark = RECT {
                            right: r.left + side,
                            ..r
                        };
                        DrawTextW(dc, wide("✓").as_ptr(), -1, &mut mark, flags | DT_CENTER);
                    }
                    if c.submenu {
                        let mut arrow = RECT {
                            left: r.right - side,
                            ..r
                        };
                        DrawTextW(dc, wide("›").as_ptr(), -1, &mut arrow, flags | DT_CENTER);
                    }
                    r.left += side;
                    r.right -= side;
                    DrawTextW(dc, c.label.as_ptr(), -1, &mut r, flags | DT_END_ELLIPSIS);
                    Some(1)
                })
            }
            _ => None,
        }
    }
}
