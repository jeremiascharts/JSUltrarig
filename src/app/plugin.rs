// The plugin for DAWs comes with the app, whole: this leaves it where every DAW looks.
use super::*;
#[cfg(not(windows))]
use std::process::Command;

/// What a DAW opens of each bundle, and the program that this begins.
const FILES: [&str; 2] = if cfg!(windows) {
    ["Contents/x86_64-win/JS UltraRig.vst3", "Contents/x86_64-win/js-ultrarig.exe"]
} else {
    ["Contents/MacOS/JS UltraRig", "Contents/MacOS/js-ultrarig"]
};

/// Each bundle: where it is in the app, and where it goes.
fn places() -> Vec<[PathBuf; 2]> {
    let exe = std::env::current_exe().unwrap_or_default();
    let system = |name| PathBuf::from(std::env::var_os(name).unwrap_or_default());
    let (from, to, all) = if cfg!(windows) {
        (exe.with_file_name("plugin"), system("CommonProgramFiles"), &[("VST3", "vst3")][..])
    } else if cfg!(target_os = "macos") {
        // (JS UltraRig.app/Contents/MacOS/JS UltraRig)
        let inside = exe.ancestors().nth(2).unwrap_or(&exe).join("PlugIns");
        (inside, system("HOME").join("Library/Audio/Plug-Ins"), &[("VST3", "vst3"), ("Components", "component")][..])
    } else {
        return Vec::new();
    };
    let place = |(kind, end): &(&str, &str)| {
        let name = format!("JS UltraRig.{end}");
        [from.join(&name), to.join(kind).join(&name)]
    };
    all.iter().map(place).collect()
}

/// How it is in this computer: "none", "old" (or not whole), or "same" as in the app. None: the app doesn't
/// bring it.
pub fn state() -> Option<&'static str> {
    let read = |two: [PathBuf; 2]| two.map(|bundle| FILES.map(|file| std::fs::read(bundle.join(file)).ok()));
    let all: Vec<_> = places().into_iter().map(read).collect();
    if all.is_empty() || all.iter().any(|[its, _]| its.contains(&None)) {
        return None;
    }
    Some(match () {
        () if all.iter().all(|[its, there]| its == there) => "same",
        () if all.iter().all(|[_, there]| there[0].is_none()) => "none",
        () => "old",
    })
}

impl App {
    pub fn install_plugin(&self) -> Result<(), String> {
        let done = places().iter().try_for_each(|[its, there]| put(its, there));
        let mut s = self.lock();
        s.plugin = state();
        self.tell(&mut s);
        done
    }
}

/// Beside its place, and then in it: a DAW may have the one there was open. And without what a Mac remembers
/// of what is downloaded: no DAW could open it until somebody said that it is to be trusted.
#[cfg(not(windows))]
fn put(its: &Path, there: &Path) -> Result<(), String> {
    let new = there.with_extension("nuevo");
    let _ = std::fs::remove_dir_all(&new);
    let copy = Command::new("/usr/bin/ditto").args(["--norsrc", "--noextattr", "--noqtn"]).args([its, &new]).output();
    let copied = copy.map_err(|e| e.to_string()).and_then(|did| match did.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&did.stderr).trim().to_string()),
    });
    let _ = copied.is_ok().then(|| std::fs::remove_dir_all(there));
    copied
        .and_then(|()| std::fs::rename(&new, there).map_err(|e| e.to_string()))
        .map_err(|e| format!("No se pudo dejar el plugin en {}: {e}", there.display()))
}

/// The folder is Windows's: it asks for permission itself, as when somebody copies something there by hand.
#[cfg(windows)]
fn put(its: &Path, there: &Path) -> Result<(), String> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr::null};
    #[repr(C)]
    struct Copy {
        over: *const c_void,
        what: u32,
        from: *const u16,
        to: *const u16,
        how: u16,
        stopped: i32,
        names: *const c_void,
        title: *const u16,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHFileOperationW(it: *mut Copy) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> *const c_void;
    }
    let list = |of: &Path| of.as_os_str().encode_wide().chain([0, 0]).collect::<Vec<u16>>();
    let (from, to) = (list(its), list(there));
    // FO_COPY. With that name (1), over what there is (0x10), and with the folders that it takes (0x200)
    let how = 0x1 | 0x10 | 0x200;
    let (from, to, names, title) = (from.as_ptr(), to.as_ptr(), null(), null());
    // SAFETY: two lists with their ends, that last as long as the call. (the window: the app's, that has
    // just been clicked)
    let mut copy = Copy { over: unsafe { GetForegroundWindow() }, what: 2, from, to, how, stopped: 0, names, title };
    match unsafe { SHFileOperationW(&mut copy) } {
        0 if copy.stopped == 0 => Ok(()),
        _ => Err("Windows no ha copiado el plugin. Cierra tu DAW, vuelve a intentarlo y dile que sí cuando pida \
                  permiso."
            .into()),
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::keep::tests::Dir;

    #[test]
    fn a_plugin_that_was_downloaded_is_left_as_one_that_was_not() {
        let dir = Dir::new("plugin");
        let [its, there] = ["app/P.vst3", "Plug-Ins/VST3/P.vst3"].map(|p| dir.0.join(p));
        let marks = |of: &Path| Command::new("xattr").arg(of.join("motor")).output().unwrap().stdout;
        std::fs::create_dir_all(&its).unwrap();
        for text in ["uno", "dos"] {
            std::fs::write(its.join("motor"), text).unwrap();
            let marked = ["-w", "com.apple.quarantine", "0083;0;Safari;"];
            assert!(Command::new("chmod").arg("755").arg(its.join("motor")).status().unwrap().success());
            assert!(Command::new("xattr").args(marked).arg(its.join("motor")).status().unwrap().success());
            assert!(!marks(&its).is_empty());
            put(&its, &there).unwrap();
            assert_eq!(std::fs::read_to_string(there.join("motor")).unwrap(), text);
            let how = std::fs::metadata(there.join("motor")).unwrap().permissions();
            assert_eq!(std::os::unix::fs::PermissionsExt::mode(&how) & 0o777, 0o755);
            assert!(!String::from_utf8_lossy(&marks(&there)).contains("quarantine"));
        }
        assert!(put(&dir.0.join("nada"), &there).is_err() && there.exists(), "lo que había, sigue");
    }
}
