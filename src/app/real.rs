// The real pedal, when it is the card that is played through, or when the program is inside a DAW and there is one.
// It is an interface then, and a board of footswitches: its own sound is put away, and each footswitch steps on the
// same one of the pedals here. (One with its maker's program is an interface too, but its footswitches stay its own.)
// How it has to be told to be as it was is written down (`NOTE`) before anything changes in it, so that a
// time that is cut short leaves nothing changed for good either. Nothing is saved in the pedal.
use super::{asio, key, lock, plain, App};
use crate::{
    live::LINK,
    port::{self, Port},
};
use std::{
    fs::File,
    io::{Read, Seek, Write},
    sync::{
        atomic::{
            AtomicBool,
            Ordering::{Acquire, Relaxed},
        },
        Condvar, Mutex, PoisonError,
    },
    time::{Duration, Instant, SystemTime},
};

/// What its footswitches send while it is a board: these controllers, one each, 127 stepped on and 0 let go.
const FEET: std::ops::RangeInclusive<u8> = 102..=105;
/// It may have been plugged in just now, or the system be starting: it has this long to answer for the first time.
const WAKES: Duration = Duration::from_secs(5);
/// It isn't there if it is silent for this long, and it has said it all after so much silence.
const SILENT: Duration = Duration::from_millis(1500);
const SAID: Duration = Duration::from_millis(120);
/// More than anything it says in one message.
const LONG: usize = 1 << 10;
/// After each thing that one with its maker's program is told: many in a row without a rest hang it.
const REST: Duration = Duration::from_millis(50);
/// The guitar comes so much lower from a pedal that can't be silent, in dB, and is made as much higher here: what
/// is heard of it by itself stays as far below. (With more, the noise of the 16 bits of a Cube would be heard.)
const LOWER: i32 = 18;
/// Who two of them say that they are with their maker's program, and what tells how the second is.
const CUBE: &str = "is SINCO-CubeBaby";
const TANK: &str = "is TANK-G";
const STATE: &str = "read 4 20000000 4";
/// What the app has in its folder for each pedal, by the name of its card. Whoever has it locked has the pedal, the app
/// or one of its plugins; and what it says is what the pedal has to be told to be as it was.
const NOTE: &str = "pedalera";
/// Inside a DAW, between two looks at whether there is a pedal; and how many times it is told, each time that it comes:
/// it may be slow to wake up.
const LOOK: Duration = Duration::from_secs(1);
const TRIES: usize = 3;
/// Why it isn't taken: somebody else of JS UltraRig has it, and sees to it.
pub const ELSEWHERE: &str = "La pedalera ya hace de interfaz en otra ventana de JS UltraRig (la app, o una pista de tu \
                             DAW), y sus botones son los de esa.";

/// What the pedal is like as an interface.
#[derive(Debug, Clone, Default)]
pub struct Is {
    /// Frames that it takes by itself from its input to its outputs, by the computer.
    pub delay: usize,
    /// How much lower the guitar comes from it, in dB.
    pub gain: i32,
    /// It has said that only what comes from the computer is heard of it.
    pub silent: bool,
    /// What there is to know of it.
    pub text: String,
}

// ---- Its cable

/// What has come by its MIDI.
struct Heard {
    /// The long message that isn't whole yet, and what the whole ones said.
    long: Option<Vec<u8>>,
    said: String,
    /// Whose footswitches its own are, and whether it says that they are let go.
    ports: Vec<&'static Port>,
    lets_go: bool,
}
static HEARD: Mutex<Heard> = Mutex::new(Heard { long: None, said: String::new(), ports: Vec::new(), lets_go: true });
static NEWS: Condvar = Condvar::new();

/// The cable, for as long as the pedal is an interface.
static CABLE: Mutex<Option<Cable>> = Mutex::new(None);

#[cfg(all(any(windows, target_os = "macos"), not(simulated), not(test)))]
extern "C" {
    fn cable_open() -> i32;
    fn cable_send(bytes: *const u8, n: usize) -> i32;
    fn cable_read(to: *mut u8, cap: usize) -> i32;
    fn cable_close();
}
/// (No other system has one. In the tests it is made up, and no real one is ever touched.)
#[cfg(not(all(any(windows, target_os = "macos"), not(simulated), not(test))))]
mod none {
    pub unsafe fn cable_open() -> i32 {
        #[cfg(test)]
        return super::tests::OPENS.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(test))]
        0
    }
    pub unsafe fn cable_send(_: *const u8, _: usize) -> i32 {
        0
    }
    pub unsafe fn cable_read(_: *mut u8, _: usize) -> i32 {
        -1
    }
    pub unsafe fn cable_close() {}
}
#[cfg(not(all(any(windows, target_os = "macos"), not(simulated), not(test))))]
use none::*;

#[no_mangle]
extern "C" fn cable_midi(bytes: *const u8, n: usize) {
    // SAFETY: the caller's bytes, which are `n`.
    lock(&HEARD).hear(unsafe { std::slice::from_raw_parts(bytes, n) });
}

impl Heard {
    fn hear(&mut self, bytes: &[u8]) {
        for &b in bytes {
            match (b, &mut self.long) {
                (0xf0, _) => self.long = Some(Vec::new()),
                (0xf7, Some(long)) => {
                    self.said += &unpacked(long).unwrap_or_default();
                    self.long = None;
                    NEWS.notify_all();
                }
                (0xf8.., _) => {} // (these may come in the middle of anything)
                (0x80.., _) => self.long = None,
                (_, Some(long)) if long.len() < LONG => long.push(b),
                _ => {}
            }
        }
        port::messages(bytes, |m| {
            if let [0xb0..=0xbf, which, value] = *m {
                if FEET.contains(&which) {
                    let foot = |down| self.ports.iter().for_each(|p| p.foot((which - FEET.start()) as usize, down));
                    foot(value > 0);
                    if value > 0 && !self.lets_go {
                        foot(false);
                    }
                }
            }
        });
    }
}

/// A line in a long MIDI message, whose bytes have seven bits, the lowest first. A Cube's console takes it as it
/// is. With their maker's program they have none, and three lines are what its own editor asks them, with every
/// number in hexadecimal: `is`, who it is; `read`, a memory, a place in it and how many bytes; and `write`, the
/// same and one byte. None: it isn't to be sent.
fn packed(line: &str) -> Option<Vec<u8>> {
    let words: Vec<&str> = line.split(' ').collect();
    let number = |word: &str| u32::from_str_radix(word, 16).ok();
    let (what, says) = match words[..] {
        ["is", ..] => (0x11, Vec::new()),
        ["read", memory, at, n] => {
            (0x23, [&[number(memory)? as u8], &number(at)?.to_le_bytes()[..], &number(n)?.to_le_bytes()[..3]].concat())
        }
        ["write", memory, at, value] => {
            let (memory, at) = (number(memory)?, number(at)?);
            // (only what it forgets, or is given back: elsewhere it keeps its presets and its program)
            let harmless = match memory {
                0 => at == 0x3000,
                4 => at == 0xd000_0000 || (0xe000_0000..0xe000_0024).contains(&(at & !0x100_0000)),
                5 => (0x8000_0000..0x8000_0030).contains(&at),
                _ => false,
            };
            let value = harmless.then(|| number(value))??;
            (0x22, [&[memory as u8], &at.to_le_bytes()[..], &[1, 0, 0, value as u8]].concat())
        }
        _ => (0x55, line.into()),
    };
    let sum = says.iter().fold(0, |a: u8, b| a.wrapping_add(*b));
    let [low, high, ..] = says.len().to_le_bytes();
    let clear = [&[0, 0x59, what, low, high, 0], &says[..], &[!sum]].concat();
    let bit = |i: usize| clear.get(i / 8).map_or(0, |b| b >> (i % 8) & 1);
    let seven = |k: usize| (0..7).map(|i| bit(7 * k + i) << i).sum();
    let all = (0..(8 * clear.len()).div_ceil(7)).map(seven);
    Some([0xf0].into_iter().chain(all).chain([0xf7]).collect())
}

