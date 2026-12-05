//! Settings/connection model, INI load/save and sshfs-win command line
//! construction. Platform independent so it can be unit tested on any host.

const HEADER: &str = "# sshfs-win-tray configuration, normally edited from the app window.\r\n";

/// Options added when "reconnect automatically" is ticked.
pub const RECONNECT_OPTIONS: [&str; 3] = ["-oreconnect", "-oServerAliveInterval=15", "-oServerAliveCountMax=3"];
/// Added in debug mode: ssh prints its connection/authentication steps.
pub const DEBUG_OPTION: &str = "-oLogLevel=DEBUG1";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Auth {
    /// Private key file (or sshfs-win's default `~/.ssh/id_rsa`).
    Key,
    /// Password stored in the config, encrypted for the current Windows user.
    Password,
    /// Password asked for on every connect.
    Ask,
}

impl Auth {
    pub const ALL: [Auth; 3] = [Auth::Key, Auth::Password, Auth::Ask];

    pub fn label(self) -> &'static str {
        match self {
            Auth::Key => "Private key (file)",
            Auth::Password => "Password (saved)",
            Auth::Ask => "Password (ask on connect)",
        }
    }

    fn ini(self) -> &'static str {
        match self {
            Auth::Key => "key",
            Auth::Password => "password",
            Auth::Ask => "ask",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conn {
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    /// `None` = first free letter, searched from Z: downwards.
    pub drive: Option<char>,
    pub path: String,
    pub auth: Auth,
    pub key: Option<String>,
    /// Encrypted password (opaque, see `win::protect`), base64.
    pub password: Option<String>,
    pub options: Vec<String>,
    pub auto: bool,
    pub reconnect: bool,
}

impl Default for Conn {
    fn default() -> Self {
        Conn {
            name: String::new(),
            host: String::new(),
            user: String::new(),
            port: 22,
            drive: None,
            path: String::new(),
            auth: Auth::Key,
            key: None,
            password: None,
            options: Vec::new(),
            auto: false,
            reconnect: true,
        }
    }
}

impl Conn {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Name is required".into());
        }
        if self.host.trim().is_empty() {
            return Err("Host is required".into());
        }
        if self.user.trim().is_empty() {
            return Err("User is required".into());
        }
        if self.port == 0 {
            return Err("Port must be 1-65535".into());
        }
        if self.auth == Auth::Password && self.password.is_none() {
            return Err("Password is required".into());
        }
        Ok(())
    }

    pub fn server(&self) -> String {
        if self.port == 22 {
            format!("{}@{}", self.user, self.host)
        } else {
            format!("{}@{}:{}", self.user, self.host, self.port)
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Config {
    pub sshfs_win: Option<String>,
    pub log_dir: Option<String>,
    pub debug: bool,
    pub conns: Vec<Conn>,
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" | "on" => Some(true),
        "no" | "false" | "0" | "off" | "" => Some(false),
        _ => None,
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

/// (key, value, line number)
type KeyValue = (String, String, usize);
/// (section name, line number, key/value pairs)
type Section = (String, usize, Vec<KeyValue>);

/// Parses the config. Invalid lines/sections are reported in the returned
/// error list and skipped; everything valid is still returned.
pub fn parse(text: &str) -> (Config, Vec<String>) {
    let mut cfg = Config::default();
    let mut errors = Vec::new();
    let mut sections: Vec<Section> = Vec::new();

    for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let name = name.trim().to_string();
            if name.is_empty() {
                errors.push(format!("line {n}: empty section name"));
            } else if sections.iter().any(|s| s.0.eq_ignore_ascii_case(&name)) {
                errors.push(format!("line {n}: duplicate connection [{name}]"));
            }
            sections.push((name, n, Vec::new()));
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            errors.push(format!("line {n}: expected key = value"));
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_string());
        match (sections.last_mut(), k.as_str()) {
            (Some(s), _) => s.2.push((k, v, n)),
            (None, "sshfs-win") => cfg.sshfs_win = Some(v).filter(|v| !v.is_empty()),
            (None, "log-dir") => cfg.log_dir = Some(v).filter(|v| !v.is_empty()),
            (None, "debug") => match parse_bool(&v) {
                Some(b) => cfg.debug = b,
                None => errors.push(format!("line {n}: debug must be yes or no")),
            },
            (None, _) => errors.push(format!("line {n}: unknown global key '{k}'")),
        }
    }

    for (name, n, kvs) in sections {
        if name.is_empty() || cfg.conns.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
            continue;
        }
        match parse_conn(&name, &kvs) {
            Ok(c) => cfg.conns.push(c),
            Err(e) => errors.push(format!("[{name}] (line {n}): {e}")),
        }
    }
    (cfg, errors)
}

