// A multi-effects of one's own, whose card is played through: the guitar is plugged into it. (A pedal that the app
// knows is `real.rs`'s.) What is heard of it by itself can't be asked: it is told by MIDI what its owner wrote down,
// when it is taken and when it is let go, and it is said that both may be heard. Nothing is saved in it.
use super::{asio, key, lock, plain, real, App, State, SETTINGS};
use crate::{
    keep,
    settings::{Settings, Unit},
    sound::Now,
};
use std::{
    collections::BTreeMap,
    ffi::{c_char, CString},
    io::ErrorKind,
    sync::atomic::Ordering::Acquire,
};

/// What a unit was told when it was taken.
#[derive(Debug, Clone, PartialEq)]
pub enum Told {
    /// Nothing: it has no MIDI, or nothing is written for it.
    Nothing,
    Sent,
    /// It couldn't be: the output with that name isn't there, or another program has it.
    Lost(String),
}

/// The units in use, by the name of their card: what each has to be told, and what it was.
pub type Units = BTreeMap<String, (Unit, Told)>;

#[cfg(all(any(windows, target_os = "macos"), not(simulated), not(test)))]
extern "C" {
    fn cable_outs(to: *mut u8, cap: usize);
    fn cable_tell(name: *const c_char, bytes: *const u8, n: usize) -> i32;
}
/// (No other system has them. In the tests they are made up, and no real one is ever touched.)
#[cfg(not(all(any(windows, target_os = "macos"), not(simulated), not(test))))]
mod none {
    pub unsafe fn cable_outs(_to: *mut u8, _cap: usize) {
        #[cfg(test)]
        {
            let all = super::lock(&super::tests::OUTS).join("\n");
            std::ptr::copy_nonoverlapping(all.as_ptr(), _to, all.len().min(_cap));
        }
    }
    pub unsafe fn cable_tell(_name: *const std::ffi::c_char, _bytes: *const u8, _n: usize) -> i32 {
        #[cfg(test)]
        {
            let name = std::ffi::CStr::from_ptr(_name).to_string_lossy().into_owned();
            if super::lock(&super::tests::OUTS).contains(&name) {
                let message = std::slice::from_raw_parts(_bytes, _n).to_vec();
                super::lock(&super::tests::SAID).push((name, message));
                return 1;
            }
        }
        0
    }
}
#[cfg(not(all(any(windows, target_os = "macos"), not(simulated), not(test))))]
use none::*;

/// The MIDI outputs there are.
pub fn outs() -> Vec<String> {
    let mut page = [0; 4 << 10];
    // SAFETY: a page with its size.
    unsafe { cable_outs(page.as_mut_ptr(), page.len()) };
    let text = page.split(|b| *b == 0).next().unwrap_or_default();
    String::from_utf8_lossy(text).lines().map(String::from).collect()
}

/// Tells the output called `port` a message. None: there is none by that name. False: it didn't go.
fn tell(port: &str, message: &[u8]) -> Option<bool> {
    let all = outs();
    // (Windows puts a number before a name in another USB port)
    let name = all.iter().find(|n| *n == port).or_else(|| all.iter().find(|n| plain(n) == plain(port)))?;
    let name = CString::new(&name[..]).ok()?;
    // SAFETY: a text with its end, and the message with its length.
    match unsafe { cable_tell(name.as_ptr() as *const c_char, message.as_ptr(), message.len()) } {
        0 => None,
        went => Some(went == 1),
    }
}

impl Unit {
    /// Its MIDI when it is taken, or else when it is let go: a program, then a value for its controller.
    fn words(&self, taken: bool) -> Vec<Vec<u8>> {
        let (program, value) = match taken {
            true => (self.take_program, self.take_value),
            false => (self.leave_program, self.leave_value),
        };
        let channel = self.channel.clamp(1, 16) - 1;
        let program = program.map(|p| vec![0xc0 | channel, p]);
        let controller = self.cc.zip(value).map(|(cc, v)| vec![0xb0 | channel, cc, v]);
        program.into_iter().chain(controller).collect()
    }
}

