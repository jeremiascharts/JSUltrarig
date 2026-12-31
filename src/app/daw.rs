// The program inside a DAW. Each of its plugins begins one with no window (`--plugin`), to play what the
// project asks for where otherwise there would be a sound card. UltraRig is the one the app has. The
// banks and the settings begin as the app's, and from then on they are the project's, that keeps them:
// here they are in a folder that lasts as long as this. The other end is `plugin/src/lib.rs`.
use super::*;
use crate::{http, keep::Memory, poll, releases, settings::Left, site, window};
use miniz_oxide::{deflate, inflate};
use pedals::{carry, fit, read_bank};
use std::{
    io::{Read, Write},
    sync::mpsc::{channel, RecvTimeoutError::Timeout},
};

/// What a project keeps begins with this, or with one of the others once it has what an older app doesn't know of
/// (1.5 knows no second, nor 1.6 a third, nor 1.8 a fourth: they say then that they can't read it, and don't touch
/// it). And it isn't more than this once it is read.
const KEPT: &[u8; 8] = b"JSURDAW\x01";
const NEWER: &[u8; 8] = b"JSURDAW\x02";
const NEWEST: &[u8; 8] = b"JSURDAW\x03";
const PICKED: &[u8; 8] = b"JSURDAW\x04";
const MOST_KEPT: usize = 64 << 20;
/// What the name of a part that is a capture's file begins with. (No bank's name has a slash.)
const CAPTURE: &str = "nam/";
/// Between two looks at whether there is something to do.
const PAUSE: Duration = Duration::from_millis(3);
/// Between two looks at what the plugin has to know.
const LOOK: Duration = Duration::from_millis(200);
/// The most that a block waits for the pedals: more, and they have stopped. (A project that is written to
/// a file has time.)
const LATE: [Duration; 2] = [Duration::from_millis(100), Duration::from_secs(10)];
/// With nothing asked for in this many ms, the project has stopped. (It may work in advance, and rest.)
const STOPPED: [i32; 2] = [1_000, 20_000];
/// With no sound to make, and nobody at their editors for this long, the pedals stop: a track that is frozen
/// leaves its processor to the others.
const IDLE: Duration = Duration::from_secs(5);
/// For what a pedal that has just begun to play begins with to be over.
const FADED: Duration = Duration::from_millis(150);
/// What a project automates, as the plugin numbers it (`engine.h`): the preset, the scene and the first eight NAM
/// captures; the most that each one takes. (0: a preset or a scene that is left as it is, a capture that is off.)
const MOST_OF: [u32; 10] = [32, 4, 1, 1, 1, 1, 1, 1, 1, 1];
/// Whether the plugin wants to be told where they are. (An older one would take that for an error.)
static TELLS: AtomicBool = AtomicBool::new(false);

/// Until its input ends: the plugin has gone. By it comes first what the project had kept, after its length.
/// By its output goes the address of its page, or why there is none; and then, each time one of them changes,
/// the frames that the pedals take and how many times there has been something new to keep, or where what the
/// project automates is (`App::daw_report`).
pub fn main() -> i32 {
    let mut out = std::io::stdout();
    let mine = std::env::temp_dir().join(format!("js-ultrarig-{}", http::new_key()));
    let begun = begin(&mine);
    let (Ok((_, first)) | Err(first)) = &begun;
    let _ = writeln!(out, "{}", first.replace('\n', " ")).and_then(|()| out.flush());
    if let Ok((app, _)) = begun {
        let (here, gone) = channel::<()>();
        std::thread::spawn(move || {
            let _here = here;
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        });
        let (mut was, mut changes, mut said, mut at) = (app.mark(), 0, None, None);
        while gone.recv_timeout(LOOK) == Err(Timeout) {
            let now = app.mark();
            if now != was {
                (was, changes) = (now, changes + 1);
            }
            let is = (app.lock().delay(true), changes);
            if said != Some(is) {
                let _ = writeln!(out, "{} {}", is.0, is.1).and_then(|()| out.flush());
                said = Some(is);
            }
            let is = TELLS.load(Relaxed).then(|| app.daw_report()).flatten();
            if let Some(is) = is.filter(|is| at.as_ref() != Some(is)) {
                let _ = writeln!(out, "{is}").and_then(|()| out.flush());
                at = Some(is);
            }
        }
        app.end();
    }
    let _ = std::fs::remove_dir_all(&mine);
    0
}

fn begin(mine: &Path) -> Result<(&'static App, String), String> {
    let mut length = [0; 4];
    let mut kept = Vec::new();
    let mut input = std::io::stdin();
    let read = input.read_exact(&mut length);
    read.and_then(|()| input.take(u32::from_le_bytes(length).into()).read_to_end(&mut kept))
        .map_err(|e| e.to_string())?;
    let [app, folder] = [&window::the_apps(), mine].map(|f| f.join(FOLDER));
    let store = Store::project(folder, app.clone());
    if store.versions().is_empty() {
        return Err("Abre la app JS UltraRig y deja que instale UltraRig. Después, cierra y abre esta ventana.".into());
    }
    unpack(&kept, &Store::app(app), &store)?;
    let app = App::begin(mine, store, Some(Mutex::default()))?;
    Ok((app, site::start(app)?))
}

