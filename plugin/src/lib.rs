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
/// What the program takes for a block of the project's, at the most.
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
const PARAMS: i32 = 4;
/// What a project automates, as `engine.h`: the most that each parameter takes.
const MOST_OF: [u32; 10] = [32, 4, 1, 1, 1, 1, 1, 1, 1, 1];
/// The project has set a parameter, and the program hasn't been told.
const NEW: u32 = 1 << 31;
/// What the state ends with when it has parameters, after their values, for them not to be taken for what the
/// program keeps. (1.6 gives the program all of it, which reads no further than it needs.)
const MARK: &[u8; 8] = b"JSURPAR\x01";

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
    /// What the project set last, or what the program said since; with `NEW`, what it has still to be told.
    params: [AtomicU32; 10],
    /// What the project shows of each one.
    shown: [AtomicU32; 10],
    /// The scene is one that the project asked for, not one that the program moved to.
    own_scene: AtomicBool,
    /// As bits, the captures whose switch the project set. The program doesn't save that: one that begins is told.
    own_nam: AtomicU32,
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

        let (mut why, mut changes, mut said) = (None, 0, [None; 10]);
        for line in BufReader::new(lines).lines() {
            let line = line?;
            if let Some(report) = line.strip_prefix("p ") {
                self.report(report, &mut said);
            } else if line.starts_with("http://") {
                self.remind();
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
    /// The project sets a parameter: the program is told with the next block, if it isn't what it knows.
    fn ask(&self, id: usize, value: u32) {
        let (Some(it), Some(most)) = (self.params.get(id), MOST_OF.get(id)) else { return };
        let value = value.min(*most);
        self.shown[id].store(value, Relaxed);
        // shortcut: a value that it has, from the program too, is nothing new and takes no command. Compare with the
        // last one that the project set, once it is known that Live gives nothing back after `kParamValuesChanged`.
        let set = it.fetch_update(Relaxed, Relaxed, |was| (was & !NEW != value).then_some(value | NEW));
        if id == 1 && set.is_ok() {
            self.own_scene.store(value > 0, Relaxed);
        }
        if id > 1 && set.is_ok() {
            self.own_nam.fetch_or(1 << (id - 2), Relaxed);
        }
        // (another preset has other scenes: the one the project asked for is asked for again)
        if id == 0 && value > 0 && set.is_ok() && self.own_scene.load(Relaxed) {
            self.params[1].fetch_or(NEW, Relaxed);
        }
    }

    /// A program that begins doesn't know of the switches that the project set: they go with the next block.
    fn remind(&self) {
        let own = self.own_nam.load(Relaxed);
        (0..8).filter(|k| own >> k & 1 == 1).for_each(|k| _ = self.params[2 + k].fetch_or(NEW, Relaxed));
    }

    /// Where the program says they are (`p preset scene captures bits`): each parameter follows where that is
    /// news, and the project hasn't asked for something else meanwhile. A preset or a scene that is left as it
    /// is stays so.
    fn report(&self, report: &str, said: &mut [Option<u32>; 10]) {
        let mut words = report.split(' ').filter_map(|w| w.parse::<u32>().ok());
        let [Some(preset), Some(scene), Some(captures), Some(bits)] = [(); 4].map(|()| words.next()) else { return };
        for (id, was) in said.iter_mut().enumerate() {
            let is = match id {
                0 => preset,
                1 => scene,
                _ if id - 2 < captures as usize => bits >> (id - 2) & 1,
                _ => continue,
            };
            let before = was.replace(is);
            if before == Some(is) || is > MOST_OF[id] || id < 2 && is == 0 {
                continue;
            }
            let follows = |now: u32| (now & NEW == 0 && now != is && (id > 1 || now > 0)).then_some(is);
            if self.params[id].fetch_update(Relaxed, Relaxed, follows).is_ok() {
                if id == 1 {
                    self.own_scene.store(false, Relaxed); // (another preset opens on its own again)
                }
                // (a hand moved it in the program; what one says at first may be from before it heard)
                if id > 1 && before.is_some() {
                    self.own_nam.fetch_and(!(1 << (id - 2)), Relaxed);
                }
                self.shown[id].store(is, Relaxed);
                self.news.fetch_or(PARAMS, Relaxed);
            }
        }
    }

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

    /// The pedals' delay, for it to be known before the program begins, what the program keeps, and the
    /// parameters that aren't as they begin.
    fn state(&self) -> Vec<u8> {
        self.shared.fetch();
        let kept = lock(&self.shared.kept);
        let mut state = [&self.shared.delay.load(Relaxed).to_le_bytes()[..], &kept].concat();
        let values: [u8; 10] = std::array::from_fn(|id| self.shared.shown[id].load(Relaxed) as u8);
        let own = self.shared.own_nam.load(Relaxed) as u8;
        // (with nothing kept, 1.6 would take them for that)
        if !kept.is_empty() && (values != [0; 10] || own != 0) {
            state.extend(values);
            state.extend([self.shared.own_scene.load(Relaxed).into(), own]);
            state.extend(MARK);
        }
        state
    }

    fn set_state(&self, state: &[u8]) -> bool {
        let Some((delay, kept)) = state.split_first_chunk() else { return false };
        // (the ten values, whether the scene is the project's, and which switches are)
        let (kept, values) = match kept.strip_suffix(MARK).and_then(|k| k.split_last_chunk::<12>()) {
            Some((kept, values)) => (kept, *values),
            None => (kept, [0; 12]),
        };
        // (hosts give back what they have just been given)
        let back = self.shared.same.load(Relaxed) && *lock(&self.shared.kept) == kept;
        // (one that isn't the same goes first: what it says as it goes would move them)
        let worked = !back && self.stop();
        // (only the switches that the project set are for the program: what it keeps says all the rest)
        self.shared.own_scene.store(values[10] > 0, Relaxed);
        // (the switches that the project set, now or in what is given)
        let own = self.shared.own_nam.swap(values[11].into(), Relaxed) | u32::from(values[11]);
        for (id, (value, most)) in values.into_iter().zip(MOST_OF).enumerate() {
            let value = u32::from(value).min(most);
            self.shared.shown[id].store(value, Relaxed);
            // (given back, what is still to be told stays so, and such a switch goes back too)
            let to = if back && id > 1 && own >> (id - 2) & 1 == 1 { value | NEW } else { value };
            let _ = self.shared.params[id]
                .fetch_update(Relaxed, Relaxed, |was| (!back || was & !NEW != value).then_some(to));
        }
        if back {
            return true;
        }
        self.shared.remind();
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
    /// A block of the DAW's took longer than it lasts, and the program doesn't know yet.
    late: bool,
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

    /// A block more in `made`, of as many frames as `input` at least. Whether the program's came.
    fn turn(&mut self, input: impl Iterator<Item = f32>, most: usize, offline: bool, params: &[AtomicU32; 10]) -> bool {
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
            return true;
        }
        let came = self.exchange(most, offline, params);
        if came.is_err() {
            self.line = None;
        }
        let came = came.unwrap_or(false);
        if !came {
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
        came
    }

    /// What is `asked` for goes, after the parameters that are new, and its sound comes in `bytes`. False: not
    /// in time.
    fn exchange(&mut self, most: usize, offline: bool, params: &[AtomicU32; 10]) -> Result<bool> {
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
        // (which parameter and its value, a word each)
        let (mut words, mut count) = ([0; 10], 0);
        for (id, it) in params.iter().enumerate() {
            let was = it.fetch_and(!NEW, Relaxed);
            if was & NEW != 0 {
                words[count] = (id as u32) << 8 | (was & !NEW);
                count += 1;
            }
        }
        // (the third word: whether it is for a file, that the program may say where the parameters are, whether
        // a block took too long, and how many words come)
        let flags = u32::from(offline) | 2 | u32::from(std::mem::take(&mut self.late)) << 2 | (count as u32) << 8;
        self.bytes.clear();
        self.bytes.extend([n as u32, most as u32, flags].iter().flat_map(|v| v.to_le_bytes()));
        self.bytes.extend(words[..count].iter().flat_map(|v| v.to_le_bytes()));
        self.bytes.extend(self.asked.iter().flat_map(|v| v.to_le_bytes()));
        // (with no answer they didn't go: a program that has gone takes what is written to it, and says nothing)
        let again = |_: &std::io::Error| {
            words[..count].iter().for_each(|w| _ = params[(w >> 8) as usize].fetch_or(NEW, Relaxed));
        };
        line.write_all(&self.bytes).inspect_err(again)?;
        self.owed = 8 * n;
        self.bytes.resize(8 * n, 0);
        while self.owed > 0 {
            if !poll::ready(line, left()) {
                return Ok(false);
            }
            self.owed -= read(line, &mut self.bytes[8 * n - self.owed..]).inspect_err(again)?;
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
    let most = part(most);
    let (e, offline, n) = (&*e, offline != 0, n.max(0) as usize);
    let Ok(mut sound) = e.sound.try_lock() else {
        // (it is leaving)
        return (0..outs as usize).for_each(|k| (*out.add(k)).write_bytes(0, n));
    };
    let sound = &mut *sound;
    sound.at(whole(rate));
    let since = Instant::now();
    // (a block that takes longer than it lasts is told to the program; not the first of a line, which has its start)
    let judged = !offline && n > 0 && sound.line.is_some();
    let mut all = true;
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
        all &= sound.turn(guitar, most, offline, &e.shared.params);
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
    // (what didn't all come is heard already, and the program counts it)
    // shortcut: what the DAW's other tracks take of the block isn't seen
    sound.late |= judged && all && since.elapsed().as_secs_f64() * rate > n as f64;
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
pub unsafe extern "C" fn engine_ask(e: *const Engine, id: u32, value: i32) {
    (*e).shared.ask(id as usize, value.max(0) as u32);
}
#[no_mangle]
pub unsafe extern "C" fn engine_show(e: *const Engine, id: u32, value: i32) {
    let e = &*e;
    if let Some((it, most)) = e.shared.shown.get(id as usize).zip(MOST_OF.get(id as usize)) {
        it.store((value.max(0) as u32).min(*most), Relaxed);
    }
}
#[no_mangle]
pub unsafe extern "C" fn engine_param(e: *const Engine, id: u32) -> i32 {
    let e = &*e;
    e.shared.shown.get(id as usize).map_or(0, |it| it.load(Relaxed) as i32)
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

    /// Says each block again, 0.5 louder on the right: `late` (given its number and its third word), after a
    /// while. `heard`: the words that came with one.
    fn echo(line: &mut TcpStream, mut late: impl FnMut(usize, u32) -> Duration, heard: &mut Vec<u32>) -> Result<()> {
        for k in 0.. {
            let mut head = [0; 12];
            line.read_exact(&mut head)?;
            let n = u32::from_le_bytes(*head.first_chunk().unwrap()) as usize;
            for _ in 0..u32::from_le_bytes(head[8..].try_into().unwrap()) >> 8 {
                let mut word = [0; 4];
                line.read_exact(&mut word)?;
                heard.push(u32::from_le_bytes(word));
            }
            let mut block = vec![0; 4 * n];
            line.read_exact(&mut block)?;
            let right = block.chunks_exact(4).flat_map(|b| (f32::from_le_bytes(b.try_into().unwrap()) + 0.5).to_le_bytes());
            let all: Vec<u8> = block.iter().copied().chain(right).collect();
            sleep(late(k, u32::from_le_bytes(head[8..].try_into().unwrap())));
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
            let slow = |k, _| if k == 5 { LATE + LATE / 4 } else { Duration::ZERO };
            echo(&mut there.accept().unwrap().0, slow, &mut Vec::new())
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

    /// The DAW waits for its whole block: the program is told when all its pieces took longer than it lasts.
    #[test]
    fn a_block_that_takes_longer_than_it_lasts_is_told_to_the_program() {
        let there = TcpListener::bind("127.0.0.1:0").unwrap();
        let line = TcpStream::connect(there.local_addr().unwrap()).unwrap();
        let program = std::thread::spawn(move || {
            let mut told = Vec::new();
            // (blocks of 1024 go in four pieces: slow all those of the first two, and one of the third)
            let slow = |k, third: u32| {
                told.extend((third & 4 != 0).then_some(k));
                Duration::from_millis(if k < 9 { 6 } else { 0 })
            };
            let _ = echo(&mut there.accept().unwrap().0, slow, &mut Vec::new());
            told
        });
        let e = Engine::new();
        *lock(&e.shared.line) = Some(line);
        for _ in 0..5 {
            let mut block = [0f32; 1024];
            let to = [block.as_mut_ptr()];
            // SAFETY: as many as it says, in the same place as what comes.
            unsafe { engine_process(&e, 48_000., 1024, 0, to.as_ptr().cast(), 1, to.as_ptr(), 1, 1024) };
        }
        drop(e);
        // (the first of a line isn't judged)
        assert_eq!(program.join().unwrap(), [8]);
    }

    /// What was written to a program that had gone waits for the next one.
    #[test]
    fn what_a_program_did_not_answer_goes_to_the_next_one() {
        let there = TcpListener::bind("127.0.0.1:0").unwrap();
        let line = || TcpStream::connect(there.local_addr().unwrap()).unwrap();
        let e = Engine::new();
        let play = || {
            let mut block = [0f32; 64];
            let to = [block.as_mut_ptr()];
            // SAFETY: as many as it says, in the same place as what comes.
            unsafe { engine_process(&e, 48_000., 64, 0, to.as_ptr().cast(), 1, to.as_ptr(), 1, 64) };
        };
        *lock(&e.shared.line) = Some(line());
        let gone = there.accept().unwrap().0;
        let gone = std::thread::spawn(move || (&gone).read_exact(&mut [0; 12]).unwrap());
        e.shared.ask(2, 1);
        play();
        gone.join().unwrap();
        *lock(&e.shared.line) = Some(line());
        let mut next = there.accept().unwrap().0;
        let next = std::thread::spawn(move || {
            let mut heard = Vec::new();
            let _ = echo(&mut next, |_, _| Duration::ZERO, &mut heard);
            heard
        });
        play();
        drop(e);
        assert_eq!(next.join().unwrap(), [2 << 8 | 1]);
    }

    #[test]
    fn only_what_the_project_changes_goes_to_the_program_and_the_rest_follows_it() {
        let there = TcpListener::bind("127.0.0.1:0").unwrap();
        let line = TcpStream::connect(there.local_addr().unwrap()).unwrap();
        let program = std::thread::spawn(move || {
            let mut heard = Vec::new();
            let _ = echo(&mut there.accept().unwrap().0, |_, _| Duration::ZERO, &mut heard);
            heard
        });
        let e = Engine::new();
        *lock(&e.shared.line) = Some(line);
        let play = || {
            let mut block = [0f32; 64];
            let to = [block.as_mut_ptr()];
            // SAFETY: as many as it says, in the same place as what comes.
            unsafe { engine_process(&e, 48_000., 64, 0, to.as_ptr().cast(), 1, to.as_ptr(), 1, 64) };
        };
        let shown = || -> Vec<u32> { e.shared.shown[..4].iter().map(|v| v.load(Relaxed)).collect() };
        let mut said = [None; 10];
        let mut report = |is: &str| {
            e.shared.report(is, &mut said);
            (shown(), e.shared.news.swap(0, Relaxed))
        };
        // where the program is at first: a preset that is left as it is stays so, and nothing is sent
        assert_eq!(report("3 1 1 1"), (vec![0, 0, 1, 0], PARAMS));
        play();
        // what the project sets goes once, and a value that it had is nothing new
        e.shared.ask(0, 5);
        e.shared.ask(0, 5);
        e.shared.ask(1, 2);
        e.shared.ask(2, 0);
        e.shared.ask(3, 1);
        // (not heard by what the program said before; and the same again says nothing)
        assert_eq!(report("3 1 1 1"), (vec![5, 2, 0, 1], 0));
        play();
        play();
        // another preset asks for its scene again
        e.shared.ask(0, 6);
        play();
        // and what moves in the program is followed: nothing of it goes back
        assert_eq!(report("7 4 2 2"), (vec![7, 4, 0, 1], PARAMS));
        play();
        e.shared.ask(1, 4); // (a value that it has from the program is nothing new either)
        play();
        // a scene that the program moved to isn't asked for in another preset
        e.shared.ask(0, 8);
        play();
        // the state has them after what the program keeps; given back, it changes nothing, and what was set and
        // not yet told still goes
        *lock(&e.shared.kept) = b"kept".to_vec();
        e.shared.ask(1, 3);
        let state = e.state();
        assert!(state.starts_with(&[&PEDAL.to_le_bytes()[..], b"kept"].concat()) && state.ends_with(MARK));
        assert!(e.set_state(&state));
        assert_eq!(shown(), [8, 3, 0, 1]);
        play();
        // that of another project, without them, begins with them all, and what was to be told goes to waste
        e.shared.ask(0, 1);
        assert!(e.set_state(&[&PEDAL.to_le_bytes()[..], b"other"].concat()));
        assert_eq!((shown(), e.state().len()), (vec![0; 4], 4 + 5));
        play();
        // restoring one with them tells only the switches that the project set, and they are shown
        assert!(e.set_state(&state));
        play();
        assert_eq!(shown(), [8, 3, 0, 1]);
        // (and the scene is still the project's)
        e.shared.ask(0, 2);
        play();
        // given back, a switch that it had set goes back too
        let state = e.state();
        e.shared.ask(2, 1);
        play();
        assert!(e.set_state(&state));
        play();
        // a program that begins is told of them, and what it says at first doesn't make them its own
        e.shared.remind();
        play();
        let own = || {
            let state = e.state();
            state[state.len() - MARK.len() - 1]
        };
        let mut fresh = [None; 10];
        e.shared.report("2 3 2 1", &mut fresh);
        assert_eq!(own(), 0b11);
        // one that it moves after that is the program's again
        e.shared.report("2 3 2 3", &mut fresh);
        assert_eq!(own(), 0b01);
        // and if the state from before that comes back, so does what the project had set in it
        let state = e.state();
        e.shared.report("2 3 2 2", &mut fresh);
        assert_eq!(own(), 0);
        assert!(e.set_state(&state));
        play();
        // and with nothing kept there are none: 1.6 would take them for what the program keeps
        lock(&e.shared.kept).clear();
        assert_eq!(e.state(), PEDAL.to_le_bytes());
        drop(e);
        // (which, and its value)
        let word = |id: u32, value: u32| id << 8 | value;
        let all = [(0, 5), (1, 2), (2, 0), (3, 1), (0, 6), (1, 2), (0, 8), (1, 3), (2, 0), (3, 1), (0, 2), (1, 3),
            (2, 1), (2, 0), (2, 0), (3, 1), (2, 1)];
        let all = all.map(|(id, value)| word(id, value));
        assert_eq!(program.join().unwrap(), all);
    }
}
