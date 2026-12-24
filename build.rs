fn main() {
    println!("cargo:rerun-if-changed=src/window.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        cc::Build::new()
            .file("src/window.c")
            .flag_if_supported("/utf-8")
            .compile("panel");
        for lib in [
            "user32", "gdi32", "comdlg32", "winmm", "shell32", "advapi32",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
}