/// Whether all of them went to that output. None: it isn't there.
fn say(tell: &mut impl FnMut(&str, &[u8]) -> Option<bool>, port: &str, words: &[Vec<u8>]) -> Option<bool> {
    if port.is_empty() {
        return None;
    }
    for word in words {
        if !tell(port, word)? {
            return Some(false);
        }
    }
    Some(true)
}

/// `units` becomes what is `wanted`: those that are no longer are told what to hear then, and the new ones what to
/// hear now, again each time until they get it. True: one that was told couldn't be told to be as before.
// shortcut: no lock between the app and its plugins: when one of them lets go of a unit, it is told so although
// another still plays through it. A note file held, as the pedal's, when somebody uses two at once.
fn keep_up(units: &mut Units, wanted: &BTreeMap<String, Unit>, mut tell: impl FnMut(&str, &[u8]) -> Option<bool>) -> bool {
    let mut stuck = false;
    units.retain(|card, (was, told)| {
        let same = wanted.get(card).is_some_and(|now| now.midi == was.midi && now.words(true) == was.words(true));
        if !same {
            // (nothing is said of one that isn't there: a program is forgotten when it is off)
            let went = say(&mut tell, &was.midi, &was.words(false));
            stuck |= went == Some(false) && *told == Told::Sent;
        }
        same
    });
    for (card, unit) in wanted {
        if let Some((was, Told::Nothing | Told::Sent)) = units.get_mut(card) {
            was.clone_from(unit); // (what it is told when it is let go may have changed)
            continue;
        }
        let words = unit.words(true);
        let told = if unit.midi.is_empty() || words.is_empty() {
            Told::Nothing
        } else if say(&mut tell, &unit.midi, &words) == Some(true) {
            Told::Sent
        } else {
            Told::Lost(unit.midi.clone())
        };
        units.insert(card.clone(), (unit.clone(), told));
    }
    stuck
}

/// Of these units, those that are there: by their card, or by their MIDI. (A pedal is `real.rs`'s.)
fn there(units: &mut BTreeMap<String, Unit>, pedal: Option<String>, cards: &[String], outs: &[String]) {
    let cards: Vec<String> = cards.iter().map(|c| key(c)).collect();
    let pedal = pedal.map(|p| key(&p));
    units.retain(|card, u| {
        pedal.as_ref() != Some(card) && (cards.contains(card) || outs.iter().any(|o| plain(o) == plain(&u.midi)))
    });
}

/// What there is to warn of now: a pedal in use that hasn't said that it is silent, and the units in use, which
/// can't say it. Nothing: neither.
pub(super) fn twice(s: &State, daw: bool) -> String {
    let on = matches!(s.now, Now::On(_));
    let pedal = pedal_heard(&s.real, daw || s.through_pedal() && on);
    let units: Vec<&Told> = match daw {
        true => s.told.values().collect(),
        false => s.told.get(&key(&s.settings.sound.card)).filter(|_| on).into_iter().collect(),
    };
    warning(pedal, &units, daw)
}

/// Whether a pedal may be heard by itself. (One that another window has is for that window to warn of.)
fn pedal_heard(is: &real::Is, in_use: bool) -> bool {
    in_use && !is.silent && !is.text.is_empty() && is.text != real::ELSEWHERE
}

