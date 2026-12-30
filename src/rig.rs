// UltraRig running on the emulated pedal: its serial console, as its editor uses it over USB, and
// its line input and output. Nothing here opens a sound card or talks to a real pedal.
use crate::{
    firmware::{Firmware, TOP},
    keep::{self, Keeper, Memory},
    live::BLOCK,
    port::{self, At, Device, Say},
    rack::Player,
    wav,
};
use fm1_soc::{machine::Machine, periph::Action};
use std::{
    ffi::OsString,
    io::{BufRead, Write as _},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::*},
        Arc,
    },
    time::Instant,
};

/// Instructions between two looks at the console and the audio.
const SLICE: u32 = 20_000;
/// The longest start: about 1 s for the firmware and its USB port.
const START_MS: u64 = 5_000;
/// The longest it takes to sound by itself: about 8 s.
const SOUND_MS: u64 = 20_000;
/// Its flash has been still this long: what it was saving is all there.
const STILL_MS: u64 = 1_500;
/// It restarted this soon: something is wrong with it.
const SOON_MS: u64 = 10_000;
/// A command's reply is over when the console has been silent this long after a whole line.
const QUIET_MS: u64 = 60;
const REPLY_MS: u64 = 3_000;
/// Two halves of 64 frames each way, and the blocks the firmware keeps between its cores.
const TAIL_MS: u64 = 100;
/// Instructions between two looks at the audio when it is played live: a turn of the pedal's two
/// cores, a small part of a block.
const LIVE_SLICE: u32 = fm1_soc::machine::SLICE;
/// Blocks played to nobody before it is played live (1 s).
const WARM: usize = 750;
/// Blocks of silence after that, for what is inside it to come out (it takes 7 to 10 ms).
const REST: usize = 16;
/// Frames of the pedal's time a block may take before its audio counts as stopped.
const LIVE_WAIT: u64 = 4 * BLOCK as u64;
/// Its MASTER knob all the way up (0 dB: the volume is the app's), and a full battery (4.2 V).
const MASTER: Action = Action::Adc { ch: 3, value: 1023 };
const BATTERY: Action = Action::Adc { ch: 8, value: 651 };
/// Its footswitches, A to D: the pin that each one takes low (port, bit).
const FEET: [(u8, u8); 4] = [(0, 10), (7, 9), (7, 7), (7, 6)];
/// It looks at them once in a while: whatever happens to them has to last this long (in seconds, the inverse).
const FOOT: u64 = 50;

/// Whether the pedals of that version of UltraRig may be `early`: only if the half that begins to play is all
/// written by then, which `a_project_gets_what_the_pedal_gives_and_no_later` has to say with its firmware.
/// shortcut: the versions that have passed it; add one when it does
pub fn early(version: &str) -> bool {
    version == "alpha15"
}

pub struct Rig {
    m: Machine,
    /// Where its memory starts in its flash.
    memory: usize,
    /// Set by whoever no longer wants it, while it starts.
    stop: Arc<AtomicBool>,
    /// Console text nobody has claimed yet.
    text: Vec<u8>,
    /// Live: its audio stopped, so only its clock tells how long a block is.
    stopped: bool,
    /// Live: each block gives the half that begins to play and not the one that just has, the same samples a
    /// `BLOCK` sooner. For a DAW, which waits for them (`Link::answer`).
    pub early: bool,
    /// Its own time when it was ready to be played.
    began: u64,
    /// And when its footswitches may change again.
    foot: u64,
    /// The flash's changes when it was last looked at, when that was, and those already kept.
    changes: u32,
    since: u64,
    kept: u32,
    keeper: Option<Arc<Keeper>>,
}

impl Rig {
    /// The pedal switched on, with a computer on its USB port, up to its answer to PING. This way
    /// it stays silent until it is told what to play. `memory`: what an earlier time left.
    pub fn start(firmware: &Firmware, memory: Option<&[u8]>, stop: Arc<AtomicBool>) -> Result<Self, String> {
        let mut rig = Self::new(firmware, memory, stop)?;
        rig.plug()?;
        Ok(rig)
    }

    /// The pedal switched on by itself, as on a stage: with its first preset and sounding. The
    /// computer comes to its USB port later.
    pub fn power_on(firmware: &Firmware, memory: Option<&[u8]>, stop: Arc<AtomicBool>) -> Result<Self, String> {
        let mut rig = Self::new(firmware, memory, stop)?;
        for what in [MASTER, BATTERY] {
            rig.m.soc.periph.apply(&what);
        }
        while rig.m.soc.periph.line_halves == 0 {
            if rig.ms() > SOUND_MS {
                return Err("UltraRig arrancó, pero no empezó a sonar.".into());
            }
            rig.step()?;
        }
        rig.plug()?;
        Ok(rig)
    }