/// What such a message says, if it is one. The answers to those three are a line each too.
fn unpacked(long: &[u8]) -> Option<String> {
    let bit = |i: usize| long[i / 7] >> (i % 7) & 1;
    let clear: Vec<u8> = (0..long.len() * 7 / 8).map(|k| (0..8).map(|i| bit(8 * k + i) << i).sum()).collect();
    let [0, 0x59, what, low, high, 0, rest @ ..] = &clear[..] else { return None };
    let (said, sum) = rest.split_at_checked(usize::from(u16::from_le_bytes([*low, *high])))?;
    if sum.first() != Some(&!said.iter().fold(0, |a: u8, b| a.wrapping_add(*b))) {
        return None;
    }
    Some(match (*what, said) {
        (0x55, _) => String::from_utf8_lossy(said).into(),
        (0x11, _) => {
            let name: Vec<u8> = said.iter().copied().take_while(u8::is_ascii_graphic).collect();
            format!("is {}\n", String::from_utf8_lossy(&name))
        }
        (0x23, [memory, a, b, c, d, n, o, p, bytes @ ..]) => {
            let [at, n] = [[*a, *b, *c, *d], [*n, *o, *p, 0]].map(u32::from_le_bytes);
            let bytes: String = bytes.iter().map(|b| format!(" {b:02x}")).collect();
            format!("read {memory:x} {at:x} {n:x}{bytes}\n")
        }
        (0, [0]) => "write ok\n".into(),
        (0, _) => "ERR\n".into(),
        _ => return None,
    })
}

struct Cable {
    serial: bool,
    /// What it answered first: `PONG` and its version, or `is` and its name, if it has its maker's program.
    is: String,
    note: File,
    /// Its own sound is put away whole; and its footswitches are for the pedals here.
    quiet: bool,
    feet: bool,
}

enum No {
    /// It has no console: it isn't one of UltraRig's.
    Console,
    /// Another program has it.
    Busy,
}

impl Cable {
    /// Up to its first answer. `over`: it isn't waited for.
    fn open(note: File, over: &AtomicBool) -> Result<Self, No> {
        let began = Instant::now();
        let mut cable = Self { serial: false, is: String::new(), note, quiet: false, feet: false };
        loop {
            // SAFETY, here and below: only who has `CABLE` uses it.
            let is = unsafe { cable_open() };
            cable.serial = is & 1 != 0;
            // (its footswitches come by MIDI, whatever its console goes by)
            let whole = is & 2 != 0 && (cable.serial || is & 4 != 0) && is & 8 == 0;
            if whole {
                // (a Cube with UltraRig says who it was too: what counts is whether it has a console)
                let made = if cable.serial { Vec::new() } else { cable.ask("is") };
                let made = made.into_iter().filter(|l| l.starts_with(CUBE) || l.starts_with(TANK));
                let pong = cable.ask("PING").into_iter().filter(|l| l.starts_with("PONG"));
                if let Some(is) = pong.chain(made).next() {
                    cable.is = is;
                    return Ok(cable);
                }
            }
            unsafe { cable_close() }
            if began.elapsed() > WAKES || over.load(Relaxed) {
                return Err(if is & 8 != 0 { No::Busy } else { No::Console });
            }
            // (who has it doesn't let it go at once, and each look costs)
            rest(if is & 8 != 0 { LOOK } else { SAID });
        }
    }

    /// Its answer to a line. Nothing: it isn't there any more.
    fn ask(&self, line: &str) -> Vec<String> {
        #[cfg(test)]
        if let Some(pedal) = lock(&tests::PEDAL).as_mut() {
            return pedal(line);
        }
        lock(&HEARD).said.clear();
        let bytes = if self.serial { Some(format!("{line}\n").into_bytes()) } else { packed(line) };
        let Some(bytes) = bytes else { return vec!["ERR".into()] };
        if unsafe { cable_send(bytes.as_ptr(), bytes.len()) } == 0 {
            return Vec::new();
        }
        let (mut said, mut since) = (String::new(), Instant::now());
        while since.elapsed() < if said.is_empty() { SILENT } else { SAID } {
            let mut page = [0; LONG];
            let new = if self.serial {
                match unsafe { cable_read(page.as_mut_ptr(), page.len()) } {
                    n @ 0.. => String::from_utf8_lossy(&page[..n as usize]).into(),
                    _ => break,
                }
            } else {
                let h = NEWS.wait_timeout_while(lock(&HEARD), Duration::from_millis(20), |h| h.said.is_empty());
                std::mem::take(&mut h.unwrap_or_else(PoisonError::into_inner).0.said)
            };
            if new.is_empty() {
                continue;
            }
            said += &new;
            since = Instant::now();
            let whole = said.rfind('\n').map_or("", |i| &said[..i]);
            if whole.lines().any(|l| l.starts_with(last(line)) || l.starts_with("ERR")) {
                break;
            }
        }
        if line.starts_with("write") {
            std::thread::sleep(REST);
        }
        said.lines().map(|l| l.trim_end().into()).collect()
    }

    /// What it has to be told to be as it was.
    fn back(&self) -> Vec<String> {
        let (mut note, mut text) = (&self.note, String::new());
        let _ = note.rewind().and_then(|()| note.read_to_string(&mut text));
        text.lines().map(Into::into).collect()
    }
    fn set_back(&self, back: &[String]) -> std::io::Result<()> {
        let mut note = &self.note;
        note.set_len(0)?;
        note.rewind()?;
        note.write_all(back.join("\n").as_bytes())?;
        note.sync_data()
    }

    /// It is as it was. (One that has another program now is told nothing.) False: it couldn't be told it all.
    fn give_back(&self) -> bool {
        let back = self.back();
        let its = |l: &String| if l.starts_with("is ") { *l == self.is } else { self.is.starts_with("PONG") };
        !back.first().is_some_and(its)
            || back.iter().all(|line| !self.ask(line).is_empty()) && self.set_back(&[]).is_ok()
    }

    /// It says that only what comes from the computer is heard of it: nothing else makes it sure.
    fn silent(&self) -> bool {
        self.quiet && self.ask("TUNER").iter().any(|l| l.starts_with("TUNER 1"))
    }