fn parse_conn(name: &str, kvs: &[KeyValue]) -> Result<Conn, String> {
    let mut c = Conn { name: name.to_string(), ..Conn::default() };
    for (k, v, n) in kvs {
        let bool_value = || parse_bool(v).ok_or(format!("line {n}: {k} must be yes or no"));
        match k.as_str() {
            "host" => c.host = v.clone(),
            "user" => c.user = v.clone(),
            "port" => c.port = v.parse().map_err(|_| format!("line {n}: invalid port '{v}'"))?,
            "drive" => c.drive = parse_drive(v).ok_or(format!("line {n}: invalid drive '{v}', use D..Z or auto"))?,
            "path" => c.path = v.clone(),
            "auth" => {
                c.auth = *Auth::ALL
                    .iter()
                    .find(|a| a.ini() == v.to_ascii_lowercase())
                    .ok_or(format!("line {n}: auth must be key, password or ask"))?
            }
            "key" => c.key = Some(v.clone()).filter(|v| !v.is_empty()),
            "password" => c.password = Some(v.clone()).filter(|v| !v.is_empty()),
            "options" => c.options = v.split_whitespace().map(String::from).collect(),
            "auto" => c.auto = bool_value()?,
            "reconnect" => c.reconnect = bool_value()?,
            _ => return Err(format!("line {n}: unknown key '{k}'")),
        }
    }
    c.validate()?;
    Ok(c)
}

/// Accepts "auto"/"" (-> Some(None)), "X", "x", "X:" or "X:\". A..C are rejected.
pub fn parse_drive(v: &str) -> Option<Option<char>> {
    if v.is_empty() || v.eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    let v = v.trim_end_matches('\\').trim_end_matches(':');
    let mut it = v.chars();
    let d = it.next()?.to_ascii_uppercase();
    (it.next().is_none() && ('D'..='Z').contains(&d)).then_some(Some(d))
}

pub fn serialize(cfg: &Config) -> String {
    let mut s = String::from(HEADER);
    if let Some(p) = &cfg.sshfs_win {
        s += &format!("sshfs-win = {p}\r\n");
    }
    if let Some(p) = &cfg.log_dir {
        s += &format!("log-dir = {p}\r\n");
    }
    s += &format!("debug = {}\r\n", yes_no(cfg.debug));
    for c in &cfg.conns {
        s += &format!("\r\n[{}]\r\nhost = {}\r\nuser = {}\r\n", c.name, c.host, c.user);
        if c.port != 22 {
            s += &format!("port = {}\r\n", c.port);
        }
        s += &format!("drive = {}\r\n", c.drive.map_or("auto".to_string(), |d| d.to_string()));
        if !c.path.is_empty() {
            s += &format!("path = {}\r\n", c.path);
        }
        if c.auth != Auth::Key {
            s += &format!("auth = {}\r\n", c.auth.ini());
        }
        if let Some(k) = &c.key {
            s += &format!("key = {k}\r\n");
        }
        if let (Auth::Password, Some(p)) = (c.auth, &c.password) {
            s += &format!("password = {p}\r\n");
        }
        if !c.options.is_empty() {
            s += &format!("options = {}\r\n", c.options.join(" "));
        }
        s += &format!("auto = {}\r\nreconnect = {}\r\n", yes_no(c.auto), yes_no(c.reconnect));
    }
    s
}

/// UNC prefix understood by `sshfs-win svc`: `\CLASS\USER@HOST[!PORT][\PATH]`.
/// The class selects home/root relative paths and the authentication:
/// `sshfs.k`/`sshfs.kr` use public keys, `sshfs`/`sshfs.r` read the password
/// from stdin (their registry entries set `Credentials=1`).
pub fn unc_prefix(c: &Conn) -> String {
    let root = c.path.starts_with('/');
    let class = match (c.auth, root) {
        (Auth::Key, false) => "sshfs.k",
        (Auth::Key, true) => "sshfs.kr",
        (_, false) => "sshfs",
        (_, true) => "sshfs.r",
    };
    let path = c.path.strip_prefix('/').unwrap_or(&c.path);
    let mut s = format!(r"\{class}\{}@{}", c.user, c.host);
    if c.port != 22 {
        s += &format!("!{}", c.port);
    }
    let path = path.trim_matches(|ch| ch == '/' || ch == '\\').replace('/', "\\");
    if !path.is_empty() {
        s.push('\\');
        s += &path;
    }
    s
}