    fn new(firmware: &Firmware, memory: Option<&[u8]>, stop: Arc<AtomicBool>) -> Result<Self, String> {
        let mut m = firmware.machine(memory)?;
        m.soc.periph.line_out = Some(Vec::new());
        Ok(Rig {
            changes: m.soc.flash.revision,
            kept: m.soc.flash.revision,
            m,
            memory: firmware.memory,
            stop,
            text: Vec::new(),
            stopped: false,
            early: false,
            began: 0,
            since: 0,
            keeper: None,
            foot: 0,
        })
    }

    fn plug(&mut self) -> Result<(), String> {
        self.m.soc.usb_plug();
        let began = self.ms();
        while !self.m.soc.usb.serial_open() {
            if self.ms() - began > START_MS {
                return Err("UltraRig no abrió su puerto USB.".into());
            }
            self.step()?;
        }
        let hello = self.command("PING")?;
        if !hello.contains("PONG") {
            return Err(format!("UltraRig no respondió a PING: {hello:?}"));
        }
        Ok(())
    }

    /// The pedal's own time since it was switched on.
    pub fn ms(&self) -> u64 {
        self.m.soc.periph.ms()
    }

    fn step(&mut self) -> Result<(), String> {
        self.wanted()?;
        self.run(SLICE)
    }

    fn wanted(&self) -> Result<(), String> {
        if self.stop.load(Relaxed) { Err("Detenido.".into()) } else { Ok(()) }
    }

    fn run(&mut self, slice: u32) -> Result<(), String> {
        self.m.run(slice)?;
        if self.m.soc.resets != 0 {
            return Err(format!("El firmware se reinició a los {} ms.", self.ms()));
        }
        self.m.soc.periph.audio.clear(); // (the emulator's own 16-bit copy: `line_out` has it all)
        self.m.soc.usb.events.clear();
        self.m.soc.usb.midi_take(); // (nobody plays what it says on its MIDI port)
        self.text.append(&mut self.m.soc.usb.serial_take());
        Ok(())
    }

    /// One line to the console, and what it answers. Sound goes on meanwhile, with a silent input.
    pub fn command(&mut self, line: &str) -> Result<String, String> {
        order(line)?;
        let sent = self.ms();
        self.m.soc.usb.serial_send(format!("{line}\n").as_bytes());
        let (mut last, mut had) = (sent, self.text.len());
        loop {
            self.step()?;
            let now = self.ms();
            if self.text.len() != had {
                (last, had) = (now, self.text.len());
            } else if self.text.ends_with(b"\n") && now - last > QUIET_MS && last > sent {
                break;
            } else if now - sent > REPLY_MS {
                break; // (some commands answer nothing)
            }
        }
        let text = std::mem::take(&mut self.text);
        Ok(String::from_utf8_lossy(&text).trim().replace('\r', ""))
    }

    /// Plays `input` into the line input and returns what comes out meanwhile, and a moment after.
    pub fn play(&mut self, input: &[i32]) -> Result<Vec<i32>, String> {
        let p = &mut self.m.soc.periph;
        p.line_in.clear();
        p.line_in.extend(input);
        p.line_out = Some(Vec::with_capacity(input.len() + 16_384));
        let (began, halves) = (self.ms(), self.m.soc.periph.line_halves);
        let mut over = None;
        loop {
            self.step()?;
            let now = self.ms();
            if self.m.soc.periph.line_halves == halves && now - began > 500 {
                self.m.soc.periph.line_in.clear(); // (or it would play once the sound starts)
                return Err("El audio está parado. Envía antes AUDIO A2L, o AUDIO THRU.".into());
            }
            if self.m.soc.periph.line_in.is_empty() && now - *over.get_or_insert(now) >= TAIL_MS {
                break;
            }
        }
        Ok(self
            .m
            .soc
            .periph
            .line_out
            .replace(Vec::new())
            .unwrap_or_default())
    }

    /// How many presets, captures and cabinets it finds in its memory.
    pub fn finds(&mut self) -> Result<[usize; 3], String> {
        let mut all = [0; 3];
        for (n, list) in all.iter_mut().zip(["PLIST", "CLIST", "ILIST"]) {
            // (one a line, and at the end `PLIST end current=6`)
            *n = self.command(list)?.lines().filter(|l| !l.starts_with(list)).count();
        }
        Ok(all)
    }