    /// It plays by itself again: one whose footswitches are its own does when it is stepped on. (A Cube with its maker's
    /// program doesn't say. And where they are for the pedals here, only its editor can: that stays so.) None: it doesn't
    /// answer any more.
    fn sounds(&self) -> Option<bool> {
        let what = match &self.is {
            is if is.starts_with(CUBE) => return Some(false),
            is if is.starts_with(TANK) => STATE,
            _ if self.quiet => "TUNER",
            _ if self.feet => "PING",
            _ => "FXS",
        };
        let said = self.ask(what);
        (!said.is_empty()).then(|| match what {
            STATE => plays(&read(|_| said.clone(), STATE)).is_some(),
            "FXS" => !on(|line| if line == what { said.clone() } else { self.ask(line) }).is_empty(),
            _ => said.iter().any(|l| l.starts_with("TUNER 0")),
        })
    }
}

impl Drop for Cable {
    fn drop(&mut self) {
        unsafe { cable_close() }
    }
}

/// How the last line begins of what it answers to one.
fn last(line: &str) -> &str {
    match line.split(' ').next().unwrap_or(line) {
        "PING" => "PONG",
        "USBA" => "XSRC usbout",
        "FSA" => "FSA end",
        "FSC" => "FSC end",
        "FXS" => "FXS peak",
        "read" => line,
        what => what,
    }
}

// ---- What it is told

/// What makes an interface of it, and what leaves it as it was.
#[derive(Debug, Default)]
struct Plan {
    does: Vec<String>,
    back: Vec<String>,
    /// Where the guitar comes in, as it is; and the frames that the pedal takes by itself.
    input: usize,
    delay: usize,
    /// Its own sound can be put away whole. Or else, how much lower it is, in dB.
    quiet: bool,
    gain: i32,
    lets_go: bool,
}

/// The number that follows `name` in a line.
fn number<T: std::str::FromStr>(line: &str, name: &str) -> Option<T> {
    line.split(' ').find_map(|w| w.strip_prefix(name)?.parse().ok())
}

/// The blocks of its chain that are on, by what turns each of them on or off.
fn on(ask: impl Fn(&str) -> Vec<String>) -> Vec<String> {
    let blocks = ask("FXS").into_iter().filter(|l| l.contains(" on=1"));
    let blocks = blocks.filter_map(|l| Some(format!("FXE {}", number::<u8>(&l, "id=")?)));
    blocks.chain(ask("AMP").into_iter().filter(|l| l == "AMP 1").map(|_| "AMP".into())).collect()
}

/// `old`: what it was to be told after another time, which was cut short. The pedal may be as it was left then, whole
/// or half, or it may have been off and on again since: in each thing, what counts is how it is now.
fn plan(ask: impl Fn(&str) -> Vec<String>, old: &[String]) -> Plan {
    // (it had its maker's program then)
    let old = if old.first().is_some_and(|l| l.starts_with("is ")) { &[] } else { old };
    // the lines of its answer that are an order too: with nothing but numbers after the word
    let orders = |what: &str| {
        let is = |l: &String| l.split_once(' ').is_some_and(|(w, n)| w == what && n.split(' ').all(|n| n.parse::<u32>().is_ok()));
        ask(what).into_iter().filter(is).collect::<Vec<_>>()
    };
    let part = |l: &str, i: usize| l.split(' ').nth(i).and_then(|w| w.parse::<u8>().ok()).unwrap_or(0);
    let mut p = Plan { lets_go: ask("CAPS").iter().any(|l| l.contains(" ccmom=1")), ..Default::default() };

    // What a footswitch does, which its first `n` words name, and what it is to do. If it does that already, it was told
    // another time, and how it was then is what counts.
    let mut foot = |is: String, n: usize, to: String, last: &str| {
        let name: String = is.split_inclusive(' ').take(n).collect();
        let was = old.iter().find(|l| is.starts_with(&to) && l.starts_with(&name)).cloned();
        p.back.push(was.unwrap_or(is));
        p.does.push(to + last);
    };
    let last = if p.lets_go { "255" } else { "127" };
    for l in orders("FSA") {
        match (part(&l, 1), part(&l, 2)) {
            (f, 0) => foot(l, 3, format!("FSA {f} 0 11 {} ", FEET.start() + f), last),
            (f, how) => foot(l, 3, format!("FSA {f} {how} 0 0 "), "255"),
        }
    }
    for l in orders("FSC") {
        let i = part(&l, 1);
        foot(l, 2, format!("FSC {i} 0 0 "), "255");
    }
    for l in ask("FSMODE").into_iter().filter(|l| l.contains(" layout=")) {
        foot(l, 1, "FSMODE layout=custom".into(), "");
    }
    if ask("MIDI").iter().any(|l| l.contains(" usb=0")) {
        p.does.push("MIDI set usb=1".into());
        p.back.push("MIDI set usb=0".into());
    }

    let usb = ask("USBA").join(" ");
    p.delay = number(&usb, "rt=").unwrap_or(0);
    let dry = number::<usize>(&usb, "dry=").filter(|_| number(&usb, "ch=") != Some(1));
    let tuner = ask("TUNER").into_iter().find(|l| l.starts_with("TUNER"));
    if let (Some(dry), Some(tuner)) = (dry, tuner) {
        // the guitar as it is has a channel of its own: the second, or the third of three
        (p.input, p.quiet) = (dry.max(1), true);
        let (mute, tone) = (number(&tuner, "mute=").unwrap_or(1), number(&tuner, "ref=").unwrap_or(440));
        // (while it tunes, only what comes from the computer goes out)
        p.does.push(format!("TUNER 1 1 {tone}"));
        if !tuner.starts_with("TUNER 1") {
            p.back.push(format!("TUNER 0 {mute} {tone}"));
        }
    } else {
        // it hasn't: every block of its chain is put away, and what is left is the guitar as it is
        let on = on(&ask);
        p.does.extend(on.iter().map(|b| format!("{b} 0")));
        let on: Vec<String> = on.iter().map(|b| format!("{b} 1")).collect();
        // (if they are all noted, the others may have been put away then)
        if !on.iter().all(|b| old.contains(b)) {
            p.back.extend(on);
        }
        // and that, much lower, if it can: its outputs and what the computer hears of it go down alike
        let gain = |l: String| Some([number::<i32>(&l, "in=")?, number(&l, "out=")?]);
        if let Some(now) = ask("GAIN").into_iter().find_map(gain) {
            p.gain = LOWER;
            if now != [-LOWER, 0] {
                p.does.push(format!("GAIN {} 0", -LOWER));
                p.back.push(format!("GAIN {} {}", now[0], now[1]));
            }
        }
    }
    // what the computer plays mustn't come back to it, and the guitar as it is has to come (both it remembers by itself)
    let (returns, no_dry) = (number(&usb, "loop=") == Some(1), p.quiet && dry == Some(0));
    for (is, to, from) in [(returns, "USBA loop 0", "USBA loop 1"), (no_dry, "USBA dry 1", "USBA dry 0")] {
        p.does.extend(is.then(|| to.into()));
        p.back.extend((is || old.iter().any(|l| l == from)).then(|| from.into()));
    }
    // whatever else was noted counts still: it is as it was left then, or it says nothing of it now
    let of = |l: &str| match l.split(' ').next() {
        Some("AMP") => "FXE".to_string(), // (one more block)
        word => word.unwrap_or("").into(),
    };
    let known: Vec<String> = p.back.iter().map(|l| of(l)).collect();
    p.back.extend(old.iter().filter(|l| !known.contains(&of(l))).cloned());
    p
}