/// The head of a block: its frames, the most that they are going to be, whether it is for a file, whether the
/// plugin wants to be told where the parameters are, and how many words with new ones come before its samples.
/// None: it isn't one of these.
fn head(bytes: [u8; 12]) -> Option<(usize, usize, usize, bool, usize)> {
    let [n, most, flags] = [0, 4, 8].map(|i| u32::from_le_bytes([0, 1, 2, 3].map(|k| bytes[i + k])) as usize);
    let (file, tells, words) = (flags & 1, flags & 2 != 0, flags >> 8);
    (n <= most && most <= live::MOST && flags & 0xfc == 0 && words <= MOST_OF.len())
        .then_some((n, most, file, tells, words))
}

/// What those words ask: the preset and the scene to go to (below 0: as they are), and what each capture's
/// switch is to be. Each word: which parameter, and its value. None: it isn't one of these.
fn asked(words: &[u8]) -> Option<([i32; 2], [Option<bool>; 8])> {
    let (mut go, mut nam) = ([-1; 2], [None; 8]);
    for word in words.chunks_exact(4) {
        let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        let (id, value) = ((word >> 8) as usize, word & 255);
        if value > *MOST_OF.get(id)? {
            return None;
        }
        match id {
            0 | 1 => go[id] = value as i32 - 1,
            _ => nam[id - 2] = Some(value > 0),
        }
    }
    Some((go, nam))
}

/// The settings, the banks that its pedals have or that aren't as the app's are, and the captures at their
/// inputs. `played`: those that are playing.
fn pack(set: &Settings, mine: &Store, app: &Store, played: &[String]) -> Vec<u8> {
    let mut all = Vec::new();
    let mut put = |part: &[u8]| {
        all.extend((part.len() as u32).to_le_bytes());
        all.extend(part);
    };
    put(&set.file());
    let banks = mine.banks(&set.version);
    // (a Mac throws away what nobody opens in three days. Nothing, and the plugin keeps what it had)
    if set.pedals.iter().any(|p| !banks.contains(&p.bank)) {
        return Vec::new();
    }
    for bank in banks {
        let [its, apps] = [mine, app].map(|s| keep::insist(|| std::fs::read(s.bank(&set.version, &bank))).ok());
        // (what the app's one still has to give has been given here: borrowed again, it would be given again)
        let given = app.captures_of(&set.version, &bank).is_file() && !mine.captures_of(&set.version, &bank).is_file();
        let used = given || set.pedals.iter().any(|p| p.bank == bank);
        if let Some(file) = its.filter(|its| used || Some(its) != apps.as_ref()) {
            put(bank.as_bytes());
            put(&file);
        }
    }
    let mut captures: Vec<_> = set.pedals.iter().flat_map(|p| &p.nam).flat_map(settings::Nam::files).collect();
    captures.sort_unstable();
    captures.dedup();
    for file in captures {
        match keep::insist(|| std::fs::read(mine.nam(file))) {
            Ok(bytes) => {
                put(format!("{CAPTURE}{file}").as_bytes());
                put(&bytes);
            }
            // (the same as with a bank: it was there, and now it isn't)
            Err(_) if played.iter().any(|p| p == file) => return Vec::new(),
            Err(_) => {}
        }
    }
    if all.len() > MOST_KEPT {
        return Vec::new(); // (it would never be read back)
    }
    let newer = set.pedals.len() > 8 || set.pedals.iter().any(|p| p.chain || !p.nam.is_empty());
    let follows = |p: &settings::Left| {
        p.follow || p.gate != Default::default() || p.nam.iter().any(|n| !n.picks.banks.is_empty())
    };
    // (a slot with more than one file among its presets: an older one would play the same in all, and forget the rest)
    let picks = |p: &settings::Left| p.nam.iter().any(|n| n.files().len() > 1);
    let head = if set.pedals.iter().any(picks) {
        PICKED
    } else if set.pedals.iter().any(follows) {
        NEWEST
    } else if newer {
        NEWER
    } else {
        KEPT
    };
    [head, &deflate::compress_to_vec(&all, 6)[..]].concat()
}

