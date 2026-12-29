// The program inside a DAW. Each of its plugins begins one with no window (`--plugin`), to play what the
// project asks for where otherwise there would be a sound card. UltraRig is the one the app has. The
// banks and the settings begin as the app's, and from then on they are the project's, that keeps them:
// here they are in a folder that lasts as long as this. The other end is `plugin/src/lib.rs`.
use super::*;
use crate::{http, poll, site, window};
use miniz_oxide::{deflate, inflate};
use pedals::carry;
use std::{
    io::{Read, Write},
    sync::mpsc::RecvTimeoutError::Timeout,
};

/// What a project keeps begins with this, or with one of the others once it has what an older app doesn't know of
/// (1.5 knows no second, nor 1.6 a third: they say then that they can't read it, and don't touch it). And it isn't
/// more than this once it is read.
const KEPT: &[u8; 8] = b"JSURDAW\x01";
const NEWER: &[u8; 8] = b"JSURDAW\x02";
const NEWEST: &[u8; 8] = b"JSURDAW\x03";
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

/// Until its input ends: the plugin has gone. By it comes first what the project had kept, after its length.
/// By its output goes the address of its page, or why there is none; and then, each time one of them changes,
/// the frames that the pedals take and how many times there has been something new to keep.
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
        let (mut was, mut changes, mut said) = (app.mark(), 0, None);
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
        let used = set.pedals.iter().any(|p| p.bank == bank);
        if let Some(file) = its.filter(|its| used || Some(its) != apps.as_ref()) {
            put(bank.as_bytes());
            put(&file);
        }
    }
    let mut captures: Vec<_> = set.pedals.iter().flat_map(|p| &p.nam).map(|n| &n.file).collect();
    captures.sort_unstable();
    captures.dedup();
    for file in captures {
        match keep::insist(|| std::fs::read(mine.nam(file))) {
            Ok(bytes) => {
                put(format!("{CAPTURE}{file}").as_bytes());
                put(&bytes);
            }
            // (the same as with a bank: it was there, and now it isn't)
            Err(_) if played.contains(file) => return Vec::new(),
            Err(_) => {}
        }
    }
    if all.len() > MOST_KEPT {
        return Vec::new(); // (it would never be read back)
    }
    let newer = set.pedals.len() > 8 || set.pedals.iter().any(|p| p.chain || !p.nam.is_empty());
    let follows = |p: &settings::Left| {
        p.follow || p.gate != Default::default() || p.nam.iter().any(|n| !n.set.banks.is_empty())
    };
    let head = if set.pedals.iter().any(follows) { NEWEST } else if newer { NEWER } else { KEPT };
    [head, &deflate::compress_to_vec(&all, 6)[..]].concat()
}

