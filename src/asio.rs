// The sound card, through its ASIO driver: what plays (`crate::live`) is played with it until it is
// told to stop. When the driver asks to begin again (other buffers, another rate), only the driver
// does: the pedals go on.
use crate::{
    live::{self, LINK},
    meter,
    sound::{Choice, Has},
};
use azo::{
    driver::{Driver, Metadata, Proxy},
    dto::ChannelId,
    sys::*,
    Host,
};
use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::*},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};

const HZ: f64 = 48_000.;
/// A driver that gives no sound for this long isn't there any more.
const SILENCE: Duration = Duration::from_secs(3);
/// A driver that wants to begin again may take this long to be ready.
const PATIENCE: Duration = Duration::from_secs(8);
/// A driver lets go of its card a moment after it is told to: nothing says when.
const LET_GO: Duration = Duration::from_millis(300);
/// A moment that lasts this long is one the computer has slept through.
const SLEPT: Duration = Duration::from_secs(2);
/// Beginning again this many times, with no more than this between them, is never ending.
const TIMES: usize = 6;
const OFTEN: Duration = Duration::from_secs(10);
/// This many calls too late in a minute are likely to be heard.
const MANY: usize = 10;
const MINUTE: Duration = Duration::from_secs(60);

/// The most channels whose names are asked for.
const CHANNELS: usize = 64;

// What the callback works with: the driver gives it nothing to know whose it is.
/// Frames in a page. 0: nothing plays.
static FRAMES: AtomicUsize = AtomicUsize::new(0);
/// The sample formats, in and out, as `meter` knows them.
static FORMAT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
/// The two pages of the input, the left output and the right one.
static PAGE: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
static MUTE: AtomicBool = AtomicBool::new(false);
/// The driver wants to begin again.
static AGAIN: AtomicBool = AtomicBool::new(false);
static CALLS: AtomicUsize = AtomicUsize::new(0);
/// When the last call came and the longest between two (ns), and how many came very late.
static LAST: AtomicUsize = AtomicUsize::new(0);
static LONGEST: AtomicUsize = AtomicUsize::new(0);
static LATE: AtomicUsize = AtomicUsize::new(0);
/// That they are too many was said.
static SAID: AtomicBool = AtomicBool::new(false);
/// Somebody wants to see the driver's own settings.
static PANEL: AtomicBool = AtomicBool::new(false);

fn now() -> usize {
    static CLOCK: OnceLock<Instant> = OnceLock::new();
    CLOCK.get_or_init(Instant::now).elapsed().as_nanos() as usize
}

unsafe extern "system" fn switch(page: i32, _: Bool) {
    let n = FRAMES.load(Acquire);
    if n == 0 || !(0..=1).contains(&page) {
        return;
    }
    let time = now();
    let gap = time.saturating_sub(LAST.swap(time, Relaxed));
    if CALLS.load(Relaxed) > 0 {
        LONGEST.fetch_max(gap, Relaxed);
        // (twice their time and 2 ms: with few frames they come by the USB's own beat)
        LATE.fetch_add(usize::from(gap > (2 * n + 96) * 1_000_000_000 / HZ as usize), Relaxed);
    }
    let at = |channel: usize| PAGE[2 * channel + page as usize].load(Relaxed) as *mut u8;
    let [from, to] = [0, 1].map(|i| FORMAT[i].load(Relaxed));
    // SAFETY: `Card::open` saw that each page holds `n` frames of its format and that none shares
    // anything with another. They live until the driver has stopped and `FRAMES` is 0.
    let (input, out) = unsafe {
        (
            std::slice::from_raw_parts(at(0), n * meter::width(from)),
            [1, 2].map(|c| std::slice::from_raw_parts_mut(at(c), n * meter::width(to))),
        )
    };
    LINK.turn(input, from, out, to, MUTE.load(Relaxed));
    CALLS.fetch_add(1, Release);
}

unsafe extern "system" fn switch_at(time: *mut Time, page: i32, direct: Bool) -> *mut Time {
    unsafe { switch(page, direct) };
    time
}

unsafe extern "system" fn rate(hz: SampleRate) {
    // (0: it follows a clock from outside it can't measure)
    if hz != 0. && (hz - HZ).abs() > 1. {
        AGAIN.store(true, Release);
    }
}

