// What isn't in Rust: each format, and what is seen.
fn main() {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mac = std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos";
    for at in ["src", "../src/page.m", "../src/page.h"] {
        println!("cargo:rerun-if-changed={at}");
    }
    let build = || {
        let mut build = cc::Build::new();
        // (nothing there is called from here, and what a DAW looks for has to be in the file)
        build.link_lib_modifier("+whole-archive").warnings(true).flag_if_supported("-Wno-unused-parameter");
        build.define("VERSION", &format!("\"{version}\"")[..]);
        build
    };
    let mut cpp = build();
    cpp.cpp(true).cpp_link_stdlib(None).file("src/vst3.cpp");
    for flag in ["-std=c++17", "-fno-exceptions", "-fno-rtti", "-fvisibility=hidden"] {
        cpp.flag(flag);
    }
    if mac {
        // (the names of these classes are for the whole DAW: another version of this may be in it)
        let named = format!("JSUltraRig_{}_##x", version.replace('.', "_"));
        build()
            .files(["src/view.m", "src/au.m", "../src/page.m"])
            .flag("-fobjc-arc")
            .flag("-fvisibility=hidden")
            .define("NAMED(x)", &named[..])
            .compile("seen");
        for name in ["Cocoa", "WebKit", "AudioToolbox", "CoreAudio"] {
            println!("cargo:rustc-link-lib=framework={name}");
        }
        for name in ["GetPluginFactory", "bundleEntry", "bundleExit", "JSUltraRigAU"] {
            println!("cargo:rustc-cdylib-link-arg=-Wl,-exported_symbol,_{name}");
        }
        // (or it would be the folder where it was built)
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,js-ultrarig-plugin");
    } else {
        cpp.file("src/view.cpp").include("../vendor/webview2");
        for lib in ["user32", "gdi32", "shell32", "ole32", "advapi32"] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
    cpp.compile("formats");
}
