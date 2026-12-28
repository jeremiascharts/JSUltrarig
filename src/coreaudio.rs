// The Mac's sound cards: `coreaudio.m` knows how they are asked, and here is when and in what words.
// (`asio.rs` is the same for Windows.)
use super::{Choice, Has, OWN};
use crate::live::{self, LINK};
use std::{
    ffi::{c_char, c_int, CStr, CString},
    process::Command,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::*},
    time::{Duration, Instant},
};

/// A card that calls nobody for this long is gone.
const SILENCE: Duration = Duration::from_secs(3);
/// One that has to be opened again gets this long to be there; and it may ask for it so many times in a
/// row, each soon after the last.
const PATIENCE: Duration = Duration::from_secs(5);
const OFTEN: Duration = Duration::from_secs(10);
const TIMES: usize = 5;
const LET_GO: Duration = Duration::from_millis(100);

/// `struct card`
#[repr(C)]
#[derive(Default)]
struct Is {
    frames: u32,
    delay: u32,
    inputs: u32,
    outputs: u32,
    was: f64,
}

// (all but the first two are for the thread that plays alone)
extern "C" {
    fn card_list(own: *const c_char, out: *mut c_char, cap: usize);
    fn card_may_listen() -> c_int;
    fn card_open(which: *const c_char, own: *const c_char, input: u32, output: u32, buffer: u32, is: *mut Is) -> c_int;
    fn card_channel(out: c_int, which: u32, text: *mut c_char, cap: usize);
    fn card_start() -> c_int;
    fn card_same() -> c_int;
    fn card_there() -> c_int;
    fn card_close();
}

/// The card is ours to play: else it is given silence.
static ON: AtomicBool = AtomicBool::new(false);
static MUTE: AtomicBool = AtomicBool::new(false);
static CALLS: AtomicUsize = AtomicUsize::new(0);

#[no_mangle]
extern "C" fn card_turn(input: *const f32, left: *mut f32, right: *mut f32, frames: u32) {
    let bytes = 4 * frames as usize;
    // SAFETY: the caller's three pages, of `frames` samples each and apart from one another.
    let (input, left, right) = unsafe {
        (
            std::slice::from_raw_parts(input as *const u8, bytes),
            std::slice::from_raw_parts_mut(left as *mut u8, bytes),
            std::slice::from_raw_parts_mut(right as *mut u8, bytes),
        )
    };
    CALLS.fetch_add(1, Relaxed);
    if ON.load(Acquire) {
        LINK.turn(input, 132, [left, right], 132, MUTE.load(Relaxed));
    } else {
        left.fill(0);
        right.fill(0);
    }
}

