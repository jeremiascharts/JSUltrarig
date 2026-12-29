// The plugin's own end: what `engine.h` says to those who speak each format (`vst3.cpp`, `au.m`) and to what
// is seen (`view.m`, `view.cpp`). What plays is the program, in a process of its own for each instance: its
// other end is `src/app/daw.rs`. If it stops, the project doesn't, and it begins again.
mod rate;
#[path = "../../src/poll.rs"]
mod poll;

use rate::Rate;
use std::{
    ffi::{c_char, c_void},
    io::{BufRead, BufReader, Read, Result, Write},
    net::TcpStream,
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::*},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread::{sleep, JoinHandle},
    time::{Duration, Instant},
};

/// At the pedals' rate there is nothing to do with it.
const RATE: usize = 48_000;
/// The frames asked for at once, at the most: a longer block of the project's goes in pieces.
const MOST: usize = 256;
/// What one pedal takes: until the program says it, it is that of a plugin just put.
const PEDAL: u32 = 192;
/// How long a block waits for its sound; and, with time, for the program to begin.
const LATE: Duration = Duration::from_millis(200);
const BEGINS: Duration = Duration::from_secs(30);
/// How long it has to answer something else, and to leave by itself.
const ANSWERS: Duration = Duration::from_secs(20);
const LEAVES: Duration = Duration::from_secs(5);
/// One that stops sooner than this doesn't begin again by itself.
const LASTED: Duration = Duration::from_secs(10);

const LATENCY: i32 = 1;
const STATE: i32 = 2;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
enum Page {
    /// Its address.
    Is(String),
    /// What there is to say instead.
    Not(String),
}
impl Default for Page {
    fn default() -> Self {
        Self::Not("Abriendo JS UltraRig…".into())
    }
}

#[derive(Default)]
struct Shared {
    /// What the project keeps, as the program last said it, and whether nothing has changed since.
    kept: Mutex<Vec<u8>>,
    same: AtomicBool,
    delay: AtomicU32,
    news: AtomicI32,
    page: Mutex<Page>,
    /// It leaves when this is closed.
    pipe: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    /// For the audio's thread to take.
    line: Mutex<Option<TcpStream>>,
    over: AtomicBool,
}

/// Where the program is: beside this, that isn't the DAW.
fn program() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::{ffi::CStr, os::unix::ffi::OsStrExt};
        #[repr(C)]
        struct Info([*const c_char; 4]); // Dl_info: the first is the file
        extern "C" {
            fn dladdr(at: *const c_void, info: *mut Info) -> i32;
        }
        let mut info = Info([std::ptr::null(); 4]);
        // SAFETY: a place of this file, and room for the answer; the name is the loader's, and stays.
        let file = unsafe {
            if dladdr(program as *const c_void, &mut info) == 0 {
                return None;
            }
            CStr::from_ptr(info.0[0])
        };
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(file.to_bytes())).with_file_name("js-ultrarig"))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        extern "system" {
            fn GetModuleHandleExW(flags: u32, at: *const c_void, module: *mut *mut c_void) -> i32;
            fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, n: u32) -> u32;
        }
        let (mut module, mut name) = (std::ptr::null_mut(), [0; 1024]);
        // SAFETY: a place of this file (4: that is what is given; 2: without holding it), and room for its name.
        let n = unsafe {
            GetModuleHandleExW(4 | 2, program as *const c_void, &mut module);
            GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32)
        };
        Some(PathBuf::from(std::ffi::OsString::from_wide(&name[..n as usize])).with_file_name("js-ultrarig.exe"))
    }
}