unsafe extern "system" fn message(
    what: MessageSelector,
    value: i32,
    _: *const c_void,
    _: *const f64,
) -> i32 {
    match what.0 {
        1 => matches!(value, 2 | 3 | 5 | 6) as i32, // does the host know this one?
        2 => 2,                                     // its ASIO version
        3 | 4 => {
            // begin again; other buffers, which is the same here
            AGAIN.store(true, Release);
            1
        }
        5 | 6 => 1, // it lost something, or its delay changed: nothing to do
        _ => 0,
    }
}

static CALLBACKS: Callbacks = Callbacks {
    buffer_switch: switch,
    buffer_switch_time_info: switch_at,
    sample_rate_did_change: rate,
    asio_message: message,
};

fn name(driver: &Metadata) -> String {
    driver.description.to_string_lossy().replace(['\r', '\n'], " ").trim().into()
}

/// The names of the cards there are now: those whose driver is installed.
pub fn list() -> Vec<String> {
    Metadata::enumerate().unwrap_or_default().iter().map(name).collect()
}

/// (The stand-ins for Windows have none.)
#[cfg(simulated)]
pub fn pedal() -> Option<String> {
    None
}

/// Shows the settings that the card's driver has of its own.
pub fn panel() {
    PANEL.store(true, Release);
}

/// As `meter` knows it.
fn format(of: SampleType) -> Option<usize> {
    Some(match of {
        SampleType::PCM_I16_LSB => 16,
        SampleType::PCM_I24_LSB => 24,
        SampleType::PCM_I32_LSB => 32,
        SampleType::PCM_I32_LSB_24 => 124,
        SampleType::PCM_F32_LSB => 132,
        _ => return None,
    })
}

/// A driver with its buffers made, ready to start.
struct Card {
    driver: Arc<Proxy>,
    name: String,
    frames: usize,
    formats: [usize; 2],
    pages: [usize; 6],
    /// The frames it says it delays the sound, in and out.
    delay: usize,
    has: Has,
}

impl Card {
    fn open(host: &Arc<Host>, choice: &Choice) -> Result<Self, String> {
        let all = Metadata::enumerate().unwrap_or_default();
        let which = all.iter().find(|d| name(d) == choice.card).ok_or_else(|| {
            format!("«{}» ya no está en este equipo. Elige otra tarjeta.", choice.card)
        })?;
        let name = name(which);
        AGAIN.store(false, Release);
        let driver = host
            .create_driver(&which.clsid)
            .map_err(|e| format!("No se pudo abrir «{name}»: {e}"))?;
        if !driver.init(None) {
            let why = driver.last_error();
            return Err(format!(
                "«{name}» no responde. Conecta la interfaz y cierra los programas que la usen. {}",
                why.to_string_lossy()
            )
            .trim_end()
            .into());
        }
        let failed = |what: &str| {
            let text = format!("«{name}» no dice {what}");
            move |e: azo::Error| format!("{text}: {e}")
        };

        let hz = || driver.get_sample_rate().map_err(failed("su frecuencia"));
        let was = hz()?;
        if (was - HZ).abs() > 1. {
            // (what counts is what it says afterwards)
            let _ = driver.can_sample_rate(HZ).and_then(|()| driver.set_sample_rate(HZ));
            if (hz()? - HZ).abs() > 1. {
                return Err(format!(
                    "«{name}» está a {was} Hz y no se deja poner a 48000. Cierra los programas \
                     que estén sonando o elige 48 kHz en su panel de control."
                ));
            }
            LINK.note(&format!("«{name}» estaba a {was} Hz: ahora a 48000."));
        }

        let counts = driver.channel_counts().map_err(failed("sus canales"))?;
        let names = |input: bool, all: i64| -> Vec<String> {
            let name = |i: usize| {
                let info = driver.channel_info(ChannelId { input, index: i as _ }).ok();
                info.map_or(String::new(), |i| i.name.to_string_lossy().trim().into())
            };
            (0..CHANNELS.min(all.max(0) as usize)).map(name).collect()
        };
        let has = Has::new(names(true, counts.in_ as i64), names(false, counts.out as i64));
        let ids = [
            (true, choice.input, counts.in_),
            (false, choice.output, counts.out),
            (false, choice.output + 1, counts.out),
        ]
        .map(|(input, index, all)| {
            if index as i64 >= all as i64 {
                return Err(format!(
                    "«{name}» tiene {all} {}: elige otra.",
                    if input { "entradas" } else { "salidas" }
                ));
            }
            Ok(ChannelId {
                input,
                index: index as _,
            })
        });
        let [input, left, right] = ids;
        let ids = [input?, left?, right?];
        let mut formats = [0; 3];
        for (id, f) in ids.iter().zip(&mut formats) {
            let info = driver.channel_info(*id).map_err(failed("cómo es un canal"))?;
            *f = format(info.sample_type)
                .ok_or_else(|| format!("«{name}» usa un formato de audio que no se conoce."))?;
        }
        if formats[1] != formats[2] {
            return Err(format!("Esas dos salidas de «{name}» no van juntas: elige otras."));
        }

        // the frames asked for, or else what the driver prefers
        let size = driver.buffer_size().map_err(failed("su búfer"))?;
        let mut made = None;
        for n in [choice.buffer as i64, size.preferred as i64] {
            let fits = n >= size.min as i64 && n <= size.max as i64;
            if !fits || !(1..=live::MOST as i64).contains(&n) {
                continue;
            }
            // SAFETY: the callbacks are the program's own, for as long as it runs; the pages are
            // used between `start` and `stop` only, and `Drop` gives them back.
            match unsafe { driver.create_buffers(ids, n as _, &raw const CALLBACKS) } {
                Ok(pages) => {
                    made = Some((n as usize, pages.flatten().map(|p| p as usize).collect::<Vec<_>>()));
                    break;
                }
                Err(_) => continue,
            }
        }
        let Some((frames, pages)) = made else {
            return Err(format!(
                "«{name}» no da un búfer que sirva (el suyo es de {}). Elige 256 o menos en su \
                 panel de control.",
                size.preferred
            ));
        };
        let mut card = Self {
            driver: Arc::new(driver),
            name,
            frames,
            formats: [formats[0], formats[1]],
            pages: [0; 6],
            delay: 0,
            has,
        };
        card.pages = card.check(&pages).ok_or("El controlador dio búferes que no valen.")?;
        if let Ok(l) = card.driver.latencies() {
            card.delay = (l.in_.max(0) + l.out.max(0)) as usize;
        }
        card.has.buffer = card.frames;
        Ok(card)
    }

