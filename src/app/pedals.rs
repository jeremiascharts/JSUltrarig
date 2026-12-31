// The pedals that are on, and their banks. A pedal is switched on beside the one that plays in its
// place and takes that place once it is ready, so changing its bank is a moment of silence and no
// more. A bank's file is of one pedal alone from before it is read until after it was last written.
use super::*;
use crate::{
    firmware::TOP,
    keep::Memory,
    migrate, nam,
    port::{At, Device, Port, Say},
    rack::Player,
    rig::Rig,
    settings::{Left, Nam, PerPreset, Pick, PRESETS},
};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    process::Command,
    sync::mpsc::Receiver,
};

/// How long somebody waits for a bank that another one has.
const PATIENCE: Duration = Duration::from_secs(10);
/// And for what a pedal has just saved to be in its bank.
const WRITTEN: Duration = Duration::from_secs(5);

/// A pedal that is on, with its bank. It leaves it written when it goes, however it goes.
pub struct On {
    rig: Rig,
    keeper: Arc<Keeper>,
    hold: Option<Hold>,
}

impl Drop for On {
    fn drop(&mut self) {
        if let Some((hold, at)) = self.hold.as_ref().zip(self.rig.place()) {
            hold.left_at(at);
        }
        self.rig.keep(true);
        if self.keeper.finish().is_ok() {
            return;
        }
        // (no room in the disk, or something has the file. What went wrong is said by the keeper, and
        // what was saved isn't given up: until it is written, nobody else has that bank)
        if let Some(hold) = self.hold.take() {
            let keeper = self.keeper.clone();
            let _ = std::thread::Builder::new().name("guardado".into()).spawn(move || hold.write_later(&keeper));
        }
    }
}
impl Device for On {
    fn hear(&mut self, say: Say) {
        self.rig.hear(say)
    }
    fn said(&mut self, to: &mut Vec<u8>) {
        self.rig.said(to)
    }
}
impl Player for On {
    fn block(&mut self, input: &[i32], out: &mut Vec<i32>) -> Result<(), String> {
        self.rig.block(input, out)
    }
    fn owes(&self) -> bool {
        self.rig.owes()
    }
}

/// Somebody has a bank.
pub struct Held {
    number: usize,
    version: String,
    bank: String,
    keeper: Option<Arc<Keeper>>,
}
impl Held {
    fn is(&self, version: &str, bank: &str) -> bool {
        self.version == version && self.bank == bank
    }
}

