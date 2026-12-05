# Architecture

## Principles

This program only launches `sshfs-win.exe`. SSH, SFTP and the file system are handled by
SSHFS-Win and WinFsp. It uses only long-stable Win32 APIs and never calls external tools
such as wmic, PowerShell or taskkill, so it keeps working on new Windows versions.

The only dependency is [`windows-sys`](https://crates.io/crates/windows-sys). The UI is built
directly from standard Win32 controls; the INI parser is hand-written. `build.rs` uses mingw's
`windres` to embed the icons and the manifest (visual styles, DPI awareness).

## Files

```
assets/         icons (make-icons.sh generates the .ico files from icon.png), README image
build.rs        embeds icons + manifest as resources
src/main.rs     entry point
src/config.rs   data model, INI load/save, sshfs-win arguments (platform independent, unit tests)
src/app.rs      main window, tray, connection state, process management
src/dialogs.rs  edit / password / settings / about dialogs
src/win.rs      Win32 helpers: controls, theme, modal dialogs, file pickers, DPAPI
```

## Mount command

```
sshfs-win.exe svc <PREFIX> <X:> <DOMAIN\USER> [sshfs options...]
```

- `PREFIX` is `\<class>\USER@HOST[!PORT][\PATH]`. The class selects the authentication and the
  start directory: `sshfs.k` / `sshfs.kr` (private key; home / root), `sshfs` / `sshfs.r`
  (password; home / root).
- The third argument is required: sshfs-win accepts extra sshfs options only after it.
- Private key: `-oIdentityFile=<cygwin path>` is appended. By default sshfs-win only specifies
  `~/.ssh/id_rsa`.
- Password: for `sshfs` / `sshfs.r` sshfs-win adds `-opassword_stdin` (this relies on the
  registry value `Credentials=1` written by the SSHFS-Win installer). The password is written
  as one line to the child's stdin, which is then closed; it never appears on a command line
  or in a log. Saved passwords are encrypted with DPAPI for the current Windows user.
- stdout/stderr go to the connection's log file; the process is started with `CREATE_NO_WINDOW`.

## Process lifetime

Each connection has its own Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). sshfs-win.exe is
assigned to it right after it starts; the sshfs.exe and ssh.exe it spawns end up in the same job.

- Disconnect: `TerminateJobObject` ends only this connection's process tree.
- This program exits or crashes: the job handle is closed and the processes end with it, no
  orphans are left behind.
- WinFsp removes the drive letter when sshfs.exe exits.

## State

A 1-second timer on the UI thread polls each connection; there are no background threads:

```
Idle ─connect─► Mounting ─drive appears─► Mounted
                  │                         │
                  └─exit / 30 s timeout─────┴─exit─► Failed(reason)
```

- Drive letters are checked with `GetLogicalDrives()`, which does not touch the file system and
  so cannot block on a dead network drive.
- The failure reason is the first known error in the sshfs output (e.g. `Permission denied`),
  otherwise its last line.

## Caveats

- The app state lives in a `thread_local! RefCell` accessed through `with_app`
  (`try_borrow_mut`). The modal loops of dialogs and message boxes dispatch `WM_TIMER`, so never
  open one while holding the state.
- When the config is moved from the exe folder to `%APPDATA%`, the old file must be deleted,
  otherwise the next start finds it first.
- Never keep the config in a winget package folder (`config::is_winget_package`): winget may
  clear it on upgrade or uninstall, and a second copy of the exe would not find it.

## Testing

- The unit tests in `config.rs` run in the Linux container via `./build.sh`.
- Mounting has to be verified manually on Windows.
