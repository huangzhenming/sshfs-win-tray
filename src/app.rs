//! Main window, tray icon and sshfs-win process management (Win32 only).

use crate::config::{self, Auth, Config, Conn};
use crate::dialogs::{self, Places, Settings};
use crate::win::*;
use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{CreateMutexW, CREATE_NO_WINDOW};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const MAIN_CLASS: &str = "SshfsWinTrayMain";
const CONFIG_FILE: &str = "config.ini";
const WM_TRAY: u32 = WM_APP + 1;
const WM_SHOW_MAIN: u32 = WM_APP + 2;
const MOUNT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_SSHFS_WIN: [&str; 2] =
    [r"C:\Program Files\SSHFS-Win\bin\sshfs-win.exe", r"C:\Program Files (x86)\SSHFS-Win\bin\sshfs-win.exe"];
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const MAX_LOG_CHARS: i32 = 400_000;

// Main window controls
const ID_TITLE: i32 = 300;
const ID_SUBTITLE: i32 = 301;
const ID_LIST: i32 = 302;
const ID_LOG: i32 = 303;
const ID_LOG_LABEL: i32 = 304;
const ID_CONNECT: i32 = 310;
const ID_OPEN: i32 = 311;
const ID_ADD: i32 = 312;
const ID_EDIT: i32 = 313;
const ID_DUP: i32 = 314;
const ID_DELETE: i32 = 315;
const ID_SETTINGS: i32 = 316;
const ID_CLEAR_LOG: i32 = 317;
const ID_ABOUT: i32 = 318;
/// Right-hand button column: (id, label, extra gap above in 96-DPI units).
const BUTTONS: [(i32, &str, i32); 8] = [
    (ID_CONNECT, "Connect", 0),
    (ID_OPEN, "Open drive", 0),
    (ID_ADD, "Add...", 18),
    (ID_EDIT, "Edit...", 0),
    (ID_DUP, "Duplicate", 0),
    (ID_DELETE, "Delete", 0),
    (ID_SETTINGS, "Settings...", 18),
    (ID_ABOUT, "About", 0),
];
const COLUMNS: [(&str, i32); 5] = [("Name", 150), ("Drive", 80), ("Server", 190), ("Remote path", 110), ("Status", 200)];
const STATUS_COLUMN: i32 = 4;
const HEADER_H: i32 = 64;

// Tray menu
const ID_TRAY_SHOW: usize = 1;
const ID_TRAY_EXIT: usize = 2;
const ID_TRAY_ABOUT: usize = 3;
const ID_TRAY_CONN: usize = 100;

/// Status dot colours (0xRRGGBB) in the list: idle, connecting, connected,
/// error. The tray uses icon resources 1..4 (see build.rs) for the same states.
const DOTS: [u32; 4] = [0xb6bdc5, 0xd29922, 0x2da44e, 0xcf222e];

#[derive(PartialEq)]
enum State {
    Idle,
    Mounting(Instant),
    Mounted,
    Failed(String),
}

impl State {
    fn dot(&self) -> usize {
        match self {
            State::Idle => 0,
            State::Mounting(_) => 1,
            State::Mounted => 2,
            State::Failed(_) => 3,
        }
    }

    fn text_color(&self) -> u32 {
        match self {
            State::Idle => color::MUTED,
            State::Mounting(_) => color::WARNING,
            State::Mounted => color::SUCCESS,
            State::Failed(_) => color::DANGER,
        }
    }
}

/// A running sshfs-win process. The job object owns sshfs-win.exe and the
/// sshfs.exe/ssh.exe it starts, so terminating it cleans up only this mount.
struct Mount {
    child: Child,
    job: HANDLE,
    drive: char,
    log_pos: u64,
    /// First recognised error line, else the last output line.
    known_error: Option<String>,
    last_line: Option<String>,
}

impl Drop for Mount {
    fn drop(&mut self) {
        unsafe {
            TerminateJobObject(self.job, 1);
            CloseHandle(self.job);
        }
        let _ = self.child.wait();
    }
}

struct Entry {
    conn: Conn,
    state: State,
    mount: Option<Mount>,
}

impl Entry {
    fn active(&self) -> bool {
        self.mount.is_some()
    }

    fn drive_text(&self) -> String {
        match (self.conn.drive, &self.mount) {
            (Some(d), _) => format!("{d}:"),
            (None, Some(m)) => format!("Auto ({}:)", m.drive),
            (None, None) => "Auto".into(),
        }
    }

    fn status_text(&self) -> String {
        match &self.state {
            State::Idle => "Not connected".into(),
            State::Mounting(_) => "Connecting...".into(),
            State::Mounted => "Connected".into(),
            State::Failed(m) => format!("Error: {m}"),
        }
    }
}

struct App {
    hwnd: HWND,
    list: HWND,
    log: HWND,
    form: Form,
    /// Folder of config.ini (next to the exe, or %APPDATA%\sshfs-win-tray).
    dir: PathBuf,
    sshfs_win: Option<String>,
    log_dir: Option<String>,
    debug: bool,
    entries: Vec<Entry>,
    tray_icons: [HICON; 4],
    shown_icon: usize,
    hide_hint_shown: bool,
}

