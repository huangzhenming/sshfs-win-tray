//! "Add/Edit connection", "Password" and "Settings" dialogs.

use crate::config::{Auth, Conn};
use crate::win::*;
use std::path::Path;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{CBN_SELCHANGE, ES_PASSWORD, IDCANCEL, IDOK, MB_ICONWARNING, WM_SETFONT};

const ID_NAME: i32 = 101;
const ID_HOST: i32 = 102;
const ID_PORT: i32 = 103;
const ID_USER: i32 = 104;
const ID_AUTH: i32 = 105;
const ID_KEY_LABEL: i32 = 106;
const ID_KEY: i32 = 107;
const ID_KEY_BROWSE: i32 = 108;
const ID_PW_LABEL: i32 = 109;
const ID_PASSWORD: i32 = 110;
const ID_AUTH_HINT: i32 = 111;
const ID_PATH: i32 = 112;
const ID_DRIVE: i32 = 113;
const ID_AUTO: i32 = 114;
const ID_RECONNECT: i32 = 115;
const ID_OPTIONS: i32 = 116;
const ID_REMEMBER: i32 = 117;

const ID_SSHFS: i32 = 201;
const ID_SSHFS_BROWSE: i32 = 202;
const ID_LOCATION: i32 = 203;
const ID_CFG_PATH: i32 = 204;
const ID_OPEN_DIR: i32 = 205;
const ID_LOG_DIR: i32 = 206;
const ID_LOG_BROWSE: i32 = 207;
const ID_STARTUP: i32 = 208;
const ID_DEBUG: i32 = 209;

fn ssh_dir() -> String {
    format!("{}\\.ssh", std::env::var("USERPROFILE").unwrap_or_default())
}

fn drive_items() -> Vec<String> {
    std::iter::once("Auto".to_string()).chain(('D'..='Z').map(|d| format!("{d}:"))).collect()
}

fn selected_auth(dlg: HWND) -> Auth {
    Auth::ALL[combo_selection(dlg, ID_AUTH).min(2)]
}

/// Shows the key or password row for the selected authentication method.
fn update_auth_ui(dlg: HWND, has_saved_password: bool) {
    let auth = selected_auth(dlg);
    for id in [ID_KEY_LABEL, ID_KEY, ID_KEY_BROWSE] {
        show(dlg, id, auth == Auth::Key);
    }
    for id in [ID_PW_LABEL, ID_PASSWORD] {
        show(dlg, id, auth == Auth::Password);
    }
    let hint = match auth {
        Auth::Key => "Empty = %USERPROFILE%\\.ssh\\id_rsa. Keys with a passphrase are not supported.",
        Auth::Password if has_saved_password => "Leave empty to keep the saved password. Stored encrypted for this Windows user.",
        Auth::Password => "Stored encrypted for this Windows user (DPAPI).",
        Auth::Ask => "You will be asked for the password on every connect.",
    };
    set_text(item(dlg, ID_AUTH_HINT), hint);
}

/// Reads and validates the form. Returns the connection and a newly typed
/// password; for a new password `conn.password` is a placeholder until the
/// caller encrypts it.
fn read_conn(dlg: HWND, saved_password: &Option<String>) -> Result<(Conn, Option<String>), String> {
    let port = item_text(dlg, ID_PORT);
    let auth = selected_auth(dlg);
    let typed = Some(get_text(item(dlg, ID_PASSWORD))).filter(|p| !p.is_empty() && auth == Auth::Password);
    let c = Conn {
        name: item_text(dlg, ID_NAME),
        host: item_text(dlg, ID_HOST),
        user: item_text(dlg, ID_USER),
        port: if port.is_empty() { 22 } else { port.parse().map_err(|_| "Port must be 1-65535")? },
        drive: match combo_selection(dlg, ID_DRIVE) {
            0 => None,
            i => Some((b'D' + i as u8 - 1) as char),
        },
        path: item_text(dlg, ID_PATH),
        auth,
        key: Some(item_text(dlg, ID_KEY)).filter(|k| !k.is_empty() && auth == Auth::Key),
        password: match auth {
            Auth::Password if typed.is_some() => Some(String::new()),
            Auth::Password => saved_password.clone(),
            _ => None,
        },
        options: item_text(dlg, ID_OPTIONS).split_whitespace().map(String::from).collect(),
        auto: is_checked(dlg, ID_AUTO),
        reconnect: is_checked(dlg, ID_RECONNECT),
    };
    c.validate()?;
    if c.name.contains(['[', ']']) {
        return Err("Name must not contain [ or ]".into());
    }
    if let Some(k) = &c.key {
        if !Path::new(k).is_file() {
            return Err(format!("Key file not found:\n{k}"));
        }
    }
    Ok((c, typed))
}