    /// Bytes in a page of the channel `c`.
    fn bytes(&self, c: usize) -> usize {
        self.frames * meter::width(self.formats[c.min(1)])
    }

    /// Six pages, all of them there and each apart from the others.
    fn check(&self, pages: &[usize]) -> Option<[usize; 6]> {
        let pages: [usize; 6] = pages.try_into().ok()?;
        let mut spans: Vec<_> = (0..6).map(|i| (pages[i], self.bytes(i / 2))).collect();
        spans.sort_unstable();
        let apart = spans.windows(2).all(|w| w[1].0 - w[0].0 >= w[0].1);
        (spans[0].0 != 0 && apart).then_some(pages)
    }

    /// Plays until `stop` (false) or until the driver wants to begin again (true).
    fn play(&self, stop: &(dyn Fn() -> bool + Sync)) -> Result<bool, String> {
        for i in 0..6 {
            PAGE[i].store(self.pages[i], Relaxed);
            if i >= 2 {
                // SAFETY: a page of the output (`check`), and nothing plays yet.
                unsafe { std::ptr::write_bytes(self.pages[i] as *mut u8, 0, self.bytes(i / 2)) };
            }
        }
        FORMAT[0].store(self.formats[0], Relaxed);
        FORMAT[1].store(self.formats[1], Relaxed);
        MUTE.store(false, Relaxed);
        CALLS.store(0, Relaxed);
        LAST.store(now(), Relaxed);
        FRAMES.store(self.frames, Release);
        if let Err(e) = self.driver.start() {
            FRAMES.store(0, Release);
            return Err(format!("«{}» no empieza a sonar: {e}", self.name));
        }
        let (mut calls, mut since) = (0, Instant::now());
        let (mut late, mut minute) = (LATE.load(Relaxed), Instant::now());
        let end = loop {
            let before = Instant::now();
            std::thread::sleep(Duration::from_millis(30));
            if stop() {
                break Ok(false);
            }
            if before.elapsed() > SLEPT {
                // (not every driver goes on by itself after that: it begins again, as if it had asked)
                AGAIN.store(true, Release);
            }
            if PANEL.swap(false, AcqRel) {
                // (some drivers only answer once it is closed)
                let driver = self.driver.clone();
                std::thread::spawn(move || {
                    if driver.open_control_panel().is_err() {
                        LINK.note("Esta tarjeta no tiene un panel propio.");
                    }
                });
            }
            // (with its panel open it may already ask, and be silent until it begins again. But it is
            // still in there: there can't be another one until somebody closes it)
            let panel = Arc::strong_count(&self.driver) > 1;
            if AGAIN.load(Acquire) && !panel {
                break Ok(true);
            }
            let made = CALLS.load(Acquire);
            if made != calls || panel {
                (calls, since) = (made, Instant::now());
            } else if since.elapsed() > SILENCE {
                break Err(format!(
                    "«{}» dejó de dar sonido. Comprueba que está conectada.",
                    self.name
                ));
            }
            if minute.elapsed() > MINUTE {
                (late, minute) = (LATE.load(Relaxed), Instant::now());
            }
            if LATE.load(Relaxed) - late >= MANY && !SAID.swap(true, Relaxed) {
                LINK.note(
                    "A la tarjeta le llega tarde su turno. Si oyes chasquidos, elige un búfer mayor \
                     en Ajustes.",
                );
            }
        };
        MUTE.store(true, Release);
        if end.is_ok() {
            // (it fades out, and the driver still has to play that)
            std::thread::sleep(Duration::from_millis(20 + 3 * self.frames as u64 / 48));
        }
        let _ = self.driver.stop(); // (it stops, or it isn't there)
        FRAMES.store(0, Release);
        end
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        FRAMES.store(0, Release);
        let _ = self.driver.dispose_buffers();
    }
}