/// The bytes that one with its maker's program answers to a `read`.
fn read(ask: impl Fn(&str) -> Vec<String>, what: &str) -> Vec<u8> {
    let said = ask(what).into_iter().find_map(|l| Some(l.strip_prefix(what)?.to_string())).unwrap_or_default();
    said.split_whitespace().filter_map(|b| u8::from_str_radix(b, 16).ok()).collect()
}

/// Which of its presets such a Tank plays, by its `STATE`: the bank in sight, the preset's, which of its four it is
/// (none: the guitar goes through it as it is), and what it is at (2: it tunes).
fn plays(state: &[u8]) -> Option<u32> {
    let [_, bank @ 0..9, one @ 0..4, 0..2] = *state else { return None };
    Some(4 * u32::from(bank) + u32::from(one))
}
/// It lets the guitar through as it is, or it plays that preset.
fn through(preset: u32) -> String {
    format!("write 4 {:x} 1", 0xe100_0000 + preset)
}
fn playing(preset: u32) -> String {
    format!("write 4 {:x} 1", 0xe000_0000 + preset)
}

/// The same as `plan` for one with its maker's program, which says that it `is` that: this goes before what it has
/// to be told, which is for no other.
fn factory(ask: impl Fn(&str) -> Vec<String>, is: &str, old: &[String]) -> Plan {
    let old = if old.first().is_some_and(|l| l == is) { &old[1..] } else { &[] };
    let was = |what: &str| old.iter().filter(|l| l.starts_with(what)).cloned().collect::<Vec<_>>();
    let cube = is.starts_with(CUBE);
    let mut p = Plan { back: vec![is.into()], ..Default::default() };

    // what the computer plays mustn't come back to it
    let returns = if cube { "0 3000" } else { "4 d0000000" };
    if read(&ask, &format!("read {returns} 1")).first().is_some_and(|v| *v > 0) {
        p.does.push(format!("write {returns} 0"));
        p.back.push(format!("write {returns} 1"));
    } else {
        p.back.extend(was(&format!("write {returns}")));
    }
    if cube {
        // Whether each of the three sections of each of its three presets is on: it is told to the copy that it
        // plays, which it forgets by itself, and known by the one that it keeps, which some say nothing else of.
        let on = |(i, v): &(usize, u8)| (10..13).contains(&(i % 16)) && *v > 0;
        let kept = read(&ask, "read 5 0 30");
        for (i, v) in kept.iter().copied().enumerate().filter(on) {
            p.does.push(format!("write 5 {:x} 0", 0x8000_0000 + i));
            p.back.push(format!("write 5 {:x} {v:x}", 0x8000_0000 + i));
        }
        if kept.is_empty() {
            p.back.extend(was("write 5 8"));
        }
    } else if let Some(preset) = plays(&read(&ask, STATE)) {
        p.does.push(through(preset));
        p.back.push(playing(preset));
    } else {
        p.back.extend(was("write 4 e0"));
    }
    p
}

impl App {
    /// Inside a DAW, which has the card, any pedal that is plugged in is an interface for as long as the plugin is there.
    pub(super) fn follow(&self) {
        let (mut there, mut tries) = (false, TRIES);
        while !self.over.load(Relaxed) {
            let is = asio::pedal().is_some();
            if there && !is {
                self.give_back(); // (that will be when it is plugged in again)
            }
            there = is;
            if !is || at_work() {
                tries = TRIES;
            } else if tries > 0 {
                match self.take_pedal() {
                    Ok(_) => tries -= 1,
                    // (whoever has it may let it go)
                    Err(text) if self.lock().real.text != text => {
                        self.note(&text);
                        self.set_real(Is { text, ..Is::default() });
                    }
                    Err(_) => {}
                }
            }
            self.tend_units(); // (and the multi-effects that were marked in the app)
            let began = SystemTime::now();
            rest(LOOK);
            // (the computer slept, and the pedal may have been off meanwhile: then it sounds again)
            if began.elapsed().is_ok_and(|t| t > 5 * LOOK) {
                *lock(&CABLE) = None;
                tries = TRIES;
                lock(&self.units).clear(); // (they are told again)
            }
        }
    }

    /// The pedal is for this program, and for no other of the app's.
    fn claim(&self) -> Result<File, String> {
        let card = asio::pedal().map(|c| key(&c)).unwrap_or_default();
        let path = self.store.apps(&format!("{NOTE} {card}.txt"));
        let file = File::options().read(true).write(true).create(true).truncate(false).open(path);
        let file = file.map_err(|e| format!("No se pudo anotar cómo estaba la pedalera: {e}"))?;
        file.try_lock().map_err(|_| ELSEWHERE)?;
        Ok(file)
    }

    /// The pedal is made an interface. Gives the input where its guitar is.
    pub(super) fn take_pedal(&self) -> Result<usize, String> {
        self.its_midi();
        let mut place = lock(&CABLE);
        *place = None;
        let cable = Cable::open(self.claim()?, &self.over);
        // (what gives it back at the end may have been here already)
        if self.over.load(Acquire) {
            return Err(String::new());
        }
        let mut cable = match cable {
            Ok(cable) => cable,
            Err(No::Busy) => {
                return Err("Otro programa está usando la pedalera. Ciérralo (el editor de UltraRig, si está abierto), o \
                            quita su MIDI de las preferencias de tu DAW, y vuelve a intentarlo."
                    .into())
            }
            Err(No::Console) => {
                self.set_real(Is {
                    text: "La pedalera no contesta, y no se puede callar desde aquí: quítale tú los efectos. Sus botones \
                           siguen siendo los suyos."
                        .into(),
                    ..Is::default()
                });
                return Ok(0);
            }
        };
        let (p, feet) = self.put_away(&cable, cable.back())?;
        (cable.quiet, cable.feet) = (p.quiet, feet);
        self.log(&format!("{} {p:?}", cable.is));
        let daw = self.in_daw();
        let [here, before] = match daw {
            true => ["este plugin", "quita el plugin o cierra el DAW"],
            false => ["la app", "elige otra tarjeta o cierra la app"],
        };
        let mut text = if cable.is.starts_with("is ") {
            "La pedalera hace de interfaz con su programa de fábrica: sus efectos están en pausa, y sus botones siguen \
             siendo los suyos."
                .into()
        } else if feet {
            format!("La pedalera hace de interfaz: su sonido está en pausa y sus botones son los de {here}.")
        } else {
            "La pedalera hace de interfaz: su sonido está en pausa, y sus botones siguen siendo los suyos. Para usarlos \
             aquí, actualiza su UltraRig."
                .into()
        };
        if cable.is.starts_with(CUBE) {
            text += " Si aún se oye alguno, apaga las tres luces de sus botones.";
        }
        text += &format!(" Antes de desconectarla, {before}: así vuelve a quedar como estaba.");
        if daw && p.input > 0 {
            text += &format!(" En el DAW, elige para tu guitarra la entrada {} de la pedalera.", p.input + 1);
        }
        if p.gain > 0 {
            text += &format!(" Por debajo queda tu guitarra limpia, {} dB más baja.", p.gain);
        } else if !p.quiet {
            text += match daw {
                true => " Si tu guitarra entra por ella, por debajo se oye limpia",
                false => " Por debajo se oye tu guitarra limpia",
            };
            text += ", porque esta pedalera no puede callarla: para que se note menos, prueba a bajar su volumen y a \
                     subir «Entrada» lo mismo.";
        }
        {
            let mut h = lock(&HEARD);
            h.ports.clone_from(&self.ports);
            h.lets_go = p.lets_go;
        }
        self.set_real(Is { delay: p.delay, gain: p.gain, silent: cable.silent(), text });
        *place = Some(cable);
        Ok(p.input)
    }

