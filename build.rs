//! Embeds the icons (assets/*.ico) and the application manifest (visual
//! styles, DPI awareness) using windres from mingw-w64. Without windres the
//! exe still works, with a drawn fallback icon and classic-looking controls.
use std::path::Path;
use std::process::Command;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
      processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware>
  </windowsSettings></application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v2"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
</assembly>
"#;

/// Icon resource ids, see `app.rs`: 1 = app, 2..4 = tray with status dot.
const ICONS: [(u32, &str); 4] = [(1, "icon.ico"), (2, "tray-1.ico"), (3, "tray-2.ico"), (4, "tray-3.ico")];

/// Version shown in the app: `git describe --tags --always --dirty` without the
/// leading "v", e.g. "1.2.0", "1.2.0-3-gabc1234" or "1.2.0-dirty". The git tag
/// is the only place the version is set; Cargo.toml's version is a placeholder.
fn git_version() -> String {
    let out = Command::new("git").args(["describe", "--tags", "--always", "--dirty"]).output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().trim_start_matches('v').to_string(),
        _ => "dev".into(),
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets");
    // Re-run (and so re-read the version) on commits, tags and source edits.
    for p in ["src", "Cargo.toml", ".git/HEAD", ".git/index", ".git/refs/tags"] {
        println!("cargo:rerun-if-changed={p}");
    }
    println!("cargo:rustc-env=APP_VERSION={}", git_version());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);
    let assets = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    let mut rc = String::new();
    for (id, file) in ICONS {
        rc += &format!("{id} ICON \"{}\"\n", assets.join(file).display().to_string().replace('\\', "/"));
    }
    rc += "1 24 \"app.manifest\"\n";
    std::fs::write(out.join("app.manifest"), MANIFEST).unwrap();
    std::fs::write(out.join("app.rc"), rc).unwrap();

    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| format!("{arch}-w64-mingw32-windres"));
    let ok = Command::new(&windres)
        .current_dir(out)
        .args(["-i", "app.rc", "-o", "app.o", "--output-format=coff"])
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", out.join("app.o").display());
    } else {
        println!("cargo:warning={windres} not found: building without icons and manifest");
    }
}