fn warning(pedal: bool, units: &[&Told], daw: bool) -> String {
    let pedal = pedal.then(|| {
        "Puede que oigas dos sonidos, el de tu pedalera y el de JS UltraRig, porque no ha quedado callada: bájale el \
         volumen y sube «Entrada» lo mismo."
            .to_string()
    });
    let guitar = if daw { "en tu DAW elige para la guitarra" } else { "en «La guitarra entra por» elige" };
    let unit = |told: &&Told| {
        let why = match told {
            Told::Nothing => "Vas a oír dos sonidos, el de tu multiefectos y el de JS UltraRig, si no lo callas en él: \
                              no se le ha mandado nada."
                .to_string(),
            Told::Sent => "Puede que oigas dos sonidos: a tu multiefectos se le ha mandado lo que pusiste, pero no hay \
                           forma de saber si ha hecho caso. Toca y escucha."
                .into(),
            Told::Lost(port) => format!(
                "Vas a oír dos sonidos, el de tu multiefectos y el de JS UltraRig, si no lo callas en él: no se ha \
                 podido hablar con «{port}» por MIDI."
            ),
        };
        format!("{why} Para callarlo, apaga su monitor directo o ponle un preset sin volumen, y {guitar} su entrada \
                 sin efectos (DI o «Dry»).")
    };
    pedal.into_iter().chain(units.iter().map(unit)).collect::<Vec<_>>().join(" ")
}

impl App {
    /// The units in use are told what their owners wrote, and those no longer in use what to hear then. (Inside a
    /// DAW, only `follow`'s thread may ask a Mac for its MIDI, for it to know what is plugged in later.)
    pub(super) fn tend_units(&self) {
        let mut units = lock(&self.units);
        // (what lets go of them all at the end may have been here already)
        let wanted = if self.over.load(Acquire) { Some(BTreeMap::new()) } else { self.wanted_units() };
        let Some(wanted) = wanted else { return };
        let stuck = keep_up(&mut units, &wanted, tell);
        let told = units.iter().map(|(card, (_, told))| (card.clone(), told.clone())).collect();
        drop(units);
        let mut s = self.lock();
        if s.told != told {
            s.told = told;
            self.tell(&mut s);
        }
        drop(s);
        if stuck {
            self.note("No se ha podido decir a tu multiefectos que vuelva a estar como antes: cámbialo en él.");
        }
    }

