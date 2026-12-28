use std::{path::PathBuf, process::Command};

fn main() {
    for file in ["src/window.c", "src/app.rc", "src/app.manifest", "src/app.ico", "vendor/webview2/WebView2.h"] {
        println!("cargo:rerun-if-changed={file}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    cc::Build::new()
        .file("src/window.c")
        .include("vendor/webview2")
        .flag_if_supported("/utf-8")
        .compile("window");
    for lib in ["user32", "gdi32", "winmm", "shell32", "ole32", "advapi32", "dwmapi"] {
        println!("cargo:rustc-link-lib={lib}");
    }
    resources();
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