/// Shows the connection editor. `taken` are the names of the other connections.
pub fn edit_connection(owner: HWND, title: &str, conn: &Conn, taken: Vec<String>) -> Option<(Conn, Option<String>)> {
    let f = create_dialog(owner, title, 480, 432);
    let (lx, lw, x, w) = (18, 104, 128, 334);

    f.label("Name", lx, 18, lw);
    let name = f.edit(ID_NAME, &conn.name, "My server", x, 18, w);

    f.label("Host", lx, 50, lw);
    f.edit(ID_HOST, &conn.host, "192.168.1.10 or example.com", x, 50, 222);
    f.label("Port", x + 232, 50, 36);
    f.edit(ID_PORT, &conn.port.to_string(), "22", x + 270, 50, w - 270);

    f.label("User", lx, 82, lw);
    f.edit(ID_USER, &conn.user, "root", x, 82, w);

    f.label("Authentication", lx, 114, lw);
    let auths: Vec<String> = Auth::ALL.iter().map(|a| a.label().to_string()).collect();
    let auth_index = Auth::ALL.iter().position(|a| *a == conn.auth).unwrap_or(0);
    f.combo(ID_AUTH, &auths, auth_index, x, 114, 222);

    f.control("STATIC", "Private key", 0, 0, ID_KEY_LABEL, lx, 150, lw, 18);
    f.edit(ID_KEY, conn.key.as_deref().unwrap_or(""), &format!("{}\\id_rsa", ssh_dir()), x, 146, w - 90);
    f.button(ID_KEY_BROWSE, "Browse...", x + w - 84, 146, 84, 25);
    f.control("STATIC", "Password", 0, 0, ID_PW_LABEL, lx, 150, lw, 18);
    let saved = conn.password.clone().filter(|_| conn.auth == Auth::Password);
    let pw_cue = if saved.is_some() { "(unchanged)" } else { "" };
    f.edit_styled(ID_PASSWORD, "", pw_cue, ES_PASSWORD as u32, x, 146, w);
    f.muted(ID_AUTH_HINT, "", x, 174, w, 2);

    f.label("Remote path", lx, 206, lw);
    f.edit(ID_PATH, &conn.path, "empty = home,  /abs/path = absolute", x, 206, w);

    f.label("Drive letter", lx, 238, lw);
    let sel = conn.drive.map_or(0, |d| (d as u8 - b'D') as usize + 1);
    f.combo(ID_DRIVE, &drive_items(), sel, x, 238, 100);

    f.checkbox(ID_AUTO, "Connect when sshfs-win-tray starts", conn.auto, x, 272, w);
    f.checkbox(ID_RECONNECT, "Reconnect automatically after network loss", conn.reconnect, x, 298, w);

    f.label("Extra options", lx, 332, lw);
    f.edit(ID_OPTIONS, &conn.options.join(" "), "sshfs options, e.g. -ocompression=yes", x, 332, w);

    f.button(IDOK, "Save", x + w - 196, 384, 96, 32);
    f.button(IDCANCEL, "Cancel", x + w - 96, 384, 96, 32);
    update_auth_ui(f.hwnd, saved.is_some());
    focus(name);

    let saved2 = saved.clone();
    let ok = run_modal(owner, &f, move |dlg, id, code| match id {
        ID_AUTH if code == CBN_SELCHANGE => {
            update_auth_ui(dlg, saved2.is_some());
            None
        }
        ID_KEY_BROWSE => {
            let cur = item_text(dlg, ID_KEY);
            if let Some(p) = browse_file(dlg, "All files|*.*", &cur, &ssh_dir()) {
                set_text(item(dlg, ID_KEY), &p);
            }
            None
        }
        IDOK => match read_conn(dlg, &saved2) {
            Ok((c, _)) if taken.iter().any(|t| t.eq_ignore_ascii_case(&c.name)) => {
                message_box(dlg, &format!("A connection named \"{}\" already exists.", c.name), MB_ICONWARNING);
                None
            }
            Ok(_) => Some(true),
            Err(e) => {
                message_box(dlg, &e, MB_ICONWARNING);
                None
            }
        },
        _ => None,
    });
    let result = if ok { read_conn(f.hwnd, &saved).ok() } else { None };
    close_dialog(owner, f);
    result
}

