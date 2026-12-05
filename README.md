# <img src="assets/icon.png" width="40" align="top"> sshfs-win-tray

[![CI](https://github.com/huangzhenming/sshfs-win-tray/actions/workflows/ci.yml/badge.svg)](https://github.com/huangzhenming/sshfs-win-tray/actions/workflows/ci.yml)

A small GUI and tray front end for [SSHFS-Win](https://github.com/winfsp/sshfs-win):
mount SSH servers as Windows drive letters.

A single ~600 KB `.exe`, no installer, no runtime, no dependencies beyond SSHFS-Win itself.

![Main window](assets/menu.png)

It keeps a list of connections and starts/stops `sshfs-win.exe svc` for them.

> **Unofficial.** sshfs-win-tray is an independent community project. It is not affiliated
> with or endorsed by the [SSHFS-Win](https://github.com/winfsp/sshfs-win) /
> [WinFsp](https://github.com/winfsp/winfsp) projects; it only runs their tools.

## Principles

- **Simple** – one window, one job: SSH servers as drive letters. No feature creep.
- **Portable** – a single exe; settings can live right next to it.
- **Lean** – depends on as little of Windows as possible: only long-stable Win32 APIs, no
  wmic, PowerShell, .NET or other runtimes that Windows may change or remove, so it keeps
  working on new Windows versions.
- **Open** – MIT licensed. Source, issues and releases on GitHub.
- **Thin** – SSH and file systems are left to SSHFS-Win and WinFsp, so Windows updates are
  their job, not ours.

## Install

1. Install [WinFsp](https://github.com/winfsp/winfsp) and SSHFS-Win:
   `winget install WinFsp.WinFsp SSHFS-Win.SSHFS-Win`
2. Download `sshfs-win-tray.exe` from [Releases](https://github.com/huangzhenming/sshfs-win-tray/releases/latest),
   put it in a folder of your choice and run it.
   The exe is not code-signed, so on first start Windows SmartScreen may say "Windows
   protected your PC"; choose *More info → Run anyway*. Each release lists the exe's SHA-256.

## Use

- **Add...** opens the connection editor: name, host, port, user, authentication, remote path,
  drive letter (or *Auto*), connect at startup, reconnect automatically, extra sshfs options.
- Authentication is one of *Private key (file)*, *Password (saved)* or *Password (ask on
  connect)*. Saved passwords are encrypted with Windows DPAPI for the current user; they are
  never put on a command line.
- Select a connection and click **Connect** (or double-click it). **Open drive** opens it in
  Explorer. **Edit / Duplicate / Delete** work on the selected, disconnected connection.
- **Settings...**: location of `sshfs-win.exe` (detected automatically), where the config file
  and the logs are kept, *Start with Windows*, and *Debug mode*, which shows a log panel with
  sshfs-win/ssh output and makes ssh verbose.
- Closing the window keeps the app in the notification area. The tray icon gets a status dot:
  yellow (connecting), green (connected) or red (an error; hover or open the window to see
  why). Right-click it to connect/disconnect or exit.

Settings and connections are stored in `config.ini` (plain INI) **next to the exe** when that
folder is writable (portable), otherwise in `%APPDATA%\sshfs-win-tray`. An existing file is
looked up in that order; Settings can move it. When installed with winget it is always kept in
`%APPDATA%\sshfs-win-tray`, so upgrades and uninstalls leave it alone. Each connection's sshfs output goes to
`logs\<name>.log` next to the config, or to the log folder chosen in Settings.

## Notes

- **Host keys are not verified.** SSHFS-Win's `svc` mode (also used by Explorer's
  "Map network drive") runs ssh with `StrictHostKeyChecking=no`. Only use it on networks you trust.
- Keys with a passphrase are not supported; use password authentication or a key without one.
- Password authentication relies on the `\sshfs\` registry entries created by the SSHFS-Win
  installer (`Credentials=1`).
- Exiting sshfs-win-tray (tray menu → Exit) disconnects everything it connected.

## Build

Cross-compiled from Linux with Docker, no Rust needed on the host:

```sh
./build.sh   # -> target/x86_64-pc-windows-gnu/release/sshfs-win-tray.exe
```

See [docs/build.md](docs/build.md). CI (GitHub Actions) runs the same build, lints, tests,
checks that the exe imports only Windows system DLLs, starts it on Windows Server 2022/2025,
and publishes a release for every `vX.Y.Z` tag. Design notes are in [docs/](docs/).

## License

MIT