/// Arguments for `sshfs-win.exe`. `locuser` must be passed for sshfs-win to
/// accept any extra sshfs options after it (svc PREFIX X: [LOCUSER] [OPTIONS]).
pub fn mount_args(c: &Conn, drive: char, locuser: &str, debug: bool) -> Vec<String> {
    let mut a = vec!["svc".into(), unc_prefix(c), format!("{drive}:"), locuser.into()];
    if c.auth != Auth::Key {
        a.push("-opassword_stdin,password_stdout".into());
    } else if let Some(k) = &c.key {
        a.push(format!("-oIdentityFile={}", cygwin_path(k).replace(',', "\\,")));
    }
    if c.reconnect {
        a.extend(RECONNECT_OPTIONS.iter().map(|s| s.to_string()));
    }
    if debug {
        a.push(DEBUG_OPTION.into());
    }
    a.extend(c.options.iter().cloned());
    a
}

/// Known ssh/sshfs failure messages and a hint for the user. When a mount
/// fails, the first matching output line is shown instead of the last line
/// (which is usually a generic "read: Connection reset by peer").
const KNOWN_ERRORS: [(&str, &str); 7] = [
    ("Permission denied", "the server rejected the login: check User and that the key is in the server's authorized_keys for that user"),
    ("Could not resolve hostname", "check Host"),
    ("Connection refused", "check Host and Port, is sshd running?"),
    ("Connection timed out", "check Host, Port and the network"),
    ("No route to host", "check Host and the network"),
    ("No such file or directory", "check Remote path"),
    ("Load key", "the private key cannot be read (passphrase-protected keys are not supported)"),
];