/// Asks for the password of `server`. Returns the password and whether to
/// remember it.
pub fn ask_password(owner: HWND, name: &str, server: &str) -> Option<(String, bool)> {
    let f = create_dialog(owner, &format!("Connect to {name}"), 400, 178);
    f.label(&format!("Password for {server}"), 18, 14, 364);
    let pw = f.edit_styled(ID_PASSWORD, "", "", ES_PASSWORD as u32, 18, 42, 364);
    f.checkbox(ID_REMEMBER, "Remember (stored encrypted for this Windows user)", false, 18, 78, 364);
    f.button(IDOK, "Connect", 190, 130, 96, 32);
    f.button(IDCANCEL, "Cancel", 286, 130, 96, 32);
    focus(pw);
    let ok = run_modal(owner, &f, |dlg, id, _| match id {
        IDOK if get_text(item(dlg, ID_PASSWORD)).is_empty() => None,
        IDOK => Some(true),
        _ => None,
    });
    let result = ok.then(|| (get_text(item(f.hwnd, ID_PASSWORD)), is_checked(f.hwnd, ID_REMEMBER)));
    close_dialog(owner, f);
    result
}

pub struct Settings {
    pub sshfs_win: Option<String>,
    pub log_dir: Option<String>,
    /// Config next to the exe (true) or in %APPDATA% (false).
    pub portable: bool,
    pub autostart: bool,
    pub debug: bool,
}

/// Paths shown in the settings dialog.
pub struct Places {
    pub detected_sshfs_win: Option<String>,
    /// config.ini next to the exe, or why it cannot be kept there.
    pub portable_config: Result<String, String>,
    pub appdata_config: String,
    pub default_log_dir: String,
}

pub fn settings(owner: HWND, s: &Settings, places: Places) -> Option<Settings> {
    let f = create_dialog(owner, "Settings", 520, 330);
    let (lx, lw, x, w) = (18, 104, 128, 374);

    f.label("sshfs-win.exe", lx, 18, lw);
    let cue = places.detected_sshfs_win.as_deref().unwrap_or(r"C:\Program Files\SSHFS-Win\bin\sshfs-win.exe");
    f.edit(ID_SSHFS, s.sshfs_win.as_deref().unwrap_or(""), cue, x, 18, w - 90);
    f.button(ID_SSHFS_BROWSE, "Browse...", x + w - 84, 18, 84, 25);
    let hint = if places.detected_sshfs_win.is_some() {
        "Leave empty to use the detected installation."
    } else {
        "SSHFS-Win was not found, please select sshfs-win.exe."
    };
    f.muted(-1, hint, x, 47, w, 1);

    f.label("Config file", lx, 78, lw);
    let locations = ["Next to sshfs-win-tray.exe (portable)".to_string(), "In the user profile (%APPDATA%)".to_string()];
    f.combo(ID_LOCATION, &locations, if s.portable { 0 } else { 1 }, x, 78, 270);
    f.button(ID_OPEN_DIR, "Open folder", x + w - 96, 78, 96, 25);
    let portable_config = places.portable_config.clone();
    let cfg_path = move |portable: bool| {
        if portable {
            places.portable_config.clone().unwrap_or_else(|why| format!("({why})"))
        } else {
            places.appdata_config.clone()
        }
    };
    f.muted(ID_CFG_PATH, &cfg_path(s.portable), x, 107, w, 0);

    f.label("Log folder", lx, 138, lw);
    f.edit(ID_LOG_DIR, s.log_dir.as_deref().unwrap_or(""), &places.default_log_dir, x, 138, w - 90);
    f.button(ID_LOG_BROWSE, "Browse...", x + w - 84, 138, 84, 25);
    f.muted(-1, "Empty = a \"logs\" folder next to the config file.", x, 167, w, 1);

    f.checkbox(ID_STARTUP, "Start with Windows (in the notification area)", s.autostart, x, 198, w);
    f.checkbox(ID_DEBUG, "Debug mode: show the log panel and verbose ssh output", s.debug, x, 224, w);

    f.button(IDOK, "OK", x + w - 196, 280, 96, 32);
    f.button(IDCANCEL, "Cancel", x + w - 96, 280, 96, 32);

    let ok = run_modal(owner, &f, move |dlg, id, code| match id {
        ID_SSHFS_BROWSE => {
            let dir = r"C:\Program Files\SSHFS-Win\bin";
            if let Some(p) = browse_file(dlg, "sshfs-win.exe|sshfs-win.exe|Programs|*.exe", &item_text(dlg, ID_SSHFS), dir) {
                set_text(item(dlg, ID_SSHFS), &p);
            }
            None
        }
        ID_LOCATION if code == CBN_SELCHANGE => {
            set_text(item(dlg, ID_CFG_PATH), &cfg_path(combo_selection(dlg, ID_LOCATION) == 0));
            None
        }
        ID_OPEN_DIR => {
            let p = cfg_path(combo_selection(dlg, ID_LOCATION) == 0);
            if let Some(dir) = Path::new(&p).parent().filter(|d| d.is_dir()) {
                crate::app::shell_open(&dir.to_string_lossy(), None);
            }
            None
        }
        ID_LOG_BROWSE => {
            if let Some(p) = browse_folder(dlg, "Folder for connection logs") {
                set_text(item(dlg, ID_LOG_DIR), &p);
            }
            None
        }
        IDOK => {
            let p = item_text(dlg, ID_SSHFS);
            if !p.is_empty() && !Path::new(&p).is_file() {
                message_box(dlg, &format!("File not found:\n{p}"), MB_ICONWARNING);
                return None;
            }
            if let (0, Err(why)) = (combo_selection(dlg, ID_LOCATION), &portable_config) {
                message_box(dlg, &format!("{why}\nKeep the config file in the user profile."), MB_ICONWARNING);
                return None;
            }
            Some(true)
        }
        _ => None,
    });
    let result = ok.then(|| Settings {
        sshfs_win: Some(item_text(f.hwnd, ID_SSHFS)).filter(|p| !p.is_empty()),
        log_dir: Some(item_text(f.hwnd, ID_LOG_DIR)).filter(|p| !p.is_empty()),
        portable: combo_selection(f.hwnd, ID_LOCATION) == 0,
        autostart: is_checked(f.hwnd, ID_STARTUP),
        debug: is_checked(f.hwnd, ID_DEBUG),
    });
    close_dialog(owner, f);
    result
}