/// Leaves in `mine` what the project had kept, or the app's settings if this is the first time.
fn unpack(kept: &[u8], app: &Store, mine: &Store) -> Result<(), String> {
    let read = |z| inflate::decompress_to_vec_with_limit(z, MOST_KEPT).ok();
    let all = match kept {
        [] => Vec::new(),
        // (without going on: the next time that it is kept, it would be lost)
        _ => [KEPT, NEWER, NEWEST, PICKED].iter().find_map(|head| kept.strip_prefix(*head)).and_then(read).ok_or(
            "Lo que guardaba este proyecto está dañado, o es de una versión más nueva de JS UltraRig.",
        )?,
    };
    let mut rest = &all[..];
    let mut next = || {
        let (n, more) = rest.split_first_chunk()?;
        let (part, more) = more.split_at_checked(u32::from_le_bytes(*n) as usize)?;
        rest = more;
        Some(part)
    };
    let mut set = match next() {
        Some(own) => Settings::read(own),
        None => Settings::read(&keep::insist(|| std::fs::read(app.file(SETTINGS))).unwrap_or_default()),
    };
    (set.check, set.first) = (false, false);
    // (another computer may have another version)
    let versions = app.versions();
    let mut start = None;
    if let Some(newest) = versions.first().filter(|_| !versions.contains(&set.version)) {
        start = Some(app.firmware(newest)?.memory);
        let delay = Settings::read(&std::fs::read(app.file(SETTINGS)).unwrap_or_default()).versions;
        set.versions.extend(delay);
        set.version = newest.clone();
    }
    std::fs::create_dir_all(mine.banks_folder(&set.version)).map_err(|e| format!("No se pudo crear la carpeta: {e}"))?;
    while let (Some(bank), Some(file)) = (next(), next()) {
        let bank = String::from_utf8_lossy(bank);
        if let Some(capture) = bank.strip_prefix(CAPTURE) {
            mine.put_nam(capture, file)?;
            continue;
        }
        let memory = keep::decode(file).ok_or("está dañado".to_string());
        let memory = memory.and_then(|m| if let Some(start) = start { carry(m, start) } else { Ok(m) });
        let done = memory.and_then(|m| mine.create(&set.version, &bank, &m));
        done.map_err(|e| format!("El banco «{bank}» del proyecto: {e}"))?; // (the same: it would be lost)
    }
    mine.borrow(&set.version)?;
    // (what came with one of those names the app's captures: here some of them may go by another name)
    for bank in mine.banks(&set.version) {
        let Some(mut of) = read_note(&mine.captures_of(&set.version, &bank)) else { continue };
        // (a project is loaded all the same without it)
        let _ = moved(&mut of, app, mine).and_then(|()| leave_note(mine, &set.version, &bank, of));
    }
    keep::put(&mine.file(SETTINGS), &[&set.file()]).map_err(|e| format!("No se pudo escribir: {e}"))
}

impl App {
    /// All that the project has to keep.
    pub fn pack(&self) -> Vec<u8> {
        let mut s = self.lock();
        self.look_where(&mut s);
        let s = self.all_written(s);
        let (set, played) = (s.settings.clone(), s.pedals.iter().flat_map(Pedal::playing).collect::<Vec<_>>());
        let installed = s.firmware.is_some();
        drop(s);
        let kept = pack(&set, &self.store, &Store::app(window::the_apps().join(FOLDER)), &played);
        // (with nothing installed there is nothing of its own to lose)
        if kept.is_empty() && installed {
            self.fail("Lo último no se ha podido guardar con el proyecto: falta un archivo, o los bancos y las \
                       capturas pasan de 64 MB.");
        }
        kept
    }

    /// It is another one when there is something new to keep.
    fn mark(&self) -> String {
        let s = self.lock();
        let version = &s.settings.version;
        let when = |bank: &String| std::fs::metadata(self.store.bank(version, bank)).and_then(|m| m.modified()).ok();
        let banks: Vec<_> = s.banks.iter().map(|b| (b, when(b))).collect();
        format!("{}{banks:?}", String::from_utf8_lossy(&s.settings.file()))
    }

    pub fn in_daw(&self) -> bool {
        self.line.is_some()
    }

    /// The sound comes by `line` from now on. False: it comes by a card.
    pub fn connect(&self, line: &mut TcpStream) -> std::io::Result<bool> {
        let Some(its) = &self.line else { return Ok(false) };
        line.write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")?;
        *lock(its) = Some(line.try_clone()?);
        Ok(true)
    }

    /// The sound of the project, until the end. While it asks for nothing, the pedals go on for whoever may be
    /// looking at their editors.
    pub(super) fn play_in(&'static self, line: &Mutex<Option<TcpStream>>) {
        let mut now: Option<TcpStream> = None;
        // (what the project switches of the captures goes by a thread of its own: the sound's doesn't wait for
        // the state)
        let (nam, its) = channel();
        let switches = move || its.iter().for_each(|(k, on)| self.daw_nam(k, on));
        if let Err(e) = std::thread::Builder::new().name("automatización".into()).spawn(switches) {
            self.log(&format!("El sistema no deja atender la automatización de las capturas: {e}"));
        }
        loop {
            Owner::tell(self, Now::Off);
            let mut asked = || {
                now = lock(line).take().or_else(|| now.take());
                Owner::over(self) || now.as_ref().is_some_and(|l| poll::ready(l, 0))
            };
            let used = || self.ports.iter().any(|p| p.in_use(IDLE)) || !self.all_on();
            let mut since = Instant::now();
            live::no_card(&LINK, &[], || {
                if used() {
                    since = Instant::now();
                }
                asked() || since.elapsed() > IDLE
            });
            while !asked() && !used() {
                std::thread::sleep(PAUSE);
            }
            if Owner::over(self) {
                return;
            }
            // (it left, or it isn't the plugin: the next one that comes)
            if now.as_mut().is_some_and(|l| self.play_by(l, &nam).is_err()) {
                now = None;
            }
        }
    }