/// Returns `line` with a hint if it is a known error, `None` otherwise.
pub fn explain_error(line: &str) -> Option<String> {
    // Printed by sshfs-win's patched sshfs (password_stdout) when login fails.
    if line == "KO" {
        return Some("authentication failed: check User and password".into());
    }
    KNOWN_ERRORS.iter().find(|(pat, _)| line.contains(pat)).map(|(_, hint)| format!("{line}  ({hint})"))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut s = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            s.push(if i <= chunk.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        acc = acc << 6 | B64.iter().position(|&b| b == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// True for a folder inside winget's portable package store
/// (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\...` per user,
/// `%ProgramFiles%\WinGet\Packages\...` per machine). winget owns that folder and
/// may clear it on upgrade or uninstall, so config.ini must not be kept there.
pub fn is_winget_package(dir: &str) -> bool {
    format!("{}\\", dir.to_ascii_lowercase().replace('/', "\\")).contains("\\winget\\packages\\")
}

/// `C:\Users\a\key` -> `/cygdrive/c/Users/a/key` (sshfs/ssh are Cygwin programs).
fn cygwin_path(p: &str) -> String {
    let b = p.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        format!("/cygdrive/{}{}", (b[0] as char).to_ascii_lowercase(), p[2..].replace('\\', "/"))
    } else {
        p.replace('\\', "/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{feff}# comment\r\nsshfs-win = D:\\sshfs\\sshfs-win.exe\r\ndebug = yes\r\n\r\n\
        [nas]\r\nhost = 192.168.1.10\r\nuser = alice\r\ndrive = x:\r\nauto = yes\r\nreconnect = no\r\n\
        [box]\nhost=h\nuser=u\nport=2222\ndrive=auto\npath=/srv/data\nkey=C:\\Users\\a b\\.ssh\\id_ed25519\noptions=-ofoo  -obar=1\n";

    #[test]
    fn parses_sample() {
        let (cfg, errs) = parse(SAMPLE);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(cfg.sshfs_win.as_deref(), Some("D:\\sshfs\\sshfs-win.exe"));
        assert!(cfg.debug);
        assert_eq!(cfg.conns.len(), 2);
        assert_eq!(cfg.conns[0].drive, Some('X'));
        assert!(cfg.conns[0].auto && !cfg.conns[0].reconnect);
        assert_eq!(cfg.conns[1].drive, None);
        assert!(cfg.conns[1].reconnect);
        assert_eq!(cfg.conns[1].port, 2222);
        assert_eq!(cfg.conns[1].options, ["-ofoo", "-obar=1"]);
    }

    #[test]
    fn serialize_roundtrip() {
        let (cfg, _) = parse(SAMPLE);
        let (again, errs) = parse(&serialize(&cfg));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(again.conns, cfg.conns);
        assert_eq!(again.sshfs_win, cfg.sshfs_win);
        assert_eq!(again.debug, cfg.debug);
    }

    #[test]
    fn reports_errors_but_keeps_valid() {
        let (cfg, errs) = parse("[a]\nhost=h\nuser=u\ndrive=C\n[b]\nhost=h\nuser=u\nfoo=1\n[c]\nhost=h\nuser=u\n[c]\n[d]\nhost=h\n");
        assert_eq!(cfg.conns.len(), 1);
        assert_eq!(cfg.conns[0].name, "c");
        assert_eq!(errs.len(), 4, "{errs:?}");
    }

    #[test]
    fn builds_args() {
        let (cfg, _) = parse(SAMPLE);
        assert_eq!(mount_args(&cfg.conns[0], 'X', "PC\\me", false), ["svc", r"\sshfs.k\alice@192.168.1.10", "X:", "PC\\me"]);
        assert_eq!(
            mount_args(&cfg.conns[1], 'Z', "PC\\me", true),
            [
                "svc",
                r"\sshfs.kr\u@h!2222\srv\data",
                "Z:",
                "PC\\me",
                "-oIdentityFile=/cygdrive/c/Users/a b/.ssh/id_ed25519",
                "-oreconnect",
                "-oServerAliveInterval=15",
                "-oServerAliveCountMax=3",
                "-oLogLevel=DEBUG1",
                "-ofoo",
                "-obar=1"
            ]
        );
    }

    #[test]
    fn password_auth() {
        let (cfg, errs) = parse("[p]\nhost=h\nuser=u\nauth=password\npassword=QUJD\n[a]\nhost=h\nuser=u\nauth=ask\npath=/\n[bad]\nhost=h\nuser=u\nauth=password\n");
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert_eq!(cfg.conns[0].auth, Auth::Password);
        assert_eq!(
            mount_args(&cfg.conns[0], 'X', "D\\me", false),
            [
                "svc",
                r"\sshfs\u@h",
                "X:",
                "D\\me",
                "-opassword_stdin,password_stdout",
                "-oreconnect",
                "-oServerAliveInterval=15",
                "-oServerAliveCountMax=3"
            ]
        );
        assert_eq!(unc_prefix(&cfg.conns[1]), r"\sshfs.r\u@h");
        let (again, _) = parse(&serialize(&cfg));
        assert_eq!(again.conns, cfg.conns);
    }

    #[test]
    fn base64_roundtrip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"\x00\xff\x10binary"] {
            assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
    }

    #[test]
    fn explains_errors() {
        assert!(explain_error("KO").is_some());
        let e = explain_error("root@192.168.1.10: Permission denied (publickey,password).").unwrap();
        assert!(e.contains("authorized_keys"));
        assert!(explain_error("debug1: Connecting to h port 22.").is_none());
        assert!(explain_error("read: Connection reset by peer").is_none());
    }

    #[test]
    fn detects_winget_packages() {
        let user = r"C:\Users\a\AppData\Local\Microsoft\WinGet\Packages\huangzhenming.sshfs-win-tray_Microsoft.Winget.Source_8wekyb3d8bbwe";
        assert!(is_winget_package(user));
        assert!(is_winget_package(r"C:\Program Files\WinGet\Packages\huangzhenming.sshfs-win-tray_x"));
        assert!(is_winget_package(r"c:/users/a/appdata/local/microsoft/winget/packages"));
        assert!(!is_winget_package(r"D:\Tools\sshfs-win-tray"));
        assert!(!is_winget_package(r"D:\winget-packages\sshfs-win-tray"));
    }

    #[test]
    fn root_and_relative_paths() {
        let mut c = Conn { user: "u".into(), host: "h".into(), path: "/".into(), ..Conn::default() };
        assert_eq!(c.server(), "u@h");
        assert_eq!(unc_prefix(&c), r"\sshfs.kr\u@h");
        c.path = "a/b/".into();
        assert_eq!(unc_prefix(&c), r"\sshfs.k\u@h\a\b");
    }
}
