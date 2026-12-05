# Features

Manages a list of SSH connections and mounts each one as a drive letter. Mounting is done by
`sshfs-win.exe`; this program only starts and stops it.

- Add, edit, duplicate and delete connections
- Three authentication methods: private key file, saved password (DPAPI-encrypted), password
  asked on connect
- Drive letter: fixed, or the first free one
- Connect at startup; reconnect after network loss (sshfs `-oreconnect`)
- Stays in the notification area when the window is closed; optional start with Windows
- Debug mode: shows the sshfs/ssh output

## Config file

`config.ini` is looked up in the exe folder, then in `%APPDATA%\sshfs-win-tray`. If neither has
one, it is created in the exe folder when that is writable, otherwise in `%APPDATA%`.
An exe installed by winget (inside a `WinGet\Packages` folder) always uses `%APPDATA%`, since
winget owns that folder; a config left there by version 0.1.0 is moved to `%APPDATA%` on start
unless one exists there already. The program reads and writes it:

```ini
debug = no

[NAS]
host = 192.168.1.10
user = alice
drive = X
auth = key
auto = no
reconnect = yes
```

| Key | Meaning |
|---|---|
| `sshfs-win`, `log-dir`, `debug` | Global (before the first `[section]`): path to sshfs-win.exe (detected by default), log folder (default `<config folder>\logs`), debug mode |
| `host`, `user` | Required |
| `port` | Default 22 |
| `drive` | `D`..`Z` or `auto` |
| `path` | Empty = home; starting with `/` = absolute path |
| `auth` | `key`, `password` or `ask` |
| `key` | Private key path; empty = `%USERPROFILE%\.ssh\id_rsa` |
| `password` | DPAPI ciphertext (base64), written by the program |
| `options` | Extra sshfs options, separated by spaces |
| `auto`, `reconnect` | `yes` / `no` |

Each connection's sshfs-win output is written to `<name>.log` in the log folder.

## Out of scope

- Private keys with a passphrase
- A GUI for sshfs options (use `options`)
- Host key verification (sshfs-win's svc mode always uses `StrictHostKeyChecking=no`)
- An installer