    /// One block after another, until there are no more for a while. Each one: its `head`, the words that it says
    /// and its samples; and back, those of the left and those of the right.
    fn play_by(&self, line: &mut TcpStream, nam: &Sender<(usize, bool)>) -> std::io::Result<()> {
        let _audio = system::audio();
        line.set_read_timeout(None)?;
        let (mut open, mut page) = (None, Vec::new());
        loop {
            let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
            let mut first = [0; 12];
            line.read_exact(&mut first)?;
            let (n, most, file, tells, words) = head(first).ok_or_else(bad)?;
            page.resize(4 * words, 0);
            line.read_exact(&mut page)?;
            let (go, switched) = asked(&page).ok_or_else(bad)?;
            if go != [-1; 2] {
                self.ports.iter().for_each(|p| p.go(go));
            }
            for (k, on) in switched.into_iter().enumerate() {
                if let Some(on) = on {
                    let _ = nam.send((k, on));
                }
            }
            TELLS.fetch_or(tells, Relaxed);
            page.resize(4 * n, 0);
            line.read_exact(&mut page)?;
            if open != Some((most, file)) {
                if file == 1 {
                    self.wait_for_pedals();
                }
                LINK.open_waiting(if file == 1 { 0 } else { most });
                open = Some((most, file));
                Owner::tell(self, Now::On(Has { buffer: most, ..Has::default() }));
            }
            let mut out = vec![0; 8 * n];
            let (l, r) = out.split_at_mut(4 * n);
            LINK.answer(&page, [l, r], LATE[file]);
            line.write_all(&out)?;
            if !poll::ready(line, STOPPED[file]) {
                return Ok(());
            }
        }
    }

    /// What is written to a file has to have them from its beginning, and where the project has them.
    fn wait_for_pedals(&self) {
        let mut on = None;
        live::no_card(&LINK, &[], || {
            // (where one was asked to go is waited for too, for as long as its port does)
            if on.is_none() && self.all_on() && !self.ports.iter().any(|p| p.going()) {
                on = Some(Instant::now());
            }
            Owner::over(self) || on.is_some_and(|t| t.elapsed() > FADED)
        });
    }
}

/// A bank goes from the app to a project, or back, with its captures: its memory, made for the version that gets it
/// (whose program ends at `start`), and what its captures do in its presets (`of`, see `Left::of`). Always as one more
/// bank there, never over one. Its name there.
fn pass(
    memory: Memory,
    mut of: Left,
    from: &Store,
    to: &Store,
    version: &str,
    start: usize,
    name: &str,
) -> Result<String, String> {
    let memory = fit(memory, start)?;
    moved(&mut of, from, to)?;
    let name = to.add(version, name, &memory)?;
    leave_note(to, version, &name, of)?;
    Ok(name)
}

/// What a bank's captures have still to give to the pedal that gets it (`App::welcome`).
fn read_note(path: &Path) -> Option<Left> {
    Settings::read(&std::fs::read(path).ok()?).pedals.into_iter().next()
}

fn leave_note(store: &Store, version: &str, bank: &str, of: Left) -> Result<(), String> {
    let note = Settings { pedals: vec![of], ..Default::default() }.file();
    keep::put(&store.captures_of(version, bank), &[&note]).map_err(|e| format!("No se pudo escribir: {e}"))
}

/// The captures that `of` names go from `from` to `to`, and `of` names them as they are there.
fn moved(of: &mut Left, from: &Store, to: &Store) -> Result<(), String> {
    let mut there = BTreeMap::new();
    for n in &mut of.nam {
        for pick in n.picks.banks.values_mut().flat_map(BTreeMap::values_mut).chain([&mut n.picks.base]) {
            if !there.contains_key(&pick.file) {
                let file = match keep::insist(|| std::fs::read(from.nam(&pick.file))) {
                    Ok(bytes) => to.add_nam(&pick.file, &bytes)?,
                    // (it wasn't there already: it goes by its name, and says so)
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => pick.file.clone(),
                    Err(e) => return Err(format!("No se pudo leer «{}»: {e}", pick.file)),
                };
                there.insert(pick.file.clone(), file);
            }
            pick.file = there[&pick.file].clone();
        }
    }
    Ok(())
}

impl App {
    // ---- The banks of the app, from a project

    /// The app: its folder, its settings and the version that it is in.
    fn of_app(&self) -> Result<(Store, Settings, String), String> {
        let app = self.store.of_app();
        let set = Settings::read(&keep::insist(|| std::fs::read(app.file(SETTINGS))).unwrap_or_default());
        let versions = app.versions();
        let version = versions.iter().find(|v| **v == set.version).or(versions.first()).cloned();
        Ok((app, set, version.ok_or("La app no tiene UltraRig instalado.")?))
    }

    pub fn apps_banks(&self) -> Result<Vec<String>, String> {
        let (app, _, version) = self.of_app()?;
        Ok(app.banks(&version))
    }