    /// Frames from its input to its output. Every version has its own: 192 in alpha 15, 320 in 14.1.
    /// (A capture adds one block of the engine's to it: 64 in the first, 128 in the other.)
    pub fn delay(&mut self) -> Result<usize, String> {
        self.command("AUDIO THRU")?;
        self.click()
    }

    /// When a click comes out, after it went in.
    fn click(&mut self) -> Result<usize, String> {
        let at = 4_800;
        let mut click = vec![0; 4 * at];
        click[2 * at..2 * at + 2].fill(4_000_000);
        let out = self.play(&click)?;
        let rest = out.get(2 * at).copied().unwrap_or(0);
        let first = (at..out.len() / 2).find(|i| (out[2 * i] - rest).abs() > 2_000);
        first.map(|i| i - at).ok_or_else(|| "UltraRig arrancó, pero no sonó.".into())
    }

    /// Ready for `block`: played for a while as it will be live, silence first and then a faint
    /// hiss, so the code it needs is compiled before the first note. What it saves from then on
    /// goes to `keeper`.
    pub fn go_live(&mut self, keeper: Option<Arc<Keeper>>) -> Result<(), String> {
        self.play(&vec![0; 48_000])?;
        self.m.soc.periph.line_hold = true;
        self.m.soc.periph.line_out = Some(Vec::with_capacity(8 * BLOCK));
        self.stopped = false;
        let (mut noise, mut out) = (1u32, Vec::new());
        for _ in 0..WARM {
            self.wanted()?;
            let input = [(); 2 * BLOCK].map(|()| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                noise as i32 >> 20 // (-72 dBFS)
            });
            out.clear();
            self.block(&input, &mut out)?;
        }
        // (what is still on its way through the pedal is heard by nobody)
        for _ in 0..REST {
            out.clear();
            self.block(&[0; 2 * BLOCK], &mut out)?;
        }
        self.m.soc.usb.serial_set(false);
        self.text.clear();
        self.began = self.ms();
        self.keeper = keeper;
        Ok(())
    }

    /// Takes `BLOCK` frames of L/R and gives as many, 24 bits, sign-extended. The pedal's clock
    /// follows the sound card's: it runs until it has taken them.
    pub fn block(&mut self, input: &[i32], out: &mut Vec<i32>) -> Result<(), String> {
        self.m.soc.periph.line_in.extend(input);
        let began = self.frame();
        let wait = if self.stopped { BLOCK as u64 } else { LIVE_WAIT };
        loop {
            self.run(LIVE_SLICE)?;
            if self.m.soc.periph.line_in.is_empty() {
                self.stopped = false;
                break;
            }
            if self.frame() - began >= wait {
                self.m.soc.periph.line_in.clear();
                self.stopped = true;
                break;
            }
        }
        if let Some(played) = &mut self.m.soc.periph.line_out {
            if !self.early {
                out.append(played);
            } else {
                // (what has just played was given the time before)
                played.clear();
                if !self.stopped {
                    self.m.soc.line_playing(out);
                }
            }
        }
        self.keep(false);
        Ok(())
    }

    /// It ended by restarting, as a real one does when it is told to or hangs, after a while of
    /// working well: started again, it will.
    pub fn restarted(&self) -> bool {
        self.m.soc.resets != 0 && self.ms() - self.began >= SOON_MS
    }

    fn frame(&self) -> u64 {
        let p = &self.m.soc.periph;
        (p.cycles as u128 * wav::RATE as u128 / p.hz as u128) as u64
    }

    /// Its memory (settings, presets, captures), to start from it another time.
    pub fn state(&self) -> &[u8] {
        &self.m.soc.flash.mem[self.memory..TOP]
    }

    /// Its preset and its scene, for the last time.
    pub fn place(&mut self) -> Option<At> {
        self.stop = Arc::default();
        self.m.soc.usb.serial_set(true);
        self.command("LVL").ok()?.lines().find_map(|l| port::place(l.as_bytes()))
    }

    /// It has saved something that isn't in its bank yet.
    pub fn owes(&self) -> bool {
        self.m.soc.flash.revision != self.kept
    }

    /// Hands what the pedal has saved to who keeps it, once it is all there. `now`: whatever there is.
    pub fn keep(&mut self, now: bool) {
        let changes = self.m.soc.flash.revision;
        if changes != self.changes {
            (self.changes, self.since) = (changes, self.ms());
        }
        if changes == self.kept || !(now || self.ms() - self.since >= STILL_MS) {
            return;
        }
        if let Some(keeper) = &self.keeper {
            if keeper.take(self.state(), now) {
                self.kept = changes;
            }
        }
    }
}