thread_local! {
    static APP_STATE: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state unless it is already borrowed (re-entrancy from
/// modal loops such as dialogs and message boxes delivering WM_TIMER).
/// Never open a dialog or message box from inside `f`.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP_STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// The exe folder if config.ini may be kept there, i.e. it is not a folder
/// that winget manages.
fn portable_dir() -> Option<PathBuf> {
    exe_dir().filter(|d| !config::is_winget_package(&d.to_string_lossy()))
}

fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join(APP)
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(".sshfs-win-tray-write-test");
    let ok = File::create(&probe).is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Where config.ini lives: next to the exe if it is there, else in %APPDATA%
/// if it is there; for a first start next to the exe when that folder is
/// writable, else %APPDATA%. A winget-installed exe always uses %APPDATA%.
fn find_data_dir() -> PathBuf {
    let exe = portable_dir();
    let appdata = appdata_dir();
    match exe {
        Some(e) if e.join(CONFIG_FILE).is_file() => e,
        _ if appdata.join(CONFIG_FILE).is_file() => appdata,
        Some(e) if writable(&e) => e,
        _ => appdata,
    }
}

/// Version 0.1.0 kept the config of a winget-installed exe in the winget
/// package folder. Moves it to %APPDATA% unless one is there already; returns
/// the old path when it was moved.
fn adopt_winget_config() -> Option<PathBuf> {
    let exe = exe_dir()?;
    let old = exe.join(CONFIG_FILE);
    let new_dir = appdata_dir();
    let new = new_dir.join(CONFIG_FILE);
    if portable_dir().is_some() || !old.is_file() || new.exists() {
        return None;
    }
    fs::create_dir_all(&new_dir).ok()?;
    fs::copy(&old, &new).ok()?;
    let _ = fs::remove_file(&old);
    Some(old)
}

pub fn run() {
    let start_hidden = std::env::args().any(|a| a == "--tray");
    unsafe {
        CreateMutexW(null(), 0, wide("Local\\sshfs-win-tray").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let other = FindWindowW(wide(MAIN_CLASS).as_ptr(), null());
            if !other.is_null() {
                PostMessageW(other, WM_SHOW_MAIN, 0, 0);
            }
            return;
        }
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as _);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);
    }

    let adopted = adopt_winget_config();
    let dir = find_data_dir();
    let (cfg, errors) = match fs::read_to_string(dir.join(CONFIG_FILE)) {
        Ok(t) => config::parse(&t),
        Err(_) => (Config::default(), Vec::new()),
    };

    let mut app = unsafe { App::create(dir, cfg) };
    let hwnd = app.hwnd;
    app.log_line(&format!("{APP} {} started, config: {}", env!("APP_VERSION"), app.cfg_path().display()));
    if let Some(old) = adopted {
        app.log_line(&format!("config moved out of the winget package folder: {}", old.display()));
    }
    unsafe { app.tray(NIM_ADD) };
    app.refresh();
    let auto: Vec<usize> = (0..app.entries.len()).filter(|&i| app.entries[i].conn.auto).collect();
    APP_STATE.with(|s| *s.borrow_mut() = Some(app));

    unsafe {
        if !start_hidden {
            ShowWindow(hwnd, SW_SHOW);
        }
        if !errors.is_empty() {
            message_box(hwnd, &format!("Problems in config.ini (ignored):\n\n{}", errors.join("\n")), MB_ICONWARNING);
        }
        for i in auto {
            toggle_connection(hwnd, i);
        }
        SetTimer(hwnd, 1, 1000, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // Dropping the app terminates all mounts.
        APP_STATE.with(|s| s.borrow_mut().take());
        DestroyWindow(hwnd);
    }
}

/// Loads icon resource `id` (embedded by build.rs) at the given size, or
/// draws a dot of `fallback` colour when the exe was built without resources.
fn load_icon(id: u16, size_metric: SYSTEM_METRICS_INDEX, fallback: u32) -> HICON {
    unsafe {
        let n = GetSystemMetrics(size_metric);
        let icon = LoadImageW(hinstance(), id as usize as _, IMAGE_ICON, n, n, 0);
        if icon.is_null() {
            dot_icon(n as usize, n as usize - 2, fallback)
        } else {
            icon
        }
    }
}

fn drive_mask() -> u32 {
    unsafe { GetLogicalDrives() }
}

fn drive_bit(d: char) -> u32 {
    1 << (d as u32 - 'A' as u32)
}

pub fn shell_open(file: &str, args: Option<&str>) {
    let args = args.map(wide);
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(file).as_ptr(),
            args.as_ref().map_or(null(), |a| a.as_ptr()),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

fn timestamp() -> String {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

fn autostart_enabled() -> bool {
    unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), wide(APP).as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut size)
            == ERROR_SUCCESS
    }
}