    /// What it plays is put away, and how it was is noted first. Also, whether its footswitches are for the pedals here.
    fn put_away(&self, cable: &Cable, mut old: Vec<String>) -> Result<(Plan, bool), String> {
        let gone = || "La pedalera ha dejado de contestar. Desconéctala y vuelve a conectarla.".to_string();
        let (daw, made) = (self.in_daw(), cable.is.starts_with("is "));
        // (a DAW may take the guitar from another card, and it would be that much too loud: there, its gain is its own)
        let ask = |line: &str| if daw && line == "GAIN" { Vec::new() } else { cable.ask(line) };
        old.retain(|l| !(daw && l.starts_with("GAIN") && !cable.ask(l).is_empty()));
        let mut p = if made { factory(ask, &cable.is, &old) } else { plan(ask, &old) };
        // (if it went while it was asked, what was noted before is still what counts)
        if cable.ask(if made { "is" } else { "PING" }).is_empty() {
            return Err(gone());
        }
        cable.set_back(&p.back).map_err(|e| format!("No se pudo anotar cómo estaba la pedalera: {e}"))?;
        let mut feet = false;
        for line in &p.does {
            let said = cable.ask(line);
            if said.is_empty() {
                return Err(gone());
            }
            feet |= said.iter().any(|l| l.starts_with("FSA end ok"));
            // (one that didn't lower it would be that much too loud here)
            if line.starts_with("GAIN") && !said.iter().any(|l| number(l, "in=") == Some(-LOWER)) {
                p.gain = 0;
            }
        }
        Ok((p, feet))
    }

    /// If it plays by itself again, that is put away again.
    pub(super) fn hush(&self) {
        let Ok(mut place) = CABLE.try_lock() else { return };
        let Some(cable) = place.as_ref() else { return };
        let silent = self.hushed(cable);
        // (it went and came back between two looks: `follow` takes it again)
        if silent.is_none() && self.in_daw() {
            *place = None;
        }
        let mut s = self.lock();
        if s.real.silent != (silent == Some(true)) {
            s.real.silent = !s.real.silent;
            self.tell(&mut s);
        }
    }

    /// What plays by itself again is put away again. Whether it says that it is silent then; None: it says nothing.
    fn hushed(&self, cable: &Cable) -> Option<bool> {
        Some(match cable.sounds()? {
            true => {
                // (it may be another preset, with other blocks)
                let old = cable.back().into_iter().filter(|l| !l.starts_with("FXE") && !l.starts_with("AMP"));
                self.put_away(cable, old.collect()).is_ok() && cable.silent()
            }
            false => cable.silent(),
        })
    }

    fn set_real(&self, is: Is) {
        let mut s = self.lock();
        LINK.set_gain((s.settings.gain + is.gain) as f32);
        s.real = is;
        self.tell(&mut s);
    }

    /// The pedal is as it was before. If it can't be now, it will be when it is there.
    pub(super) fn give_back(&self) {
        let mut place = lock(&CABLE);
        lock(&HEARD).ports.clear();
        self.set_real(Is::default());
        let there = asio::pedal().is_some();
        let open = || {
            let note = there.then(|| self.claim().ok())??;
            (note.metadata().ok()?.len() > 0).then(|| Cable::open(note, &self.over).ok())?
        };
        let mut told = place.take().map(|c| c.give_back());
        // (or by another cable: that one is of before, if the pedal went and came back)
        if told != Some(true) {
            told = open().map(|c| c.give_back()).or(told);
        }
        if told == Some(false) {
            self.note(
                "La pedalera no ha podido volver a quedar como estaba. Lo hará cuando la conectes con JS UltraRig \
                 abierto.",
            );
        }
        if told.is_some() {
            self.its_midi();
        }
    }

    /// Its MIDI is a controller too, if it was chosen, but not while it is an interface (`App::midi_name`).
    fn its_midi(&self) {
        let s = self.lock();
        let is = is_its(&s.settings.midi, &s.pedal);
        drop(s);
        if is {
            crate::window::midi_changed();
        }
    }
}

/// A while doing nothing but hearing what is plugged in: a Mac says it to the thread that used its MIDI first, if it
/// listens.
fn rest(long: Duration) {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::c_void;
        #[link(name = "CoreFoundation", kind = "framework")]
        extern "C" {
            static kCFRunLoopDefaultMode: *const c_void;
            fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, once: u8) -> i32;
        }
        // SAFETY: the system's own mode. (1: there is nothing to listen to yet)
        if unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, long.as_secs_f64(), 0) } != 1 {
            return;
        }
    }
    std::thread::sleep(long);
}