/// The computer's end of its USB cable.
impl Device for Rig {
    fn hear(&mut self, say: Say) {
        let usb = &mut self.m.soc.usb;
        match say {
            Say::Open(open) => {
                usb.serial_set(open);
                self.text.clear();
            }
            Say::Bytes(b) => usb.serial_send(&b),
            Say::Where => usb.serial_send(b"LVL\n"),
            Say::Midi(m) => usb.midi_send(&m),
            Say::Foot(which, down) => {
                let Some(&(port, bit)) = FEET.get(which) else { return };
                let pins = &mut self.m.soc.periph;
                let at = pins.cycles.max(self.foot);
                self.foot = at + pins.hz / FOOT;
                pins.schedule(at, Action::Pin { port, bit, low: down });
            }
        }
    }
    fn said(&mut self, to: &mut Vec<u8>) {
        to.append(&mut self.text);
    }
}

/// What the console takes as an order.
fn order(line: &str) -> Result<(), String> {
    if line.contains(['\n', '\r']) || !line.is_ascii() {
        return Err("Una orden es una sola línea ASCII.".into());
    }
    Ok(())
}

#[cfg(test)]
pub fn tone(ms: usize, level: f64) -> Vec<i32> {
    (0..48 * ms)
        .flat_map(|i| {
            let t = i as f64 * 440. / wav::RATE as f64;
            [((t * std::f64::consts::TAU).sin() * level * 8_388_607.) as i32; 2]
        })
        .collect()
}

fn peak(samples: &[i32]) -> f64 {
    let top = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    20. * (top.max(1) as f64 / 8_388_608.).log10()
}

/// `out` as `input` later and louder: the delay in frames, the gain, and what is left of `out`
/// without it (energy, 0 to 1). None: nothing to compare.
#[cfg(test)]
pub fn straight(input: &[i32], out: &[i32]) -> Option<(usize, f64, f64)> {
    const SEEK: usize = 1200;
    let left = |s: &[i32], i: usize| s[2 * i] as f64;
    let span = (SEEK / 2)..(input.len() / 2).min((out.len() / 2).checked_sub(SEEK)?);
    let first = |s: &[i32]| s.chunks_exact(2).position(|f| f[0].unsigned_abs() > 2000);
    let near = first(out)?.checked_sub(first(input)?)?;
    let fit = |d: usize| {
        let (mut xx, mut xy, mut yy) = (0., 0., 0.);
        for i in span.clone().step_by(3) {
            let (x, y) = (left(input, i), left(out, i + d));
            (xx, xy, yy) = (xx + x * x, xy + x * y, yy + y * y);
        }
        (d, xy / xx, 1. - xy * xy / (xx * yy))
    };
    let (d, gain, error) = (near.saturating_sub(40)..(near + 40).min(SEEK))
        .map(fit)
        .min_by(|a, b| a.2.total_cmp(&b.2))?;
    Some((d, (gain * 1e5).round() / 1e5, error.max(0.)))
}

impl Player for Rig {
    fn block(&mut self, input: &[i32], out: &mut Vec<i32>) -> Result<(), String> {
        Rig::block(self, input, out)
    }
    fn owes(&self) -> bool {
        Rig::owes(self)
    }
}

const USAGE: &str = "Uso: js-ultrarig-virtual --rig FIRMWARE.json [opciones] [ORDEN]...

  --state ARCHIVO.banco    ajustes y presets de una sesión a otra
  --wav ENTRADA SALIDA     procesa un WAV de 48 kHz después de las órdenes
  --slow                   sin compilar el código de la pedalera: igual, y mucho más despacio

FIRMWARE.json, y a su lado el .bin que describe, son de un paquete oficial de UltraRig. Cada ORDEN es
una línea de su consola, entre comillas. Sin órdenes ni WAV se leen de la entrada estándar.
Ejemplo: --rig c15i_g_app.json --wav guitarra.wav salida.wav \"AUDIO A2L\"";