    /// One of the app's banks comes into the project, as one more, to this pedal. Its name here.
    pub fn bring_bank(&'static self, id: usize, bank: &str) -> Result<String, String> {
        let (app, set, version) = self.of_app()?;
        if !app.banks(&version).iter().any(|b| b == bank) {
            return Err("Ese banco ya no está.".into());
        }
        // what its captures do in the app: what it still has to give, or else what they do in the pedal that has it,
        // or in one that had it, or in the first one
        let of = read_note(&app.captures_of(&version, bank)).unwrap_or_else(|| {
            let has = |p: &&Left| p.bank == bank;
            let had = |p: &&Left| p.gate.banks.contains_key(bank) || p.nam.iter().any(|n| n.picks.banks.contains_key(bank));
            let left = set.pedals.iter().find(has).or_else(|| set.pedals.iter().find(had)).or(set.pedals.first());
            left.map(|p| p.of(bank)).unwrap_or_default()
        });
        let memory = read_bank(&app.bank(&version, bank))?;
        let (mine, start) = {
            let s = self.lock();
            (s.settings.version.clone(), s.memory()?)
        };
        if memory.start > start {
            let its = releases::label(&mine);
            return Err(format!("Este proyecto usa UltraRig {its}, anterior al de la app, y no entiende sus bancos. \
                                Para traer uno, vuelve a esa versión en los Ajustes de la app."));
        }
        let name = pass(memory, of, &app, &self.store, &mine, start, bank)?;
        let mut s = self.lock();
        s.banks = self.store.banks(&mine);
        drop(s);
        self.open_bank(id, &name, None)?;
        Ok(name)
    }

    /// The bank of a pedal goes to the app, as one more there. Its name there.
    pub fn give_bank(&self, id: usize) -> Result<String, String> {
        let (app, _, version) = self.of_app()?;
        let start = app.firmware(&version)?.memory;
        let (left, memory) = self.bank_of(id)?;
        pass(memory, left.of(&left.bank), &self.store, &app, &version, start, &left.bank)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        firmware::{tests::synthetic, TOP},
        keep::{tests::Dir, Memory},
        nam,
        rig::{tests::firmware, Rig},
        settings::{Known, Left, Nam, PerPreset, Pick},
    };
    use std::net::TcpListener;