fn set_autostart(on: bool) -> Result<(), String> {
    unsafe {
        let (key, name) = (wide(RUN_KEY), wide(APP));
        let r = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = wide(&format!("\"{}\" --tray", exe.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, cmd.as_ptr() as *const _, (cmd.len() * 2) as u32)
        } else {
            match RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) {
                ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                r => r,
            }
        };
        if r == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("cannot update the Windows startup entry (error {r})"))
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static mut TASKBAR_CREATED: u32 = 0;
    if TASKBAR_CREATED == 0 {
        TASKBAR_CREATED = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
    }
    if let Some(r) = theme_message(msg, wp, lp) {
        return r;
    }
    match msg {
        WM_TIMER => {
            with_app(|a| a.tick());
        }
        WM_SIZE => {
            with_app(|a| a.layout());
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp as *mut MINMAXINFO);
            let debug = with_app(|a| a.debug).unwrap_or(false);
            mmi.ptMinTrackSize = POINT { x: scale(680), y: scale(if debug { 600 } else { 420 }) };
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            with_app(|a| {
                if !a.hide_hint_shown {
                    a.hide_hint_shown = true;
                    a.balloon("sshfs-win-tray is still running", "Use the tray icon to reopen it or to exit.", NIIF_INFO);
                }
            });
        }
        WM_SHOW_MAIN => show_main(hwnd),
        WM_TRAY => match lp as u32 {
            WM_LBUTTONUP => show_main(hwnd),
            WM_RBUTTONUP => tray_menu(hwnd),
            _ => {}
        },
        WM_COMMAND => on_command(hwnd, (wp & 0xffff) as i32),
        WM_NOTIFY => {
            let hdr = &*(lp as *const NMHDR);
            if hdr.idFrom == ID_LIST as usize {
                match hdr.code {
                    NM_DBLCLK => on_command(hwnd, ID_CONNECT),
                    NM_CUSTOMDRAW => return list_custom_draw(&mut *(lp as *mut NMLVCUSTOMDRAW)),
                    LVN_ITEMCHANGED => {
                        with_app(|a| a.update_buttons());
                    }
                    _ => {}
                }
            }
        }
        m if m == TASKBAR_CREATED => {
            with_app(|a| a.tray(NIM_ADD));
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

/// Colours the status column by state and mutes the server/path columns.
fn list_custom_draw(cd: &mut NMLVCUSTOMDRAW) -> LRESULT {
    const ITEM_SUBITEM: u32 = CDDS_ITEMPREPAINT | CDDS_SUBITEM;
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
        CDDS_ITEMPREPAINT => CDRF_NOTIFYSUBITEMDRAW as LRESULT,
        ITEM_SUBITEM => {
            let row = cd.nmcd.dwItemSpec;
            cd.clrText = match cd.iSubItem {
                STATUS_COLUMN => with_app(|a| a.entries.get(row).map(|e| e.state.text_color())).flatten().unwrap_or(color::TEXT),
                2 | 3 => color::MUTED,
                _ => color::TEXT,
            };
            CDRF_NEWFONT as LRESULT
        }
        _ => CDRF_DODEFAULT as LRESULT,
    }
}

unsafe fn show_main(hwnd: HWND) {
    if IsIconic(hwnd) != 0 {
        ShowWindow(hwnd, SW_RESTORE);
    } else {
        ShowWindow(hwnd, SW_SHOW);
    }
    SetForegroundWindow(hwnd);
}

unsafe fn tray_menu(hwnd: HWND) {
    let Some(menu) = with_app(|a| a.build_tray_menu()) else { return };
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // Both calls are required or the menu will not close properly (see TrackPopupMenu docs).
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, null()) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    match cmd {
        0 => {}
        ID_TRAY_SHOW => show_main(hwnd),
        ID_TRAY_EXIT => PostQuitMessage(0),
        ID_TRAY_ABOUT => dialogs::about(hwnd),
        i => toggle_connection(hwnd, i - ID_TRAY_CONN),
    }
}

/// Connects or disconnects entry `i`, asking for the password first when
/// the connection is set to "ask on connect".
unsafe fn toggle_connection(hwnd: HWND, i: usize) {
    let Some(Some((name, server))) = with_app(|a| a.toggle(i)) else { return };
    if let Some((password, remember)) = dialogs::ask_password(hwnd, &name, &server) {
        let err = with_app(|a| a.connect_with_password(i, password, remember)).flatten();
        if let Some(e) = err {
            message_box(hwnd, &e, MB_ICONWARNING);
        }
    }
}