struct Args {
    firmware: PathBuf,
    state: Option<PathBuf>,
    wav: Option<(PathBuf, PathBuf)>,
    slow: bool,
    orders: Vec<String>,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Args> {
    let mut args = args.into_iter();
    let firmware = args.next()?.into();
    let mut a = Args { firmware, state: None, wav: None, slow: false, orders: Vec::new() };
    while let Some(arg) = args.next() {
        match arg.to_str()? {
            "--state" => a.state = Some(args.next()?.into()),
            "--wav" => a.wav = Some((args.next()?.into(), args.next()?.into())),
            "--slow" => a.slow = true,
            s if s.starts_with("--") => return None,
            s => a.orders.push(s.into()),
        }
    }
    Some(a)
}

/// The program that a .json describes, which is beside it.
pub fn load(json: &Path) -> Result<Firmware, String> {
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    Firmware::new(&read(json)?, read(&json.with_extension("bin"))?)
}

fn run(a: Args) -> Result<(), String> {
    // (what can be refused is, before the seconds a start takes)
    let input = match &a.wav {
        Some((from, to)) => {
            if to.exists() {
                return Err(format!("{} ya existe. Elige otro nombre.", to.display()));
            }
            let file = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
            Some((wav::decode(&file)?, to))
        }
        None => None,
    };
    let mut firmware = load(&a.firmware)?;
    firmware.jit = !a.slow;
    let mut memory = None;
    if let Some(path) = &a.state {
        let note;
        (memory, note) = keep::open(path)?;
        eprint!("{note}");
    }
    if memory.as_ref().is_some_and(|m| m.start != firmware.memory) {
        return Err("Ese banco es de otra versión de UltraRig.".into());
    }
    let mut rig = Rig::start(&firmware, memory.as_ref().map(|m| &m.bytes[..]), Arc::default())?;
    eprintln!("UltraRig {} en marcha.", firmware.version);
    for order in &a.orders {
        println!("{}", rig.command(order)?);
    }
    if let Some((input, to)) = input {
        let wall = Instant::now();
        let out = rig.play(&input)?;
        let mut f = std::fs::File::create_new(to).map_err(|e| format!("{}: {e}", to.display()))?;
        f.write_all(&wav::encode(&out)).map_err(|e| e.to_string())?;
        eprintln!(
            "{:.1} s de audio en {:.1} s. Salida {:.1} dBFS.",
            out.len() as f64 / 2. / wav::RATE as f64,
            wall.elapsed().as_secs_f64(),
            peak(&out)
        );
    } else if a.orders.is_empty() {
        eprintln!("Escribe órdenes (INFO, STAT, PLIST…). Fin de entrada para salir.");
        for line in std::io::stdin().lock().lines() {
            let line = line.map_err(|e| e.to_string())?;
            if !line.trim().is_empty() {
                match rig.command(line.trim()) {
                    Ok(reply) => println!("{reply}"),
                    Err(e) if rig.m.halted().is_some() || rig.m.soc.resets != 0 => return Err(e),
                    Err(e) => eprintln!("{e}"),
                }
            }
        }
    }
    if let Some(path) = &a.state {
        keep::save(path, &Memory { start: rig.memory, bytes: rig.state().into() })?;
    }
    Ok(())
}

/// The pedal's console without the app, for its tests and for whoever wants to look inside. Its
/// exit code.
pub fn console(args: impl IntoIterator<Item = OsString>) -> i32 {
    match parse(args).map(run) {
        None => {
            eprintln!("{USAGE}");
            2
        }
        Some(Err(e)) => {
            eprintln!("{e}");
            1
        }
        Some(Ok(())) => 0,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::port::Port;
    use std::time::Duration;

    fn args(s: &[&str]) -> Option<Args> {
        parse(s.iter().map(OsString::from))
    }

    #[test]
    fn arguments() {
        let a = args(&["a.json", "INFO", "--wav", "x", "y", "AUDIO A2L", "--state", "s", "--slow"]).unwrap();
        assert_eq!((a.orders, a.slow), (vec!["INFO".to_string(), "AUDIO A2L".into()], true));
        assert_eq!((a.wav, a.state), (Some(("x".into(), "y".into())), Some("s".into())));
        for bad in [&[][..], &["i", "--wav", "x"], &["i", "--otra"]] {
            assert!(args(bad).is_none());
        }
    }

    #[test]
    fn a_half_silent_copy_is_not_a_straight_one() {
        let input = tone(200, 0.25);
        let mut out = vec![0; 640];
        out.extend(input.iter().map(|v| v / 2));
        out.extend([0; 4800]);
        let (delay, gain, error) = straight(&input, &out).unwrap();
        assert_eq!((delay, gain), (320, 0.5));
        assert!(error < 1e-9);
        for half in out.chunks_mut(128).step_by(2) {
            half.fill(0);
        }
        assert!(straight(&input, &out).is_none_or(|(_, _, error)| error > 0.1));
        assert!(straight(&input, &[0; 9600]).is_none());
    }

    /// The program that `ULTRARIG` says: the .json of an official package.
    pub fn firmware() -> Firmware {
        load(Path::new(&std::env::var_os("ULTRARIG").expect("ULTRARIG"))).unwrap()
    }

    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn it_plays_dry_and_through_its_engine() {
        let mut rig = Rig::start(&firmware(), None, Arc::default()).unwrap();
        assert!(rig.command("INFO").unwrap().contains("healthy=1"));
        let input = tone(300, 0.25);
        assert!(rig.play(&input).is_err(), "callado hasta la orden");
        rig.command("AUDIO THRU").unwrap();
        let out = rig.play(&input).unwrap();
        let (delay, gain, error) = straight(&input, &out).unwrap();
        assert!((64..=320).contains(&delay) && delay % BLOCK == 0, "{delay}");
        assert!(gain == 0.625 && error < 1e-9, "{gain} {error}");
        assert_eq!(rig.delay().unwrap(), delay);
        println!("{delay} muestras en seco");
        rig.command("AUDIO A2L").unwrap();
        let out = rig.play(&input).unwrap();
        assert!(peak(&out) > -30., "{} dBFS", peak(&out));
        // no gap: every 64 frames of the tone's middle sound
        for block in out[out.len() / 4..out.len() / 2].chunks_exact(128) {
            assert!(peak(block) > -40.);
        }
        let stat = rig.command("STAT").unwrap();
        assert!(stat.contains("und=0"), "{stat}");
    }

    /// Live or from a file, the same samples; and an order that stops the sound leaves the
    /// delay as it was.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn it_plays_the_same_live() {
        let input = tone(400, 0.25);
        let mut rig = Rig::start(&firmware(), None, Arc::default()).unwrap();
        rig.command("AUDIO A2L").unwrap();
        let through = rig.click().unwrap();
        let dry = rig.delay().unwrap();
        rig.go_live(None).unwrap();
        let blocks = |rig: &mut Rig, input: &[i32]| {
            let mut all = Vec::new();
            for b in input.chunks_exact(2 * BLOCK) {
                let mut out = Vec::new();
                rig.block(b, &mut out).unwrap();
                assert_eq!(out.len(), b.len());
                all.append(&mut out);
            }
            all
        };
        let missing = rig.m.soc.periph.line_missing;
        let out = blocks(&mut rig, &input);
        let (delay, gain, error) = straight(&input, &out).unwrap();
        assert_eq!((delay, gain), (dry, 0.625));
        assert!(error < 1e-9, "{error}");
        assert_eq!(rig.m.soc.periph.line_missing, missing);
        // the engine, switched on while it plays
        rig.hear(Say::Open(true));
        rig.hear(Say::Bytes(b"AUDIO A2L\n".into()));
        let out = blocks(&mut rig, &input);
        for b in out[out.len() / 2..].chunks_exact(2 * BLOCK) {
            assert!(peak(b) > -40.);
        }
        // an impulse tells the engine's own delay
        let mut click = vec![0; 200 * 2 * BLOCK];
        let at = 100 * BLOCK;
        click[2 * at..2 * at + 2].fill(4_000_000);
        let out = blocks(&mut rig, &click);
        let rest = out[2 * at];
        let first = (at..out.len() / 2).find(|i| (out[2 * i] - rest).abs() > 2000);
        assert_eq!(first, Some(at + through));
        assert_eq!(rig.m.soc.periph.line_missing, missing);
        let mut said = Vec::new();
        rig.said(&mut said);
        assert!(!said.is_empty());
    }

    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn it_keeps_a_preset_from_one_session_to_the_next() {
        let firmware = firmware();
        let mut rig = Rig::start(&firmware, None, Arc::default()).unwrap();
        assert!(!rig.command("PLIST").unwrap().contains("Prueba"));
        assert!(rig.command("PSAVE 0 Prueba").unwrap().contains("ok"));
        assert!(rig.owes());
        let state = rig.state().to_vec();
        let mut rig = Rig::start(&firmware, Some(&state), Arc::default()).unwrap();
        assert!(rig.command("PLIST").unwrap().contains("'Prueba'"));
        assert!(!rig.owes());
    }

    /// At once or not, one that is stepped on through its port is heard by its program.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn its_footswitches_are_stepped_on_from_the_computer() {
        let mut rig = Rig::start(&firmware(), None, Arc::default()).unwrap();
        rig.command("AUDIO A2L").unwrap();
        rig.play(&[0; 96_000]).unwrap();
        for foot in 0..FEET.len() {
            rig.hear(Say::Foot(foot, true));
            rig.hear(Say::Foot(foot, false));
            rig.play(&[0; 48_000]).unwrap();
            let said = rig.command("EVT 50").unwrap();
            assert!(said.contains(&format!(" fsw {foot} ")), "{said}");
        }
        assert_eq!(rig.command("EVT 50").unwrap().matches(" fsw ").count(), FEET.len());
    }