/// Until this goes. (Never with the state locked: it needs it.)
struct Hold(&'static App, usize);
impl Hold {
    /// Where the pedal that has the bank was when it went off. (Its editor only asks while it is in sight, and a
    /// footswitch may have moved it since.)
    fn left_at(&self, at: At) {
        let mut s = self.0.lock();
        let Some(bank) = s.held.iter().find(|h| h.number == self.1).map(|h| h.bank.clone()) else { return };
        if let Some(p) = s.pedals.iter_mut().find(|p| p.bank == bank && p.is == Is::On && p.at != at) {
            p.at = at;
            self.0.keep(&mut s);
        }
    }
    /// What a pedal that has gone couldn't write, until it is written, or the app is closed. (It takes
    /// all of this, not a part: the bank is free when it ends, and no sooner.)
    fn write_later(self, keeper: &Keeper) {
        let last = || self.0.over.load(Relaxed) || keeper.in_vain();
        loop {
            let began = Instant::now();
            while began.elapsed() < keep::RETRY_LATER && !last() {
                std::thread::sleep(Duration::from_millis(50));
            }
            let last = last();
            match keeper.again() {
                Ok(done) => return self.0.say(false, &done),
                Err(_) if last => return,
                Err(_) => {}
            }
        }
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.held.retain(|h| h.number != self.1);
        self.0.news.notify_all();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Is {
    Starting,
    On,
    Failed,
}

/// What there is in a place, or on its way there: which start of the pedal it was, and with what.
struct Plays {
    turn: usize,
    version: String,
    bank: String,
}

/// A NAM slot.
struct Capture {
    id: usize,
    its: Nam,
    /// Its files as they were last read, all of them, so that going from one preset to another reads nothing.
    // shortcut: those of every bank; with dozens in one slot, read only those of the bank that is on.
    read: Vec<Read>,
    /// What the automation of the project that it is in says of its switch. It isn't saved.
    daw: Option<bool>,
}
/// One of them: the number by which it plays, and why it can't if it can't.
struct Read {
    number: usize,
    file: String,
    error: String,
}
impl Capture {
    /// `pick`, with the switch as the project has it: over what is remembered, and never in its place.
    fn asked(&self, mut pick: Pick) -> Pick {
        pick.set.on = self.daw.unwrap_or(pick.set.on);
        pick
    }
    /// What has been read does `now`: its file plays, and the others don't. Nothing changes while its file is
    /// still to be read.
    fn play(&self, place: usize, now: &Pick, orders: &Sender<Order<On>>) {
        if self.read.iter().any(|r| r.file == now.file) {
            for r in &self.read {
                let set = nam::Set { on: now.set.on && r.file == now.file, ..now.set };
                let _ = orders.send(Order::NamSet(place, r.number, set));
            }
        }
    }
}

pub struct Pedal {
    id: usize,
    /// Its place among those that play. They are always in that order.
    pub place: usize,
    bank: String,
    is: Is,
    /// Why it isn't on.
    text: String,
    level: i32,
    pan: i32,
    late: i32,
    at: At,
    /// Its chain is that of the one before it, going on.
    chain: bool,
    /// The preset in `at` was picked from the list: it is loaded as it is switched on, even the first.
    chosen: bool,
    /// The NAM captures at its input, and the last time they were read.
    nam: Vec<Capture>,
    reading: usize,
    /// What those do, and their gate, change with the preset and the scene.
    follow: bool,
    gate: PerPreset<nam::Gate>,
    /// Its last start, and what puts an end to it.
    turn: usize,
    pub stop: Arc<AtomicBool>,
    plays: Option<Plays>,
}

impl Pedal {
    pub fn left(&self) -> Left {
        let Self { level, pan, late, at, chain, follow, .. } = *self;
        let nam = self.nam.iter().map(|c| c.its.clone()).collect();
        Left { bank: self.bank.clone(), level, pan, late, at, chain, nam, follow, gate: self.gate.clone() }
    }
    /// What one of its slots has for where it is now; what it does there; and what their gate does.
    fn has(&self, c: &Capture) -> Pick {
        c.its.picks.get(self.follow, &self.bank, self.at)
    }
    fn does(&self, c: &Capture) -> Pick {
        c.asked(self.has(c))
    }
    fn gate_does(&self) -> nam::Gate {
        self.gate.get(self.follow, &self.bank, self.at)
    }
    /// Its captures and their gate do what they are to where it is now.
    fn sync(&self, orders: &Sender<Order<On>>) {
        for c in &self.nam {
            c.play(self.place, &self.does(c), orders);
        }
        let _ = orders.send(Order::NamGate(self.place, self.gate_does()));
    }
    /// The files of its captures that nothing is wrong with.
    pub fn playing(&self) -> impl Iterator<Item = String> + '_ {
        let read = self.nam.iter().flat_map(|c| &c.read);
        read.filter(|r| r.error.is_empty()).map(|r| r.file.clone())
    }
    /// `again`: how many times a version was installed over itself. Its page isn't the one it was.
    pub fn seen(&self, (url, version): &(String, String), again: usize) -> Value {
        let again = if again > 0 { format!("&n={again}") } else { String::new() };
        let gate = self.gate_does();
        json!({
            "id": self.id,
            "url": format!("{url}?v={version}{again}"),
            "bank": self.bank,
            "state": match self.is { Is::Starting => "starting", Is::On => "on", Is::Failed => "failed" },
            "level": self.level,
            "pan": self.pan,
            "late": self.late,
            "chain": self.chain,
            "text": self.text,
            "at": self.at,
            "follow": self.follow,
            "gate": { "on": gate.on, "db": gate.db },
            "nam": self.nam.iter().map(|c| {
                let Pick { file, set } = self.does(c);
                let name = file.strip_suffix(".nam").unwrap_or(&file);
                let error = c.read.iter().find(|r| r.file == file).map_or("", |r| &r.error);
                json!({ "id": c.id, "file": file, "name": name, "on": set.on, "in": set.input, "out": set.output,
                        "error": error, "varies": !c.its.picks.banks.is_empty() })
            }).collect::<Vec<_>>(),
        })
    }
}

/// What a bank's file has in it.
pub fn read_bank(path: &Path) -> Result<Memory, String> {
    let file = keep::insist(|| std::fs::read(path)).map_err(|e| format!("No se pudo leer el banco: {e}"))?;
    Ok(keep::decode(&file).ok_or("El banco está dañado.")?)
}

/// What its output is multiplied by. `pan` is a balance: in the middle both sides are as they were.
fn gains(level: i32, pan: i32) -> rack::Gains {
    let all = if level <= *settings::LEVEL.start() { 0. } else { 10f32.powf(level as f32 / 20.) };
    [pan, -pan].map(|away| all * (1. - away.max(0) as f32 / 100.))
}

/// `memory` for a version whose program ends at `start`. One of a newer version isn't understood
/// by an older one, whose program ends before.
pub fn fit(memory: Memory, start: usize) -> Result<Memory, String> {
    if memory.start > start {
        return Err("Ese banco es de una versión de UltraRig más nueva que la que está en uso.".into());
    }
    carry(memory, start)
}

/// The same when that version isn't an older one, wherever its program ends.
pub fn carry(memory: Memory, start: usize) -> Result<Memory, String> {
    if memory.start == start {
        return Ok(memory);
    }
    if !migrate::knows(start) || !migrate::knows(memory.start) {
        return Err("Esta versión de UltraRig guarda los presets en otro sitio, y JS UltraRig aún no \
                    sabe pasarlos.".into());
    }
    Ok(Memory { start, bytes: migrate::migrate(&memory.bytes, memory.start, start) })
}

/// As a pedal is when UltraRig has just been installed in it.
pub fn blank(start: usize) -> Memory {
    Memory { start, bytes: vec![0xff; TOP - start] }
}

fn gone() -> String {
    "Esa pedalera ya no está.".into()
}

impl State {
    /// The automation goes by number: each capture takes what is said of its own, and does it.
    fn number_captures(&mut self, orders: &Sender<Order<On>>) {
        let mut said = self.daw.into_iter();
        for p in &mut self.pedals {
            p.nam.iter_mut().for_each(|c| c.daw = said.next().flatten());
            p.sync(orders);
        }
    }
    fn find(&self, id: usize) -> Result<usize, String> {
        self.pedals.iter().position(|p| p.id == id).ok_or_else(gone)
    }
    /// The pedal that has a bank, or is going to, counting from 1.
    fn owner(&self, bank: &str) -> Option<usize> {
        self.pedals.iter().position(|p| p.bank == bank).map(|i| i + 1)
    }
    /// A place for one more: after the others if there is room, so what comes later in the chain is
    /// later in the list too.
    fn room(&self, most: usize) -> Option<usize> {
        let taken = |i: &usize| self.pedals.iter().any(|p| p.place == *i);
        let after = self.pedals.iter().map(|p| p.place + 1).max().unwrap_or(0);
        (after..most).next().or_else(|| (0..most).rev().find(|i| !taken(i)))
    }
    pub(super) fn memory(&self) -> Result<usize, String> {
        Ok(self.firmware.as_ref().ok_or("Instala primero UltraRig.")?.memory)
    }
    /// The captures of the pedal number `i` and their gate do in its bank what `of` says (`Left::of`). It gets the
    /// slots that it lacks, off in its other banks, and those that it has more are off in this one.
    fn take(&mut self, i: usize, of: &Left) {
        if of.nam.is_empty() && self.pedals[i].nam.is_empty() {
            return;
        }
        let off = |mut pick: Pick| {
            pick.set.on = false;
            pick
        };
        // (one that never had any has had nothing to untick)
        let had = !self.pedals[i].nam.is_empty() || !self.pedals[i].gate.banks.is_empty();
        for n in of.nam.iter().skip(self.pedals[i].nam.len()) {
            let picks = PerPreset { base: off(n.picks.base.clone()), ..Default::default() };
            let id = self.number();
            self.pedals[i].nam.push(Capture { id, its: Nam { picks }, read: Vec::new(), daw: None });
        }
        let p = &mut self.pedals[i];
        for (k, c) in p.nam.iter_mut().enumerate() {
            let its = match of.nam.get(k) {
                Some(n) => n.picks.all(true, &of.bank),
                None => {
                    let off = off(c.its.picks.base.clone());
                    (-1..PRESETS).map(|n| ([n, 0], off.clone())).collect()
                }
            };
            c.its.picks.banks.insert(p.bank.clone(), its);
        }
        p.gate.banks.insert(p.bank.clone(), of.gate.all(true, &of.bank));
        // (and it is said: its other banks change with it)
        if !std::mem::replace(&mut p.follow, true) && had {
            let said = "«Cambiar con el preset y la escena» vuelve a estar marcado en esta pedalera: cada banco suena \
                        otra vez con lo que tenía en cada preset.";
            self.notes.push((false, said.into()));
        }
    }
    /// What every pedal remembers of the presets of a bank goes by another name (`stays`: by that one too).
    fn rename_memory(&mut self, from: &str, to: &str, stays: bool) {
        for p in &mut self.pedals {
            p.gate.rename(from, to, stays);
            p.nam.iter_mut().for_each(|c| c.its.picks.rename(from, to, stays));
        }
    }
}

impl App {
    // ---- Their banks' files

    fn hold(&'static self, version: &str, bank: &str, stop: &AtomicBool) -> Result<Hold, String> {
        let began = Instant::now();
        let mut s = self.lock();
        while s.held.iter().any(|h| h.is(version, bank)) {
            if stop.load(Relaxed) {
                return Err("Detenido.".into());
            }
            if began.elapsed() > PATIENCE {
                return Err(format!("El banco «{bank}» todavía se está guardando. Vuelve a elegirlo."));
            }
            s = self.wait(s);
        }
        let number = s.number();
        s.held.push(Held { number, version: version.into(), bank: bank.into(), keeper: None });
        Ok(Hold(self, number))
    }

    /// Until something changes, or a moment has passed.
    pub(super) fn wait<'a>(&self, s: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.news.wait_timeout(s, Duration::from_millis(50)).unwrap_or_else(PoisonError::into_inner).0
    }

    /// Nobody has any bank for which `which`, or else the time is over.
    pub(super) fn free(&self, which: impl Fn(&Held) -> bool) -> Result<(), String> {
        let began = Instant::now();
        let mut s = self.lock();
        while s.held.iter().any(&which) {
            if began.elapsed() > PATIENCE {
                return Err("Un banco tarda demasiado en guardarse. Vuelve a intentarlo.".into());
            }
            s = self.wait(s);
        }
        Ok(())
    }

    /// The first bank that no pedal has, or else a new one.
    fn some_bank(&self, s: &mut State) -> Result<String, String> {
        if let Some(b) = s.banks.iter().find(|b| s.owner(b).is_none()) {
            return Ok(b.clone());
        }
        let version = s.settings.version.clone();
        let free = |b: &String| !s.banks.iter().any(|had| had.eq_ignore_ascii_case(b));
        let name = (2..).map(|n| format!("Banco {n}")).find(free).unwrap_or_default();
        let name = self.store.create(&version, &name, &blank(s.memory()?))?;
        s.banks = self.store.banks(&version);
        Ok(name)
    }

    /// Where the chain of the pedal number `i` goes on: the bank named after its own, as it was left
    /// the last time, or an empty one.
    fn its_next_bank(&self, s: &mut State, i: usize) -> Result<String, String> {
        // (with room for the rest in the 40 letters of a name)
        let of: String = s.pedals[i].bank.split(" (sigue").next().unwrap_or_default().chars().take(29).collect();
        for n in 1.. {
            let name = if n == 1 { format!("{of} (sigue)") } else { format!("{of} (sigue {n})") };
            match s.banks.iter().find(|b| b.to_lowercase() == name.to_lowercase()) {
                Some(b) if s.owner(b).is_none() => return Ok(b.clone()),
                Some(_) => {}
                None => {
                    let version = s.settings.version.clone();
                    let name = self.store.create(&version, &name, &blank(s.memory()?))?;
                    s.banks = self.store.banks(&version);
                    return Ok(name);
                }
            }
        }
        unreachable!()
    }

    // ---- On and off

    /// The pedals of the last time, or the first one, with the version that was in use.
    pub(super) fn first_pedals(&'static self) {
        let mut s = self.lock();
        let last = s.settings.pedals.clone();
        let lost = last.into_iter().map(|left| self.one_more(&mut s, left)).filter(Option::is_none).count();
        if lost > 0 {
            s.notes.push((true, format!("Este equipo puede con {} pedaleras: faltan {lost} de las que había.", self.most)));
        }
        if s.pedals.is_empty() {
            self.one_more(&mut s, Left::default());
        }
        let last = s.settings.version.clone();
        let version = s.installed.iter().find(|v| **v == last).or(s.installed.first()).cloned();
        drop(s);
        if let Some(Err(e)) = version.map(|v| self.use_version(&v)) {
            self.lock().error = e;
        }
    }

    /// A pedal with nothing in it yet. None: there is no room.
    fn one_more(&'static self, s: &mut State, left: Left) -> Option<usize> {
        let place = s.room(self.most)?;
        if s.editors[place].0.is_empty() {
            let page = move |name: &str| {
                let version = self.lock().editors[place].1.clone();
                self.store.page(&version, name)
            };
            match editor::start(place, &self.key, self.ports[place], page) {
                Ok(url) => s.editors[place].0 = url,
                Err(e) => s.notes.push((true, e)),
            }
        }
        let id = s.number();
        let nam: Vec<_> = left.nam.into_iter().map(|its| Capture { id: s.number(), its, read: Vec::new(), daw: None }).collect();
        let captures = !nam.is_empty();
        s.pedals.push(Pedal {
            id,
            place,
            bank: left.bank,
            is: Is::Starting,
            text: String::new(),
            level: left.level,
            pan: left.pan,
            late: left.late,
            at: left.at,
            chain: left.chain,
            chosen: false,
            nam,
            reading: 0,
            follow: left.follow,
            gate: left.gate,
            turn: 0,
            stop: Arc::default(),
            plays: None,
        });
        s.pedals.sort_by_key(|p| p.place);
        // (inside a DAW, for the parameters to know where it is, and to be taken where they say)
        self.ports[place].follow(left.follow || self.in_daw());
        let i = s.pedals.iter().position(|p| p.id == id);
        if let Some(i) = i.filter(|_| captures) {
            self.read_captures(s, i);
        }
        i
    }

    // ---- The NAM captures at their inputs

    fn slot(&self, id: usize, name: &str, set: nam::Set) -> Result<nam::Slot, String> {
        let file = keep::insist(|| std::fs::read(self.store.nam(name)));
        let file = file.map_err(|_| format!("No se encuentra el archivo «{name}»."))?;
        nam::Slot::load(id, &file, set)
    }

    /// Reads the captures of the pedal number `i`, and puts them at its input once they are all read.
    fn read_captures(&'static self, s: &mut State, i: usize) {
        let turn = s.number();
        s.pedals[i].reading = turn;
        let files = |c: &Capture| c.its.files().into_iter().map(String::from).collect::<Vec<_>>();
        let slots: Vec<_> = s.pedals[i].nam.iter().map(|c| (c.id, files(c))).collect();
        let list: Vec<(usize, Vec<_>)> =
            slots.into_iter().map(|(id, its)| (id, its.into_iter().map(|file| (s.number(), file)).collect())).collect();
        s.loading += 1;
        let run = move || {
            let read: Vec<_> = list.into_iter().map(|(id, its)| {
                let load = |(number, file): (usize, String)| {
                    let slot = self.slot(number, &file, nam::Set::default());
                    (number, file, slot)
                };
                (id, its.into_iter().map(load).collect::<Vec<_>>())
            }).collect();
            let mut s = self.lock();
            s.loading -= 1;
            // (none: it has gone, or they are being read again, as they are now)
            let Some(i) = s.pedals.iter().position(|p| p.reading == turn) else { return };
            let p = &mut s.pedals[i];
            let mut chain = nam::Chain::default();
            for (id, its) in read {
                let Some(c) = p.nam.iter_mut().find(|c| c.id == id) else { continue };
                // (a hand may have moved it meanwhile, or the pedal may have moved)
                let now = c.asked(c.its.picks.get(p.follow, &p.bank, p.at));
                c.read = its.into_iter().map(|(number, file, slot)| {
                    let error = match slot {
                        Ok(mut slot) => {
                            slot.set(nam::Set { on: now.set.on && file == now.file, ..now.set });
                            chain.0.push(slot);
                            String::new()
                        }
                        Err(e) => e,
                    };
                    Read { number, file, error }
                }).collect();
            }
            chain.gate(p.gate_does());
            let _ = self.orders.send(Order::Nam(p.place, Box::new(chain)));
            self.tell(&mut s);
        };
        let thread = std::thread::Builder::new().name("capturas".into()).stack_size(8 << 20);
        if let Err(e) = thread.spawn(run) {
            s.loading -= 1;
            s.notes.push((true, format!("El sistema no deja leer las capturas: {e}")));
        }
    }

    /// A capture from a .nam file: one more at the end of the pedal's, or else the one of `slot`.
    pub fn add_nam(&'static self, id: usize, name: &str, file: &[u8], slot: Option<usize>) -> Result<(), String> {
        // (tried before it is kept)
        nam::Slot::load(0, file, nam::Set::default()).map_err(|e| format!("{name}: {e}"))?;
        let name = self.store.add_nam(name, file)?;
        let captures = self.store.nams();
        let mut s = self.lock();
        s.captures = captures;
        let i = if let Some(slot) = slot {
            let (i, k) = Self::find_nam(&s, id, slot)?;
            Self::choose(&mut s.pedals[i], k, name);
            i
        } else {
            let (i, id) = (s.find(id)?, s.number());
            if s.pedals[i].nam.is_empty() {
                // (the first one: from now on each preset has its own captures)
                s.pedals[i].follow = true;
                self.ports[s.pedals[i].place].follow(true);
                self.look_where(&mut s);
            }
            let p = &mut s.pedals[i];
            // (one that is added to a pedal that follows plays where it is, and nowhere else)
            let mut picks = PerPreset { base: Pick { file: name.clone(), ..Default::default() }, ..Default::default() };
            picks.put(p.follow, &p.bank, p.at, Pick { file: name, set: nam::Set { on: true, input: 0, output: 0 } });
            p.nam.push(Capture { id, its: Nam { picks }, read: Vec::new(), daw: None });
            i
        };
        s.number_captures(&self.orders);
        self.read_captures(&mut s, i);
        self.keep(&mut s);
        Ok(())
    }

    /// A capture from a .nam file that goes to the list and into no slot, to be chosen from.
    pub fn list_nam(&self, name: &str, file: &[u8]) -> Result<(), String> {
        nam::Slot::load(0, file, nam::Set::default()).map_err(|e| format!("{name}: {e}"))?;
        self.store.list_nam(name, file)?;
        let captures = self.store.nams();
        let mut s = self.lock();
        s.captures = captures;
        self.tell(&mut s);
        Ok(())
    }

    /// Another file in the slot number `k`, where the pedal is (in every preset if it doesn't follow them).
    fn choose(p: &mut Pedal, k: usize, file: String) {
        let set = p.has(&p.nam[k]).set;
        p.nam[k].its.picks.put(p.follow, &p.bank, p.at, Pick { file, set });
    }

    /// Another of the captures there are goes into a slot, that keeps its settings. One that can't be played leaves
    /// it as it is.
    pub fn use_nam(&'static self, id: usize, slot: usize, name: &str) -> Result<(), String> {
        if !settings::nam_file(name) {
            return Err("Esa captura ya no está.".into());
        }
        self.slot(0, name, nam::Set::default())?; // (tried before it takes the other's place)
        let mut s = self.lock();
        let (i, k) = Self::find_nam(&s, id, slot)?;
        Self::choose(&mut s.pedals[i], k, name.into());
        // (one that is read already, for another preset, plays at once)
        let ready = s.loading == 0 && s.pedals[i].nam[k].read.iter().any(|r| r.file == name && r.error.is_empty());
        if ready {
            s.pedals[i].sync(&self.orders);
        } else {
            self.read_captures(&mut s, i);
        }
        self.keep(&mut s);
        Ok(())
    }

    fn find_nam(s: &State, id: usize, slot: usize) -> Result<(usize, usize), String> {
        let i = s.find(id)?;
        let k = s.pedals[i].nam.iter().position(|c| c.id == slot);
        Ok((i, k.ok_or("Esa captura ya no está.")?))
    }

    /// What it does from now on: where the pedal is, if it follows it.
    pub fn set_nam(&self, id: usize, slot: usize, on: Option<bool>, input: Option<i32>, output: Option<i32>) -> Result<(), String> {
        let mut s = self.lock();
        let (i, k) = Self::find_nam(&s, id, slot)?;
        // (its switch is the hand's again)
        if on.is_some() {
            let number = k + s.pedals[..i].iter().map(|p| p.nam.len()).sum::<usize>();
            if let Some(said) = s.daw.get_mut(number) {
                *said = None;
            }
        }
        let p = &mut s.pedals[i];
        let Pick { file, set: was } = p.has(&p.nam[k]);
        let (input, output) = (input.unwrap_or(was.input), output.unwrap_or(was.output));
        let set = nam::Set { on: on.unwrap_or(was.on), input, output };
        p.nam[k].its.picks.put(p.follow, &p.bank, p.at, Pick { file, set });
        p.nam[k].daw = p.nam[k].daw.filter(|_| on.is_none());
        p.nam[k].play(p.place, &p.does(&p.nam[k]), &self.orders);
        self.keep(&mut s);
        Ok(())
    }

    pub fn set_gate(&self, id: usize, on: Option<bool>, db: Option<i32>) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        let p = &mut s.pedals[i];
        let was = p.gate_does();
        let gate = nam::Gate { on: on.unwrap_or(was.on), db: db.unwrap_or(was.db) };
        p.gate.put(p.follow, &p.bank, p.at, gate);
        let _ = self.orders.send(Order::NamGate(p.place, gate));
        self.keep(&mut s);
        Ok(())
    }

    /// Whether its captures and their gate change with the preset and the scene. Switched off, they do in all of them
    /// what they did before (`base`), and what each has of its own stays for the next time.
    pub fn follow_nam(&self, id: usize, on: bool) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        let p = &mut s.pedals[i];
        if !on {
            // (one that plays here and is off with nothing of its own, having been added in a preset, goes on
            // playing: in all of them)
            for k in 0..p.nam.len() {
                let now = p.has(&p.nam[k]);
                if now.set.on && !p.nam[k].its.picks.base.set.on {
                    p.nam[k].its.picks.base = now;
                }
            }
        }
        p.follow = on;
        self.ports[p.place].follow(on || self.in_daw());
        p.sync(&self.orders);
        self.keep(&mut s);
        Ok(())
    }

    /// What the project's automation says of the switch of the capture number `k`, counting along the pedals.
    /// Nothing, if there is none.
    pub fn daw_nam(&self, k: usize, on: bool) {
        let mut s = self.lock();
        if let Some(said) = s.daw.get_mut(k) {
            *said = Some(on);
            s.number_captures(&self.orders);
            self.tell(&mut s);
        }
    }

    /// Where the parameters that a project automates are, as the plugin reads it: the preset and the scene of
    /// the first pedal (0: none), how many captures there are and, as bits, which of the first eight play. None:
    /// not yet, something is on its way.
    // shortcut: with several pedals at different places, the parameters show the first one's: one set of
    // parameters for each, if somebody automates them apart.
    pub fn daw_report(&self) -> Option<String> {
        if self.ports.iter().any(|p| p.going()) || !self.all_on() {
            return None;
        }
        let s = self.lock();
        let [preset, scene] = s.pedals.first()?.at.map(|v| v + 1);
        let (mut n, mut bits) = (0, 0);
        for (p, c) in s.pedals.iter().flat_map(|p| p.nam.iter().map(move |c| (p, c))).take(8) {
            bits |= u32::from(p.does(c).set.on) << n;
            n += 1;
        }
        Some(format!("p {preset} {scene} {n} {bits}"))
    }

    /// The capture goes one place towards the guitar.
    pub fn up_nam(&'static self, id: usize, slot: usize) -> Result<(), String> {
        let mut s = self.lock();
        let (i, k) = Self::find_nam(&s, id, slot)?;
        if k > 0 {
            s.pedals[i].nam.swap(k, k - 1);
            s.number_captures(&self.orders);
            self.read_captures(&mut s, i);
            self.keep(&mut s);
        }
        Ok(())
    }

    pub fn remove_nam(&'static self, id: usize, slot: usize) -> Result<(), String> {
        let mut s = self.lock();
        let (i, k) = Self::find_nam(&s, id, slot)?;
        s.pedals[i].nam.remove(k);
        s.number_captures(&self.orders);
        self.read_captures(&mut s, i);
        self.keep(&mut s);
        Ok(())
    }

    /// A bank that came with its captures, between the app and a project, gives them to the first pedal that has it.
    // shortcut: its note goes before the settings are written, a few seconds later: killed in between, it is brought
    // once more.
    fn welcome(&'static self, s: &mut State, i: usize) {
        let bank = s.pedals[i].bank.clone();
        let note = self.store.captures_of(&s.settings.version, &bank);
        let Ok(file) = std::fs::read(&note) else { return };
        if let Some(of) = Settings::read(&file).pedals.first() {
            s.take(i, of);
            s.number_captures(&self.orders);
            self.ports[s.pedals[i].place].follow(s.pedals[i].follow || self.in_daw());
            self.read_captures(s, i);
            self.keep(s);
        }
        let _ = std::fs::remove_file(note);
        // (and what an update copied to other versions: what pedals remember of a bank is for all of them)
        for other in s.installed.iter().map(|v| self.store.captures_of(v, &bank)) {
            if std::fs::read(&other).is_ok_and(|its| its == file) {
                let _ = std::fs::remove_file(other);
            }
        }
    }

    /// Switches the pedal number `i` on with its bank, whatever it was doing.
    fn boot(&'static self, s: &mut State, i: usize) {
        let Some(firmware) = s.firmware.clone() else { return };
        self.welcome(s, i);
        let (version, turn) = (s.settings.version.clone(), s.number());
        let p = &mut s.pedals[i];
        p.stop.store(true, Relaxed);
        p.stop = Arc::default();
        (p.turn, p.is) = (turn, Is::Starting);
        p.text.clear();
        let (bank, at, chain, stop) = (p.bank.clone(), p.at, p.chain, p.stop.clone());
        let chosen = std::mem::take(&mut p.chosen);
        if p.plays.is_none() {
            s.editors[p.place].1 = version.clone();
        }
        let run = move || {
            let start = || self.switch_on(&firmware, &version, &bank, at, (chain, chosen), stop);
            let on = catch_unwind(AssertUnwindSafe(start));
            let on = on.unwrap_or_else(|_| Err("UltraRig hizo algo que no se esperaba.".into()));
            self.ready(Plays { turn, version, bank }, on);
        };
        let thread = std::thread::Builder::new().name("encendido".into()).stack_size(8 << 20);
        if let Err(e) = thread.spawn(run) {
            let p = &mut s.pedals[i];
            (p.is, p.text) = (Is::Failed, format!("El sistema no deja encenderla: {e}"));
        }
        self.keep(s);
    }

    fn switch_on(
        &'static self,
        firmware: &Firmware,
        version: &str,
        bank: &str,
        [preset, scene]: At,
        // (whether it goes on a chain, and whether that preset was picked: the first one is loaded only if so)
        (chain, chosen): (bool, bool),
        stop: Arc<AtomicBool>,
    ) -> Result<On, String> {
        let hold = self.hold(version, bank, &stop)?;
        let path = self.store.bank(version, bank);
        let (memory, note) = keep::open(&path)?;
        self.fail(&note);
        // (a bank has its file from the start: what is saved in an empty one would take its place)
        if memory.is_none() && note.is_empty() {
            return Err(format!("No se encuentra el archivo del banco «{bank}». ¿Lo has movido de su carpeta?"));
        }
        let memory = memory.map(|m| fit(m, firmware.memory)).transpose()?;
        let mut rig = Rig::power_on(firmware, memory.as_ref().map(|m| &m.bytes[..]), stop)?;
        // (one that isn't there any more: it stays in the first)
        for (what, n) in [("PLOAD", preset), ("SNAP", scene)] {
            // (a chain that goes on asks for the first too, to know whether there is one)
            if n > 0 || what == "PLOAD" && (chain || chosen) {
                let said = rig.command(&format!("{what} {n}"))?;
                // (nothing saved in it: it would keep most of its processor for an amp it has not)
                if chain && said.contains("ERR PLOAD") && (n == 0 || rig.command("PLOAD 0")?.contains("ERR PLOAD")) {
                    rig.command("AMPX 0")?;
                }
            }
        }
        let keeper = Arc::new(Keeper::new(&path, firmware.memory, |said| match said {
            Ok(done) => self.say(false, done),
            Err(e) => self.fail(e),
        }));
        // (a DAW waits for each block: it may have it as soon as it begins to play)
        rig.early = self.in_daw() && crate::rig::early(version);
        rig.go_live(Some(keeper.clone()))?;
        for h in &mut self.lock().held {
            if h.number == hold.1 {
                h.keeper = Some(keeper.clone());
            }
        }
        Ok(On { rig, keeper, hold: Some(hold) })
    }

    /// It is on, or it won't be.
    fn ready(&self, plays: Plays, on: Result<On, String>) {
        let mut s = self.lock();
        let Some(i) = s.pedals.iter().position(|p| p.turn == plays.turn) else {
            drop(s);
            return drop(on); // (nobody waits for it any more)
        };
        let place = s.pedals[i].place;
        // (what nobody takes goes at the end, without the state locked: its bank needs it)
        let mut back = None;
        match on {
            Ok(on) => {
                s.editors[place].1 = plays.version.clone();
                back = self.orders.send(Order::Put(place, plays.turn, Box::new(on))).err();
                s.pedals[i].plays = Some(plays);
                s.pedals[i].sync(&self.orders);
                self.tune(&s);
            }
            Err(e) => {
                // (the one that was there goes on, if it can)
                let now = s.settings.version.clone();
                let p = &mut s.pedals[i];
                match p.plays.take_if(|was| was.version != now) {
                    None if p.plays.is_some() => {
                        let was = p.plays.as_ref().map(|was| (was.turn, was.bank.clone()));
                        (p.turn, p.bank) = was.unwrap_or_default();
                        p.is = Is::On;
                        s.notes.push((true, e));
                        self.ports[place].again(); // (its editor had let go of it)
                        // (where it is in the bank it had, and what its captures do there)
                        self.look_where(&mut s);
                        s.pedals[i].sync(&self.orders);
                    }
                    old => {
                        (p.is, p.text) = (Is::Failed, e);
                        if old.is_some() {
                            let _ = self.orders.send(Order::Take(place));
                        }
                    }
                }
            }
        }
        self.keep(&mut s);
        drop(s);
        drop(back);
    }

    /// What the rack has to say, until it goes.
    pub(super) fn janitor(&'static self, news: Receiver<News<On>>) {
        for what in news {
            match what {
                News::Plays(_, turn) => {
                    let mut s = self.lock();
                    if let Some(p) = s.pedals.iter_mut().find(|p| p.turn == turn) {
                        p.is = Is::On;
                    }
                    self.tell(&mut s);
                }
                News::Out(_, on) => drop(on),
                News::Nam(captures) => drop(captures),
                News::Moved => self.look_where(&mut self.lock()),
                News::Failed(_, turn, on, why) => {
                    // (some orders end in a restart, and a real pedal comes back by itself too)
                    let again = on.rig.restarted();
                    drop(on);
                    self.log(&why);
                    let mut s = self.lock();
                    let Some(i) = s.pedals.iter().position(|p| p.plays.as_ref().is_some_and(|w| w.turn == turn))
                    else {
                        continue;
                    };
                    s.pedals[i].plays = None;
                    if s.pedals[i].turn != turn {
                        continue; // (another one is coming)
                    }
                    if again && !self.over.load(Relaxed) {
                        self.boot(&mut s, i);
                    } else {
                        (s.pedals[i].is, s.pedals[i].text) = (Is::Failed, why);
                        self.tell(&mut s);
                    }
                }
            }
        }
    }

    /// What is in its place goes, and what was on its way doesn't come.
    fn clear(&self, s: &mut State, i: usize) {
        let turn = s.number();
        let p = &mut s.pedals[i];
        p.stop.store(true, Relaxed);
        (p.turn, p.is) = (turn, Is::Starting);
        p.text.clear();
        if p.plays.take().is_some() {
            let _ = self.orders.send(Order::Take(p.place));
        }
        self.tell(s);
    }

    /// How each one sounds in the whole.
    pub(super) fn tune(&self, s: &State) {
        for p in &s.pedals {
            // (alone, there is nothing to place it against. Its level it keeps: that another one goes
            // is no reason for it to be louder)
            let [pan, late] = if s.pedals.len() > 1 && s.settings.side { [p.pan, p.late] } else { [0; 2] };
            let _ = self.orders.send(Order::Gains(p.place, gains(p.level, pan)));
            let _ = self.orders.send(Order::Late(p.place, late as usize));
        }
    }

    /// Every pedal off, and what they had, written. For the versions to be changed.
    pub(super) fn all_off(&self) -> Result<(), String> {
        let mut s = self.lock();
        for i in 0..s.pedals.len() {
            self.clear(&mut s, i);
        }
        drop(s);
        self.free(|_| true)
    }

    /// Every pedal with that version: with the bank it had, if there it is there too.
    pub(super) fn use_version(&'static self, version: &str) -> Result<(), String> {
        let firmware = self.store.firmware(version)?;
        let mut s = self.lock();
        s.firmware = Some(Arc::new(firmware));
        s.settings.version = version.into();
        s.installed = self.store.versions();
        s.banks = self.store.banks(version);
        let wanted: Vec<String> = s.pedals.iter_mut().map(|p| std::mem::take(&mut p.bank)).collect();
        for (i, bank) in wanted.into_iter().enumerate() {
            if s.banks.contains(&bank) && s.owner(&bank).is_none() {
                s.pedals[i].bank = bank;
            }
        }
        for i in 0..s.pedals.len() {
            if s.pedals[i].bank.is_empty() {
                match self.some_bank(&mut s) {
                    Ok(bank) => (s.pedals[i].bank, s.pedals[i].at) = (bank, [0; 2]),
                    Err(e) => {
                        (s.pedals[i].is, s.pedals[i].text) = (Is::Failed, e);
                        continue;
                    }
                }
            }
            self.boot(&mut s, i);
        }
        self.keep(&mut s);
        Ok(())
    }

    // ---- What the page asks for

    pub fn add_pedal(&'static self) -> Result<usize, String> {
        let mut s = self.lock();
        s.memory()?;
        if s.pedals.len() >= self.most {
            return Err(format!("Este equipo puede con {} a la vez.", self.most));
        }
        let bank = self.some_bank(&mut s)?;
        let left = Left { bank, ..Left::default() };
        let i = self.one_more(&mut s, left).ok_or_else(gone)?;
        self.boot(&mut s, i);
        self.tune(&s);
        Ok(s.pedals[i].id)
    }

    /// One more after the last one, `id`, for its chain to go on in series.
    pub fn continue_pedal(&'static self, id: usize) -> Result<usize, String> {
        let mut s = self.lock();
        s.memory()?;
        let i = s.find(id)?;
        if i + 1 != s.pedals.len() {
            return Err("La cadena sigue ya en la pedalera siguiente.".into());
        }
        if s.pedals.len() >= self.most {
            return Err(format!("Este equipo puede con {} a la vez.", self.most));
        }
        if s.pedals[i].place + 1 >= self.most {
            // (a gap left by one that went: at the next start there is none)
            return Err("Cierra la app y vuelve a abrirla para poner otra pedalera al final.".into());
        }
        let bank = self.its_next_bank(&mut s, i)?;
        let left = Left { bank, chain: true, ..Left::default() };
        let i = self.one_more(&mut s, left).ok_or_else(gone)?;
        self.boot(&mut s, i);
        self.tune(&s);
        Ok(s.pedals[i].id)
    }

    pub fn remove_pedal(&self, id: usize) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        if s.pedals.len() < 2 {
            return Err("Tiene que quedar una pedalera.".into());
        }
        self.clear(&mut s, i);
        let gone = s.pedals.remove(i);
        self.ports[gone.place].follow(false); // (and nothing is asked of its place any more)
        s.pedals[0].chain = false; // (nothing feeds the first one)
        // (its place may be somebody else's next)
        let _ = self.orders.send(Order::Nam(gone.place, Box::default()));
        s.number_captures(&self.orders);
        if let [p] = &mut s.pedals[..] {
            // (silent because the other one was heard: now nothing would be)
            p.level = if p.level <= *settings::LEVEL.start() { 0 } else { p.level };
        }
        self.tune(&s);
        self.keep(&mut s);
        Ok(())
    }

    pub fn set_pedal(&self, id: usize, level: Option<i32>, pan: Option<i32>, late: Option<i32>) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        let p = &mut s.pedals[i];
        (p.level, p.pan, p.late) = (level.unwrap_or(p.level), pan.unwrap_or(p.pan), late.unwrap_or(p.late));
        self.tune(&s);
        self.keep(&mut s);
        Ok(())
    }

    /// Another bank for a pedal; and with a `preset` (from 0), that one of it, or of the one it has.
    pub fn open_bank(&'static self, id: usize, bank: &str, preset: Option<i32>) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        if !s.banks.iter().any(|b| b == bank) {
            return Err("Ese banco ya no está.".into());
        }
        if let Some(n) = s.owner(bank).filter(|n| *n != i + 1) {
            return Err(format!("El banco «{bank}» está en la pedalera {n}."));
        }
        let now = s.settings.version.clone();
        let p = &mut s.pedals[i];
        if p.bank == bank && p.is != Is::Failed {
            match preset {
                None if p.is == Is::On => self.ports[p.place].again(), // (its editor had let go of it)
                Some(n) if p.is == Is::On => self.ports[p.place].jump([n, -1]),
                // (on its way, with another one: again, with this)
                Some(n) => {
                    (p.at, p.chosen) = ([n, 0], true);
                    self.boot(&mut s, i);
                }
                None => {}
            }
            return Ok(());
        }
        (p.bank, p.at, p.chosen) = (bank.into(), [preset.unwrap_or(0), 0], preset.is_some());
        if let Some(was) = p.plays.as_ref().filter(|was| was.version == now && was.bank == bank) {
            // (it still plays: it is enough that the other one doesn't come)
            p.stop.store(true, Relaxed);
            (p.turn, p.is) = (was.turn, Is::On);
            self.ports[p.place].again(); // (the same)
            preset.iter().for_each(|n| self.ports[p.place].jump([*n, -1]));
            p.chosen = false;
            self.look_where(&mut s);
            s.pedals[i].sync(&self.orders);
            self.keep(&mut s);
        } else {
            self.boot(&mut s, i);
        }
        Ok(())
    }

    /// A new bank for a pedal, with what is in `memory` or with nothing. `near`: another name like
    /// that one will do. `of`: the bank it is a copy of, whose presets' captures it has too.
    pub fn new_bank(
        &'static self,
        id: usize,
        name: &str,
        memory: Option<Memory>,
        near: bool,
        of: Option<&str>,
    ) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        let start = s.memory()?;
        let memory = memory.map_or(Ok(blank(start)), |m| fit(m, start))?;
        let version = s.settings.version.clone();
        let make = if near { Store::add } else { Store::create };
        (s.pedals[i].bank, s.pedals[i].at) = (make(&self.store, &version, name, &memory)?, [0; 2]);
        if let Some(of) = of {
            let new = s.pedals[i].bank.clone();
            s.rename_memory(of, &new, true);
        }
        s.banks = self.store.banks(&version);
        self.boot(&mut s, i);
        Ok(())
    }

    /// All that a pedal has saved is in its bank.
    fn written(&self, s: &State, p: &Pedal) -> bool {
        let held = s.held.iter().find(|h| h.is(&s.settings.version, &p.bank));
        held.is_none_or(|h| h.keeper.as_ref().is_some_and(|k| k.settled()) && !self.places.owes(p.place))
    }

    /// The same, for all those that are on, as soon as it is; or a while later, as it is.
    pub(super) fn all_written<'a>(&'a self, mut s: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let began = Instant::now();
        while s.pedals.iter().any(|p| p.is == Is::On && !self.written(&s, p)) && began.elapsed() < WRITTEN {
            s = self.wait(s);
        }
        s
    }

    /// None of them is on its way.
    pub(super) fn all_on(&self) -> bool {
        let s = self.lock();
        s.loading == 0 && s.pedals.iter().all(|p| p.is != Is::Starting)
    }

    /// Where each one is now, to be remembered, and for its captures to go with it.
    pub(super) fn look_where(&self, s: &mut State) {
        if moves(&mut s.pedals, &self.ports, &self.orders) {
            self.keep(s);
        }
    }

    /// Whether another installed version has a bank of that name.
    fn elsewhere(&self, s: &State, bank: &str) -> bool {
        let now = &s.settings.version;
        s.installed.iter().any(|v| v != now && self.store.banks(v).iter().any(|b| b == bank))
    }

    /// A pedal as it is left, and what its bank has in it once all that it saved is there.
    pub(super) fn bank_of(&self, id: usize) -> Result<(Left, Memory), String> {
        let began = Instant::now();
        let mut s = self.lock();
        let (path, left) = loop {
            let p = &s.pedals[s.find(id)?];
            if self.written(&s, p) {
                break (self.store.bank(&s.settings.version, &p.bank), p.left());
            }
            if began.elapsed() > WRITTEN {
                return Err("La pedalera todavía está guardando. Vuelve a intentarlo.".into());
            }
            s = self.wait(s);
        };
        drop(s);
        Ok((left, read_bank(&path)?))
    }

    /// The bank of a pedal again, with another name, for it to go on with the new one.
    pub fn copy_bank(&'static self, id: usize, name: &str) -> Result<(), String> {
        let (left, memory) = self.bank_of(id)?;
        self.new_bank(id, name, Some(memory), false, Some(&left.bank))
    }

    pub fn rename_bank(&self, id: usize, to: &str) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        if s.pedals[i].is == Is::Starting {
            return Err("Espera a que la pedalera termine de encenderse.".into());
        }
        let (version, bank) = (s.settings.version.clone(), s.pedals[i].bank.clone());
        let mut new = String::new();
        let mut rename = || {
            new = self.store.rename(&version, &bank, to)?;
            Ok(self.store.bank(&version, &new))
        };
        match s.held.iter_mut().find(|h| h.is(&version, &bank)) {
            Some(Held { keeper: Some(k), bank, .. }) => {
                k.move_to(|_| rename())?;
                bank.clone_from(&new);
            }
            _ => drop(rename()?),
        }
        if let Some(was) = &mut s.pedals[i].plays {
            was.bank.clone_from(&new);
        }
        s.pedals[i].bank = new.clone();
        s.banks = self.store.banks(&version);
        // (what is remembered of its presets goes with it: and stays too, for another version with a bank of its name)
        let stays = self.elsewhere(&s, &bank);
        s.rename_memory(&bank, &new, stays);
        s.pedals[i].sync(&self.orders);
        self.keep(&mut s);
        Ok(())
    }

    /// Takes the bank of a pedal away, and gives it another one.
    pub fn trash_bank(&'static self, id: usize) -> Result<(), String> {
        let mut s = self.lock();
        let i = s.find(id)?;
        let (version, bank) = (s.settings.version.clone(), s.pedals[i].bank.clone());
        // (with no room in the disk for what it has saved, that isn't waited for)
        if let Some(k) = s.held.iter().find(|h| h.is(&version, &bank)).and_then(|h| h.keeper.as_ref()) {
            k.forget();
        }
        self.clear(&mut s, i);
        drop(s);
        let done = self.free(|h| h.is(&version, &bank)).and_then(|()| self.store.trash(&version, &bank));
        let mut s = self.lock();
        s.banks = self.store.banks(&version);
        // (what is remembered of its presets goes to the trash with it, for a bank imported from there to have it)
        if let Ok(Some(gone)) = &done {
            let stays = self.elsewhere(&s, &bank);
            s.rename_memory(&bank, gone, stays);
        }
        let i = s.find(id)?;
        if done.is_ok() {
            s.pedals[i].bank.clear();
            (s.pedals[i].bank, s.pedals[i].at) = (self.some_bank(&mut s)?, [0; 2]);
        }
        self.boot(&mut s, i);
        done.map(drop)
    }

    /// Shows the banks' files.
    pub fn show_banks(&self) -> Result<(), String> {
        let folder = self.store.banks_folder(&self.lock().settings.version);
        let with = if cfg!(windows) { "explorer" } else { "open" };
        Command::new(with).arg(&folder).spawn().map_err(|e| format!("No se pudo abrir {}: {e}", folder.display()))?;
        Ok(())
    }
}