    /// Through the real wiring: its pedal is switched on early, and what comes by the plugin's line is as late
    /// as the plugin is told.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn a_project_is_as_late_as_it_says() {
        let _one = lock(&crate::app::tests::ONE);
        let json = PathBuf::from(std::env::var_os("ULTRARIG").expect("ULTRARIG"));
        let delay = Rig::start(&firmware(), None, Default::default()).unwrap().delay().unwrap();
        let dir = Dir::new("daw-late");
        let store = Store::new(dir.0.join(FOLDER)).unwrap();
        let file = |p: PathBuf| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(p).unwrap());
        store.begin("alpha15", &[file(json.with_extension("bin")), file(json)]).unwrap();
        store.finish("alpha15").unwrap();
        let versions = [("alpha15".into(), Known { delay, sum: String::new() })].into();
        let set = Settings { versions, version: "alpha15".into(), check: false, first: false, ..Default::default() };
        std::fs::write(store.file(SETTINGS), set.file()).unwrap();
        let app = App::begin(&dir.0, store, Some(Mutex::default())).unwrap();

        let there = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut plugin = TcpStream::connect(there.local_addr().unwrap()).unwrap();
        assert!(app.connect(&mut there.accept().unwrap().0).unwrap());
        plugin.read_exact(&mut [0; "HTTP/1.1 101 Switching Protocols\r\n\r\n".len()]).unwrap();
        // a block of the DAW's, for a file so that it has time, with a click at its start or nothing
        let mut block = |click: f32| {
            let mut page = [0; 4 * 256];
            page[..4].copy_from_slice(&click.to_le_bytes());
            plugin.write_all(&[256u32, 256, 1].map(u32::to_le_bytes).concat()).unwrap();
            plugin.write_all(&page).unwrap();
            let mut out = [0; 8 * 256];
            plugin.read_exact(&mut out).unwrap();
            std::array::from_fn::<f32, 256, _>(|i| f32::from_le_bytes([0, 1, 2, 3].map(|k| out[4 * i + k])))
        };
        block(0.); // (the pedal is on from here)
        let port = app.ports[app.lock().pedals[0].place];
        let user = port.open().unwrap();
        assert!(port.send(user, None, b"AUDIO THRU\n"));
        (0..40).for_each(|_| {
            block(0.);
        });
        let heard = [0.5, 0., 0., 0.].map(&mut block).concat();
        let late = app.lock().delay(true);
        assert_eq!((heard.iter().position(|v| v.abs() > 0.01), late), (Some(late), delay));
        drop(plugin);
        app.end();
    }

    #[test]
    fn what_the_project_sets_is_read_and_nothing_else() {
        let of = |n: u32, most: u32, flags: u32| {
            head([n, most, flags].map(u32::to_le_bytes).concat().try_into().unwrap())
        };
        assert_eq!(of(64, 128, 1), Some((64, 128, 1, false, 0)), "as 1.6 asks");
        assert_eq!(of(64, 64, 2 | 3 << 8), Some((64, 64, 0, true, 3)));
        for (n, most, flags) in [(65, 64, 0), (1, 1 << 30, 0), (1, 1, 4), (1, 1, 11 << 8)] {
            assert_eq!(of(n, most, flags), None, "{n} {most} {flags}");
        }
        let words = |all: &[(u32, u32)]| {
            asked(&all.iter().flat_map(|&(id, v)| (id << 8 | v).to_le_bytes()).collect::<Vec<_>>())
        };
        let mut nam = [None; 8];
        assert_eq!(words(&[]), Some(([-1; 2], nam)));
        // (a preset left as it is says nothing)
        assert_eq!(words(&[(0, 0), (1, 4)]), Some(([-1, 3], nam)));
        (nam[0], nam[7]) = (Some(true), Some(false));
        assert_eq!(words(&[(0, 32), (2, 1), (9, 0)]), Some(([31, -1], nam)));
        for bad in [(0, 33), (1, 5), (2, 2), (10, 0), (1 << 20, 0)] {
            assert_eq!(words(&[bad]), None, "{bad:?}");
        }
    }

    /// The app as a plugin begins it, in folders of its own, with a socket for the plugin.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn what_a_project_automates_gets_to_the_pedals_and_is_not_saved_for_its_captures() {
        let _one = lock(&crate::app::tests::ONE);
        let dir = Dir::new("automation");
        let json = std::path::PathBuf::from(std::env::var_os("ULTRARIG").unwrap());
        let [its, bin] = [&json, &json.with_extension("bin")].map(|f| std::fs::read(f).unwrap());
        let installed = Store::new(dir.0.join("app")).unwrap();
        installed.begin("alpha15", &[("a_app.json".into(), its), ("a_app.bin".into(), bin)]).unwrap();
        installed.finish("alpha15").unwrap();
        let capture = br#"{"version":"0.5.4","architecture":"Linear","sample_rate":48000,
            "config":{"receptive_field":1,"bias":false},"weights":[1.0]}"#;
        installed.add_nam("A.nam", capture).unwrap();
        let on = nam::Set { on: true, input: 0, output: 0 };
        let slot = || Nam { picks: PerPreset { base: Pick { file: "A.nam".into(), set: on }, ..Default::default() } };
        let left = Left { bank: "Uno".into(), nam: vec![slot(), slot()], ..Default::default() };
        let memory = installed.firmware("alpha15").unwrap().memory;
        installed.create("alpha15", "Uno", &pedals::blank(memory)).unwrap();
        let set = Settings { version: "alpha15".into(), pedals: vec![left], ..Default::default() };
        std::fs::write(installed.file(SETTINGS), set.file()).unwrap();
        let mine = dir.0.join("mine");
        std::fs::create_dir(&mine).unwrap();
        let store = Store::project(mine.join(FOLDER), dir.0.join("app"));
        unpack(b"", &installed, &store).unwrap();
        let app = App::begin(&mine, store, Some(Mutex::default())).unwrap();

        let there = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut plugin = TcpStream::connect(there.local_addr().unwrap()).unwrap();
        app.connect(&mut there.accept().unwrap().0).unwrap();
        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") {
            answer.push(0);
            plugin.read_exact(answer.last_mut().map(std::slice::from_mut).unwrap()).unwrap();
        }
        // a block of 64 frames, for a file or not, with the parameters that are new
        let mut block = |file: u32, set: &[(u32, u32)]| {
            let flags = file | 2 | (set.len() as u32) << 8;
            let mut all = [64u32, 64, flags].map(u32::to_le_bytes).concat();
            all.extend(set.iter().flat_map(|&(id, v)| (id << 8 | v).to_le_bytes()));
            all.extend([0; 256]);
            plugin.write_all(&all).unwrap();
            plugin.read_exact(&mut [0; 512]).unwrap();
        };
        let mut plays = |set: &[(u32, u32)], is: &str| {
            block(0, set);
            let began = Instant::now();
            while app.daw_report().as_deref() != Some(is) {
                assert!(began.elapsed() < Duration::from_secs(20), "{is}: {:?}", app.daw_report());
                block(0, &[]);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let saved = || app.lock().settings.pedals[0].clone();
        plays(&[], "p 1 1 2 3");
        // presets of its own, to go to: by its console, as its editor
        let user = app.ports[0].open().unwrap();
        assert!(app.ports[0].send(user, None, b"PSAVE 1 DOS\nPSAVE 0 UNO\nSNAPSAVE 0\nSNAPSAVE 1\nSNAP 0\n"));
        // (nothing is heard of it until the pedal has had a while for them)
        (0..1000).for_each(|_| plays(&[], "p 1 1 2 3"));
        app.ports[0].close(user);
        // the second preset, and the first capture off: it isn't saved
        plays(&[(0, 2), (2, 0)], "p 2 0 2 2");
        assert_eq!((saved().at, saved().nam[0].picks.base.set.on), ([1, -1], true));
        // still off in another preset; and the scene comes after it
        plays(&[(0, 1), (1, 2)], "p 1 2 2 2");
        // the hand that only turns it doesn't give it back, and the one that switches it does
        let id = app.snapshot(&app.lock())["pedals"][0]["id"].as_u64().unwrap() as usize;
        let of = |k: usize| app.snapshot(&app.lock())["pedals"][0]["nam"][k]["id"].as_u64().unwrap() as usize;
        let first = of(0);
        app.set_nam(id, first, None, Some(3), None).unwrap();
        assert_eq!(app.daw_report().as_deref(), Some("p 1 2 2 2"));
        assert_eq!(saved().nam[0].picks.base.set, nam::Set { input: 3, ..on });
        app.set_nam(id, first, Some(true), None, None).unwrap();
        plays(&[], "p 1 2 2 3");
        // what the project says goes by number: a capture that is moved takes that of its new one
        plays(&[(2, 0)], "p 1 2 2 2");
        app.up_nam(id, of(1)).unwrap();
        plays(&[], "p 1 2 2 2");
        // written to a file: nothing sounds until the pedal is where it is asked to be
        block(1, &[(0, 2)]);
        assert!(!app.ports[0].going() && app.ports[0].at() == Some([1, -1]), "{:?}", app.ports[0].at());
        drop(plugin);
        app.end();
    }

    #[test]
    fn a_bank_goes_across_with_its_captures_as_one_more() {
        let dir = Dir::new("across");
        let [from, to] = ["a", "b"].map(|n| Store::new(dir.0.join(n)).unwrap());
        let memory = Memory { start: 0xf0000, bytes: vec![1; TOP - 0xf0000] };
        std::fs::create_dir_all(to.banks_folder("v")).unwrap();
        to.create("v", "Uno", &memory).unwrap();
        // (the same name, another capture)
        from.add_nam("Plexi.nam", b"la que va").unwrap();
        to.add_nam("Plexi.nam", b"la que estaba").unwrap();
        let pick = Pick { file: "Plexi.nam".into(), set: nam::Set { on: true, input: 0, output: -3 } };
        let picks = PerPreset { base: pick, ..Default::default() };
        let left = Left { bank: "Uno".into(), nam: vec![Nam { picks }], ..Default::default() };
        let name = pass(memory.clone(), left.of("Uno"), &from, &to, "v", memory.start, "Uno").unwrap();
        assert_eq!(name, "Uno 2");
        let note = Settings::read(&std::fs::read(to.captures_of("v", &name)).unwrap()).pedals.remove(0);
        let came = note.nam[0].picks.get(true, &note.bank, [31, 0]);
        assert_eq!((&came.file[..], came.set.output), ("Plexi 2.nam", -3));
        assert_eq!(std::fs::read(to.nam(&came.file)).unwrap(), b"la que va");
        assert_eq!(std::fs::read(to.nam("Plexi.nam")).unwrap(), b"la que estaba");
    }

    #[test]
    fn what_a_project_keeps_comes_back() {
        let dir = Dir::new("daw");
        let app = Store::new(dir.0.join("app")).unwrap();
        let (json, image) = synthetic(&[0x5a; 100]);
        let files = [("a_app.json".into(), json.to_string().into_bytes()), ("a_app.bin".into(), image)];
        app.begin("alpha15", &files).unwrap();
        app.finish("alpha15").unwrap();
        let start = app.firmware("alpha15").unwrap().memory;
        let memory = |with: u8| Memory { start, bytes: vec![with; TOP - start] };
        for (bank, with) in [("Uno", 1), ("Dos", 2), ("Tres", 3)] {
            app.create("alpha15", bank, &memory(with)).unwrap();
        }
        let left = Left { bank: "Uno".into(), at: [7, 1], ..Default::default() };
        let set = Settings { version: "alpha15".into(), gain: 3, pedals: vec![left], ..Default::default() };
        std::fs::write(app.file(SETTINGS), set.file()).unwrap();

        let project = |name: &str, kept: &[u8]| {
            let mine = Store::project(dir.0.join(name), dir.0.join("app"));
            std::fs::create_dir(dir.0.join(name)).unwrap();
            unpack(kept, &app, &mine).unwrap();
            let set = Settings::read(&std::fs::read(mine.file(SETTINGS)).unwrap());
            (mine, set)
        };
        let has = |mine: &Store, bank: &str| keep::open(&mine.bank("alpha15", bank)).unwrap().0.unwrap().bytes[0];
        // the first time, as the app
        let (one, mut own) = project("a", b"");
        assert_eq!(own, Settings { check: false, first: false, ..set });
        assert_eq!(one.banks("alpha15"), ["Dos", "Tres", "Uno"]);
        // what changes here is its own; and what changes in the app, only what it didn't have as its own
        own.gain = -2;
        keep::save(&one.bank("alpha15", "Dos"), &memory(9)).unwrap();
        let kept = pack(&own, &one, &app, &[]);
        assert!(kept.starts_with(KEPT)); // (one with nothing new is still read by 1.5)
        for bank in ["Uno", "Dos", "Tres"] {
            keep::save(&app.bank("alpha15", bank), &memory(5)).unwrap();
        }
        let (two, set) = project("b", &kept);
        assert_eq!((set, ["Uno", "Dos", "Tres"].map(|b| has(&two, b))), (own.clone(), [1, 9, 5]));
        // (the plugin adds its parameters after it, and 1.6 gives the program all of it: it is read all the same)
        assert_eq!(project("t", &[&kept[..], b"\x03\0\0\0\0\0\0\0\0\0\0\0JSURPAR\x01"].concat()).1, own);
        // with a version that this computer doesn't have, the one it has
        own.version = "alpha16".into();
        std::fs::create_dir_all(one.banks_folder("alpha16")).unwrap();
        keep::save(&one.bank("alpha16", "Uno"), &memory(1)).unwrap();
        let (three, set) = project("c", &pack(&own, &one, &app, &[]));
        assert_eq!((set.version, has(&three, "Uno"), has(&three, "Dos")), ("alpha15".into(), 1, 5));
        // what can't be read isn't taken for nothing; nor is there anything to keep without its banks
        let four = Store::project(dir.0.join("d"), dir.0.join("app"));
        assert!(unpack(&kept[..kept.len() - 9], &app, &four).is_err() && unpack(b"JSURDAW\x05x", &app, &four).is_err());
        // a capture goes with the project, and it is its own there
        own.version = "alpha15".into();
        app.add_nam("Plexi.nam", b"una captura").unwrap();
        // (in a project, another one of that name doesn't take the app's place)
        assert_eq!(one.add_nam("Plexi.nam", b"otra").unwrap(), "Plexi 2.nam");
        assert_eq!(one.add_nam("Plexi.nam", b"una captura").unwrap(), "Plexi.nam");
        let plexi = |set| Pick { file: "Plexi.nam".into(), set };
        let picks = PerPreset { base: plexi(nam::Set { on: true, input: 0, output: -3 }), ..Default::default() };
        own.pedals[0].nam = vec![Nam { picks }];
        let kept = pack(&own, &one, &app, &[]);
        assert!(kept.starts_with(NEWER));
        std::fs::remove_file(app.nam("Plexi.nam")).unwrap();
        let (five, set) = project("e", &kept);
        assert_eq!((set.pedals, std::fs::read(five.nam("Plexi.nam")).unwrap()), (own.pedals.clone(), b"una captura".to_vec()));
        // what follows the presets begins so that 1.6 doesn't take it for its own, and comes back
        own.pedals[0].follow = true;
        own.pedals[0].gate.put(true, "Uno", [7, 1], nam::Gate { on: true, db: -50 });
        own.pedals[0].nam[0].picks.put(true, "Uno", [7, 1], plexi(nam::Set { on: false, input: 3, output: 0 }));
        let kept = pack(&own, &five, &app, &[]);
        assert!(kept.starts_with(NEWEST));
        assert_eq!(project("g", &kept).1.pedals, own.pedals);
        // a preset with a file of its own goes with its file, and 1.8 doesn't take it for its own
        five.put_nam("Otra.nam", b"la otra").unwrap();
        let mut two_files = own.clone();
        let other = Pick { file: "Otra.nam".into(), ..Default::default() };
        two_files.pedals[0].nam[0].picks.put(true, "Uno", [8, 0], other);
        let kept = pack(&two_files, &five, &app, &[]);
        assert!(kept.starts_with(PICKED));
        let (six, set) = project("h", &kept);
        assert_eq!((set.pedals, std::fs::read(six.nam("Otra.nam")).unwrap()), (two_files.pedals, b"la otra".to_vec()));
        // and what 1.6 kept is read, with nothing that follows
        let old = br#"{"version":"alpha15","pedals":[{"bank":"Uno","at":[2,0],"nam":[{"file":"Plexi.nam","out":-3}]}]}"#;
        let parts = [&(old.len() as u32).to_le_bytes()[..], old].concat();
        let (_, set) = project("f", &[NEWER, &deflate::compress_to_vec(&parts, 6)[..]].concat());
        let pedal = &set.pedals[0];
        let output = pedal.nam[0].picks.base.set.output;
        assert_eq!((pedal.at, pedal.follow, &pedal.gate, output), ([2, 0], true, &PerPreset::default(), -3));
        // what comes with a bank of the app that the project didn't have names the captures as it gets them
        app.create("alpha15", "Cuatro", &memory(4)).unwrap();
        app.add_nam("Nota.nam", b"la del banco").unwrap();
        let named = || {
            let base = Pick { file: "Nota.nam".into(), ..Default::default() };
            Nam { picks: PerPreset { base, ..Default::default() } }
        };
        let there = Left { bank: "Cuatro".into(), nam: vec![named()], ..Default::default() };
        let note = Settings { pedals: vec![there.of("Cuatro")], ..Default::default() }.file();
        std::fs::write(app.captures_of("alpha15", "Cuatro"), note).unwrap();
        five.put_nam("Nota.nam", b"la del proyecto").unwrap();
        let mut too = own.clone();
        too.pedals[0].nam.push(named());
        let (seven, _) = project("i", &pack(&too, &five, &app, &[]));
        let came = Settings::read(&std::fs::read(seven.captures_of("alpha15", "Cuatro")).unwrap()).pedals.remove(0);
        let read = |file: &str| std::fs::read(seven.nam(file)).unwrap();
        assert_eq!(read(&came.nam[0].picks.get(true, "Cuatro", [0, 0]).file), b"la del banco");
        assert_eq!(read("Nota.nam"), b"la del proyecto");
        // once a pedal has had them, that bank is the project's: they don't come to it again
        std::fs::remove_file(seven.captures_of("alpha15", "Cuatro")).unwrap();
        let (eight, _) = project("j", &pack(&too, &seven, &app, &[]));
        assert!(!eight.captures_of("alpha15", "Cuatro").exists());
        // one that was playing and isn't there: nothing, and the plugin keeps what it had
        std::fs::remove_file(five.nam("Plexi.nam")).unwrap();
        assert!(pack(&own, &five, &app, &["Plexi.nam".into()]).is_empty());
        assert!(!pack(&own, &five, &app, &[]).is_empty());
        std::fs::remove_file(two.bank("alpha15", "Uno")).unwrap();
        assert!(pack(&own, &two, &app, &[]).is_empty());
    }
}
