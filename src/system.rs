// What the system is asked for so the sound doesn't break.

/// The scheduler treats this thread as one that plays audio, until this goes.
pub struct Audio(#[cfg(windows)] *mut std::ffi::c_void);

#[cfg(windows)]
#[link(name = "avrt")]
extern "system" {
    fn AvSetMmThreadCharacteristicsW(task: *const u16, index: *mut u32) -> *mut std::ffi::c_void;
    fn AvRevertMmThreadCharacteristics(handle: *mut std::ffi::c_void) -> i32;
}
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn SetProcessInformation(process: *mut std::ffi::c_void, class: i32, info: *const u32, size: u32) -> i32;
    fn SetThreadExecutionState(what: u32) -> u32;
}

#[cfg(windows)]
pub fn audio() -> Audio {
    // ProcessPowerThrottling, version 1: the execution speed (1) and the clock's precision (4) are
    // ours to say, and neither is to be saved (0), also with the window behind others or minimised.
    // (a Windows that doesn't know of the second is asked for the first; one that knows of none: as before)
    for what in [5u32, 1] {
        let full = [1u32, what, 0];
        // SAFETY: this process's own pseudo-handle and three words, alive for the call.
        if unsafe { SetProcessInformation(GetCurrentProcess(), 4, full.as_ptr(), 12) } != 0 {
            break;
        }
    }
    let task: Vec<u16> = "Pro Audio\0".encode_utf16().collect();
    let mut index = 0;
    // SAFETY: a NUL-terminated name and a word to write to, both alive for the call.
    // (null: refused, and the thread runs as any other)
    Audio(unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) })
}

#[cfg(windows)]
impl Drop for Audio {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle this same thread was given above, given back once.
            unsafe { AvRevertMmThreadCharacteristics(self.0) };
        }
    }
}

#[cfg(target_os = "macos")]
extern "C" {
    fn mach_thread_self() -> u32;
    fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
    fn thread_policy_set(thread: u32, flavor: u32, policy: *const u32, count: u32) -> i32;
}

/// It gets a processor for each block of sound, before that block's time is over
/// (THREAD_TIME_CONSTRAINT_POLICY), as long as it is awake for no more than three quarters of it.
#[cfg(target_os = "macos")]
pub fn audio() -> Audio {
    let mut base = [1, 1];
    // SAFETY: two words to write to, and four to read, alive for the calls.
    unsafe { mach_timebase_info(&mut base) };
    let block = crate::live::BLOCK as u64 * 1_000_000_000 / 48_000;
    let ticks = |ns: u64| (ns * u64::from(base[1]) / u64::from(base[0])) as u32;
    let policy = [ticks(block), ticks(block * 3 / 4), ticks(block), 1];
    unsafe { thread_policy_set(mach_thread_self(), 2, policy.as_ptr(), 4) }; // (refused: as any other)
    Audio()
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn audio() -> Audio {
    Audio()
}

/// The computer doesn't go to sleep by itself while the thread that asks for it lives, or until it
/// says no. (A Mac doesn't while a card plays.)
pub fn awake(_on: bool) {
    // SAFETY: a number in, a number out. (ES_CONTINUOUS, and ES_SYSTEM_REQUIRED)
    #[cfg(windows)]
    unsafe {
        SetThreadExecutionState(if _on { 0x8000_0001 } else { 0x8000_0000 });
    }
}

/// The processor's name, as it says it.
pub fn processor() -> String {
    let mut name = String::new();
    #[cfg(target_arch = "x86_64")]
    {
        // (the instruction is in every x86-64 processor, these answers in all since 2003)
        #[allow(unused_unsafe)]
        let ask = |leaf| unsafe { std::arch::x86_64::__cpuid(leaf) };
        if ask(0x8000_0000).eax >= 0x8000_0004 {
            let words = (0x8000_0002u32..=0x8000_0004).flat_map(|leaf| {
                let r = ask(leaf);
                [r.eax, r.ebx, r.ecx, r.edx]
            });
            let bytes: Vec<u8> = words.flat_map(u32::to_le_bytes).take_while(|b| *b != 0).collect();
            name = String::from_utf8_lossy(&bytes).trim().into();
        }
    }
    if name.is_empty() {
        name = std::env::consts::ARCH.into();
    }
    format!("{name}, {} hilos", threads())
}

pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// A program opened from inside a ZIP runs from a copy in the folder for temporary files, which
/// goes away later with all that was kept beside it.
pub fn packed(folder: &std::path::Path) -> bool {
    match (folder.canonicalize(), std::env::temp_dir().canonicalize()) {
        (Ok(folder), Ok(temporary)) => folder.starts_with(temporary),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_opened_from_its_zip_is_known() {
        let inside = std::env::temp_dir().join(format!("Temp1_JS-UltraRig-{}.zip", std::process::id())).join("JS UltraRig");
        std::fs::create_dir_all(&inside).unwrap();
        assert!(packed(&inside));
        std::fs::remove_dir_all(inside.parent().unwrap()).unwrap();
        assert!(!packed(&inside), "it isn't there any more");
        assert!(!packed(env!("CARGO_MANIFEST_DIR").as_ref()));
    }
}