/// Asks the program for `what`: the connection, from where its answer begins.
fn ask(address: &str, what: &str) -> Result<TcpStream> {
    let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let (host, key) = address.strip_prefix("http://").and_then(|a| a.split_once('/')).ok_or_else(bad)?;
    let mut line = TcpStream::connect(host)?;
    line.set_nodelay(true)?;
    line.set_read_timeout(Some(ANSWERS))?;
    line.set_write_timeout(Some(ANSWERS))?;
    line.write_all(format!("GET /{key}{what} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes())?;
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        line.read_exact(&mut byte)?;
        head.extend(byte);
    }
    let well = [&b"HTTP/1.1 200"[..], b"HTTP/1.1 101"].iter().any(|h| head.starts_with(h));
    well.then_some(line).ok_or_else(bad)
}

impl Shared {
    /// The program from its beginning to its end, and again if it was its own doing.
    fn run(&self) {
        loop {
            let began = Instant::now();
            let said = self.once();
            *lock(&self.pipe) = None;
            *lock(&self.line) = None;
            let again = !self.over.load(Acquire) && began.elapsed() > LASTED;
            *lock(&self.page) = match said {
                _ if again => Page::default(),
                Ok(Some(why)) => Page::Not(why),
                Ok(None) => Page::Not("El motor del plugin se ha cerrado. Cierra esta ventana y vuelve a abrirla.".into()),
                Err(e) => Page::Not(format!("No se pudo abrir el motor del plugin: {e}")),
            };
            if !again {
                return;
            }
        }
    }

    /// Once. If it had no page to give, why.
    fn once(&self) -> Result<Option<String>> {
        let mut command = Command::new(program().ok_or(std::io::ErrorKind::NotFound)?);
        command.arg("--plugin").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // (a Mac shuts some DAWs in a folder of their own and calls it their home: the app isn't there)
        command.env_remove("HOME");
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // (no console)
        let mut child = {
            // (one at a time: on a Mac, one that began meanwhile would hold the other's pipes too)
            static ONE: Mutex<()> = Mutex::new(());
            let _one = lock(&ONE);
            command.spawn()?
        };
        let (pipe, lines) = (child.stdin.take(), child.stdout.take());
        *lock(&self.child) = Some(child);
        let (Some(mut pipe), Some(lines)) = (pipe, lines) else { return Ok(None) };
        // (writing to one that has just stopped would take the DAW with it)
        #[cfg(target_os = "macos")]
        {
            extern "C" {
                fn fcntl(file: i32, what: i32, ...) -> i32;
            }
            // SAFETY: a file that is open, and what is asked for it (F_SETNOSIGPIPE) has a number.
            unsafe { fcntl(std::os::fd::AsRawFd::as_raw_fd(&pipe), 73, 1) };
        }
        let kept = lock(&self.kept).clone();
        let _ = pipe.write_all(&(kept.len() as u32).to_le_bytes()).and_then(|()| pipe.write_all(&kept));
        *lock(&self.pipe) = Some(pipe);
        if self.over.load(Acquire) {
            *lock(&self.pipe) = None;
        }

        let (mut why, mut changes) = (None, 0);
        for line in BufReader::new(lines).lines() {
            let line = line?;
            if line.starts_with("http://") {
                *lock(&self.line) = ask(&line, "sound").ok();
                *lock(&self.page) = Page::Is(line);
            } else if let Some((delay, n)) = line.split_once(' ').and_then(|(d, n)| Some((d.parse().ok()?, n.parse().ok()?))) {
                if self.delay.swap(delay, Relaxed) != delay {
                    self.news.fetch_or(LATENCY, Relaxed);
                }
                if changes != n {
                    changes = n;
                    self.fetch(); // (or, if the program broke, all since the project was last saved would be lost)
                    self.same.store(false, Relaxed);
                    self.news.fetch_or(STATE, Relaxed);
                }
            } else {
                why = Some(line);
            }
        }
        if let Some(child) = &mut *lock(&self.child) {
            child.wait()?;
        }
        Ok(why)
    }
}

impl Shared {
    /// What the project has to keep, as it is now, if there is somebody to ask.
    fn fetch(&self) {
        let page = lock(&self.page).clone();
        if let Page::Is(address) = page {
            let mut kept = Vec::new();
            if ask(&address, "project").and_then(|mut l| l.read_to_end(&mut kept)).is_ok_and(|n| n > 0) {
                *lock(&self.kept) = kept;
                self.same.store(true, Relaxed);
            }
        }
    }
}

pub struct Engine {
    shared: Arc<Shared>,
    /// Only the audio's thread has it.
    sound: Mutex<Sound>,
    runs: Mutex<Option<JoinHandle<()>>>,
}

impl Engine {
    fn new() -> Self {
        let shared = Shared { delay: PEDAL.into(), same: true.into(), ..Default::default() };
        Self { shared: Arc::new(shared), sound: Mutex::default(), runs: Mutex::default() }
    }

    fn starts(&self) -> bool {
        lock(&self.runs).as_ref().is_some_and(|t| !t.is_finished())
    }

    fn start(&self) {
        let mut runs = lock(&self.runs);
        if runs.as_ref().is_none_or(JoinHandle::is_finished) {
            let shared = self.shared.clone();
            *lock(&shared.page) = Page::default();
            *runs = std::thread::Builder::new().name("motor del plugin".into()).spawn(move || shared.run()).ok();
        }
    }

    /// Whether it was at work.
    fn stop(&self) -> bool {
        let Some(run) = lock(&self.runs).take().filter(|t| !t.is_finished()) else { return false };
        self.shared.over.store(true, Release);
        *lock(&self.shared.pipe) = None;
        lock(&self.sound).line = None;
        let since = Instant::now();
        while !run.is_finished() {
            if since.elapsed() > LEAVES {
                let _ = lock(&self.shared.child).as_mut().map(Child::kill);
            }
            sleep(Duration::from_millis(5));
        }
        let _ = run.join();
        self.shared.over.store(false, Release);
        true
    }

    /// The pedals' delay, for it to be known before the program begins, and what the program keeps.
    fn state(&self) -> Vec<u8> {
        self.shared.fetch();
        [&self.shared.delay.load(Relaxed).to_le_bytes()[..], &lock(&self.shared.kept)].concat()
    }

    fn set_state(&self, state: &[u8]) -> bool {
        let Some((delay, kept)) = state.split_first_chunk() else { return false };
        // (hosts give back what they have just been given)
        if self.shared.same.load(Relaxed) && *lock(&self.shared.kept) == kept {
            return true;
        }
        let worked = self.stop();
        *lock(&self.shared.kept) = kept.into();
        self.shared.same.store(true, Relaxed);
        if self.shared.delay.swap(u32::from_le_bytes(*delay), Relaxed) != u32::from_le_bytes(*delay) {
            self.shared.news.fetch_or(LATENCY, Relaxed);
        }
        if worked {
            self.start();
        }
        true
    }

    fn latency(&self, rate: f64) -> u32 {
        let rate = whole(rate);
        // (the program computes each block before it answers: only the pedals are late, whatever the blocks)
        let late = self.shared.delay.load(Relaxed);
        if rate == RATE {
            return late;
        }
        let there = Rate::delay(rate, RATE) as f64;
        let back = Rate::delay(RATE, rate) as f64;
        (there + (f64::from(late) + back) * rate as f64 / RATE as f64).round() as u32
    }
}

fn whole(rate: f64) -> usize {
    (rate.round() as usize).clamp(8_000, 768_000)
}
fn part(most: i32) -> usize {
    most.clamp(1, MOST as i32) as usize
}
/// What `most` frames of the project's are at the pedals' rate, at the most.
fn most_there(rate: usize, most: usize) -> usize {
    (most * RATE).div_ceil(rate)
}

/// The sound, between the project and the program.
#[derive(Default)]
struct Sound {
    line: Option<TcpStream>,
    /// What it is still to answer of a block that it was too late for.
    owed: usize,
    /// It has been waited for, and it didn't come.
    waited: bool,
    rate: usize,
    rates: Option<(Rate, [Rate; 2])>,
    /// At the pedals' rate, what is asked for and what comes; and at the project's, what hasn't gone yet.
    asked: Vec<f32>,
    bytes: Vec<u8>,
    made: [Vec<f32>; 2],
}

impl Sound {
    /// Another place in the project: what there was goes to waste.
    fn at(&mut self, rate: usize) {
        if self.rate != rate {
            let back = || Rate::new(RATE, rate);
            self.rates = (rate != RATE).then(|| (Rate::new(rate, RATE), [back(), back()]));
            self.rate = rate;
            self.made = Default::default();
        }
    }

    /// A block more in `made`, of as many frames as `input` at least.
    fn turn(&mut self, input: impl Iterator<Item = f32>, most: usize, offline: bool) {
        self.asked.clear();
        let most = match &mut self.rates {
            None => {
                self.asked.extend(input);
                most
            }
            Some((there, _)) => {
                there.turn(input, &mut self.asked);
                most_there(self.rate, most)
            }
        };
        let n = self.asked.len();
        if n == 0 {
            return;
        }
        let came = self.exchange(most, offline);
        if came.is_err() {
            self.line = None;
        }
        if !came.unwrap_or(false) {
            self.bytes.clear();
            self.bytes.resize(8 * n, 0);
        }
        for (side, its) in self.bytes.chunks_exact(4 * n).enumerate() {
            let its = its.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            match &mut self.rates {
                None => self.made[side].extend(its),
                Some((_, back)) => back[side].turn(its, &mut self.made[side]),
            }
        }
    }

    /// What is `asked` for goes, and its sound comes in `bytes`. False: not in time.
    fn exchange(&mut self, most: usize, offline: bool) -> Result<bool> {
        let Some(line) = &mut self.line else { return Ok(false) };
        let end = Instant::now() + if offline { BEGINS } else { LATE };
        let left = || end.saturating_duration_since(Instant::now()).as_millis() as i32;
        while self.owed > 0 {
            if !poll::ready(line, if offline { left() } else { 0 }) {
                return Ok(false);
            }
            let mut waste = [0; 4096];
            let n = self.owed.min(waste.len());
            self.owed -= read(line, &mut waste[..n])?;
        }
        let n = self.asked.len();
        self.bytes.clear();
        self.bytes.extend([n, most, offline.into()].iter().flat_map(|v| (*v as u32).to_le_bytes()));
        self.bytes.extend(self.asked.iter().flat_map(|v| v.to_le_bytes()));
        line.write_all(&self.bytes)?;
        self.owed = 8 * n;
        self.bytes.resize(8 * n, 0);
        while self.owed > 0 {
            if !poll::ready(line, left()) {
                return Ok(false);
            }
            self.owed -= read(line, &mut self.bytes[8 * n - self.owed..])?;
        }
        Ok(true)
    }
}

/// Something, or it is over.
fn read(line: &mut TcpStream, to: &mut [u8]) -> Result<usize> {
    match line.read(to)? {
        0 => Err(std::io::ErrorKind::UnexpectedEof.into()),
        n => Ok(n),
    }
}

// ---- `engine.h`. All of it unsafe for the same: what it is given is what it says there.

#[no_mangle]
pub extern "C" fn engine_new() -> *mut Engine {
    Box::into_raw(Box::new(Engine::new()))
}
#[no_mangle]
pub unsafe extern "C" fn engine_free(e: *mut Engine) {
    Box::from_raw(e).stop();
}
#[no_mangle]
pub unsafe extern "C" fn engine_start(e: *const Engine) {
    (*e).start();
}

#[no_mangle]
pub unsafe extern "C" fn engine_process(
    e: *const Engine,
    rate: f64,
    most: i32,
    offline: i32,
    input: *const *const f32,
    ins: i32,
    out: *const *mut f32,
    outs: i32,
    n: i32,
) {
    let (e, offline, most, n) = (&*e, offline != 0, part(most), n.max(0) as usize);
    let Ok(mut sound) = e.sound.try_lock() else {
        // (it is leaving)
        return (0..outs as usize).for_each(|k| (*out.add(k)).write_bytes(0, n));
    };
    let sound = &mut *sound;
    sound.at(whole(rate));
    let since = Instant::now();
    while sound.line.is_none() {
        sound.line = e.shared.line.try_lock().ok().and_then(|mut l| l.take());
        if sound.line.is_some() {
            (sound.owed, sound.waited) = (0, false);
        } else if !offline || sound.waited || !e.starts() {
            break;
        } else {
            sound.waited = since.elapsed() > BEGINS;
            sleep(Duration::from_millis(5));
        }
    }
    // (what comes and what goes may be in the same place)
    let of = |k: usize, i: usize| *(*input.add(k)).add(i);
    for from in (0..n).step_by(most) {
        let m = most.min(n - from);
        let guitar = (from..from + m).map(|i| match ins {
            0 => 0.,
            1 => of(0, i),
            _ => (of(0, i) + of(1, i)) / 2.,
        });
        sound.turn(guitar, most, offline);
        for i in 0..m {
            let [l, r] = [0, 1].map(|side| sound.made[side][i]);
            match outs {
                0 => {}
                1 => *(*out).add(from + i) = (l + r) / 2.,
                _ => (*(*out).add(from + i), *(*out.add(1)).add(from + i)) = (l, r),
            }
        }
        sound.made.iter_mut().for_each(|made| drop(made.drain(..m)));
    }
}

#[no_mangle]
pub unsafe extern "C" fn engine_latency(e: *const Engine, rate: f64) -> u32 {
    (*e).latency(rate)
}
#[no_mangle]
pub unsafe extern "C" fn engine_state(
    e: *const Engine,
    to: extern "C" fn(*mut c_void, *const u8, usize),
    with: *mut c_void,
) {
    let state = (*e).state();
    to(with, state.as_ptr(), state.len());
}
#[no_mangle]
pub unsafe extern "C" fn engine_set_state(e: *const Engine, bytes: *const u8, n: usize) -> i32 {
    (n > 0 && (*e).set_state(std::slice::from_raw_parts(bytes, n))).into()
}
#[no_mangle]
pub unsafe extern "C" fn engine_news(e: *const Engine) -> i32 {
    let e = &*e;
    e.shared.news.swap(0, Relaxed)
}
#[no_mangle]
pub unsafe extern "C" fn engine_page(e: *const Engine, out: *mut c_char, cap: usize) -> i32 {
    let e = &*e;
    let page = lock(&e.shared.page).clone();
    let is = matches!(page, Page::Is(_));
    let (Page::Is(mut text) | Page::Not(mut text)) = page;
    text.truncate(text.floor_char_boundary(cap - 1));
    std::ptr::copy_nonoverlapping(text.as_ptr().cast(), out, text.len());
    *out.add(text.len()) = 0;
    is.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Says each block again, 0.5 louder on the right: `late`, after a while.
    fn echo(line: &mut TcpStream, late: impl Fn(usize) -> Duration) -> Result<()> {
        for k in 0.. {
            let mut head = [0; 12];
            line.read_exact(&mut head)?;
            let n = u32::from_le_bytes(*head.first_chunk().unwrap()) as usize;
            let mut block = vec![0; 4 * n];
            line.read_exact(&mut block)?;
            let right = block.chunks_exact(4).flat_map(|b| (f32::from_le_bytes(b.try_into().unwrap()) + 0.5).to_le_bytes());
            let all: Vec<u8> = block.iter().copied().chain(right).collect();
            sleep(late(k));
            line.write_all(&all)?;
        }
        Ok(())
    }

    /// The program answers each block with its own sound: only the pedals are late, and at other rates what
    /// the two conversions take too.
    #[test]
    fn it_is_as_late_as_the_pedals() {
        let e = Engine::new();
        assert_eq!([48_000., 44_100., 96_000.].map(|rate| e.latency(rate)), [PEDAL, 267, 512]);
    }

    #[test]
    fn a_late_block_is_silence_and_the_next_ones_are_right() {
        let there = TcpListener::bind("127.0.0.1:0").unwrap();
        let line = TcpStream::connect(there.local_addr().unwrap()).unwrap();
        let program = std::thread::spawn(move || {
            let slow = |k| if k == 5 { LATE + LATE / 4 } else { Duration::ZERO };
            echo(&mut there.accept().unwrap().0, slow)
        });
        let e = Engine::new();
        *lock(&e.shared.line) = Some(line);
        let (mut silent, mut now) = (0, 0.);
        for k in 0..400 {
            let n = [700, 1, 64, 256][k % 4];
            let mut block: Vec<f32> = (0..n).map(|i| now + i as f32 / 1000.).collect();
            let was = block.clone();
            let mut right = vec![0.; n];
            let to = [block.as_mut_ptr(), right.as_mut_ptr()];
            // SAFETY: as many as it says, and the first in the same place as what comes.
            unsafe { engine_process(&e, 48_000., 512, 0, to.as_ptr().cast(), 1, to.as_ptr(), 2, n as i32) };
            for i in 0..n {
                let (l, r) = (block[i], right[i]);
                let quiet = l == 0. && r == 0.;
                silent += usize::from(quiet);
                assert!(quiet || (l == was[i] && r == was[i] + 0.5), "{k} {i}: {l} {r}, {}", was[i]);
            }
            now = if now > 5. { 1. } else { now + 1. };
            if silent > 0 {
                sleep(Duration::from_millis(1));
            }
        }
        assert!((1..20_000).contains(&silent), "{silent}");
        // and one that goes is silence, and not the end of the project
        drop(e);
        assert!(program.join().unwrap().is_err());
    }
}
