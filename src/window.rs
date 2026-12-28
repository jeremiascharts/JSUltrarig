// The window's end in Rust: what `window.c` asks for, or `window.m` on a Mac, and what it is told.
// Where there is no window of ours (another system, or the program looked at in a browser), the few
// things that need one do what they can.
use std::{
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, PoisonError},
};

static OVER: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Where this person's programs keep what they know. (Of whoever it is, and not of the program, which a system
/// may have shut in a place of its own.)
fn home() -> PathBuf {
    #[cfg(windows)]
    let home = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let home = std::env::home_dir().map(|h| h.join("Library/Application Support"));
    home.unwrap_or_default().join("JS UltraRig")
}
/// There the app says where it is, for the plugins.
const PLACE: &str = "carpeta.txt";

fn here_is(folder: &Path) {
    let (home, folder) = (home(), folder.to_string_lossy());
    let at = home.join(PLACE);
    if std::fs::read_to_string(&at).ok().as_deref() != Some(&folder) {
        let _ = std::fs::create_dir_all(home).and_then(|()| std::fs::write(at, &*folder));
    }
}
/// Where the app was the last time.
pub fn the_apps() -> PathBuf {
    let home = home();
    std::fs::read_to_string(home.join(PLACE)).map_or(home, PathBuf::from)
}

/// Until the page says that it is over: for who has no window.
pub fn stay_open() {
    let over = OVER.0.lock().unwrap_or_else(PoisonError::into_inner);
    let _over = OVER.1.wait_while(over, |over| !*over).unwrap_or_else(PoisonError::into_inner);
}
fn over() {
    *OVER.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    OVER.1.notify_all();
}