/// Handles main window buttons. Dialogs run outside of `with_app`.
unsafe fn on_command(hwnd: HWND, id: i32) {
    match id {
        ID_CONNECT => {
            if let Some(Some(i)) = with_app(|a| a.selected()) {
                toggle_connection(hwnd, i);
            }
        }
        ID_OPEN => {
            with_app(|a| a.open_selected());
        }
        ID_CLEAR_LOG => {
            with_app(|a| set_text(a.log, ""));
        }
        ID_ABOUT => dialogs::about(hwnd),
        ID_ADD | ID_EDIT | ID_DUP => {
            let Some(Some((index, conn, taken))) = with_app(|a| {
                let sel = a.selected();
                let others = |skip: Option<usize>| {
                    a.entries.iter().enumerate().filter(|(i, _)| Some(*i) != skip).map(|(_, e)| e.conn.name.clone()).collect()
                };
                match (id, sel) {
                    (ID_ADD, _) => Some((None, Conn::default(), others(None))),
                    (ID_EDIT, Some(i)) if !a.entries[i].active() => Some((Some(i), a.entries[i].conn.clone(), others(Some(i)))),
                    (ID_DUP, Some(i)) => {
                        let mut c = a.entries[i].conn.clone();
                        c.name = format!("{} (copy)", c.name);
                        c.auto = false;
                        Some((None, c, others(None)))
                    }
                    _ => None,
                }
            }) else {
                return;
            };
            let title = if index.is_some() { "Edit connection" } else { "Add connection" };
            if let Some((mut conn, new_password)) = dialogs::edit_connection(hwnd, title, &conn, taken) {
                if let Some(pw) = new_password {
                    conn.password = protect(&pw);
                    if conn.password.is_none() {
                        message_box(hwnd, "Cannot encrypt the password, it was not saved.", MB_ICONWARNING);
                        conn.auth = Auth::Ask;
                    }
                }
                with_app(|a| a.save_conn(index, conn));
            }
        }
        ID_DELETE => {
            let Some(Some((i, name))) =
                with_app(|a| a.selected().filter(|&i| !a.entries[i].active()).map(|i| (i, a.entries[i].conn.name.clone())))
            else {
                return;
            };
            if message_box(hwnd, &format!("Delete connection \"{name}\"?"), MB_YESNO | MB_ICONQUESTION) == IDYES {
                with_app(|a| {
                    a.entries.remove(i);
                    a.save();
                    a.refresh();
                });
            }
        }
        ID_SETTINGS => {
            let Some((current, places)) = with_app(|a| {
                let s = Settings {
                    sshfs_win: a.sshfs_win.clone(),
                    log_dir: a.log_dir.clone(),
                    portable: Some(&a.dir) == exe_dir().as_ref(),
                    autostart: autostart_enabled(),
                    debug: a.debug,
                };
                let portable_config = match (exe_dir(), portable_dir()) {
                    (Some(_), None) => Err("winget manages the folder of sshfs-win-tray.exe.".to_string()),
                    (_, Some(d)) if d == a.dir || writable(&d) => Ok(d.join(CONFIG_FILE).display().to_string()),
                    _ => Err("The folder of sshfs-win-tray.exe is not writable.".to_string()),
                };
                let places = Places {
                    detected_sshfs_win: DEFAULT_SSHFS_WIN.iter().find(|p| Path::new(p).is_file()).map(|p| p.to_string()),
                    portable_config,
                    appdata_config: appdata_dir().join(CONFIG_FILE).display().to_string(),
                    default_log_dir: a.dir.join("logs").display().to_string(),
                };
                (s, places)
            }) else {
                return;
            };
            if let Some(s) = dialogs::settings(hwnd, &current, places) {
                let mut errors = Vec::new();
                if s.autostart != current.autostart {
                    errors.extend(set_autostart(s.autostart).err());
                }
                with_app(|a| {
                    a.sshfs_win = s.sshfs_win;
                    a.log_dir = s.log_dir;
                    a.debug = s.debug;
                    if s.portable != current.portable {
                        errors.extend(a.move_config(s.portable).err());
                    }
                    a.save();
                    a.layout();
                });
                if !errors.is_empty() {
                    message_box(hwnd, &errors.join("\n"), MB_ICONWARNING);
                }
            }
        }
        _ => {}
    }
}