/// What `ask` leaves written.
fn text(ask: impl FnOnce(*mut c_char, usize)) -> String {
    let mut page = vec![0u8; 16 << 10];
    ask(page.as_mut_ptr() as *mut c_char, page.len());
    CStr::from_bytes_until_nul(&page).map_or(String::new(), |t| t.to_string_lossy().trim().into())
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

pub fn list() -> Vec<String> {
    let own = c(OWN);
    // SAFETY: a text with its end, and a page with its size.
    text(|out, cap| unsafe { card_list(own.as_ptr(), out, cap) }).lines().map(String::from).collect()
}

/// Where a Mac keeps its cards' settings.
pub fn panel() {
    if Command::new("open").args(["-b", "com.apple.audio.AudioMIDISetup"]).spawn().is_err() {
        LINK.note("No se pudo abrir «Configuración de Audio MIDI».");
    }
}

fn open(choice: &Choice) -> Result<(Is, Has), String> {
    let (which, own, name) = (c(&choice.card), c(OWN), &choice.card);
    let [input, output, buffer] = [choice.input, choice.output, choice.buffer].map(|n| n as u32);
    let mut is = Is::default();
    // SAFETY: two texts with their end, and a place for what it is like.
    match unsafe { card_open(which.as_ptr(), own.as_ptr(), input, output, buffer, &mut is) } {
        0 => {}
        1 => return Err(format!("«{name}» no está conectada a este Mac. Conéctala o elige otra tarjeta.")),
        2 => {
            return Err(format!(
                "«{name}» está a {} Hz y no se deja poner a 48000. Cierra los programas que estén sonando, o \
                 elige 48000 Hz en «Configuración de Audio MIDI».",
                is.was
            ))
        }
        3 => {
            return Err(format!("«{name}» tiene {} entradas y {} salidas: elige otras.", is.inputs, is.outputs));
        }
        _ => return Err(format!("macOS no deja abrir «{name}». Desconéctala, vuelve a conectarla e inténtalo otra vez.")),
    }
    if (is.was - 48_000.).abs() > 1. {
        LINK.note(&format!("«{name}» estaba a {} Hz: ahora a 48000.", is.was));
    }
    let names = |out: c_int, n: u32| -> Vec<String> {
        // SAFETY: a page with its size.
        (0..n.min(64)).map(|i| text(|page, cap| unsafe { card_channel(out, i, page, cap) })).collect()
    };
    let mut has = Has::new(names(0, is.inputs), names(1, is.outputs));
    has.buffer = is.frames as usize;
    Ok((is, has))
}

/// Until `stop` (false), or until the card has to be opened again (true).
fn at_work(name: &str, is: &Is, stop: &(dyn Fn() -> bool + Sync)) -> Result<bool, String> {
    MUTE.store(false, Relaxed);
    ON.store(true, Release);
    // SAFETY, this one and those below: the card is open, and this thread's.
    if unsafe { card_start() } == 0 {
        return Err(format!("«{name}» no empieza a sonar. Cierra los programas que la usen y vuelve a intentarlo."));
    }
    let (mut calls, mut since) = (CALLS.load(Relaxed), Instant::now());
    let again = (1..).find_map(|n| {
        std::thread::sleep(Duration::from_millis(30));
        let made = CALLS.load(Relaxed);
        if made != calls {
            (calls, since) = (made, Instant::now());
        }
        if stop() {
            Some(Ok(false))
        } else if since.elapsed() > SILENCE || unsafe { card_there() } == 0 {
            Some(Err(format!("«{name}» dejó de dar sonido. Comprueba que está conectada.")))
        } else {
            (n % 16 == 0 && unsafe { card_same() } == 0).then_some(Ok(true))
        }
    });
    // (it fades out, and the card still has to play that)
    MUTE.store(true, Relaxed);
    std::thread::sleep(Duration::from_millis(20 + 3 * is.frames as u64 / 48));
    again.unwrap_or(Ok(false))
}

/// The card stops, and whatever it had begun ends.
fn close() {
    ON.store(false, Release);
    // SAFETY: this thread's.
    unsafe { card_close() };
    std::thread::sleep(LET_GO);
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
    close();
    end
}

fn with_a_card(
    choice: &Choice,
    reserve: usize,
    stop: &(dyn Fn() -> bool + Sync),
    tell: &(dyn Fn(&Has) + Sync),
) -> Result<(), String> {
    let name = &choice.card;
    let (mut is, has) = live::idle(&LINK, || {
        // SAFETY: a question, and a number for an answer.
        if unsafe { card_may_listen() } == 0 {
            LINK.note(
                "macOS no deja que JS UltraRig oiga la guitarra. Dale permiso en Ajustes del Sistema, \
                 «Privacidad y seguridad», «Micrófono», y abre la app otra vez.",
            );
        }
        open(choice)
    })?;
    LINK.open(is.frames as usize, reserve);
    LINK.set_card(is.delay as usize);
    tell(&has);
    let (mut times, mut last) = (0, Instant::now());
    while at_work(name, &is, stop)? {
        times = if last.elapsed() < OFTEN { times + 1 } else { 1 };
        last = Instant::now();
        if times > TIMES {
            return Err(format!("Otro programa cambia «{name}» una y otra vez. Ciérralo y vuelve a intentarlo."));
        }
        let (now, has) = loop {
            close();
            match open(choice) {
                Ok(it) => break it,
                Err(e) if last.elapsed() > PATIENCE || stop() => return Err(e),
                Err(_) => {}
            }
        };
        LINK.again(now.frames as usize);
        LINK.set_card(now.delay as usize);
        tell(&has);
        is = now;
    }
    Ok(())
}

/// How the card has behaved, for the log.
pub fn report() -> String {
    format!("{} entregas de la tarjeta.", CALLS.swap(0, Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// With a card whose outputs come back by its inputs, as BlackHole does (`JSUR_LAZO` is its name):
    /// what goes out is what comes in, as late as it is said to be.
    #[test]
    #[ignore = "it needs such a card"]
    fn what_goes_out_comes_back() {
        const SECONDS: usize = 6;
        #[derive(Default)]
        struct Heard {
            gave: Vec<i32>,
            got: Vec<i32>,
        }
        struct Noise<'a>(&'a Mutex<Heard>, u32);
        impl live::Pedal for Noise<'_> {
            fn block(&mut self, input: &[i32], out: &mut Vec<i32>) {
                let mut heard = self.0.lock().unwrap();
                for f in input.chunks_exact(2) {
                    self.1 = self.1.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let v = self.1 as i32 >> 12;
                    out.extend([v, v]);
                    heard.gave.push(v);
                    heard.got.push(f[0]);
                }
            }
        }
        let choice = Choice { card: std::env::var("JSUR_LAZO").unwrap(), buffer: 128, ..Default::default() };
        println!("{:?}", list());
        assert!(list().contains(&choice.card));
        let heard = Mutex::new(Heard::default());
        LINK.set_volume(0.);
        std::thread::scope(|s| {
            s.spawn(|| {
                let _audio = crate::system::audio();
                LINK.play(&mut Noise(&heard, 1));
            });
            let began = Instant::now();
            let stop = || began.elapsed() > Duration::from_secs(SECONDS as u64);
            // (no question of whether it may listen: nobody is there to answer)
            let (is, has) = open(&choice).unwrap();
            println!("{has:?}, {} Hz antes", is.was);
            LINK.open(is.frames as usize, live::FIRST);
            LINK.set_card(is.delay as usize);
            assert_eq!(at_work(&choice.card, &is, &stop), Ok(false));
            close();
            LINK.end();
        });
        let f = LINK.figures();
        print!("{}", f.report());
        let Heard { gave, got } = heard.into_inner().unwrap();
        // (a second in the middle of it, with the volume where it is to be)
        let from = gave.len() - 2 * 48_000;
        let piece = &gave[from..from + 24_000];
        // (the volume gets as near to its place as an f32 lets it)
        let same = |(a, b): (&i32, &i32)| (a - b).abs() <= 2 + a.abs() / 10_000;
        let late = (0..24_000).find(|d| piece.iter().zip(&got[from + d..]).all(same));
        println!("{} de {} muestras de entrada no son cero", got.iter().filter(|v| **v != 0).count(), got.len());
        let said = f.delay + f.card;
        println!("lo que sale vuelve {late:?} muestras después; dice {said}");
        assert!(late.is_some_and(|d| d.abs_diff(said) <= is_near(f.card)));
        assert_eq!(f.gaps, 0);
    }
    /// A buffer more or less: a card made of a program has no converters.
    fn is_near(card: usize) -> usize {
        card / 2
    }
}