    /// What a project gets (`Link::answer`, the pedal early) is what the pedal gives, sample by sample and no
    /// later: in blocks of any size, through orders, another preset and a change of its own delay.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn a_project_gets_what_the_pedal_gives_and_no_later() {
        use crate::{live, meter};
        use std::time::Duration;
        const FULL: f32 = 8_388_608.;
        fn on(early: bool) -> Rig {
            let mut rig = Rig::power_on(&firmware(), None, Arc::default()).unwrap();
            rig.command("AUDIO A2L").unwrap();
            rig.command("PSAVE 0 Prueba").unwrap();
            rig.early = early;
            rig.go_live(None).unwrap();
            rig.hear(Say::Open(true));
            rig
        }
        /// What it is told while it plays, at the same block with and without.
        fn told(rig: &mut Rig, block: usize) {
            let order = match block {
                2_000 => "AUDIO THRU\n",
                3_000 => "AUDIO A2L\n",
                5_000 => "PLOAD 0\n",
                _ => return,
            };
            rig.hear(Say::Bytes(order.into()));
        }
        struct Early(Rig, usize);
        impl live::Pedal for Early {
            fn block(&mut self, input: &[i32], out: &mut Vec<i32>) {
                told(&mut self.0, self.1);
                self.1 += 1;
                self.0.block(input, out).unwrap();
            }
        }