    /// The units in use now. In the app, the one that is its card; inside a DAW, those that are there, as the app has
    /// them (and not as the copy that the project keeps). None: it can't be said now.
    fn wanted_units(&self) -> Option<BTreeMap<String, Unit>> {
        if self.line.is_none() {
            let s = self.lock();
            let card = &s.settings.sound.card;
            // (one that couldn't be opened sounds by itself again; and a pedal is `real.rs`'s)
            let out = card.is_empty() || s.pedal.as_ref() == Some(card) || matches!(s.now, Now::Error(_));
            let unit = s.settings.units.get_key_value(&key(card)).filter(|(_, u)| u.on && !out);
            return Some(unit.map(|(card, u)| (card.clone(), u.clone())).into_iter().collect());
        }
        let file = match keep::insist(|| std::fs::read(self.store.apps(SETTINGS))) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(_) => return None,
        };
        let mut units = Settings::read(&file).units;
        units.retain(|_, u| u.on);
        // (the system isn't asked what it has where nothing is marked)
        if !units.is_empty() {
            there(&mut units, asio::pedal(), &asio::list(), &outs());
        }
        Some(units)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        sync::Mutex,
        time::{Duration, Instant},
    };

    /// The made-up MIDI outputs, and what has been told to them.
    pub static OUTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    pub static SAID: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(Vec::new());

    fn unit() -> Unit {
        let (take_program, leave_program, cc) = (Some(99), Some(0), Some(80));
        Unit { on: true, midi: "GT".into(), channel: 3, take_program, leave_program, cc, take_value: Some(127), ..Default::default() }
    }

    #[test]
    fn a_unit_is_told_when_it_is_taken_and_when_it_is_let_go() {
        assert_eq!(unit().words(true), [vec![0xc2, 99], vec![0xb2, 80, 127]]);
        assert_eq!(unit().words(false), [vec![0xc2, 0]]); // (no value for then: no controller)
        assert!(Unit::default().words(true).is_empty());

        // what comes of telling: None, the port isn't there
        let (went, said) = (Cell::new(None), RefCell::new(Vec::new()));
        let tell = |port: &str, m: &[u8]| {
            said.borrow_mut().push((port.to_string(), m.to_vec()));
            went.get()
        };
        let heard = || said.take().into_iter().map(|(port, m)| format!("{port} {m:02x?}")).collect::<Vec<_>>();
        let (mut units, mut wanted) = (Units::new(), BTreeMap::from([("card".to_string(), unit())]));
        let told = |units: &Units| units["card"].1.clone();

        assert!(!keep_up(&mut units, &wanted, tell));
        assert_eq!((told(&units), heard()), (Told::Lost("GT".into()), vec!["GT [c2, 63]".into()]));
        // it is told again until it gets it, and no more
        went.set(Some(true));
        keep_up(&mut units, &wanted, tell);
        assert_eq!((told(&units), heard().len()), (Told::Sent, 2));
        keep_up(&mut units, &wanted, tell);
        assert!(heard().is_empty());
        // what it is told when let go changes: nothing to say now; what it is told when taken: it is let go first
        wanted.get_mut("card").unwrap().leave_program = Some(5);
        keep_up(&mut units, &wanted, tell);
        assert!(heard().is_empty());
        wanted.get_mut("card").unwrap().take_program = Some(98);
        keep_up(&mut units, &wanted, tell);
        assert_eq!(heard(), ["GT [c2, 05]", "GT [c2, 62]", "GT [b2, 50, 7f]"]);
        // let go: and one that is busy is said to be stuck, but not one that has gone
        went.set(Some(false));
        assert!(keep_up(&mut units, &BTreeMap::new(), tell) && units.is_empty());
        assert_eq!(heard(), ["GT [c2, 05]"]);
        went.set(Some(true));
        keep_up(&mut units, &wanted, tell);
        went.set(None);
        assert!(!keep_up(&mut units, &BTreeMap::new(), tell) && units.is_empty());
        // without MIDI, nothing is said
        heard();
        wanted.get_mut("card").unwrap().midi.clear();
        keep_up(&mut units, &wanted, tell);
        assert_eq!((told(&units), keep_up(&mut units, &BTreeMap::new(), tell), heard().len()), (Told::Nothing, false, 0));
    }

    #[test]
    fn a_daw_finds_the_units_that_are_there() {
        let marked = |card: &str, midi: &str| (card.to_string(), Unit { midi: midi.into(), ..unit() });
        let all = BTreeMap::from([marked("GT1000", ""), marked("TankG", ""), marked("Other", "2- GT MIDI")]);
        let found = |pedal: Option<&str>, cards: &[&str], outs: &[&str]| {
            let mut units = all.clone();
            let [cards, outs] = [cards, outs].map(|n| n.iter().map(|s| s.to_string()).collect::<Vec<_>>());
            there(&mut units, pedal.map(String::from), &cards, &outs);
            units.into_keys().collect::<Vec<_>>()
        };
        assert!(found(None, &[], &[]).is_empty());
        assert_eq!(found(None, &["2- GT-1000"], &["GT MIDI"]), ["GT1000", "Other"]);
        assert!(found(Some("Tank-G"), &["Tank-G"], &[]).is_empty()); // (that one is `real.rs`'s)
        assert_eq!(found(None, &["Tank-G"], &[]), ["TankG"]);
    }

    #[test]
    fn a_plugin_takes_the_units_of_the_app_and_lets_them_go() {
        let _one = lock(&crate::app::tests::ONE);
        let folder = std::env::temp_dir().join(format!("js-ultrarig-unidad-{}", std::process::id()));
        let [app, mine] = ["app", "proyecto"].map(|f| folder.join(f).join("datos"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&mine).unwrap();
        // the app's settings, and not the project's: one that is there by its MIDI, and one that isn't
        let marked = |card: &str, midi: &str| (card.to_string(), Unit { midi: midi.into(), ..unit() });
        let units = BTreeMap::from([marked("GT1000", "GT"), marked("Otro", "Nadie")]);
        std::fs::write(app.join(SETTINGS), Settings { units, ..Default::default() }.file()).unwrap();
        *lock(&OUTS) = vec!["2- GT".into()]; // (Windows' number, for one in another USB port)
        let heard = || std::mem::take(&mut *lock(&SAID));
        let gt = |m: &[u8]| ("2- GT".to_string(), m.to_vec());

        let store = crate::store::Store::project(mine, app);
        let plugin = App::begin(&folder.join("proyecto"), store, Some(Mutex::default())).unwrap();
        let began = Instant::now();
        while plugin.lock().told.is_empty() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(heard(), [gt(&[0xc2, 99]), gt(&[0xb2, 80, 127])]);
        assert!(twice(&plugin.lock(), true).contains("dos sonidos"));
        plugin.end();
        assert_eq!(heard(), [gt(&[0xc2, 0])]);
        lock(&OUTS).clear();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_app_takes_the_unit_that_is_its_card_and_lets_it_go() {
        let _one = lock(&crate::app::tests::ONE);
        let folder = std::env::temp_dir().join(format!("js-ultrarig-suelta-{}", std::process::id()));
        let data = folder.join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let sound = crate::app::first("GT-1000");
        let units = BTreeMap::from([("GT1000".to_string(), unit())]);
        let settings = Settings { sound, units, chosen: true, check: false, ..Default::default() };
        std::fs::write(data.join(SETTINGS), settings.file()).unwrap();
        // (no card is opened: that one was the end of the last time)
        let barred = r#"[{"what":"tarjeta","with":"GT-1000","ends":0,"trying":true}]"#;
        std::fs::write(data.join(crate::app::GUARD), barred).unwrap();

        let app = App::start(&folder).unwrap();
        let until = |what: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !what() {
                assert!(began.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&|| matches!(app.lock().now, Now::Error(_)));
        until(&|| lock(&app.units).is_empty());
        *lock(&OUTS) = vec!["GT".into()];
        lock(&SAID).clear();
        let heard = || std::mem::take(&mut *lock(&SAID)).into_iter().map(|(_, m)| m).collect::<Vec<_>>();
        // the card is said to be well or not, and who looks every so often does the rest
        let card = |now: Now, words: &[Vec<u8>]| {
            app.lock().now = now;
            until(&|| lock(&SAID).len() >= words.len());
            assert_eq!(heard(), words);
        };
        card(Now::Off, &unit().words(true));
        card(Now::Error("x".into()), &unit().words(false));
        card(Now::Off, &unit().words(true));
        app.guard.over(crate::app::CARD);
        let mut choice = crate::app::first("GT-1000");
        crate::sound::Owner::may_open(app, &mut choice).unwrap();
        assert!(choice.unit); // (so it is tried for an echo)
        app.end();
        assert_eq!(heard(), unit().words(false));
        lock(&OUTS).clear();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn it_is_warned_of_while_both_may_be_heard() {
        let tells = [(Told::Nothing, "no se le ha mandado nada"), (Told::Sent, "no hay forma de saber"),
                     (Told::Lost("GT".into()), "con «GT» por MIDI")];
        for (told, words) in &tells {
            for daw in [false, true] {
                let said = warning(false, &[told], daw);
                assert!(said.contains("dos sonidos") && said.contains(words) && said.contains("sin efectos"), "{said}");
            }
        }
        assert_eq!(warning(false, &[], false), "");
        assert!(warning(true, &[], false).contains("tu pedalera"));
        // a pedal: while it is in use and hasn't said that it is silent
        let is = |silent, text: &str| real::Is { silent, text: text.into(), ..Default::default() };
        assert!(pedal_heard(&is(false, "La pedalera no contesta."), true));
        for (silent, text, in_use) in [(true, "x", true), (false, "x", false), (false, "", true), (false, real::ELSEWHERE, true)] {
            assert!(!pedal_heard(&is(silent, text), in_use), "{silent} {text} {in_use}");
        }
    }
}