#[cfg(any(windows, simulated, target_os = "macos"))]
mod its {
    use crate::{app::App, site, system};
    use std::{
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, Ordering::Relaxed},
            OnceLock,
        },
    };

    extern "C" {
        fn window_main();
        fn window_quit();
        fn window_wait();
        fn window_stay();
        fn window_midi_changed();
    }

    static APP: OnceLock<&'static App> = OnceLock::new();
    static ASKED: AtomicBool = AtomicBool::new(false);

    const PACKED: &str = "JS UltraRig está abierto desde dentro del ZIP, y ahí no se guardaría nada.\n\n\
        Cierra esta ventana. Haz clic derecho en el ZIP, elige «Extraer todo», y abre «JS UltraRig» \
        en la carpeta que aparece.";

    /// Opens the window, and stays in it until it is closed.
    pub fn open() {
        // SAFETY: called once, on the program's first thread; it calls back what is below.
        unsafe { window_main() }
    }
    // SAFETY, all of them: they leave a message for the window, from any thread, and it may be gone.
    pub fn quit() {
        super::over();
        unsafe { window_quit() }
    }
    pub fn wait() {
        unsafe { window_wait() }
    }
    pub fn stay() {
        unsafe { window_stay() }
    }
    /// (The list that this asks for isn't a sign that something was plugged in or out.)
    pub fn midi_changed() {
        ASKED.store(true, Relaxed);
        unsafe { window_midi_changed() }
    }

    /// Where the program is.
    #[cfg(any(windows, simulated))]
    fn folder() -> PathBuf {
        std::env::current_exe().ok().and_then(|p| Some(p.parent()?.into())).unwrap_or_else(|| ".".into())
    }

    /// Where a Mac keeps what programs know, or beside the app if there is a folder `datos` there: to
    /// carry it all along. (Not always beside: one that was downloaded runs from a copy nobody can write
    /// in, until somebody moves it.)
    #[cfg(not(any(windows, simulated)))]
    fn folder() -> PathBuf {
        // (JS UltraRig.app/Contents/MacOS/JS UltraRig)
        let exe = std::env::current_exe().unwrap_or_default();
        match exe.ancestors().nth(4) {
            Some(beside) if beside.join("datos").is_dir() => beside.into(),
            _ => super::home(),
        }
    }

    /// Leaves `text` in the `cap` units of 16 bits there are at `out`, cut if it doesn't fit.
    fn give(text: &str, out: *mut u16, cap: usize) {
        let mut units: Vec<u16> = text.encode_utf16().take(cap.saturating_sub(1)).collect();
        // (not between the two halves of a letter)
        if units.last().is_some_and(|u| (0xd800..0xdc00).contains(u)) {
            units.pop();
        }
        units.push(0);
        if cap > 0 {
            // SAFETY: the caller has room for `cap`, and these are no more.
            unsafe { std::ptr::copy_nonoverlapping(units.as_ptr(), out, units.len()) };
        }
    }

    /// # Safety
    /// `text` ends with a 0.
    unsafe fn taken(text: *const u16) -> String {
        let n = (0..).take_while(|i| unsafe { *text.add(*i) } != 0).count();
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, n) })
    }

    #[no_mangle]
    extern "C" fn app_url(out: *mut u16, cap: usize) -> i32 {
        let folder = folder();
        let begun = if system::packed(&folder) {
            Err(PACKED.into())
        } else {
            App::start(&folder).and_then(|app| {
                let _ = APP.set(app);
                super::here_is(&folder);
                site::start(app)
            })
        };
        let (Ok(text) | Err(text)) = &begun;
        give(text, out, cap);
        begun.is_ok().into()
    }

    #[no_mangle]
    extern "C" fn app_folder(out: *mut u16, cap: usize) {
        let at = folder().join("datos").join("navegador");
        // (it makes its own folder, and may not make the one that is in)
        let _ = std::fs::create_dir_all(&at);
        give(&at.to_string_lossy(), out, cap);
    }

    /// Whether WebView2 can be tried, its version `with`.
    #[no_mangle]
    extern "C" fn app_may_open(with: *const u16) -> i32 {
        // SAFETY: a text of the caller's, with its end.
        let with = unsafe { taken(with) };
        APP.get().is_none_or(|app| app.may_open_window(&with)).into()
    }

    #[no_mangle]
    extern "C" fn app_opened() {
        if let Some(app) = APP.get() {
            app.window_opened();
        }
    }

    /// (Asked for before there is anything else: the window is born where it was.)
    #[no_mangle]
    extern "C" fn app_place(place: *mut i32) -> i32 {
        let Some((at, how)) = crate::app::last_place(&folder()) else { return 0 };
        // SAFETY: the caller has room for the four.
        unsafe { std::ptr::copy_nonoverlapping(at.as_ptr(), place, 4) };
        how
    }

    #[no_mangle]
    extern "C" fn app_set_place(place: *const i32, maximised: i32) {
        // SAFETY: the caller gives the four.
        let at = [0, 1, 2, 3].map(|i| unsafe { *place.add(i) });
        if let Some(app) = APP.get() {
            app.set_window_place((at, if maximised != 0 { 2 } else { 1 }));
        }
    }

    #[no_mangle]
    extern "C" fn app_midi_name(out: *mut u16, cap: usize) {
        give(&APP.get().map_or(String::new(), |app| app.midi_name()), out, cap);
    }

    #[no_mangle]
    extern "C" fn app_midi_list(names: *const u16, state: i32) {
        let Some(app) = APP.get() else { return };
        // SAFETY: a text of the caller's, with its end.
        let names = unsafe { taken(names) }.lines().map(String::from).collect();
        let wrong = "Otro programa está usando tu controlador MIDI. Ciérralo y vuelve a elegirlo.";
        app.midi_list(names, if state == 3 { wrong } else { "" });
        if !ASKED.swap(false, Relaxed) {
            app.devices();
        }
    }

    #[no_mangle]
    extern "C" fn app_midi(message: u32) {
        if let Some(app) = APP.get() {
            app.midi(&message.to_le_bytes());
        }
    }

    /// What comes from a Mac's MIDI: whole messages, or a piece of a long one.
    #[no_mangle]
    extern "C" fn app_midi_bytes(bytes: *const u8, n: usize) {
        if let Some(app) = APP.get() {
            // SAFETY: the caller's bytes, which are `n`.
            app.midi(unsafe { std::slice::from_raw_parts(bytes, n) });
        }
    }

    #[no_mangle]
    extern "C" fn app_close_asked() -> i32 {
        APP.get().is_some_and(|app| app.ask_to_close()).into()
    }

    #[no_mangle]
    extern "C" fn app_end() {
        if let Some(app) = APP.get() {
            app.end();
        }
    }

    #[no_mangle]
    extern "C" fn app_note(line: *const u16) {
        // SAFETY: a text of the caller's, with its end.
        let line = unsafe { taken(line) };
        if let Some(app) = APP.get() {
            app.log(&line);
        }
    }
}

#[cfg(not(any(windows, simulated, target_os = "macos")))]
mod its {
    pub fn quit() {
        super::over();
    }
    pub fn wait() {}
    pub fn stay() {}
    pub fn midi_changed() {}
}

pub use its::*;