/// Leaves in `mine` what the project had kept, or the app's settings if this is the first time.
fn unpack(kept: &[u8], app: &Store, mine: &Store) -> Result<(), String> {
    let read = |z| inflate::decompress_to_vec_with_limit(z, MOST_KEPT).ok();
    let all = match kept {
        [] => Vec::new(),
        // (without going on: the next time that it is kept, it would be lost)
        _ => [KEPT, NEWER, NEWEST].iter().find_map(|head| kept.strip_prefix(*head)).and_then(read).ok_or(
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
    keep::put(&mine.file(SETTINGS), &[&set.file()]).map_err(|e| format!("No se pudo escribir: {e}"))
}

impl App {
    /// All that the project has to keep.
    pub fn pack(&self) -> Vec<u8> {
        let mut s = self.lock();
        self.look_where(&mut s);
        let s = self.all_written(s);
        let (set, played) = (s.settings.clone(), s.pedals.iter().flat_map(Pedal::playing).collect::<Vec<_>>());
        drop(s);
        let kept = pack(&set, &self.store, &Store::app(window::the_apps().join(FOLDER)), &played);
        if kept.is_empty() && set.pedals.iter().any(|p| !p.nam.is_empty()) {
            self.fail("Lo último no se ha podido guardar con el proyecto: falta un archivo, o las capturas pasan de 64 MB.");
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
    pub(super) fn play_in(&self, line: &Mutex<Option<TcpStream>>) {
        let mut now: Option<TcpStream> = None;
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
            if now.as_mut().is_some_and(|l| self.play_by(l).is_err()) {
                now = None;
            }
        }
    }

    /// One block after another, until there are no more for a while. Each one: its frames, the most that they are
    /// going to be, whether it is for a file, and its samples; and back, those of the left and those of the right.
    fn play_by(&self, line: &mut TcpStream) -> std::io::Result<()> {
        let _audio = system::audio();
        line.set_read_timeout(None)?;
        let (mut open, mut page) = (None, Vec::new());
        loop {
            let mut head = [0; 12];
            line.read_exact(&mut head)?;
            let [n, most, file] = [0, 4, 8].map(|i| u32::from_le_bytes([0, 1, 2, 3].map(|k| head[i + k])) as usize);
            if n > most || most > live::MOST || file > 1 {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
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

    /// What is written to a file has to have them from its beginning.
    fn wait_for_pedals(&self) {
        let mut on = None;
        live::no_card(&LINK, &[], || {
            if on.is_none() && self.all_on() {
                on = Some(Instant::now());
            }
            Owner::over(self) || on.is_some_and(|t| t.elapsed() > FADED)
        });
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
        settings::{Known, Left, Nam, PerPreset},
    };
    use std::net::TcpListener;

    /// Through the real wiring: its pedal is switched on early, and what comes by the plugin's line is as late
    /// as the plugin is told.
    #[test]
    #[ignore = "requiere ULTRARIG"]
    fn a_project_is_as_late_as_it_says() {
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
        // with a version that this computer doesn't have, the one it has
        own.version = "alpha16".into();
        std::fs::create_dir_all(one.banks_folder("alpha16")).unwrap();
        keep::save(&one.bank("alpha16", "Uno"), &memory(1)).unwrap();
        let (three, set) = project("c", &pack(&own, &one, &app, &[]));
        assert_eq!((set.version, has(&three, "Uno"), has(&three, "Dos")), ("alpha15".into(), 1, 5));
        // what can't be read isn't taken for nothing; nor is there anything to keep without its banks
        let four = Store::project(dir.0.join("d"), dir.0.join("app"));
        assert!(unpack(&kept[..kept.len() - 9], &app, &four).is_err() && unpack(b"JSURDAW\x04x", &app, &four).is_err());
        // a capture goes with the project, and it is its own there
        own.version = "alpha15".into();
        app.add_nam("Plexi.nam", b"una captura").unwrap();
        // (in a project, another one of that name doesn't take the app's place)
        assert_eq!(one.add_nam("Plexi.nam", b"otra").unwrap(), "Plexi 2.nam");
        assert_eq!(one.add_nam("Plexi.nam", b"una captura").unwrap(), "Plexi.nam");
        let set = PerPreset { base: nam::Set { on: true, input: 0, output: -3 }, ..Default::default() };
        own.pedals[0].nam = vec![Nam { file: "Plexi.nam".into(), set }];
        let kept = pack(&own, &one, &app, &[]);
        assert!(kept.starts_with(NEWER));
        std::fs::remove_file(app.nam("Plexi.nam")).unwrap();
        let (five, set) = project("e", &kept);
        assert_eq!((set.pedals, std::fs::read(five.nam("Plexi.nam")).unwrap()), (own.pedals.clone(), b"una captura".to_vec()));
        // what follows the presets begins so that 1.6 doesn't take it for its own, and comes back
        own.pedals[0].follow = true;
        own.pedals[0].gate.put(true, "Uno", [7, 1], nam::Gate { on: true, db: -50 });
        own.pedals[0].nam[0].set.put(true, "Uno", [7, 1], nam::Set { on: false, input: 3, output: 0 });
        let kept = pack(&own, &five, &app, &[]);
        assert!(kept.starts_with(NEWEST));
        assert_eq!(project("g", &kept).1.pedals, own.pedals);
        // and what 1.6 kept is read, with nothing that follows
        let old = br#"{"version":"alpha15","pedals":[{"bank":"Uno","at":[2,0],"nam":[{"file":"Plexi.nam","out":-3}]}]}"#;
        let parts = [&(old.len() as u32).to_le_bytes()[..], old].concat();
        let (_, set) = project("f", &[NEWER, &deflate::compress_to_vec(&parts, 6)[..]].concat());
        let pedal = &set.pedals[0];
        let output = pedal.nam[0].set.base.output;
        assert_eq!((pedal.at, pedal.follow, &pedal.gate, output), ([2, 0], false, &PerPreset::default(), -3));
        // one that was playing and isn't there: nothing, and the plugin keeps what it had
        std::fs::remove_file(five.nam("Plexi.nam")).unwrap();
        assert!(pack(&own, &five, &app, &["Plexi.nam".into()]).is_empty());
        assert!(!pack(&own, &five, &app, &[]).is_empty());
        std::fs::remove_file(two.bank("alpha15", "Uno")).unwrap();
        assert!(pack(&own, &two, &app, &[]).is_empty());
    }
}