pub const REPO_URL: &str = "https://github.com/huangzhenming/sshfs-win-tray";

/// What the app is and is not; shown in the About dialog.
const PRINCIPLES: [(&str, &str); 5] = [
    ("Simple", "One window, one job: SSH servers as drive letters."),
    ("Portable", "A single exe; settings can live right next to it."),
    ("Lean", "Only long-stable Win32 APIs, so new Windows keeps working."),
    ("Open", "MIT licensed. Source, issues and releases on GitHub."),
    ("Thin", "SSH and file systems are left to SSHFS-Win and WinFsp."),
];

pub fn about(owner: HWND) {
    const SS_ICON: u32 = 0x3;
    let f = create_dialog(owner, "About sshfs-win-tray", 500, 398);
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{LoadImageW, SendMessageW, IMAGE_ICON, STM_SETICON};
        let n = f.px(48);
        let icon = LoadImageW(hinstance(), 1 as _, IMAGE_ICON, n, n, 0);
        let pic = f.control("STATIC", "", SS_ICON, 0, -1, 24, 22, 48, 48);
        SendMessageW(pic, STM_SETICON, icon as usize, 0);
        let title = f.control("STATIC", "SSHFS-Win Tray", SS_NOPREFIX, 0, -1, 88, 20, 340, 30);
        SendMessageW(title, WM_SETFONT, font("", 15, 600) as usize, 0);
    }
    f.muted(-1, &format!("Version {}", env!("APP_VERSION")), 90, 52, 340, 1);
    f.label("A small GUI and tray front end for SSHFS-Win.", 24, 86, 452);

    let mut y = 120;
    for (word, text) in PRINCIPLES {
        let w = f.control("STATIC", word, SS_NOPREFIX, 0, -1, 24, y, 80, 20);
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(w, WM_SETFONT, font("", 9, 600) as usize, 0) };
        f.muted(-1, text, 104, y, 372, 1);
        y += 26;
    }
    f.muted(-1, "Unofficial, built on SSHFS-Win and WinFsp (not affiliated with them). Inspired by SSHFS-Win Manager.", 24, y + 14, 452, 2);
    f.muted(-1, &format!("MIT License.  {REPO_URL}"), 24, y + 54, 452, 1);

    f.button(IDOK, "View on GitHub", 256, 348, 130, 32);
    f.button(IDCANCEL, "Close", 392, 348, 84, 32);
    if run_modal(owner, &f, |_, id, _| (id == IDOK).then_some(true)) {
        crate::app::shell_open(REPO_URL, None);
    }
    close_dialog(owner, f);
}
