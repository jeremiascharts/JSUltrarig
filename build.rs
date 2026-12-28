use std::{path::PathBuf, process::Command};

fn main() {
    let files = ["src/window.c", "src/wasapi.c", "src/cable.c"];
    let others = ["src/app.rc", "src/app.manifest", "src/app.ico", "vendor/webview2/WebView2.h"];
    for file in files.into_iter().chain(others) {
        println!("cargo:rerun-if-changed={file}");
    }
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => {}
        Ok("macos") if std::env::var_os("CARGO_CFG_SIMULATED").is_none() => return mac(),
        _ => return,
    }
    cc::Build::new()
        .files(files)
        .include("vendor/webview2")
        .flag_if_supported("/utf-8")
        .compile("window");
    for lib in ["user32", "gdi32", "winmm", "shell32", "ole32", "advapi32", "dwmapi", "cfgmgr32"] {
        println!("cargo:rustc-link-lib={lib}");
    }
    resources();
}

fn mac() {
    let files = ["src/window.m", "src/page.m", "src/coreaudio.m", "src/net.m", "src/cable.m"];
    for file in files.into_iter().chain(["src/page.h"]) {
        println!("cargo:rerun-if-changed={file}");
    }
    cc::Build::new().files(files).flag("-fobjc-arc").flag("-Wno-unused-parameter").compile("mac");
    for name in ["Cocoa", "WebKit", "CoreAudio", "CoreMIDI", "AVFoundation", "IOKit"] {
        println!("cargo:rustc-link-lib=framework={name}");
    }
}

/// The icon, the manifest and what Explorer says of the file (`app.rc`). The program works the
/// same without them, so a toolchain without `windres` only warns.
fn resources() {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app.o");
    let numbers = version.replace('.', ",");
    let made = ["x86_64-w64-mingw32-windres", "llvm-windres", "windres"].iter().any(|tool| {
        Command::new(tool)
            .args(["-I", "src", "-i", "src/app.rc", "-O", "coff", "-o"])
            .arg(&out)
            .arg(format!("-DVERSION={numbers},0"))
            .arg(format!("-DVERSION_TEXT=\\\"{version}\\\""))
            .status()
            .is_ok_and(|s| s.success())
    });
    if made {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    } else {
        println!("cargo:warning=sin windres: el programa queda sin icono ni datos de versión");
    }
}
