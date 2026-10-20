//! sshfs-win-tray: a small GUI and tray front end for SSHFS-Win.
//!
//! Everything SSH/FUSE related is delegated to `sshfs-win.exe svc`; this program
//! keeps a list of connections, starts/stops one sshfs-win process per
//! connection and shows the result.
#![cfg_attr(windows, windows_subsystem = "windows")]

// Only the unit tests use it on other platforms.
#[cfg_attr(not(windows), allow(dead_code))]
mod config;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod dialogs;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("sshfs-win-tray only runs on Windows");
}