/// Each pedal that is on is where its port says, and a followed one's captures do what they do there. True: one of
/// them has moved.
fn moves(pedals: &mut [Pedal], ports: &[&Port], orders: &Sender<Order<On>>) -> bool {
    let mut moved = false;
    for p in pedals.iter_mut().filter(|p| p.is == Is::On) {
        let at = ports[p.place].at().unwrap_or(p.at);
        if at != p.at {
            (p.at, moved) = (at, true);
            if p.follow {
                p.sync(orders);
            }
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_in_the_whole() {
        assert_eq!(gains(0, 0), [1., 1.]);
        assert_eq!(gains(-40, 0), [0., 0.]);
        assert_eq!(gains(0, -100), [1., 0.]);
        assert_eq!(gains(0, 100), [0., 1.]);
        assert_eq!(gains(0, 50), [0.5, 1.]);
        assert!((gains(6, 0)[0] - 1.995).abs() < 1e-3);
    }

    #[test]
    fn a_bank_of_before_fits_and_one_of_later_does_not() {
        let old = blank(0xa4000);
        assert_eq!(fit(old.clone(), 0xa4000), Ok(old.clone()));
        assert_eq!(fit(old.clone(), 0xb0000), Ok(blank(0xb0000)));
        assert!(fit(blank(0xb0000), 0xa4000).unwrap_err().contains("más nueva"));
        assert_eq!(carry(blank(0xb0000), 0xa4000), Ok(old.clone()));
        assert!(fit(old, 0xbf000).unwrap_err().contains("otro sitio"));
    }

    #[test]
    fn a_followed_pedal_that_moves_has_its_captures_and_gate_told() {
        struct Moved;
        impl Device for Moved {
            fn hear(&mut self, _: Say) {}
            fn said(&mut self, to: &mut Vec<u8>) {
                to.extend(b"LVL p=1 s=0\n");
            }
        }
        let port = Port::new();
        port.exchange(&mut Moved);
        let set = |on| nam::Set { on, input: 0, output: 0 };
        let pick = |file: &str| Pick { file: file.into(), set: set(true) };
        let mut picks = PerPreset { base: pick("a.nam"), ..Default::default() };
        picks.put(true, "A", [1, 0], pick("b.nam"));
        let gate = PerPreset { base: nam::Gate { on: true, db: -50 }, ..Default::default() };
        let read = |number, file: &str| Read { number, file: file.into(), error: String::new() };
        let read = vec![read(7, "a.nam"), read(8, "b.nam")];
        let capture = Capture { id: 6, its: Nam { picks }, read, daw: None };
        let mut pedals = [Pedal {
            id: 1,
            place: 0,
            bank: "A".into(),
            is: Is::On,
            text: String::new(),
            level: 0,
            pan: 0,
            late: 0,
            at: [0, 0],
            chain: false,
            chosen: false,
            nam: vec![capture],
            reading: 0,
            follow: true,
            gate,
            turn: 0,
            stop: Arc::default(),
            plays: None,
        }];
        let (orders, sent) = std::sync::mpsc::channel();
        assert!(moves(&mut pedals, &[&port], &orders));
        let told: Vec<_> = sent.try_iter().collect();
        // (the preset it is at has another file in that slot: it plays, and the one before doesn't)
        assert!(matches!(told[..], [Order::NamSet(0, 7, a), Order::NamSet(0, 8, b), Order::NamGate(0, g)]
            if a == set(false) && b == set(true) && g.on));
        assert!(!moves(&mut pedals, &[&port], &orders) && sent.try_recv().is_err(), "where it was: nothing to tell");
    }
}