        // 24 s, with silences: at the last one, past 17 of them sounding, it shortens its delay by 64
        let mut input = tone(24_000, 0.25);
        let silent = |(s, _): &(usize, &mut [i32])| s % 10 >= 8 || *s == 22;
        input.chunks_mut(96_000).enumerate().filter(silent).for_each(|(_, second)| second.fill(0));
        let (mut rig, mut pedal) = (on(false), Vec::new());
        for (k, block) in input.chunks_exact(2 * BLOCK).enumerate() {
            told(&mut rig, k);
            let mut out = Vec::new();
            rig.block(block, &mut out).unwrap();
            out.resize(2 * BLOCK, 0);
            pedal.append(&mut out);
        }

        static LINK: live::Link = live::Link::new();
        LINK.set_volume(0.);
        let mut early = Early(on(true), 0);
        let engine = std::thread::spawn(move || LINK.play(&mut early));
        LINK.open_waiting(0);
        let (mut got, mut sizes) = (Vec::new(), [1, 64, 7, 256, 255, 100, 3, 128].into_iter().cycle());
        while got.len() < pedal.len() {
            let n = sizes.next().unwrap().min((pedal.len() - got.len()) / 2);
            let guitar = input[got.len()..][..2 * n].chunks_exact(2);
            let page: Vec<u8> = guitar.flat_map(|f| (f[0] as f32 / FULL).to_le_bytes()).collect();
            let (mut l, mut r) = (vec![0; 4 * n], vec![0; 4 * n]);
            LINK.answer(&page, [&mut l, &mut r], Duration::from_secs(10));
            for (l, r) in l.chunks_exact(4).zip(r.chunks_exact(4)) {
                got.extend([l, r].map(|v| (meter::read(v, 132) * FULL) as i32));
            }
        }
        LINK.end();
        engine.join().unwrap();
        assert!(peak(&pedal) > -30.);
        // (the first block is the one that is queued for them)
        assert!(got[..2 * BLOCK].iter().all(|v| *v == 0));
        assert_eq!((2 * BLOCK..pedal.len()).find(|&i| got[i] != pedal[i]), None);
        assert_eq!(LINK.figures().gaps, 0);
    }

    /// Followed, where its console takes it is learned while it plays, and without a gap. Its editor, in sight,
    /// is left to ask by itself.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn where_it_is_is_learned_while_it_plays() {
        let mut rig = Rig::start(&firmware(), None, Arc::default()).unwrap();
        for order in ["AUDIO THRU", "PSAVE 1 DOS", "PSAVE 0 UNO", "SNAPSAVE 0", "SNAPSAVE 1", "SNAP 0"] {
            let said = rig.command(order).unwrap();
            assert!(!said.contains("ERR"), "{order}: {said}");
        }
        rig.go_live(None).unwrap();
        let port = Port::new();
        port.plug(true);
        port.follow(true);
        let missing = rig.m.soc.periph.line_missing;
        let input = tone(1000, 0.25);
        // one block of the sound and of its port, as the program plays it
        let play = |rig: &mut Rig, out: &mut Vec<i32>| {
            port.exchange(rig);
            rig.block(&input[..2 * BLOCK], out).unwrap();
        };
        let goes = |rig: &mut Rig, order: &str, at: At| {
            let mut out = Vec::new();
            if !order.is_empty() {
                let user = port.open().unwrap();
                assert!(port.send(user, None, format!("{order}\n").as_bytes()));
                (0..100).for_each(|_| play(rig, &mut out));
                port.close(user);
            }
            let blocks = (0..3000).find(|_| {
                play(rig, &mut out);
                port.at() == Some(at)
            });
            assert!(blocks.is_some(), "{order}: {:?}", port.at());
        };
        goes(&mut rig, "", [0, 0]);
        goes(&mut rig, "PLOAD 1", [1, -1]);
        goes(&mut rig, "PLOAD 0", [0, 0]);
        goes(&mut rig, "SNAP 1", [0, 1]);
        // taken there by the program (`Port::go`): another preset and, right after it, a scene of its own; then
        // one with no scenes, and one with nothing in it, that leaves it where it was
        let all = [([1, -1], [1, -1]), ([0, 1], [0, 1]), ([-1, 0], [0, 0]), ([1, 1], [1, -1]), ([0, -1], [0, 0])];
        for (to, at) in all.into_iter().chain([([9, -1], [0, 0]), ([0, 1], [0, 1])]) {
            port.go(to);
            let mut out = Vec::new();
            let blocks = (0..3000).find(|_| {
                play(&mut rig, &mut out);
                !port.going()
            });
            assert_eq!((blocks.is_some(), port.at()), (true, Some(at)), "{to:?}");
        }
        // one that has the levels pushed to it asks when it wants: nobody asks for it
        let user = port.open().unwrap();
        assert!(port.send(user, None, b"LVLSUB 200\n"));
        let (mut out, mut said) = (Vec::new(), Vec::new());
        for _ in 0..6000 {
            play(&mut rig, &mut out);
            said.append(&mut port.receive(user, Duration::ZERO).unwrap());
        }
        let said = String::from_utf8_lossy(&said);
        assert!(said.contains("\n@L ") && said.lines().all(|l| port::place(l.as_bytes()).is_none()), "{said}");
        port.close(user);
        goes(&mut rig, "PLOAD 1", [1, -1]);
        assert_eq!(rig.m.soc.periph.line_missing, missing);
        // and the sound is as straight as it was (silence first, for what was on its way)
        let silence = [0; 200 * 2 * BLOCK];
        let mut out = Vec::new();
        for block in silence.chunks_exact(2 * BLOCK).chain(input.chunks_exact(2 * BLOCK)) {
            port.exchange(&mut rig);
            rig.block(block, &mut out).unwrap();
        }
        let (_, gain, error) = straight(&input, &out[silence.len()..]).unwrap();
        assert!(gain == 0.625 && error < 1e-9, "{gain} {error}");
        rig.m.soc.usb.serial_set(true);
        let stat = rig.command("STAT").unwrap();
        assert!(stat.contains("und=0"), "{stat}");
    }

    /// Compiled or not, on this processor or on another: the same samples.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn it_sounds_the_same_interpreted() {
        let sound = |jit: bool| {
            let mut firmware = firmware();
            firmware.jit = jit;
            let mut rig = Rig::start(&firmware, None, Arc::default()).unwrap();
            rig.command("AUDIO A2L").unwrap();
            rig.play(&tone(150, 0.25)).unwrap()
        };
        let (fast, slow) = std::thread::scope(|s| {
            let slow = s.spawn(|| sound(false));
            (sound(true), slow.join().unwrap())
        });
        assert!(peak(&fast) > -30. && fast == slow);
    }
}