/// Plays through a card until `stop`. `reserve`: the one to begin with. `tell`: what the card is
/// like, each time it opens.
pub fn play(
    choice: &Choice,
    reserve: usize,
    stop: &(dyn Fn() -> bool + Sync),
    tell: &(dyn Fn(&Has) + Sync),
) -> Result<(), String> {
    let end = with_a_card(choice, reserve, stop, tell);
    std::thread::sleep(LET_GO); // (whatever comes next may want the same one)
    end
}

fn with_a_card(
    choice: &Choice,
    reserve: usize,
    stop: &(dyn Fn() -> bool + Sync),
    tell: &(dyn Fn(&Has) + Sync),
) -> Result<(), String> {
    let host = Host::new();
    let mut card = live::idle(&LINK, || {
        Card::open(&host, choice).or_else(|_| {
            // (another program, or the session before, may be letting go of it)
            std::thread::sleep(2 * LET_GO);
            Card::open(&host, choice)
        })
    })?;
    PANEL.store(false, Relaxed);
    LONGEST.store(0, Relaxed);
    LATE.store(0, Relaxed);
    SAID.store(false, Relaxed);
    LINK.open(card.frames, reserve);
    LINK.set_card(card.delay);
    tell(&card.has);
    let (mut choice, mut times, mut last) = (choice.clone(), 0, Instant::now());
    loop {
        let again = match card.play(stop) {
            // (some say they can have those frames, and then don't play)
            Err(_) if choice.buffer != 0 && CALLS.load(Relaxed) < 3 => {
                choice.buffer = 0;
                true
            }
            end => end?,
        };
        if !again {
            return Ok(());
        }
        times = if last.elapsed() < OFTEN { times + 1 } else { 1 };
        last = Instant::now();
        if times > TIMES {
            return Err(format!("«{}» se reinicia una y otra vez.", card.name));
        }
        drop(card);
        card = loop {
            std::thread::sleep(LET_GO);
            match Card::open(&host, &choice) {
                Ok(c) => break c,
                Err(e) if last.elapsed() > PATIENCE || stop() => return Err(e),
                Err(_) => {}
            }
        };
        LINK.again(card.frames);
        LINK.set_card(card.delay);
        tell(&card.has);
    }
}

/// How the card has behaved, for the log.
pub fn report() -> String {
    format!(
        "{} entregas de la tarjeta, {} muy tarde (la mayor espera, {:.1} ms).",
        CALLS.load(Relaxed),
        LATE.load(Relaxed),
        LONGEST.load(Relaxed) as f64 / 1e6
    )
}
