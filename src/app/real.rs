// The real pedal, when it is the card that is played through. It is an interface then, and a board of
// footswitches: its own sound is put away, and each footswitch steps on the same one of the pedals here.
// How it has to be told to be as it was is written down (`Settings::back`) before anything changes in it, so
// that a time that is cut short leaves nothing changed for good either. Nothing is saved in the pedal.
use super::{lock, App};
use crate::port::{self, Port};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Condvar, Mutex, PoisonError,
    },
    time::{Duration, Instant},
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

/// What the pedal is like as an interface.
#[derive(Debug, Clone, Default)]
pub struct Is {
    /// Frames that it takes by itself from its input to its outputs, by the computer.
    pub delay: usize,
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

#[cfg(all(any(windows, target_os = "macos"), not(simulated)))]
extern "C" {
    fn cable_open() -> i32;
    fn cable_send(bytes: *const u8, n: usize) -> i32;
    fn cable_read(to: *mut u8, cap: usize) -> i32;
    fn cable_close();
}
/// (No other system has one.)
#[cfg(not(all(any(windows, target_os = "macos"), not(simulated))))]
mod none {
    pub unsafe fn cable_open() -> i32 {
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
#[cfg(not(all(any(windows, target_os = "macos"), not(simulated))))]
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

/// A line as a Cube's console takes it: a long MIDI message, whose bytes have seven bits, the lowest first.
fn packed(line: &str) -> Vec<u8> {
    let sum = line.bytes().fold(0, u8::wrapping_add);
    let [low, high, ..] = line.len().to_le_bytes();
    let clear = [&[0, 0x59, 0x55, low, high, 0], line.as_bytes(), &[!sum]].concat();
    let bit = |i: usize| clear.get(i / 8).map_or(0, |b| b >> (i % 8) & 1);
    let seven = |k: usize| (0..7).map(|i| bit(7 * k + i) << i).sum();
    let all = (0..(8 * clear.len()).div_ceil(7)).map(seven);
    [0xf0].into_iter().chain(all).chain([0xf7]).collect()
}

/// What such a message says, if it is one.
fn unpacked(long: &[u8]) -> Option<String> {
    let bit = |i: usize| long[i / 7] >> (i % 7) & 1;
    let clear: Vec<u8> = (0..long.len() * 7 / 8).map(|k| (0..8).map(|i| bit(8 * k + i) << i).sum()).collect();
    let [0, 0x59, 0x55, low, high, 0, rest @ ..] = &clear[..] else { return None };
    let (said, sum) = rest.split_at_checked(usize::from(u16::from_le_bytes([*low, *high])))?;
    let right = sum.first() == Some(&!said.iter().fold(0, |a: u8, b| a.wrapping_add(*b)));
    right.then(|| String::from_utf8_lossy(said).into())
}

struct Cable {
    serial: bool,
}

enum No {
    /// It has no console: it isn't one of UltraRig's.
    Console,
    /// Another program has it.
    Busy,
}

impl Cable {
    /// Up to its first answer. `over`: it isn't waited for.
    fn open(over: &AtomicBool) -> Result<Self, No> {
        let began = Instant::now();
        loop {
            // SAFETY, here and below: only who has `CABLE` uses it.
            let is = unsafe { cable_open() };
            let cable = Self { serial: is & 1 != 0 };
            // (its footswitches come by MIDI, whatever its console goes by)
            let whole = is & 2 != 0 && (cable.serial || is & 4 != 0) && is & 8 == 0;
            if whole && cable.ask("PING").iter().any(|l| l.starts_with("PONG")) {
                return Ok(cable);
            }
            drop(cable);
            if began.elapsed() > WAKES || over.load(Relaxed) {
                return Err(if is & 8 != 0 { No::Busy } else { No::Console });
            }
            std::thread::sleep(SAID);
        }
    }

    /// Its answer to a line. Nothing: it isn't there any more.
    fn ask(&self, line: &str) -> Vec<String> {
        lock(&HEARD).said.clear();
        let bytes = if self.serial { format!("{line}\n").into_bytes() } else { packed(line) };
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
        said.lines().map(|l| l.trim_end().into()).collect()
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
    /// Its own sound can be put away whole.
    quiet: bool,
    lets_go: bool,
}

/// The number that follows `name` in a line.
fn number(line: &str, name: &str) -> Option<usize> {
    line.split(' ').find_map(|w| w.strip_prefix(name)?.parse().ok())
}

/// `old`: what it was to be told after another time, which was cut short. The pedal may be as it was left then, or
/// it may have been off and on again since: in each thing, what counts is how it is now.
fn plan(ask: impl Fn(&str) -> Vec<String>, old: &[String]) -> Plan {
    let word = |l: &str| l.split(' ').next().unwrap_or("").to_string();
    let was = |what: &str| old.iter().filter(|l| word(l) == what).cloned().collect::<Vec<_>>();
    // the lines of its answer that are an order too: with nothing but numbers after the word
    let orders = |what: &str| {
        let is = |l: &String| word(l) == what && l.contains(' ') && l.split(' ').skip(1).all(|w| w.parse::<u32>().is_ok());
        ask(what).into_iter().filter(is).collect::<Vec<_>>()
    };
    let part = |l: &str, i: usize| l.split(' ').nth(i).and_then(|w| w.parse::<u8>().ok()).unwrap_or(0);
    let mut p = Plan { lets_go: ask("CAPS").iter().any(|l| l.contains(" ccmom=1")), ..Default::default() };

    let rows = orders("FSA");
    let pairs = orders("FSC");
    let mode: Vec<String> = ask("FSMODE").into_iter().filter(|l| l.contains(" layout=")).collect();
    let step = |l: &String| format!("FSA {} 0 11 {} {}", part(l, 1), FEET.start() + part(l, 1), if p.lets_go { 255 } else { 127 });
    let ours = rows.first().is_some_and(|l| *l == step(l));
    p.does.extend(rows.iter().map(|l| if part(l, 2) == 0 { step(l) } else { format!("FSA {} {} 0 0 255", part(l, 1), part(l, 2)) }));
    p.does.extend(pairs.iter().map(|l| format!("FSC {} 0 0 255", part(l, 1))));
    p.does.extend(mode.first().map(|_| "FSMODE layout=custom".into()));
    p.back = if ours { [was("FSA"), was("FSC"), was("FSMODE")].concat() } else { [rows, pairs, mode].concat() };
    if ask("MIDI").iter().any(|l| l.contains(" usb=0")) {
        p.does.push("MIDI set usb=1".into());
        p.back.push("MIDI set usb=0".into());
    } else {
        p.back.extend(was("MIDI"));
    }

    let usb = ask("USBA").join(" ");
    if let Some(dry) = number(&usb, "dry=") {
        // the guitar as it is has a channel of its own: the second, or the third of three
        (p.input, p.delay, p.quiet) = (dry.max(1), number(&usb, "rt=").unwrap_or(0), true);
        let tuner = ask("TUNER").join(" ");
        let (mute, tone) = (number(&tuner, "mute=").unwrap_or(1), number(&tuner, "ref=").unwrap_or(440));
        // (while it tunes, only what comes from the computer goes out)
        p.does.extend([format!("TUNER 1 1 {tone}")]);
        p.back.extend(if tuner.starts_with("TUNER 1") { was("TUNER") } else { vec![format!("TUNER 0 {mute} {tone}")] });
        if dry == 0 {
            p.does.push("USBA dry 1".into());
        }
        let before = was("USBA"); // (this one it remembers by itself)
        p.back.extend(if before.is_empty() && dry == 0 { vec!["USBA dry 0".into()] } else { before });
    } else {
        // it hasn't: every block of its chain is put away, and what is left is the guitar as it is
        let blocks = ask("FXS").into_iter().filter(|l| l.contains(" on=1"));
        let blocks = blocks.filter_map(|l| Some(format!("FXE {}", number(&l, "id=")?)));
        let amp = ask("AMP").into_iter().filter(|l| l == "AMP 1").map(|_| "AMP".into());
        let on: Vec<String> = blocks.chain(amp).collect();
        p.does.extend(on.iter().map(|b| format!("{b} 0")));
        p.back.extend(if on.is_empty() { [was("FXE"), was("AMP")].concat() } else { on.iter().map(|b| format!("{b} 1")).collect() });
    }
    p
}

impl App {
    /// The pedal is about to be the card: it is made an interface. Gives the input where its guitar is.
    pub(super) fn take_pedal(&self) -> Result<usize, String> {
        self.its_midi();
        let mut place = lock(&CABLE);
        *place = None;
        let cable = match Cable::open(&self.over) {
            Ok(cable) => cable,
            Err(No::Busy) => {
                return Err("Otro programa está usando la pedalera. Ciérralo (el editor de UltraRig, si está abierto) y \
                            vuelve a intentarlo."
                    .into())
            }
            Err(No::Console) => {
                self.lock().real = Is {
                    delay: 0,
                    text: "La pedalera no contesta: puede que no tenga UltraRig. La app la usa sólo como tarjeta: quítale \
                           tú los efectos, y sus botones siguen siendo los suyos."
                        .into(),
                };
                return Ok(0);
            }
        };
        let old = self.lock().settings.back.clone();
        let p = plan(|line| cable.ask(line), &old);
        self.log(&format!("{} {p:?}", cable.ask("PING").join(" ")));
        self.set_back(p.back);
        let mut feet = false;
        for line in &p.does {
            let said = cable.ask(line);
            if said.is_empty() {
                return Err("La pedalera ha dejado de contestar. Desconéctala y vuelve a conectarla.".into());
            }
            feet |= said.iter().any(|l| l.starts_with("FSA end ok"));
        }
        let mut text = String::from(
            "La pedalera hace de interfaz: su sonido está en pausa y sus botones son los de la app. Vuelve a quedar como \
             estaba al elegir otra tarjeta o cerrar la app.",
        );
        if !p.quiet {
            text += " Por debajo se oye tu guitarra limpia, porque esta pedalera no puede callarla.";
        }
        if !feet {
            text += " Para usar aquí sus botones, actualiza el UltraRig de la pedalera.";
        }
        {
            let mut h = lock(&HEARD);
            h.ports.clone_from(&self.ports);
            h.lets_go = p.lets_go;
        }
        self.lock().real = Is { delay: p.delay, text };
        *place = Some(cable);
        Ok(p.input)
    }

    /// The pedal is as it was before. If it can't be now, it will be when it is there.
    pub(super) fn give_back(&self) {
        let mut place = lock(&CABLE);
        lock(&HEARD).ports.clear();
        self.lock().real = Is::default();
        let back = self.lock().settings.back.clone();
        if back.is_empty() {
            *place = None;
            return;
        }
        let there = self.lock().pedal.is_some();
        let Some(cable) = place.take().or_else(|| there.then(|| Cable::open(&self.over))?.ok()) else { return };
        if back.iter().all(|line| !cable.ask(line).is_empty()) {
            self.set_back(Vec::new());
        }
        self.its_midi();
    }

    /// Its MIDI is a controller too, if it was chosen, but not while it is an interface (`App::midi_name`).
    fn its_midi(&self) {
        let is = is_its(&self.lock().settings.midi);
        if is {
            crate::window::midi_changed();
        }
    }

    /// What it has to be told, on disk before anything else happens.
    fn set_back(&self, back: Vec<String>) {
        let mut s = self.lock();
        if s.settings.back != back {
            s.settings.back = back;
            s.unsaved.get_or_insert_with(Instant::now);
            drop(s);
            self.save();
        }
    }
}

/// Whether a MIDI port with that name is a pedal's.
pub fn is_its(name: &str) -> bool {
    name.to_lowercase().contains("ultrarig")
}
/// The pedal is an interface now.
pub fn at_work() -> bool {
    lock(&CABLE).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap};

    #[test]
    fn a_line_goes_in_a_long_message_and_comes_out_of_one() {
        let bytes = |hex: &str| hex.split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect::<Vec<_>>();
        assert_eq!(packed("PING"), bytes("f0 00 32 55 22 00 00 00 28 49 1c 1d 0a 0d f7"));
        let long = bytes(
            "f0 00 32 55 12 01 00 00 23 53 02 01 01 03 04 0c 10 31 62 00 09 03 46 0c 10 32 6a 54 21 09 f7",
        );
        assert_eq!(packed("FSA 0 0 11 102 255"), long);
        // (in pieces, with a clock in the middle, and after one that was cut)
        let mut h = Heard { long: None, said: String::new(), ports: Vec::new(), lets_go: true };
        let pong = bytes("f0 00 32 55 f8 3a 00 00 00 28 4f 1c 1d 02 02 4f 42 14 f7");
        [&long[..9], &[0xb0, 1, 2], &pong[..7], &pong[7..]].iter().for_each(|piece| h.hear(piece));
        assert_eq!(h.said, "PONG x\n");
        h.hear(&[0xf0, 1, 2, 3, 0xf7]);
        assert_eq!(h.said, "PONG x\n");
    }

    /// A pedal that keeps what it is told, and answers as the real ones.
    struct Pedal {
        /// Each thing that can be told, by its name, and what it is now.
        is: RefCell<BTreeMap<String, String>>,
        cube: bool,
    }
    impl Pedal {
        fn new(cube: bool) -> Self {
            let mut is: BTreeMap<String, String> = BTreeMap::new();
            for (f, g) in (0..if cube { 3 } else { 4 }).flat_map(|f| (0..3).map(move |g| (f, g))) {
                is.insert(format!("FSA {f} {g}"), format!("{} {f} 255", g + 1));
            }
            is.insert("layout".into(), "factory".into());
            is.insert("midi".into(), "usb=0".into());
            let its = if cube { [("FXE 2", "1"), ("FXE 5", "0"), ("FXE 7", "1")] } else { [("dry", "0"), ("tuner", "0 1 442"), ("FSC 0", "4 0 255")] };
            is.extend(its.map(|(k, v)| (k.to_string(), v.to_string())));
            Self { is: RefCell::new(is), cube }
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
                ["USBA" | "TUNER" | "AMP", ..] if self.cube => vec!["ERR".into()],
                ["USBA", ref dry @ ..] => {
                    if let [_, dry] = dry {
                        is.insert("dry".into(), dry.to_string());
                    }
                    vec![format!("USBA ok=1 dry={} ch=2 rt=869", is["dry"]), "XSRC usbin".into(), "XSRC usbout".into()]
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
                    all(&is, "FXE").into_iter().map(on).chain(["FXS peak=0".into()]).collect()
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
        for cube in [false, true] {
            let pedal = Pedal::new(cube);
            let was = pedal.is.borrow().clone();
            let tell = |lines: &[String]| lines.iter().for_each(|l| assert!(!pedal.ask(l)[0].starts_with("ERR"), "{l}"));
            let p = plan(|l| pedal.ask(l), &[]);
            assert_eq!((p.input, p.delay, p.quiet), if cube { (0, 0, false) } else { (1, 869, true) });
            tell(&p.does);
            let taken = pedal.is.borrow().clone();
            assert_eq!(taken["FSA 2 0"], "11 104 255");
            assert_eq!(taken["FSA 1 2"], "0 0 255");
            assert!(taken["layout"] == "custom" && taken.iter().all(|(k, v)| !k.starts_with("FXE") || v == "0"));
            assert!(cube || (taken["tuner"] == "1 1 442" && taken["dry"] == "1"));

            // the program was cut short, and the pedal is as it was left
            let again = plan(|l| pedal.ask(l), &p.back);
            tell(&again.does);
            assert_eq!(*pedal.is.borrow(), taken);
            // or it was off meanwhile: it forgets most of that, but not all
            let kept = |k: &String| if cube { !k.starts_with("FXE") } else { k == "dry" };
            pedal.is.borrow_mut().iter_mut().filter(|(k, _)| !kept(k)).for_each(|(k, v)| v.clone_from(&was[k]));
            let after = plan(|l| pedal.ask(l), &again.back);
            tell(&after.does);
            assert_eq!(*pedal.is.borrow(), taken);
            tell(&after.back);
            assert_eq!(*pedal.is.borrow(), was);
        }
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
        assert!(ask("TUNER")[0].starts_with("TUNER 1 mute=1") && ask("USBA")[0].contains(" dry=1 "));
        p.back.iter().for_each(|l| assert!(!ask(l).iter().any(|a| a.starts_with("ERR")), "{l}"));
        assert_eq!(is(), was);
        assert!(ask("USBA")[0].contains(" dry=0 "));
    }
}