impl App {
    unsafe fn create(dir: PathBuf, cfg: Config) -> App {
        let class = wide(MAIN_CLASS);
        let icon = load_icon(1, SM_CXICON, 0x2f6fdf);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance(),
            lpszClassName: class.as_ptr(),
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: brush(color::BG),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let style = WS_OVERLAPPEDWINDOW;
        let mut r = RECT { left: 0, top: 0, right: scale(900), bottom: scale(if cfg.debug { 640 } else { 480 }) };
        AdjustWindowRectEx(&mut r, style, 0, WS_EX_CONTROLPARENT);
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("SSHFS-Win Tray").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            r.right - r.left,
            r.bottom - r.top,
            null_mut(),
            null_mut(),
            hinstance(),
            null(),
        );
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, load_icon(1, SM_CXSMICON, 0x2f6fdf) as isize);
        let form = Form::new(hwnd);

        let title = form.control("STATIC", "SSHFS-Win Tray", SS_NOPREFIX, 0, ID_TITLE, 0, 0, 10, 10);
        SendMessageW(title, WM_SETFONT, font("", 15, 600) as WPARAM, 0);
        let subtitle = form.control("STATIC", "", SS_NOPREFIX, 0, ID_SUBTITLE, 0, 0, 10, 10);
        set_role(subtitle, ROLE_MUTED);

        let list_style = WS_TABSTOP | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS;
        let list = form.control("SysListView32", "", list_style, 0, ID_LIST, 0, 0, 10, 10);
        SetWindowTheme(list, wide("Explorer").as_ptr(), null());
        let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
        SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
        // The small image list (status dots) also sets a comfortable row height.
        let (n, d) = (scale(24), scale(10));
        let images = ImageList_Create(n, n, ILC_COLOR32, 4, 0);
        for rgb in DOTS {
            ImageList_ReplaceIcon(images, -1, dot_icon(n as usize, d as usize, rgb));
        }
        SendMessageW(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, images as isize);
        for (i, (title, width)) in COLUMNS.iter().enumerate() {
            let mut text = wide(title);
            let col = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: scale(*width), pszText: text.as_mut_ptr(), ..std::mem::zeroed() };
            SendMessageW(list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
        }
        for (id, label, _) in BUTTONS {
            form.button(id, label, 0, 0, 10, 10);
        }
        set_role(item(hwnd, ID_CONNECT), ROLE_PRIMARY);

        let label = form.control("STATIC", "DEBUG OUTPUT", SS_NOPREFIX, 0, ID_LOG_LABEL, 0, 0, 10, 10);
        SendMessageW(label, WM_SETFONT, font("", 8, 600) as WPARAM, 0);
        set_role(label, ROLE_MUTED);
        form.button(ID_CLEAR_LOG, "Clear log", 0, 0, 10, 10);
        let log_style = WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32;
        let log = form.control("EDIT", "", log_style, 0, ID_LOG, 0, 0, 10, 10);
        set_role(log, ROLE_LOG);
        SendMessageW(log, WM_SETFONT, font("Consolas", 9, 400) as WPARAM, 0);
        let m = scale(8) as isize;
        SendMessageW(log, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, m | m << 16);
        SendMessageW(log, EM_SETLIMITTEXT, 0, 0);

        let entries = cfg.conns.into_iter().map(|conn| Entry { conn, state: State::Idle, mount: None }).collect();
        let app = App {
            hwnd,
            list,
            log,
            form,
            dir,
            sshfs_win: cfg.sshfs_win,
            log_dir: cfg.log_dir,
            debug: cfg.debug,
            entries,
            tray_icons: [1, 2, 3, 4].map(|id| load_icon(id, SM_CXSMICON, DOTS[id as usize - 1])),
            shown_icon: 0,
            hide_hint_shown: false,
        };
        app.layout();
        app
    }

    fn cfg_path(&self) -> PathBuf {
        self.dir.join(CONFIG_FILE)
    }

    fn logs_dir(&self) -> PathBuf {
        self.log_dir.as_ref().map(PathBuf::from).unwrap_or_else(|| self.dir.join("logs"))
    }

    /// Moves config.ini next to the exe (`portable`) or to %APPDATA%.
    fn move_config(&mut self, portable: bool) -> Result<(), String> {
        let new_dir = if portable { exe_dir().ok_or("cannot find the exe folder")? } else { appdata_dir() };
        fs::create_dir_all(&new_dir).map_err(|e| format!("cannot create {}: {e}", new_dir.display()))?;
        let old = self.cfg_path();
        self.dir = new_dir;
        self.save();
        if old != self.cfg_path() {
            // Otherwise the lookup order would still find the old file first.
            let _ = fs::remove_file(&old);
        }
        self.log_line(&format!("config moved to {}", self.cfg_path().display()));
        Ok(())
    }

    /// Positions the controls for the current client size.
    fn layout(&self) {
        let f = &self.form;
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetClientRect(self.hwnd, &mut r) };
        let (w, h) = (r.right, r.bottom);
        let (m, bw, bh) = (f.px(16), f.px(128), f.px(34));
        let top = f.px(HEADER_H);
        let log_h = if self.debug { (h / 3).max(f.px(130)) } else { 0 };
        let buttons_h: i32 = BUTTONS.iter().map(|b| f.px(b.2) + bh + f.px(8)).sum();
        let list_h = if self.debug { (h - top - m - log_h - f.px(38)).max(buttons_h) } else { h - top - m };
        let bx = w - m - bw;
        let mv = |id: i32, x: i32, y: i32, cw: i32, ch: i32, show: bool| unsafe {
            let c = item(self.hwnd, id);
            MoveWindow(c, x, y, cw, ch, 1);
            ShowWindow(c, if show { SW_SHOW } else { SW_HIDE });
        };
        mv(ID_TITLE, m, f.px(14), f.px(400), f.px(28), true);
        mv(ID_SUBTITLE, m, f.px(42), f.px(500), f.px(18), true);
        mv(ID_LIST, m, top, bx - 2 * m + f.px(4), list_h, true);
        let mut y = top;
        for (id, _, gap) in BUTTONS {
            y += f.px(gap);
            mv(id, bx, y, bw, bh, true);
            y += bh + f.px(8);
        }
        // Debug panel: full width below the list and the button column.
        let log_y = top + list_h + f.px(14);
        mv(ID_LOG_LABEL, m, log_y + f.px(6), f.px(200), f.px(16), self.debug);
        mv(ID_CLEAR_LOG, w - m - f.px(96), log_y, f.px(96), f.px(26), self.debug);
        mv(ID_LOG, m, log_y + f.px(32), w - 2 * m, h - m - log_y - f.px(32), self.debug);
        // Let the last column take the remaining width.
        unsafe { SendMessageW(self.list, LVM_SETCOLUMNWIDTH, COLUMNS.len() - 1, LVSCW_AUTOSIZE_USEHEADER as isize) };
    }

    fn selected(&self) -> Option<usize> {
        let i = unsafe { SendMessageW(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) };
        (i >= 0 && (i as usize) < self.entries.len()).then_some(i as usize)
    }

    fn select(&self, i: usize) {
        let state = LVIS_SELECTED | LVIS_FOCUSED;
        let item = LVITEMW { stateMask: state, state, ..unsafe { std::mem::zeroed() } };
        unsafe {
            SendMessageW(self.list, LVM_SETITEMSTATE, i, &item as *const _ as isize);
            SendMessageW(self.list, LVM_ENSUREVISIBLE, i, 0);
        }
    }

    fn save_conn(&mut self, index: Option<usize>, conn: Conn) {
        let i = match index {
            Some(i) => {
                self.entries[i].conn = conn;
                self.entries[i].state = State::Idle;
                i
            }
            None => {
                self.entries.push(Entry { conn, state: State::Idle, mount: None });
                self.entries.len() - 1
            }
        };
        self.save();
        self.refresh();
        self.select(i);
        // LVN_ITEMCHANGED from select() is skipped while the state is borrowed.
        self.update_buttons();
    }

    fn save(&mut self) {
        let cfg = Config {
            sshfs_win: self.sshfs_win.clone(),
            log_dir: self.log_dir.clone(),
            debug: self.debug,
            conns: self.entries.iter().map(|e| e.conn.clone()).collect(),
        };
        let path = self.cfg_path();
        if let Err(e) = fs::create_dir_all(&self.dir).and_then(|_| fs::write(&path, config::serialize(&cfg))) {
            self.log_line(&format!("cannot save {}: {e}", path.display()));
        }
    }

    fn log_line(&self, line: &str) {
        self.append_log(&format!("[{}] {line}\r\n", timestamp()));
    }

    fn append_log(&self, text: &str) {
        unsafe {
            let len = GetWindowTextLengthW(self.log);
            if len > MAX_LOG_CHARS {
                SetWindowTextW(self.log, wide("").as_ptr());
            }
            let end = GetWindowTextLengthW(self.log) as usize;
            SendMessageW(self.log, EM_SETSEL, end, end as isize);
            SendMessageW(self.log, EM_REPLACESEL, 0, wide(text).as_ptr() as isize);
        }
    }

    fn open_selected(&self) {
        if let Some(m) = self.selected().and_then(|i| self.entries[i].mount.as_ref()) {
            shell_open(&format!("{}:\\", m.drive), None);
        }
    }

    fn log_path(&self, c: &Conn) -> PathBuf {
        let safe: String = c.name.chars().map(|ch| if ch.is_alphanumeric() || "-_.".contains(ch) { ch } else { '_' }).collect();
        self.logs_dir().join(format!("{safe}.log"))
    }

    fn find_sshfs_win(&self) -> Result<String, String> {
        match &self.sshfs_win {
            Some(p) if Path::new(p).is_file() => Ok(p.clone()),
            Some(p) => Err(format!("sshfs-win not found at {p}")),
            None => DEFAULT_SSHFS_WIN
                .iter()
                .find(|p| Path::new(p).is_file())
                .map(|p| p.to_string())
                .ok_or_else(|| "SSHFS-Win is not installed (winget install SSHFS-Win.SSHFS-Win)".into()),
        }
    }

    /// Disconnects an active entry or connects an idle one. Returns
    /// `(name, user@host)` when a password has to be asked for first.
    fn toggle(&mut self, i: usize) -> Option<(String, String)> {
        let e = self.entries.get_mut(i)?;
        if e.active() {
            e.mount = None;
            e.state = State::Idle;
            let name = e.conn.name.clone();
            self.log_line(&format!("[{name}] disconnected"));
        } else if e.conn.auth == Auth::Ask {
            return Some((e.conn.name.clone(), e.conn.server()));
        } else {
            self.mount(i, None);
        }
        self.refresh();
        None
    }

    fn connect_with_password(&mut self, i: usize, password: String, remember: bool) -> Option<String> {
        let mut warning = None;
        if remember {
            match protect(&password) {
                Some(blob) => {
                    let c = &mut self.entries[i].conn;
                    c.auth = Auth::Password;
                    c.password = Some(blob);
                    self.save();
                }
                None => warning = Some("Cannot encrypt the password, it was not saved.".to_string()),
            }
        }
        self.mount(i, Some(password));
        self.refresh();
        warning
    }

    /// Picks the drive letter for entry `i`, considering letters reserved by
    /// other connections that are still connecting.
    fn pick_drive(&self, i: usize) -> Result<char, String> {
        let used = drive_mask() | self.entries.iter().filter_map(|e| e.mount.as_ref()).fold(0, |m, x| m | drive_bit(x.drive));
        match self.entries[i].conn.drive {
            Some(d) if used & drive_bit(d) != 0 => Err(format!("drive {d}: is already in use")),
            Some(d) => Ok(d),
            None => ('D'..='Z').rev().find(|&d| used & drive_bit(d) == 0).ok_or_else(|| "no free drive letter".into()),
        }
    }

    fn mount(&mut self, i: usize, password: Option<String>) {
        let c = &self.entries[i].conn;
        let password =
            match (c.auth, password) {
                (Auth::Key, _) => None,
                (_, Some(p)) => Some(p),
                (Auth::Password, None) => match c.password.as_deref().and_then(unprotect) {
                    Some(p) => Some(p),
                    None => return self.fail(
                        i,
                        "cannot decrypt the saved password (saved by another Windows user or PC?), edit the connection and enter it again"
                            .into(),
                    ),
                },
                (Auth::Ask, None) => return,
            };
        match self.spawn(i, password) {
            Ok(m) => {
                let e = &mut self.entries[i];
                e.mount = Some(m);
                e.state = State::Mounting(Instant::now());
            }
            Err(msg) => self.fail(i, msg),
        }
    }

    fn spawn(&self, i: usize, password: Option<String>) -> Result<Mount, String> {
        let c = &self.entries[i].conn;
        let drive = self.pick_drive(i)?;
        let exe = self.find_sshfs_win()?;
        let locuser = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
        let args = config::mount_args(c, drive, &locuser, self.debug);
        let cmdline = format!("\"{exe}\" {}", args.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(" "));
        self.log_line(&format!("[{}] connecting: {cmdline}", c.name));

        let log_path = self.log_path(c);
        let _ = fs::create_dir_all(self.logs_dir());
        let mut log = File::create(&log_path).map_err(|e| format!("cannot create {}: {e}", log_path.display()))?;
        let header = format!("> {cmdline}\r\n");
        let _ = log.write_all(header.as_bytes());
        let log2 = log.try_clone().map_err(|e| e.to_string())?;

        let mut child = Command::new(&exe)
            .args(&args)
            .stdin(if password.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(log)
            .stderr(log2)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("cannot start {exe}: {e}"))?;
        // sshfs (password_stdin) reads one line from stdin and answers ssh's
        // password prompt with it; closing stdin afterwards is fine.
        if let (Some(pw), Some(mut stdin)) = (password, child.stdin.take()) {
            let _ = stdin.write_all(format!("{pw}\n").as_bytes());
        }

        unsafe {
            let job = CreateJobObjectW(null(), null());
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            );
            // sshfs-win.exe needs a moment to initialise Cygwin before it starts
            // sshfs.exe, so assigning right after spawn captures the whole tree.
            let mut m = Mount { child, job, drive, log_pos: header.len() as u64, known_error: None, last_line: None };
            if job.is_null() || AssignProcessToJobObject(job, m.child.as_raw_handle() as HANDLE) == 0 {
                let _ = m.child.kill();
                return Err("cannot create job object".into());
            }
            Ok(m)
        }
    }

    fn fail(&mut self, i: usize, msg: String) {
        let e = &mut self.entries[i];
        e.mount = None;
        e.state = State::Failed(msg.clone());
        let name = e.conn.name.clone();
        self.log_line(&format!("[{name}] error: {msg}"));
        self.balloon(&format!("{name}: connection failed"), &msg, NIIF_ERROR);
    }

    /// Copies new sshfs output from the connection's log file to the debug
    /// panel and remembers the lines that best explain a failure.
    fn pump_log(&mut self, i: usize) {
        let path = self.log_path(&self.entries[i].conn);
        let name = self.entries[i].conn.name.clone();
        let Some(m) = self.entries[i].mount.as_mut() else { return };
        let Ok(mut f) = File::open(path) else { return };
        let mut buf = Vec::new();
        if f.seek(SeekFrom::Start(m.log_pos)).and_then(|_| f.read_to_end(&mut buf)).is_err() {
            return;
        }
        m.log_pos += buf.len() as u64;
        let text = String::from_utf8_lossy(&buf);
        let mut out = String::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            out += &format!("[{name}] {line}\r\n");
            if m.known_error.is_none() {
                m.known_error = config::explain_error(line);
            }
            m.last_line = Some(line.to_string());
        }
        if !out.is_empty() {
            self.append_log(&out);
        }
    }

    fn tick(&mut self) {
        let mut changed = false;
        let mask = drive_mask();
        for i in 0..self.entries.len() {
            if !self.entries[i].active() {
                continue;
            }
            self.pump_log(i);
            let e = &mut self.entries[i];
            let Some(m) = e.mount.as_mut() else { continue };
            let exited = !matches!(m.child.try_wait(), Ok(None));
            let drive = m.drive;
            match e.state {
                _ if exited => {
                    let msg = match (&e.state, m.known_error.take(), m.last_line.take()) {
                        (State::Mounted, None, _) => "connection lost".to_string(),
                        (_, Some(err), _) | (_, None, Some(err)) => err,
                        _ => "sshfs-win exited, enable debug mode in Settings for details".to_string(),
                    };
                    self.fail(i, msg);
                    changed = true;
                }
                State::Mounting(_) if mask & drive_bit(drive) != 0 => {
                    e.state = State::Mounted;
                    let name = e.conn.name.clone();
                    self.log_line(&format!("[{name}] connected as {drive}:"));
                    changed = true;
                }
                State::Mounting(t) if t.elapsed() > MOUNT_TIMEOUT => {
                    self.fail(i, "timed out".into());
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            self.refresh();
        }
    }

    /// Updates header, list, buttons, tray icon and tooltip from the states.
    fn refresh(&mut self) {
        self.refresh_list();
        self.update_buttons();
        let any = |dot: usize| self.entries.iter().any(|e| e.state.dot() == dot);
        self.shown_icon = [3, 1, 2].into_iter().find(|&d| any(d)).unwrap_or(0);
        let connected = self.entries.iter().filter(|e| e.state == State::Mounted).count();
        let subtitle = match self.entries.len() {
            0 => "No connections yet - click Add... to create one".to_string(),
            1 => format!("1 connection  \u{00b7}  {connected} connected"),
            n => format!("{n} connections  \u{00b7}  {connected} connected"),
        };
        set_text(item(self.hwnd, ID_SUBTITLE), &subtitle);
        unsafe { self.tray(NIM_MODIFY) };
    }

    fn refresh_list(&self) {
        unsafe {
            let count = SendMessageW(self.list, LVM_GETITEMCOUNT, 0, 0) as usize;
            for i in count..self.entries.len() {
                let item = LVITEMW { iItem: i as i32, ..std::mem::zeroed() };
                SendMessageW(self.list, LVM_INSERTITEMW, 0, &item as *const _ as isize);
            }
            for i in (self.entries.len()..count).rev() {
                SendMessageW(self.list, LVM_DELETEITEM, i, 0);
            }
            for (i, e) in self.entries.iter().enumerate() {
                let path = if e.conn.path.is_empty() { "~".to_string() } else { e.conn.path.clone() };
                let cols = [e.conn.name.clone(), e.drive_text(), e.conn.server(), path, e.status_text()];
                for (sub, text) in cols.iter().enumerate() {
                    let mut text = wide(text);
                    let item = LVITEMW { iSubItem: sub as i32, pszText: text.as_mut_ptr(), ..std::mem::zeroed() };
                    SendMessageW(self.list, LVM_SETITEMTEXTW, i, &item as *const _ as isize);
                }
                let image = LVITEMW { mask: LVIF_IMAGE, iItem: i as i32, iImage: e.state.dot() as i32, ..std::mem::zeroed() };
                SendMessageW(self.list, LVM_SETITEMW, 0, &image as *const _ as isize);
            }
        }
    }

    fn update_buttons(&self) {
        let sel = self.selected().map(|i| &self.entries[i]);
        let connect_label = match sel.map(|e| &e.state) {
            Some(State::Mounted) => "Disconnect",
            Some(State::Mounting(_)) => "Cancel",
            _ => "Connect",
        };
        set_text(item(self.hwnd, ID_CONNECT), connect_label);
        let idle = sel.is_some_and(|e| !e.active());
        let states = [
            (ID_CONNECT, sel.is_some()),
            (ID_OPEN, sel.is_some_and(|e| e.state == State::Mounted)),
            (ID_EDIT, idle),
            (ID_DUP, sel.is_some()),
            (ID_DELETE, idle),
        ];
        for (id, on) in states {
            enable(self.hwnd, id, on);
        }
    }

    unsafe fn build_tray_menu(&self) -> HMENU {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, ID_TRAY_SHOW, wide("Open SSHFS-Win Tray").as_ptr());
        SetMenuDefaultItem(menu, ID_TRAY_SHOW as u32, 0);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        for (i, e) in self.entries.iter().enumerate() {
            let mut label = format!("{}  ({})", e.conn.name, e.drive_text());
            if e.state != State::Idle {
                label += &format!("  -  {}", e.status_text().chars().take(50).collect::<String>());
            }
            let flags = MF_STRING | if e.state == State::Mounted { MF_CHECKED } else { 0 };
            AppendMenuW(menu, flags, ID_TRAY_CONN + i, wide(&label.replace('&', "&&")).as_ptr());
        }
        if !self.entries.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }
        AppendMenuW(menu, MF_STRING, ID_TRAY_ABOUT, wide("About").as_ptr());
        AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, wide("Exit (disconnect all)").as_ptr());
        menu
    }

    fn tooltip(&self) -> String {
        let mut t = APP.to_string();
        for e in &self.entries {
            t += &format!("\n{}: {}", e.conn.name, e.status_text());
        }
        t
    }

    fn base_nid(&self) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid
    }

    unsafe fn tray(&self, op: u32) {
        let mut nid = self.base_nid();
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = self.tray_icons[self.shown_icon];
        copy_wide(&mut nid.szTip, &self.tooltip());
        Shell_NotifyIconW(op, &nid);
    }

    fn balloon(&self, title: &str, text: &str, flags: u32) {
        let mut nid = self.base_nid();
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = flags;
        copy_wide(&mut nid.szInfoTitle, title);
        copy_wide(&mut nid.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.entries.clear(); // terminates every mount
        unsafe {
            let nid = self.base_nid();
            Shell_NotifyIconW(NIM_DELETE, &nid);
            for icon in self.tray_icons {
                DestroyIcon(icon);
            }
        }
    }
}