/// Whether a MIDI port with that name is the pedal's whose card is `card`.
pub fn is_its(name: &str, card: &Option<String>) -> bool {
    name.to_lowercase().contains("ultrarig") || card.as_ref().is_some_and(|c| name.contains(plain(c)))
}
/// The pedal is an interface now.
pub fn at_work() -> bool {
    lock(&CABLE).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::Now;
    use std::{
        cell::RefCell,
        collections::BTreeMap,
        sync::{atomic::AtomicI32, Arc},
    };

    /// The made-up pedal at the end of the cable: what `cable_open` says of it, and its answers.
    pub static OPENS: AtomicI32 = AtomicI32::new(0);
    pub static PEDAL: Mutex<Option<Box<dyn FnMut(&str) -> Vec<String> + Send>>> = Mutex::new(None);

    #[test]
    fn a_line_goes_in_a_long_message_and_comes_out_of_one() {
        let bytes = |hex: &str| hex.split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect::<Vec<_>>();
        assert_eq!(packed("PING").unwrap(), bytes("f0 00 32 55 22 00 00 00 28 49 1c 1d 0a 0d f7"));
        let long = bytes(
            "f0 00 32 55 12 01 00 00 23 53 02 01 01 03 04 0c 10 31 62 00 09 03 46 0c 10 32 6a 54 21 09 f7",
        );
        assert_eq!(packed("FSA 0 0 11 102 255").unwrap(), long);
        // (in pieces, with a clock in the middle, and after one that was cut)
        let mut h = Heard { long: None, said: String::new(), ports: Vec::new(), lets_go: true };
        let pong = bytes("f0 00 32 55 f8 3a 00 00 00 28 4f 1c 1d 02 02 4f 42 14 f7");
        [&long[..9], &[0xb0, 1, 2], &pong[..7], &pong[7..]].iter().for_each(|piece| h.hear(piece));
        assert_eq!(h.said, "PONG x\n");
        h.hear(&[0xf0, 1, 2, 3, 0xf7]);
        assert_eq!(h.said, "PONG x\n");
        // (these, and their answers, are of pedals with their maker's program)
        for (line, hex) in [
            ("is", "f0 00 32 45 00 00 00 40 7f f7"),
            ("read 0 3000 1", "f0 00 32 0d 41 00 00 00 00 00 60 00 00 10 00 00 00 4e 01 f7"),
            ("read 5 0 30", "f0 00 32 0d 41 00 00 40 02 00 00 00 00 00 06 00 00 4a 01 f7"),
            (STATE, "f0 00 32 0d 41 00 00 00 02 00 00 00 00 42 00 00 00 57 01 f7"),
            ("write 5 80000005 64", "f0 00 32 09 49 00 00 40 02 05 00 00 00 18 00 00 00 64 20 00 f7"),
            ("write 4 d0000000 0", "f0 00 32 09 49 00 00 00 02 00 00 00 00 1d 00 00 00 00 54 00 f7"),
            (&through(0), "f0 00 32 09 49 00 00 00 02 00 00 00 08 1e 00 00 00 01 30 00 f7"),
            (&playing(0), "f0 00 32 09 49 00 00 00 02 00 00 00 00 1e 00 00 00 01 32 00 f7"),
        ] {
            assert_eq!(packed(line).unwrap(), bytes(hex), "{line}");
        }
        h.said.clear();
        for hex in [
            "f0 00 32 0d 49 00 00 00 00 00 60 00 00 10 00 00 00 01 1a 03 f7",
            "f0 00 32 01 08 00 00 00 00 7f 01 f7",
            "f0 00 32 01 08 00 00 40 00 7e 01 f7",
        ] {
            h.hear(&bytes(hex));
        }
        assert_eq!(h.said, "read 0 3000 1 01\nwrite ok\nERR\n");
        // what a pedal would keep isn't written, nor what makes no sense
        for line in ["write 5 a 0", "write 5 80000030 0", "write 0 3001 0", "write 4 20000002 0", "write 5 x 0", "write 5 8000000a x"] {
            assert_eq!(packed(line), None, "{line}");
        }
    }

    /// A pedal that keeps what it is told, and answers as the real ones.
    struct Pedal {
        /// Each thing that can be told, by its name, and what it is now.
        is: RefCell<BTreeMap<String, String>>,
        cube: bool,
        /// A Cube of those that may come: its volume can be told, and it returns what the computer plays.
        new: bool,
    }
    impl Pedal {
        fn new(cube: bool, new: bool) -> Self {
            let mut is: BTreeMap<String, String> = BTreeMap::new();
            for (f, g) in (0..if cube { 3 } else { 4 }).flat_map(|f| (0..3).map(move |g| (f, g))) {
                is.insert(format!("FSA {f} {g}"), format!("{} {f} 255", g + 1));
            }
            is.insert("layout".into(), "factory".into());
            is.insert("midi".into(), "usb=0".into());
            let its: &[_] = match cube {
                true => &[("FXE 2", "1"), ("FXE 5", "0"), ("FXE 7", "1")],
                false => &[("dry", "0"), ("tuner", "0 1 442"), ("FSC 0", "4 0 255"), ("loop", "1")],
            };
            is.extend(its.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            let more = [("gain", "3 -2"), ("loop", "1"), ("dry", "0")];
            is.extend(more.into_iter().filter(|_| new).map(|(k, v)| (k.to_string(), v.to_string())));
            Self { is: RefCell::new(is), cube, new }
        }
        fn ask(&self, line: &str) -> Vec<String> {
            let mut is = self.is.borrow_mut();
            let words: Vec<&str> = line.split(' ').collect();
            let all = |is: &BTreeMap<String, String>, what: &str| {
                is.iter().filter(|(k, _)| k.starts_with(what)).map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>()
            };
            match words[..] {
                ["CAPS"] => vec!["CAPS v=1 midi=1 ccmom=1".into()],
                ["MIDI", ref how @ ..] => {
                    if let [_, usb] = how {
                        is.insert("midi".into(), usb.to_string());
                    }
                    vec![format!("MIDI {} ble=0", is["midi"])]
                }
                ["FSA"] => [all(&is, "FSA"), vec!["FSA end".into()]].concat(),
                ["FSA", f, g, a, b, c] => {
                    is.insert(format!("FSA {f} {g}"), format!("{a} {b} {c}"));
                    vec![format!("FSA end ok {f} {g} {a} {b} {c}")]
                }
                ["FSC", ..] if self.cube => vec!["ERR FSC".into()],
                ["FSC"] => [all(&is, "FSC"), vec!["FSC end".into()]].concat(),
                ["FSC", i, a, b, c] => {
                    is.insert(format!("FSC {i}"), format!("{a} {b} {c}"));
                    vec!["FSC end".into()]
                }
                ["FSMODE", ref how @ ..] => {
                    if let Some(layout) = how.first() {
                        is.insert("layout".into(), layout.replace("layout=", ""));
                    }
                    vec![format!("FSMODE layout={} mode=preset bank=1 bypass=0", is["layout"])]
                }
                ["TUNER" | "AMP", ..] if self.cube => vec!["ERR".into()],
                ["USBA" | "GAIN", ..] if self.cube && !self.new => vec!["ERR".into()],
                ["USBA", ref how @ ..] => {
                    if let [what, value] = how {
                        is.insert(what.to_string(), value.to_string());
                    }
                    let (dry, ch) = (&is["dry"], if self.cube { 1 } else { 2 });
                    let whole = format!("USBA ok=1 loop={} dry={dry} ch={ch} rt=869", is["loop"]);
                    vec![whole, "XSRC usbin".into(), "XSRC usbout".into()]
                }
                ["GAIN", ref how @ ..] => {
                    if !how.is_empty() {
                        is.insert("gain".into(), how.join(" "));
                    }
                    let (i, o) = is["gain"].split_once(' ').unwrap();
                    vec![format!("GAIN in={i} out={o} dB")]
                }
                ["TUNER", ref how @ ..] => {
                    if !how.is_empty() {
                        is.insert("tuner".into(), how.join(" "));
                    }
                    let t: Vec<&str> = is["tuner"].split(' ').collect();
                    vec![format!("TUNER {} mute={} ref={}", t[0], t[1], t[2])]
                }
                ["FXS"] => {
                    let on = |l: String| format!("FX P0 id={} drive on={} x=0", &l[4..5], &l[6..]);
                    all(&is, "FXE").into_iter().map(on).chain(["FXS on=1".into(), "FXS peak=0".into()]).collect()
                }
                ["FXE", id, on] => {
                    is.insert(format!("FXE {id}"), on.into());
                    vec!["FXE ok".into()]
                }
                _ => panic!("{line}"),
            }
        }
    }

    #[test]
    fn a_pedal_is_as_it_was_whatever_happens_meanwhile() {
        for (cube, new) in [(false, false), (true, false), (true, true)] {
            let pedal = Pedal::new(cube, new);
            let was = pedal.is.borrow().clone();
            let tell = |lines: &[String]| lines.iter().for_each(|l| assert!(!pedal.ask(l)[0].starts_with("ERR"), "{l}"));
            let p = plan(|l| pedal.ask(l), &[]);
            let as_it_should = [(1, 869, true, 0), (0, 0, false, 0), (0, 869, false, LOWER)][usize::from(cube) + usize::from(new)];
            assert_eq!((p.input, p.delay, p.quiet, p.gain), as_it_should);
            tell(&p.does);
            let taken = pedal.is.borrow().clone();
            assert_eq!(taken["FSA 2 0"], "11 104 255");
            assert_eq!(taken["FSA 1 2"], "0 0 255");
            assert!(taken["layout"] == "custom" && taken.iter().all(|(k, v)| !k.starts_with("FXE") || v == "0"));
            assert!(cube || (taken["tuner"] == "1 1 442" && taken["dry"] == "1"));
            assert!(!new || taken["gain"] == "-18 0");
            assert!(taken.get("loop").is_none_or(|l| l == "0"));

            // the program was cut short, at any moment: while it took the pedal, or while it gave it back
            let mut again = Plan::default();
            for (from, lines) in [(&was, &p.does), (&taken, &p.back)] {
                for n in 0..=lines.len() {
                    pedal.is.borrow_mut().clone_from(from);
                    tell(&lines[..n]);
                    again = plan(|l| pedal.ask(l), &p.back);
                    tell(&again.does);
                    assert_eq!(*pedal.is.borrow(), taken, "{n}");
                    tell(&again.back);
                    assert_eq!(*pedal.is.borrow(), was, "{n}");
                }
            }
            tell(&again.does);
            // or it was off meanwhile: it forgets most of that, but not all
            let kept = |k: &String| if cube { !k.starts_with("FXE") } else { k == "dry" || k == "loop" };
            pedal.is.borrow_mut().iter_mut().filter(|(k, _)| !kept(k)).for_each(|(k, v)| v.clone_from(&was[k]));
            let after = plan(|l| pedal.ask(l), &again.back);
            tell(&after.does);
            assert_eq!(*pedal.is.borrow(), taken);
            tell(&after.back);
            assert_eq!(*pedal.is.borrow(), was);

            // or it plays another preset of its own, by a footswitch: that one is what there is to leave as it was
            tell(&after.does);
            let step = |is: &mut BTreeMap<String, String>| match cube {
                true => ["FXE 2 0", "FXE 5 1", "FXE 7 1"].iter().for_each(|l| drop(is.insert(l[..5].into(), l[6..].into()))),
                false => drop(is.insert("tuner".into(), "0 1 442".into())),
            };
            step(&mut pedal.is.borrow_mut());
            let stepped = plan(|l| pedal.ask(l), &after.back);
            tell(&stepped.does);
            assert_eq!(*pedal.is.borrow(), taken);
            tell(&stepped.back);
            let mut then = was;
            step(&mut then);
            assert_eq!(*pedal.is.borrow(), then);
        }
    }

    /// One with its maker's program: what is known of its memories.
    struct Made {
        is: &'static str,
        at: RefCell<BTreeMap<(u32, u32), u8>>,
    }
    impl Made {
        fn new(is: &'static str) -> Self {
            let mut at = BTreeMap::new();
            if is.starts_with(CUBE) {
                at.insert((0, 0x3000), 1);
                for i in 0..48 {
                    // (not every section is on)
                    let v = if (10..13).contains(&(i % 16)) { u8::from(i != 27) } else { 100 };
                    at.extend([((5, i), v), ((5, 0x8000_0000 + i), v)]);
                }
            } else {
                at.insert((4, 0xd000_0000), 1);
                at.extend((0..).zip([3, 2, 1, 1]).map(|(i, v)| ((4, 0x2000_0000 + i), v)));
            }
            Self { is, at: RefCell::new(at) }
        }
        fn ask(&self, line: &str) -> Vec<String> {
            assert!(packed(line).is_some(), "{line}");
            let mut at = self.at.borrow_mut();
            let words: Vec<&str> = line.split(' ').collect();
            let n: Vec<u32> = words[1..].iter().filter_map(|w| u32::from_str_radix(w, 16).ok()).collect();
            match (words[0], &n[..]) {
                ("is", _) => vec![self.is.into()],
                ("read", [memory, from, n]) => {
                    let bytes: String = (0..*n).map(|i| format!(" {:02x}", at[&(*memory, from + i)])).collect();
                    vec!["read 4 20000000 4 00".into(), format!("{line}{bytes}")][usize::from(line == STATE)..].into()
                }
                ("write", [4, to @ 0xe000_0000..=0xe1ff_ffff, 1]) => {
                    let (preset, off) = (to & 0xff, to >> 24 == 0xe1);
                    let is = [preset / 4, preset / 4, if off { 0xff } else { preset % 4 }, 1];
                    at.extend((0..).zip(is).map(|(i, v)| ((4, 0x2000_0000 + i), v as u8)));
                    vec!["write ok".into()]
                }
                ("write", [memory, to, value]) => {
                    *at.get_mut(&(*memory, *to)).unwrap() = *value as u8;
                    vec!["write ok".into()]
                }
                _ => panic!("{line}"),
            }
        }
    }

    #[test]
    fn one_with_its_makers_program_is_as_it_was_too() {
        for is in ["is SINCO-CubeBaby", "is TANK-Gv2_099"] {
            let pedal = Made::new(is);
            let cube = is.starts_with(CUBE);
            let was = pedal.at.borrow().clone();
            let tell = |lines: &[String]| lines.iter().for_each(|l| assert!(!pedal.ask(l)[0].starts_with("ERR"), "{l}"));
            // (what another pedal has to be told isn't for this one)
            let p = factory(|l| pedal.ask(l), is, &["is OTHER".into(), "write 4 e0000003 1".into()]);
            assert_eq!((p.does.len(), p.back.len()), if cube { (9, 10) } else { (2, 3) }, "{p:?}");
            tell(&p.does);
            let taken = pedal.at.borrow().clone();
            if cube {
                let plays = |i: u32| if (10..13).contains(&(i % 16)) { 0 } else { 100 };
                assert!((0..48).all(|i| taken[&(5, i)] == was[&(5, i)] && taken[&(5, 0x8000_0000 + i)] == plays(i)));
                assert!(taken[&(0, 0x3000)] == 0);
            } else {
                assert!(taken[&(4, 0xd000_0000)] == 0 && taken[&(4, 0x2000_0002)] == 0xff);
            }
            // the program was cut short, and the pedal is as it was left, or it was off meanwhile
            let mut back = p.back;
            for forgets in [false, true] {
                if forgets {
                    let kept = |k: &(u32, u32)| *k == (4, 0xd000_0000);
                    pedal.at.borrow_mut().iter_mut().filter(|(k, _)| !kept(k)).for_each(|(k, v)| *v = was[k]);
                }
                let again = factory(|l| pedal.ask(l), is, &back);
                tell(&again.does);
                assert_eq!(*pedal.at.borrow(), taken);
                back = again.back;
            }
            tell(&back);
            let sees = |k: &(u32, u32)| *k != (4, 0x2000_0000); // (the bank in sight is the preset's then)
            assert!(pedal.at.borrow().iter().filter(|(k, _)| sees(k)).all(|(k, v)| was[k] == *v), "{is}");
        }
    }

    /// Every way in which it may be taken and not be silent is warned of.
    #[test]
    fn only_a_pedal_that_says_so_is_silent() {
        let _one = lock(&crate::app::tests::ONE);
        let folder = std::env::temp_dir().join(format!("js-ultrarig-callada-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("datos")).unwrap();
        // (no card: nothing of this computer is opened)
        std::fs::write(folder.join("datos/ajustes.json"), r#"{"chosen":true,"check":false}"#).unwrap();
        let app = App::start(&folder).unwrap();
        let plug = |opens, pedal: Box<dyn FnMut(&str) -> Vec<String> + Send>| {
            OPENS.store(opens, Relaxed);
            *lock(&PEDAL) = Some(pedal);
        };
        // (a DAW's page: it warns of whatever pedal is there)
        let warned = || !crate::app::units::twice(&app.lock(), true).is_empty();
        let tunes = Arc::new(AtomicBool::new(true));
        let tank = || {
            let (pedal, tunes) = (Pedal::new(false, false), tunes.clone());
            move |line: &str| match line {
                "PING" => vec!["PONG x".into()],
                "STEP" => pedal.ask("TUNER 0 1 442"), // (a footswitch: it plays again)
                l if l.starts_with("TUNER ") && !tunes.load(Relaxed) => pedal.ask("TUNER"),
                l => pedal.ask(l),
            }
        };

        // (the app's own page only while the pedal plays)
        app.lock().real.text = "La pedalera no contesta.".into();
        for (card, heard) in [("Pedal", true), ("Otra", false)] {
            let mut s = app.lock();
            (s.pedal, s.now, s.settings.sound.card) = (Some("Pedal".into()), Now::On(Default::default()), card.into());
            assert_eq!(!crate::app::units::twice(&s, false).is_empty(), heard, "{card}");
            (s.pedal, s.settings.sound.card) = (None, String::new());
        }
        app.lock().real = Is::default();

        // a Tank with UltraRig that says that it tunes, which silences it
        plug(1 | 2, Box::new(tank()));
        assert_eq!(app.take_pedal(), Ok(1));
        assert!(!warned());
        // it plays again, and it is silenced again; or it can't be
        for (takes, said) in [(true, false), (false, true)] {
            tunes.store(takes, Relaxed);
            lock(&PEDAL).as_mut().unwrap()("STEP");
            for _ in 0..100 {
                app.hush(); // (another test's app may be at the cable)
                if warned() == said {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(warned(), said, "{takes}");
        }
        app.give_back();

        // one that was never silenced: it won't tune, or it can't
        plug(1 | 2, Box::new(tank()));
        app.take_pedal().unwrap();
        assert!(warned());
        app.give_back();
        for (opens, pedal) in [
            (2 | 4, Box::new({
                let cube = Pedal::new(true, false);
                move |l: &str| match l {
                    "PING" => vec!["PONG x".into()],
                    "is" => Vec::new(),
                    l => cube.ask(l),
                }
            }) as Box<dyn FnMut(&str) -> Vec<String> + Send>),
            (2 | 4, Box::new({
                let made = Made::new("is SINCO-CubeBaby");
                move |l: &str| if l == "PING" { Vec::new() } else { made.ask(l) }
            })),
        ] {
            plug(opens, pedal);
            app.take_pedal().unwrap();
            assert!(warned());
            app.give_back();
        }
        // one that stops answering while it is taken, one that somebody else has, and one with no console
        let (pedal, mut pings) = (tank(), 0);
        plug(1 | 2, Box::new(move |l: &str| {
            pings += u32::from(l == "PING");
            if pings > 1 { Vec::new() } else { pedal(l) }
        }));
        assert!(app.take_pedal().is_err() && !app.lock().real.silent);
        app.give_back();
        plug(8, Box::new(|_: &str| Vec::new()));
        assert!(app.take_pedal().is_err() && !app.lock().real.silent);
        plug(0, Box::new(|_: &str| Vec::new()));
        assert_eq!(app.take_pedal(), Ok(0));
        assert!(warned());
        app.give_back();
        *lock(&PEDAL) = None;
        app.end();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_one_has_the_pedal_and_what_it_notes_is_for_the_next() {
        let _one = lock(&crate::app::tests::ONE);
        let folder = std::env::temp_dir().join(format!("js-ultrarig-nota-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let app = App::start(&folder).unwrap();
        let cable = || Cable { serial: false, is: String::new(), note: app.claim().unwrap(), quiet: false, feet: false };
        let one = cable();
        assert!(app.claim().is_err() && one.back().is_empty());
        for note in ["FSA 0 0 1 0 255", "AMP 1"] {
            one.set_back(&["is X".into(), note.into()]).unwrap();
            assert_eq!(one.back(), ["is X", note]);
        }
        drop(one);
        assert_eq!(cable().back(), ["is X", "AMP 1"]);
        app.end();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn ultrarig_itself_is_left_as_it_was() {
        use crate::rig::{tests::firmware, Rig};
        let rig = RefCell::new(Rig::start(&firmware(), None, Default::default()).unwrap());
        let ask = |line: &str| {
            let said = rig.borrow_mut().command(line).unwrap();
            assert!(said.lines().any(|l| l.starts_with(last(line))), "{line}: {said}");
            said.lines().map(String::from).collect::<Vec<_>>()
        };
        let is = || ["FSA", "FSC", "FSMODE", "TUNER", "MIDI"].map(ask);
        ask("MIDI set usb=0");
        let was = is();
        let p = plan(ask, &[]);
        assert!(p.input == 1 && p.quiet && p.lets_go && p.delay > 0, "{p:?}");
        p.does.iter().for_each(|l| assert!(!ask(l).iter().any(|a| a.starts_with("ERR")), "{l}"));
        assert_eq!(ask("FSA")[3], "FSA 1 0 11 103 255");
        assert!(ask("TUNER")[0].starts_with("TUNER 1 mute=1"));
        assert!(ask("USBA")[0].contains(" dry=1 ") && ask("USBA")[0].contains(" loop=0 "), "{:?}", ask("USBA"));
        p.back.iter().for_each(|l| assert!(!ask(l).iter().any(|a| a.starts_with("ERR")), "{l}"));
        assert_eq!(is(), was);
        assert!(ask("USBA")[0].contains(" dry=0 ") && ask("USBA")[0].contains(" loop=1 "));
    }
}
