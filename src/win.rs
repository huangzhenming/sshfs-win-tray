//! Thin helpers over raw Win32: building forms out of standard controls, a
//! small light theme (colours, fonts, owner-drawn buttons), modal dialogs,
//! file/folder pickers and DPAPI.

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const APP: &str = "sshfs-win-tray";

/// Palette (COLORREF, 0x00BBGGRR).
pub mod color {
    const fn rgb(r: u32, g: u32, b: u32) -> u32 {
        r | g << 8 | b << 16
    }
    pub const BG: u32 = rgb(0xff, 0xff, 0xff);
    pub const TEXT: u32 = rgb(0x1f, 0x23, 0x28);
    pub const MUTED: u32 = rgb(0x65, 0x6d, 0x76);
    pub const BORDER: u32 = rgb(0xd0, 0xd7, 0xde);
    pub const HOVER: u32 = rgb(0xf3, 0xf4, 0xf6);
    pub const PRESSED: u32 = rgb(0xe6, 0xe8, 0xeb);
    pub const DISABLED: u32 = rgb(0x8c, 0x95, 0x9f);
    pub const ACCENT: u32 = rgb(0x2f, 0x6f, 0xdf);
    pub const ACCENT_HOVER: u32 = rgb(0x3d, 0x7d, 0xec);
    pub const ACCENT_PRESSED: u32 = rgb(0x25, 0x58, 0xb5);
    pub const ACCENT_DISABLED: u32 = rgb(0xa9, 0xc3, 0xef);
    pub const SUCCESS: u32 = rgb(0x1a, 0x7f, 0x37);
    pub const WARNING: u32 = rgb(0x9a, 0x67, 0x00);
    pub const DANGER: u32 = rgb(0xcf, 0x22, 0x2e);
    pub const LOG_BG: u32 = rgb(0x1e, 0x1e, 0x1e);
    pub const LOG_TEXT: u32 = rgb(0xd4, 0xd4, 0xd4);
}

/// Static control styles (not exported by windows-sys without extra features).
pub const SS_NOPREFIX: u32 = 0x80;
const SS_ENDELLIPSIS: u32 = 0x4000;
const SS_PATHELLIPSIS: u32 = 0x8000;

/// How a control is coloured, stored in its GWLP_USERDATA.
pub const ROLE_MUTED: isize = 1;
pub const ROLE_LOG: isize = 2;
pub const ROLE_PRIMARY: isize = 3;

pub fn set_role(h: HWND, role: isize) {
    unsafe { SetWindowLongPtrW(h, GWLP_USERDATA, role) };
}

fn role(h: HWND) -> isize {
    unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn copy_wide(dst: &mut [u16], s: &str) {
    let src: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..src.len()].copy_from_slice(&src);
    dst[src.len()] = 0;
}

pub fn message_box(owner: HWND, text: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(owner, wide(text).as_ptr(), wide(APP).as_ptr(), flags) }
}

pub fn hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(null()) }
}

pub fn get_text(h: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(h);
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn set_text(h: HWND, s: &str) {
    if get_text(h) != s {
        unsafe {
            SetWindowTextW(h, wide(s).as_ptr());
            InvalidateRect(h, null(), 1);
        }
    }
}

pub fn item(dlg: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(dlg, id) }
}

pub fn item_text(dlg: HWND, id: i32) -> String {
    get_text(item(dlg, id)).trim().to_string()
}

