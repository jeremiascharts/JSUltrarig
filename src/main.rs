#![cfg_attr(windows, windows_subsystem = "windows")]
// (only a window and a sound card use some of it, or only a system)
#![allow(dead_code)]
mod app;
mod editor;
mod firmware;
mod guard;
mod http;
mod image;
mod keep;
mod live;
mod meter;
mod migrate;
mod nam;
mod net;
mod packages;
mod poll;
mod port;
mod rack;
mod releases;
mod rig;
mod settings;
mod site;
mod sound;
mod store;
mod system;
mod wav;
mod window;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--rig") {
        std::process::exit(rig::console(args.into_iter().skip(1)));
    }
    if args.first().is_some_and(|a| a == "--plugin") {
        std::process::exit(app::daw::main());
    }
    #[cfg(windows)]
    window::open();
    #[cfg(target_os = "macos")]
    if args.is_empty() {
        return window::open();
    }
    // Elsewhere, or with a folder to look at, there is no window nor a sound card: only a page.
    #[cfg(not(windows))]
    {
        let [folder] = &args[..] else {
            eprintln!("Uso: js-ultrarig-virtual CARPETA\n     js-ultrarig-virtual --rig FIRMWARE.json ORDEN…");
            std::process::exit(2);
        };
        let begun = app::App::start(folder.as_ref()).and_then(|a| Ok((a, site::start(a)?)));
        match begun {
            Ok((app, url)) => {
                println!("{url}");
                window::stay_open();
                app.end();
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
}