pub fn is_checked(dlg: HWND, id: i32) -> bool {
    unsafe { SendMessageW(item(dlg, id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}

pub fn enable(dlg: HWND, id: i32, on: bool) {
    unsafe { EnableWindow(item(dlg, id), on as i32) };
}

pub fn show(dlg: HWND, id: i32, on: bool) {
    unsafe { ShowWindow(item(dlg, id), if on { SW_SHOW } else { SW_HIDE }) };
}

pub fn focus(h: HWND) {
    unsafe { SetFocus(h) };
}

thread_local! {
    static DPI: Cell<i32> = const { Cell::new(0) };
    static FONTS: RefCell<Vec<(&'static str, i32, i32, HFONT)>> = const { RefCell::new(Vec::new()) };
    static BRUSHES: RefCell<Vec<(u32, HBRUSH)>> = const { RefCell::new(Vec::new()) };
    static HOT: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub fn screen_dpi() -> i32 {
    DPI.with(|d| {
        if d.get() == 0 {
            unsafe {
                let dc = GetDC(null_mut());
                d.set(GetDeviceCaps(dc, LOGPIXELSY as i32));
                ReleaseDC(null_mut(), dc);
            }
        }
        d.get()
    })
}

pub fn scale(v: i32) -> i32 {
    v * screen_dpi() / 96
}

/// A cached font: `face` "" = system message font (Segoe UI), size in points.
pub fn font(face: &'static str, pt: i32, weight: i32) -> HFONT {
    FONTS.with(|f| {
        if let Some(e) = f.borrow().iter().find(|e| e.0 == face && e.1 == pt && e.2 == weight) {
            return e.3;
        }
        let h = unsafe {
            let mut m: NONCLIENTMETRICSW = std::mem::zeroed();
            m.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
            SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, m.cbSize, &mut m as *mut _ as *mut _, 0);
            let mut lf = m.lfMessageFont;
            lf.lfHeight = -pt * screen_dpi() / 72;
            lf.lfWeight = weight;
            if !face.is_empty() {
                copy_wide(&mut lf.lfFaceName, face);
            }
            CreateFontIndirectW(&lf)
        };
        f.borrow_mut().push((face, pt, weight, h));
        h
    })
}

pub fn ui_font() -> HFONT {
    font("", 9, 400)
}

pub fn brush(c: u32) -> HBRUSH {
    BRUSHES.with(|b| {
        if let Some(e) = b.borrow().iter().find(|e| e.0 == c) {
            return e.1;
        }
        let h = unsafe { CreateSolidBrush(c) };
        b.borrow_mut().push((c, h));
        h
    })
}

/// Colours static/check-box/read-only-edit backgrounds and draws owner-drawn
/// buttons. Call first from every window procedure that hosts controls.
pub unsafe fn theme_message(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let (hdc, ctrl) = (wp as HDC, lp as HWND);
            let (fg, bg) = match role(ctrl) {
                ROLE_LOG => (color::LOG_TEXT, color::LOG_BG),
                ROLE_MUTED => (color::MUTED, color::BG),
                _ => (color::TEXT, color::BG),
            };
            SetTextColor(hdc, fg);
            SetBkColor(hdc, bg);
            Some(brush(bg) as LRESULT)
        }
        WM_DRAWITEM => {
            let dis = &*(lp as *const DRAWITEMSTRUCT);
            if dis.CtlType != ODT_BUTTON {
                return None;
            }
            draw_button(dis);
            Some(1)
        }
        _ => None,
    }
}

unsafe fn draw_button(dis: &DRAWITEMSTRUCT) {
    let (h, hdc, rc) = (dis.hwndItem, dis.hDC, dis.rcItem);
    let primary = role(h) == ROLE_PRIMARY;
    let disabled = dis.itemState & ODS_DISABLED != 0;
    let pressed = dis.itemState & ODS_SELECTED != 0;
    let hot = HOT.with(|c| c.get()) == h;
    let (fill, border, text) = match (primary, disabled, pressed, hot) {
        (true, true, _, _) => (color::ACCENT_DISABLED, color::ACCENT_DISABLED, color::BG),
        (true, _, true, _) => (color::ACCENT_PRESSED, color::ACCENT_PRESSED, color::BG),
        (true, _, _, true) => (color::ACCENT_HOVER, color::ACCENT_HOVER, color::BG),
        (true, _, _, _) => (color::ACCENT, color::ACCENT, color::BG),
        (false, true, _, _) => (color::BG, color::BORDER, color::DISABLED),
        (false, _, true, _) => (color::PRESSED, color::BORDER, color::TEXT),
        (false, _, _, true) => (color::HOVER, color::BORDER, color::TEXT),
        (false, _, _, _) => (color::BG, color::BORDER, color::TEXT),
    };
    FillRect(hdc, &rc, brush(color::BG));
    let pen = CreatePen(PS_SOLID, 1, border);
    let old_pen = SelectObject(hdc, pen);
    let old_brush = SelectObject(hdc, brush(fill));
    let r = scale(8);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r, r);
    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    DeleteObject(pen);

    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, text);
    let old_font = SelectObject(hdc, SendMessageW(h, WM_GETFONT, 0, 0) as HGDIOBJ);
    let mut label = wide(&get_text(h));
    let mut tr = rc;
    DrawTextW(hdc, label.as_mut_ptr(), -1, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    SelectObject(hdc, old_font);
    if dis.itemState & ODS_FOCUS != 0 && dis.itemState & ODS_NOFOCUSRECT == 0 {
        let mut fr = rc;
        InflateRect(&mut fr, -scale(3), -scale(3));
        DrawFocusRect(hdc, &fr);
    }
}

/// Tracks the hovered button so it can be drawn highlighted.
unsafe extern "system" fn button_subclass(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    match msg {
        WM_MOUSEMOVE if HOT.with(|c| c.get()) != h => {
            let old = HOT.with(|c| c.replace(h));
            if !old.is_null() {
                InvalidateRect(old, null(), 0);
            }
            let mut t =
                TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
            InvalidateRect(h, null(), 0);
        }
        WM_MOUSELEAVE => {
            HOT.with(|c| {
                if c.get() == h {
                    c.set(null_mut())
                }
            });
            InvalidateRect(h, null(), 0);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// Lays out controls in 96-DPI units, scaled to the screen DPI.
pub struct Form {
    pub hwnd: HWND,
}

impl Form {
    pub fn new(hwnd: HWND) -> Form {
        Form { hwnd }
    }

    pub fn px(&self, v: i32) -> i32 {
        scale(v)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn control(&self, class: &str, text: &str, style: u32, ex: u32, id: i32, x: i32, y: i32, w: i32, h: i32) -> HWND {
        unsafe {
            let c = CreateWindowExW(
                ex,
                wide(class).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                scale(x),
                scale(y),
                scale(w),
                scale(h),
                self.hwnd,
                id as isize as HMENU,
                hinstance(),
                null(),
            );
            SendMessageW(c, WM_SETFONT, ui_font() as WPARAM, 1);
            c
        }
    }

    pub fn label(&self, text: &str, x: i32, y: i32, w: i32) -> HWND {
        self.control("STATIC", text, SS_NOPREFIX, 0, -1, x, y + 4, w, 18)
    }

    /// Grey helper text; `lines` > 1 wraps, `lines` == 0 is a single-line path.
    pub fn muted(&self, id: i32, text: &str, x: i32, y: i32, w: i32, lines: i32) -> HWND {
        let style = SS_NOPREFIX
            | match lines {
                0 => SS_PATHELLIPSIS,
                1 => SS_ENDELLIPSIS,
                _ => 0,
            };
        let lines = lines.max(1);
        let l = self.control("STATIC", text, style, 0, id, x, y, w, 16 * lines + 2);
        set_role(l, ROLE_MUTED);
        l
    }

    pub fn edit(&self, id: i32, text: &str, cue: &str, x: i32, y: i32, w: i32) -> HWND {
        self.edit_styled(id, text, cue, 0, x, y, w)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn edit_styled(&self, id: i32, text: &str, cue: &str, style: u32, x: i32, y: i32, w: i32) -> HWND {
        let style = WS_TABSTOP | ES_AUTOHSCROLL as u32 | style;
        let e = self.control("EDIT", text, style, WS_EX_CLIENTEDGE, id, x, y, w, 25);
        unsafe {
            let m = scale(4) as isize;
            SendMessageW(e, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, m | m << 16);
            if !cue.is_empty() {
                SendMessageW(e, EM_SETCUEBANNER, 0, wide(cue).as_ptr() as LPARAM);
            }
        }
        e
    }

    /// Owner-drawn flat button; `IDOK` buttons are drawn as primary (accent).
    pub fn button(&self, id: i32, text: &str, x: i32, y: i32, w: i32, h: i32) -> HWND {
        let b = self.control("BUTTON", text, WS_TABSTOP | BS_OWNERDRAW as u32, 0, id, x, y, w, h);
        if id == IDOK {
            set_role(b, ROLE_PRIMARY);
        }
        unsafe { SetWindowSubclass(b, Some(button_subclass), 1, 0) };
        b
    }

    pub fn checkbox(&self, id: i32, text: &str, checked: bool, x: i32, y: i32, w: i32) -> HWND {
        let c = self.control("BUTTON", text, WS_TABSTOP | BS_AUTOCHECKBOX as u32, 0, id, x, y, w, 22);
        unsafe { SendMessageW(c, BM_SETCHECK, if checked { BST_CHECKED } else { BST_UNCHECKED } as usize, 0) };
        c
    }

    #[allow(clippy::too_many_arguments)]
    pub fn combo(&self, id: i32, items: &[String], selected: usize, x: i32, y: i32, w: i32) -> HWND {
        let c = self.control("COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, 0, id, x, y, w, 300);
        unsafe {
            for s in items {
                SendMessageW(c, CB_ADDSTRING, 0, wide(s).as_ptr() as LPARAM);
            }
            SendMessageW(c, CB_SETCURSEL, selected, 0);
        }
        c
    }
}

pub fn combo_selection(dlg: HWND, id: i32) -> usize {
    unsafe { SendMessageW(item(dlg, id), CB_GETCURSEL, 0, 0).max(0) as usize }
}

/// Creates a top-level window of the shared dialog class, `w` x `h` client
/// area in 96-DPI units, centred over `owner` (or the screen).
pub fn create_dialog(owner: HWND, title: &str, w: i32, h: i32) -> Form {
    const CLASS: &str = "SshfsWinTrayDialog";
    unsafe {
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        if GetClassInfoW(hinstance(), class.as_ptr(), &mut wc) == 0 {
            wc.lpfnWndProc = Some(dialog_proc);
            wc.hInstance = hinstance();
            wc.lpszClassName = class.as_ptr();
            wc.hbrBackground = brush(color::BG);
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            RegisterClassW(&wc);
        }
        let style = WS_CAPTION | WS_SYSMENU | WS_POPUP;
        let mut r = RECT { left: 0, top: 0, right: scale(w), bottom: scale(h) };
        AdjustWindowRectEx(&mut r, style, 0, WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let mut area = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
        if !owner.is_null() && IsWindowVisible(owner) != 0 && IsIconic(owner) == 0 {
            GetWindowRect(owner, &mut area);
        }
        let x = area.left + (area.right - area.left - ww) / 2;
        let y = area.top + (area.bottom - area.top - wh) / 2;
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide(title).as_ptr(),
            style,
            x.max(0),
            y.max(0),
            ww,
            wh,
            owner,
            null_mut(),
            hinstance(),
            null(),
        );
        Form::new(hwnd)
    }
}

/// `(dialog, control id, notification code)` -> `Some(accept)` closes the dialog.
type CommandHandler = Box<dyn FnMut(HWND, i32, u32) -> Option<bool>>;

thread_local! {
    static HANDLER: RefCell<Option<CommandHandler>> = const { RefCell::new(None) };
    static RESULT: Cell<Option<bool>> = const { Cell::new(None) };
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = theme_message(msg, wp, lp) {
        return r;
    }
    match msg {
        WM_COMMAND => {
            let (id, code) = ((wp & 0xffff) as i32, (wp >> 16 & 0xffff) as u32);
            let r = HANDLER.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.as_mut().and_then(|f| f(hwnd, id, code))));
            if r.is_some() {
                RESULT.with(|c| c.set(r));
            }
            0
        }
        WM_CLOSE => {
            RESULT.with(|c| c.set(Some(false)));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Shows `form` modally over `owner`. `on_command(dialog, id, code)` returns
/// `Some(true)` to accept, `Some(false)` to cancel, `None` to keep going.
/// IDCANCEL (Esc / close box) cancels without calling the handler.
/// Returns whether the dialog was accepted; the window is still alive so the
/// caller can read the controls, and is destroyed by `close_dialog`.
pub fn run_modal(owner: HWND, form: &Form, mut on_command: impl FnMut(HWND, i32, u32) -> Option<bool> + 'static) -> bool {
    HANDLER.with(|h| {
        *h.borrow_mut() = Some(Box::new(move |dlg, id, code| if id == IDCANCEL { Some(false) } else { on_command(dlg, id, code) }))
    });
    RESULT.with(|c| c.set(None));
    unsafe {
        EnableWindow(owner, 0);
        ShowWindow(form.hwnd, SW_SHOW);
        SetForegroundWindow(form.hwnd);
        let mut msg: MSG = std::mem::zeroed();
        let mut quit = false;
        while RESULT.with(|c| c.get()).is_none() {
            if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                quit = true;
                break;
            }
            if IsDialogMessageW(form.hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        EnableWindow(owner, 1);
        HANDLER.with(|h| h.borrow_mut().take());
        if quit {
            PostQuitMessage(0);
        }
        RESULT.with(|c| c.get()).unwrap_or(false)
    }
}

pub fn close_dialog(owner: HWND, form: Form) {
    unsafe {
        DestroyWindow(form.hwnd);
        if !owner.is_null() && IsWindowVisible(owner) != 0 {
            SetForegroundWindow(owner);
        }
    }
}

/// Standard "Open" file picker. Returns the chosen path.
pub fn browse_file(owner: HWND, filter: &str, initial: &str, initial_dir: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    copy_wide(&mut buf, initial);
    let dir = wide(initial_dir);
    // Filter strings are pairs separated by NULs, e.g. "Programs\0*.exe\0".
    let filter: Vec<u16> = filter.encode_utf16().map(|c| if c == '|' as u16 { 0 } else { c }).chain([0, 0]).collect();
    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrInitialDir = dir.as_ptr();
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
        if GetOpenFileNameW(&mut ofn) == 0 {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Standard folder picker. Needs COM initialised on this thread.
pub fn browse_folder(owner: HWND, title: &str) -> Option<String> {
    let title = wide(title);
    let mut buf = [0u16; 260];
    unsafe {
        let bi = BROWSEINFOW {
            hwndOwner: owner,
            pszDisplayName: buf.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            ..std::mem::zeroed()
        };
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
        ILFree(pidl);
        if ok == 0 {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Encrypts `plain` for the current Windows user (DPAPI), returns base64.
pub fn protect(plain: &str) -> Option<String> {
    let data = plain.as_bytes();
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        if CryptProtectData(&input, wide(APP).as_ptr(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        let b64 = crate::config::base64_encode(std::slice::from_raw_parts(out.pbData, out.cbData as usize));
        LocalFree(out.pbData as _);
        Some(b64)
    }
}

/// Reverses `protect`. Fails for another user or another machine.
pub fn unprotect(b64: &str) -> Option<String> {
    let data = crate::config::base64_decode(b64)?;
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        if CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return None;
        }
        let plain = String::from_utf8_lossy(std::slice::from_raw_parts(out.pbData, out.cbData as usize)).into_owned();
        LocalFree(out.pbData as _);
        Some(plain)
    }
}

/// A `n`x`n` icon with a centred dot of diameter `d`.
pub fn dot_icon(n: usize, d: usize, rgb: u32) -> HICON {
    let px = dot_bgra(n, d, rgb);
    let mask = vec![0u8; n.div_ceil(32) * 4 * n];
    unsafe { CreateIcon(hinstance(), n as i32, n as i32, 1, 32, mask.as_ptr(), px.as_ptr()) }
}

/// `n`x`n` BGRA pixels (top row first) with a centred filled circle of
/// diameter `d` and a 1px anti-aliased edge. `rgb` is 0xRRGGBB.
pub fn dot_bgra(n: usize, d: usize, rgb: u32) -> Vec<u8> {
    let mut px = vec![0u8; n * n * 4];
    let c = (n as f32 - 1.0) / 2.0;
    let r = d as f32 / 2.0;
    for y in 0..n {
        for x in 0..n {
            let dist = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let alpha = (r - dist).clamp(0.0, 1.0);
            let p = &mut px[(y * n + x) * 4..][..4];
            p[0] = (rgb & 0xff) as u8;
            p[1] = (rgb >> 8 & 0xff) as u8;
            p[2] = (rgb >> 16 & 0xff) as u8;
            p[3] = (alpha * 255.0) as u8;
        }
    }
    px
}
