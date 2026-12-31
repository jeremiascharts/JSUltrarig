// The program without its window: the pedals that are on and their banks (`pedals`), UltraRig's
// versions (`install`), the sound card, and what is remembered from one time to the next. The page
// that is seen (`site`) is told what there is and says what to do; the window brings MIDI, and asks
// before it closes.
use crate::{
    editor,
    firmware::Firmware,
    guard::Guard,
    http,
    keep::{self, Keeper},
    live::{self, LINK},
    port::{self, Port},
    rack::{self, News, Order, Places, Rack},
    releases::{self, Release},
    settings::{self, Settings},
    sound::{self, asio, Choice, Has, Now, Owner},
    store::Store,
    system,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    net::TcpStream,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::*},
        mpsc::{channel, Sender},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[path = "app/daw.rs"]
pub mod daw;
#[path = "app/install.rs"]
mod install;
#[path = "app/pedals.rs"]
mod pedals;
#[path = "app/plugin.rs"]
mod plugin;

mod presets;
#[path = "app/real.rs"]
mod real;
#[path = "app/units.rs"]
mod units;
use pedals::{Held, On, Pedal};

const FOLDER: &str = "datos";
const SETTINGS: &str = "ajustes.json";
const LOG: &str = "registro.txt";
/// What is being tried as the program starts, and what it is called there.
const GUARD: &str = "arranque.json";
const CARD: &str = "tarjeta";
const WINDOW: &str = "ventana";
/// A card that has played this many frames is one that works.
const WORKS: usize = 3 * 48_000;
/// The most the log grows.
const LOG_MOST: u64 = 64 << 10;
/// The buffer that is asked for the first time.
const BUFFER: usize = 128;
/// What was plugged in this long before the card was known to be gone may be the card, back. (That
/// it is gone takes three seconds to be known.)
const AGO: Duration = Duration::from_secs(4);
/// Between two looks at how everything goes.
const TICK: Duration = Duration::from_millis(500);
/// How long the settings stay as they are before they are written down.
const STILL: Duration = Duration::from_secs(1);
/// A guitar somebody plays gives more than this (-50 dB). This long without it is worth a word.
const PLAYED: f32 = 0.003;
const MUTE: Duration = Duration::from_secs(12);
/// And so are this many looks in a row with a load above `live::TIGHT`.
const LOOKS: usize = 6;
/// The computer doesn't go to sleep by itself for this long after the last note.
const RESTS: Duration = Duration::from_secs(10 * 60);
/// New versions are looked for this often, and not as soon as the program starts.
const LOOKED: u64 = 20 * 3600;
const SETTLES: Duration = Duration::from_secs(10);
/// What a card may take to end, with a pedal to be left as it was.
const LAST: Duration = Duration::from_secs(4);
/// Notes kept for a page that hasn't come yet.
const NOTES: usize = 6;

pub struct App {
    /// Where the program is.
    folder: PathBuf,
    store: Store,
    /// It plays in a project of a DAW and not through a sound card: what its sound comes by is left here.
    line: Option<Mutex<Option<TcpStream>>>,
    guard: Guard,
    /// In the addresses of its pages.
    key: String,
    state: Mutex<State>,
    news: Condvar,
    orders: Sender<Order<On>>,
    places: Places<On>,
    ports: Vec<&'static Port>,
    /// The most pedals at once.
    most: usize,
    /// Which time it is that what to play through changes.
    choice: AtomicUsize,
    /// When something was last heard at the input, in ms since the program began. 0: never.
    heard: AtomicUsize,
    began: Instant,
    over: AtomicBool,
    engine: Mutex<Option<JoinHandle<Rack<On>>>>,
    janitor: Mutex<Option<JoinHandle<()>>>,
    sound: Mutex<Option<JoinHandle<()>>>,
    /// Whoever writes the settings has it meanwhile.
    saving: Mutex<()>,
    /// The multi-effects in use (`units`).
    units: Mutex<units::Units>,
    /// The presets of the banks, by name (`presets`).
    presets: Mutex<presets::Index>,
}

struct State {
    /// Which time it is that something of this changes.
    turn: usize,
    settings: Settings,
    /// Since when they aren't written down as they are.
    unsaved: Option<Instant>,
    /// The version in use. None: there is nothing installed.
    firmware: Option<Arc<Firmware>>,
    installed: Vec<String>,
    banks: Vec<String>,
    /// The NAM captures there are to put in a slot, by their files' names.
    captures: Vec<String>,
    pedals: Vec<Pedal>,
    /// Pedals whose NAM captures are being read.
    loading: usize,
    /// What a project's automation says of the switches of the captures, by their number along the pedals.
    daw: [Option<bool>; 8],
    /// The banks somebody has.
    held: Vec<Held>,
    /// The last number given to a pedal, to a start of one or to a holder of a bank.
    numbers: usize,
    /// Each place's editor: its address, and the version whose page it serves.
    editors: Vec<(String, String)>,
    /// How many times a version was installed over itself.
    again: usize,
    /// The newest version there is to install.
    news: Option<Release>,
    job: Option<Job>,
    /// Why the last installation wasn't done.
    error: String,
    cards: Vec<String>,
    /// The one of them that is a real pedal, and what it is like while it is played through.
    pedal: Option<String>,
    real: real::Is,
    now: Now,
    /// What the card with that name is like.
    has: Option<(String, Has)>,
    figures: Shown,
    midis: Vec<String>,
    /// The MIDI outputs, and what each multi-effects in use has been told, by the name of its card.
    outs: Vec<String>,
    told: BTreeMap<String, units::Told>,
    /// How the plugin for DAWs is in this computer (`plugin`).
    plugin: Option<&'static str>,
    /// When something was last plugged in or out with the card thought to be well.
    plugged: Option<Instant>,
    /// What there is to tell whoever is in front: whether it went wrong, and the text.
    notes: Vec<(bool, String)>,
    /// The page that is served: the last one that came. 0: none yet.
    page: usize,
    /// It is asked whether the program can be closed, until it answers: the page that was asked last
    /// (0: none yet).
    closing: Option<usize>,
}

/// Something that takes a while, and can be stopped.
struct Job {
    text: String,
    part: f64,
    stop: Arc<AtomicBool>,
    /// It is all there, and it is for the page to say when it can take the pedals: something may be
    /// unsaved in an editor.
    asks: bool,
}

/// What is shown of how the sound goes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Shown {
    /// Frames of the queues and of the card.
    delay: usize,
    card: usize,
    /// In hundredths.
    load: usize,
    gaps: usize,
}

impl State {
    /// What is played through is a real pedal.
    fn through_pedal(&self) -> bool {
        self.pedal.as_ref() == Some(&self.settings.sound.card)
    }
    fn number(&mut self) -> usize {
        self.numbers += 1;
        self.numbers
    }
    /// Frames through all the pedals.
    fn delay(&self, daw: bool) -> usize {
        let set = &self.settings;
        let each = set.versions.get(&set.version).map_or(0, |k| k.delay);
        rack::delay(set.side, self.pedals.len(), each, daw.then(|| crate::rig::early(&set.version)))
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The card to begin with, before anybody chooses one. (Not a pedal: it stops being one for that.)
fn likely<'a>(cards: &'a [String], pedal: Option<&String>) -> Option<&'a String> {
    let all = || cards.iter().filter(|c| *c != sound::OWN && Some(*c) != pedal);
    all().find(|c| c.to_lowercase().contains("m-audio")).or(all().next())
}

/// The input for a guitar, from 0. On the AIR 192|4 the first one is the microphone's.
fn guitar(card: &str) -> usize {
    let name: String = card.chars().filter(char::is_ascii_alphanumeric).collect();
    usize::from(name.to_lowercase().contains("air1924"))
}

/// Its name without the number that Windows puts before it in each other USB port: «2- UltraRig Audio».
fn plain(card: &str) -> &str {
    let rest = card.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.strip_prefix("- ").filter(|_| rest.len() < card.len()).unwrap_or(card)
}

/// What the app keeps of a card by: its name, in what a file's name can have, the same in any USB port.
fn key(card: &str) -> String {
    plain(card).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// A card as it is first tried.
fn first(card: &str) -> Choice {
    Choice { card: card.into(), input: guitar(card), output: 0, buffer: BUFFER, unit: false }
}

/// Where the window was the last time, before there is anything else.
pub fn last_place(folder: &Path) -> Option<settings::Place> {
    Settings::read(&std::fs::read(folder.join(FOLDER).join(SETTINGS)).ok()?).window
}

fn seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl App {
    /// Everything at work, with what it was left with. `folder`: where the program is.
    pub fn start(folder: &Path) -> Result<&'static Self, String> {
        Self::begin(folder, Store::new(folder.join(FOLDER))?, None)
    }

    fn begin(folder: &Path, store: Store, line: Option<Mutex<Option<TcpStream>>>) -> Result<&'static Self, String> {
        // (if something else has the file for a moment, going on without it would write over it)
        let settings = Settings::read(&keep::insist(|| std::fs::read(store.file(SETTINGS))).unwrap_or_default());
        // (as many as the processor takes: a thread stays for the card and the window)
        let most = system::threads().saturating_sub(1).max(1);
        let ports: Vec<&'static Port> = (0..most).map(|_| &*Box::leak(Box::new(Port::new()))).collect();
        let (orders, its) = channel();
        let (tell, news) = channel();
        let mut rack = Rack::new(&ports, its, tell);
        let app: &'static Self = Box::leak(Box::new(Self {
            folder: folder.into(),
            key: http::new_key(),
            most: most.min(rack.most()),
            places: rack.places(),
            orders,
            ports,
            choice: AtomicUsize::new(1),
            heard: AtomicUsize::new(0),
            began: Instant::now(),
            over: AtomicBool::new(false),
            engine: Mutex::new(None),
            janitor: Mutex::new(None),
            sound: Mutex::new(None),
            saving: Mutex::new(()),
            units: Mutex::default(),
            presets: Mutex::default(),
            news: Condvar::new(),
            guard: Guard::new(store.file(GUARD)),
            state: Mutex::new(State {
                turn: 1,
                unsaved: None,
                firmware: None,
                installed: store.versions(),
                banks: Vec::new(),
                captures: store.nams(),
                pedals: Vec::new(),
                held: Vec::new(),
                numbers: 0,
                loading: 0,
                daw: [None; 8],
                editors: vec![Default::default(); most],
                again: 0,
                news: None,
                job: None,
                error: String::new(),
                cards: Vec::new(),
                pedal: None,
                real: real::Is::default(),
                now: Now::Off,
                has: None,
                figures: Shown::default(),
                midis: Vec::new(),
                outs: Vec::new(),
                told: BTreeMap::new(),
                plugin: if line.is_none() { plugin::state() } else { None },
                plugged: None,
                notes: Vec::new(),
                page: 0,
                closing: None,
                settings,
            }),
            store,
            line,
        }));
        // (what a thread that fails says: with a window and no console, nobody would hear it)
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |what| {
            app.log(&what.to_string());
            usual(what);
        }));
        {
            let mut s = app.lock();
            LINK.set_gain(s.settings.gain as f32);
            LINK.set_volume(s.settings.volume as f32);
            if app.line.is_none() {
                app.look_for_cards(&mut s);
            }
            let _ = app.orders.send(Order::Side(s.settings.side));
        }
        let thread = |name: &str| std::thread::Builder::new().name(name.into()).stack_size(8 << 20);
        let cant = |e: std::io::Error| format!("El sistema no deja empezar: {e}");
        let engine = thread("motor").spawn(move || {
            let _audio = system::audio();
            LINK.play(&mut rack);
            rack
        });
        *lock(&app.engine) = Some(engine.map_err(cant)?);
        *lock(&app.janitor) = Some(thread("pedaleras").spawn(move || app.janitor(news)).map_err(cant)?);
        *lock(&app.sound) = Some(thread("tarjeta").spawn(|| app.play()).map_err(cant)?);
        thread("vigía").spawn(|| app.watch()).map_err(cant)?;
        if app.line.is_some() {
            thread("pedalera").spawn(|| app.follow()).map_err(cant)?;
        }
        app.log(&format!("JS UltraRig {}. {}", env!("CARGO_PKG_VERSION"), system::processor()));
        app.forget_uploads(); // (of a time that was cut short)
        app.first_pedals();
        Ok(app)
    }

    fn play(&'static self) {
        match &self.line {
            None => sound::run(self),
            Some(line) => self.play_in(line),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// The page has to know: something changed.
    fn tell(&self, s: &mut State) {
        s.turn += 1;
        self.news.notify_all();
    }

    /// The same, and it is to be remembered.
    fn keep(&self, s: &mut State) {
        s.settings.pedals = s.pedals.iter().map(Pedal::left).collect();
        s.unsaved.get_or_insert_with(Instant::now);
        self.tell(s);
    }

    pub fn note(&self, text: &str) {
        self.say(false, text);
    }
    /// The same, for what went wrong.
    pub fn fail(&self, text: &str) {
        self.say(true, text);
    }
    fn say(&self, wrong: bool, text: &str) {
        if text.is_empty() {
            return;
        }
        self.log(text);
        let mut s = self.lock();
        if !s.notes.iter().any(|(_, t)| t == text) {
            s.notes.push((wrong, text.into()));
        }
        if s.notes.len() > NOTES {
            s.notes.remove(0);
        }
        self.news.notify_all();
    }

    /// A line for whoever looks into what happened.
    pub fn log(&self, text: &str) {
        let path = self.store.file(LOG);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MOST) {
            let _ = std::fs::rename(&path, keep::beside(&path, ".antes"));
        }
        let at = self.began.elapsed().as_secs_f64();
        let line = format!("{} {at:9.3} {}\r\n", seconds(), text.trim().replace('\n', "\r\n    "));
        let file = std::fs::OpenOptions::new().create(true).append(true).open(path);
        let _ = file.and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    }

    // ---- The sound card

    fn look_for_cards(&self, s: &mut State) {
        let (cards, pedal) = (asio::list(), asio::pedal());
        if !s.settings.chosen && s.settings.sound.card.is_empty() {
            if let Some(card) = likely(&cards, pedal.as_ref()) {
                s.settings.sound = first(card);
                self.choice.fetch_add(1, Release);
            }
        }
        let card = &mut s.settings.sound.card;
        if let Some(is) = pedal.as_ref().filter(|p| !cards.contains(card) && plain(p) == plain(card)) {
            card.clone_from(is);
        }
        if s.cards != cards || s.pedal != pedal {
            (s.cards, s.pedal) = (cards, pedal);
            self.tell(s);
        }
    }

    /// Something was plugged in or out. A card that wasn't there may be now.
    pub fn devices(&self) {
        let mut s = self.lock();
        self.look_for_cards(&mut s);
        if matches!(s.now, Now::Error(_)) {
            self.choice.fetch_add(1, Release);
        } else {
            s.plugged = Some(Instant::now());
        }
    }

    /// The card is tried again.
    pub fn retry(&self) {
        self.guard.over(CARD);
        let mut s = self.lock();
        self.look_for_cards(&mut s);
        self.choice.fetch_add(1, Release);
    }

    /// Something else to play through, or another gain or volume.
    pub fn set_sound(&self, what: &Value) -> Result<(), String> {
        let mut s = self.lock();
        let bad = || String::from("Ese valor no sirve.");
        let mut choice = s.settings.sound.clone();
        let mut marked = false; // (a card was marked as a multi-effects, or unmarked: it is opened anew)
        for (name, v) in what.as_object().ok_or_else(bad)? {
            let index = || v.as_u64().map(|n| n as usize).filter(|n| *n <= live::MOST).ok_or_else(bad);
            match &name[..] {
                "card" => {
                    choice = first(v.as_str().ok_or_else(bad)?);
                    s.settings.chosen = true;
                    // (by where the guitar of one's multi-effects comes without effects, it is remembered)
                    if let Some(unit) = s.settings.units.get(&key(&choice.card)).filter(|u| u.on) {
                        choice.input = unit.input;
                    }
                }
                "input" => {
                    choice.input = index()?;
                    if let Some(unit) = s.settings.units.get_mut(&key(&choice.card)) {
                        unit.input = choice.input;
                    }
                }
                "output" => choice.output = index()?,
                "buffer" => choice.buffer = index()?,
                "gain" => {
                    s.settings.gain = settings::within(v, &settings::GAIN).ok_or_else(bad)?;
                    LINK.set_gain((s.settings.gain + s.real.gain) as f32);
                }
                "volume" => {
                    s.settings.volume = settings::within(v, &settings::VOLUME).ok_or_else(bad)?;
                    LINK.set_volume(s.settings.volume as f32);
                }
                "midi" => {
                    s.settings.midi = v.as_str().ok_or_else(bad)?.into();
                    crate::window::midi_changed();
                }
                "first" => s.settings.first = v.as_bool().ok_or_else(bad)?,
                // what is said of the card as a multi-effects
                "unit" => {
                    let card = key(&choice.card);
                    let mut unit = s.settings.units.get(&card).cloned().unwrap_or_default();
                    let was = unit.on;
                    for (name, v) in v.as_object().filter(|_| !card.is_empty()).ok_or_else(bad)? {
                        unit.set(name, v).ok_or_else(bad)?;
                    }
                    if unit.on && !was {
                        unit.input = choice.input;
                    }
                    marked |= unit.on != was;
                    s.settings.units.insert(card, unit);
                }
                _ => return Err(bad()),
            }
        }
        let was = std::mem::replace(&mut s.settings.sound, choice);
        let is = &s.settings.sound;
        if *is != was || marked {
            if (&is.card, is.buffer) != (&was.card, was.buffer) {
                s.settings.reserve = live::FIRST;
            }
            self.guard.over(CARD); // (somebody wants it)
            self.choice.fetch_add(1, Release);
        }
        self.keep(&mut s);
        Ok(())
    }

    /// One after another, or side by side.
    pub fn set_side(&self, side: bool) {
        let mut s = self.lock();
        if s.settings.side != side {
            s.settings.side = side;
            let _ = self.orders.send(Order::Side(side));
            self.tune(&s);
            self.keep(&mut s);
        }
    }

    /// What was heard at the input, for as long as somebody looks at it.
    pub fn heard(&self, peak: f32) {
        if peak > PLAYED {
            self.heard.store(self.began.elapsed().as_millis() as usize, Relaxed);
        }
    }

    // ---- MIDI

    /// The input that was chosen, by its name. (Not a pedal's while it is played through: `real` has it.)
    pub fn midi_name(&self) -> String {
        let s = self.lock();
        let its = s.through_pedal() && real::is_its(&s.settings.midi, &s.pedal);
        if its { String::new() } else { s.settings.midi.clone() }
    }

    /// The inputs there are, and what is wrong with the one that was chosen. (The outputs are asked here too: on a
    /// Mac, by the window's thread.)
    pub fn midi_list(&self, names: Vec<String>, wrong: &str) {
        let outs = units::outs();
        let mut s = self.lock();
        if s.midis != names || s.outs != outs {
            (s.midis, s.outs) = (names, outs);
            self.tell(&mut s);
        }
        drop(s);
        self.fail(wrong);
    }

    /// What comes from the controller, for the pedals.
    pub fn midi(&self, bytes: &[u8]) {
        port::messages(bytes, |m| self.ports.iter().for_each(|p| p.midi(m)));
    }

    // ---- The window

    /// Whether it can be tried, with this version of WebView2 in it. If not, the page is seen in
    /// the browser.
    pub fn may_open_window(&self, with: &str) -> bool {
        // (another version of this program is worth another try too)
        let may = self.guard.begin(WINDOW, &format!("{with}, {}", env!("CARGO_PKG_VERSION")));
        if !may {
            self.note(
                "La última vez, la ventana de la app no llegó a abrirse. Ahora se abre en el \
                 navegador, y todo funciona igual.",
            );
        }
        may
    }
    /// It is open, with the page in it.
    pub fn window_opened(&self) {
        self.guard.over(WINDOW);
    }

    pub fn set_window_place(&self, place: settings::Place) {
        let mut s = self.lock();
        if s.settings.window != Some(place) {
            s.settings.window = Some(place);
            self.keep(&mut s);
        }
    }

    /// The page is asked whether the program can be closed. False: there is no page to ask.
    pub fn ask_to_close(&self) -> bool {
        let mut s = self.lock();
        s.closing = (s.page != 0).then_some(0);
        self.news.notify_all();
        s.closing.is_some()
    }

    /// It knows, and it will say.
    pub fn knows_it_closes(&self) {
        self.lock().closing = None;
    }

    // ---- What the page is told

    /// One more page wants to know. The one before it is told no more.
    pub fn new_page(&self) -> usize {
        let mut s = self.lock();
        s.page += 1;
        self.tell(&mut s);
        s.page
    }

    /// What there is to tell a page that knows as much as `turn`. None: it isn't the last one, or
    /// this is the end.
    pub fn look(&self, page: usize, turn: &mut usize) -> Option<Vec<Value>> {
        let mut s = self.lock();
        if s.page != page || self.over.load(Relaxed) {
            return None;
        }
        let mut all = Vec::new();
        if s.turn != *turn {
            *turn = s.turn;
            all.push(json!({ "state": self.snapshot(&s) }));
        }
        for (wrong, text) in s.notes.drain(..) {
            all.push(json!({ "note": { "kind": if wrong { "error" } else { "info" }, "text": text } }));
        }
        // (each page once: when the computer wakes up, the one there was is still taken for good, and
        // nobody is there)
        if s.closing.is_some_and(|asked| asked != page) {
            s.closing = Some(page);
            all.push(json!({ "ask": "close" }));
        }
        Some(all)
    }

    fn snapshot(&self, s: &State) -> Value {
        let (set, choice) = (&s.settings, &s.settings.sound);
        let named = |name: &String| json!({ "name": name, "label": releases::label(name) });
        let installed = s.installed.iter().map(|v| {
            let mut one = named(v);
            one["current"] = (*v == set.version).into();
            one
        });
        let has = s.has.as_ref().filter(|(card, _)| *card == choice.card).map(|(_, h)| h.clone());
        let has = has.unwrap_or_else(|| Has::guess(choice));
        let of_pedal = if s.pedal.is_some() && !s.through_pedal() {
            "Hay una pedalera conectada. Elígela como tarjeta para usarla de interfaz y botonera."
        } else {
            &s.real.text
        };
        let midis = s.midis.iter().filter(|m| !(s.through_pedal() && real::is_its(m, &s.pedal)));
        // (a pedal isn't marked: the app knows what to do with it; nor are the Mac's own; and a DAW's cards are its own)
        let may = !choice.card.is_empty() && choice.card != sound::OWN && s.pedal.as_ref() != Some(&choice.card);
        let unit = (self.line.is_none() && may)
            .then(|| set.units.get(&key(&choice.card)).cloned().unwrap_or_default().json());
        let (state, text) = match &s.now {
            Now::Off if self.line.is_some() => (
                "off",
                "El proyecto está parado. Dale a reproducir, o activa la escucha de la pista.",
            ),
            Now::Off if cfg!(windows) && s.cards.is_empty() => (
                "off",
                "Windows no tiene ningún controlador ASIO de 64 bits. Instala el de tu interfaz: el \
                 de la AIR 192 está en m-audio.com.",
            ),
            Now::Off if cfg!(target_os = "macos") && s.cards.iter().all(|c| c == sound::OWN) => (
                "off",
                "No hay ninguna interfaz de sonido conectada. Conecta la tuya y aparecerá aquí. Sin ella \
                 puedes usar la entrada y la salida del Mac, con auriculares.",
            ),
            Now::Off => ("off", ""),
            Now::Starting => ("starting", ""),
            Now::On(_) => ("on", ""),
            Now::Error(e) => ("error", &e[..]),
        };
        let ms = |frames: usize| frames as f64 / 48.;
        let pedal = ms(s.delay(self.line.is_some()));
        let card = ms(s.figures.delay + s.figures.card);
        json!({
            "app": env!("CARGO_PKG_VERSION"),
            "daw": self.line.is_some(),
            "plugin": s.plugin,
            "phase": if s.firmware.is_some() { "ready" } else { "install" },
            "first": set.first,
            "mode": if set.side { "parallel" } else { "series" },
            "most": self.most,
            "ultrarig": {
                "installed": installed.collect::<Vec<_>>(),
                "news": s.news.as_ref().map(|r| {
                    let mut one = named(&r.name);
                    one["again"] = s.installed.contains(&r.name).into();
                    one
                }),
                "job": s.job.as_ref().map(|j| json!({ "text": j.text, "part": j.part, "asks": j.asks })),
                "error": s.error,
                "check": set.check,
            },
            "sound": {
                "cards": s.cards,
                "card": choice.card,
                "pedal": s.pedal,
                "of_pedal": of_pedal,
                "inputs": has.inputs,
                "outputs": has.outputs,
                "input": choice.input,
                "output": choice.output,
                "buffer": choice.buffer,
                "gain": set.gain,
                "volume": set.volume,
                "midis": midis.collect::<Vec<_>>(),
                "midi": set.midi,
                "unit": unit,
                "outs": s.outs,
                "twice": units::twice(s, self.line.is_some()),
                "state": state,
                "text": text,
                "deaf": text == sound::DEAF,
                "delay": { "total": pedal + card, "pedal": pedal, "card": card },
                "load": s.figures.load as f64 / 100.,
                "gaps": s.figures.gaps,
            },
            "pedals": s.pedals.iter().map(|p| p.seen(&s.editors[p.place], s.again)).collect::<Vec<_>>(),
            "banks": s.banks,
            "captures": s.captures,
        })
    }

    // ---- What it does by itself

    fn save(&self) {
        let _one = lock(&self.saving);
        let mut s = self.lock();
        if s.unsaved.take().is_none() {
            return;
        }
        let file = s.settings.file();
        drop(s);
        // (a folder it can't write in: they last as long as the program)
        let path = self.store.file(SETTINGS);
        if let Err(e) = keep::put(&path, &[&file]) {
            self.log(&format!("No se pudieron guardar los ajustes: {e}"));
        }
    }

    fn watch(&'static self) {
        // since when the card plays and nothing comes in, and through what; looks in a row with the
        // computer at its limit
        let (mut mute, mut through, mut tight) = (None, Choice::default(), 0);
        let mut tried = false;
        let mut ticks = 0u32;
        while !self.over.load(Relaxed) {
            std::thread::sleep(TICK);
            LINK.notes().lines().for_each(|n| self.note(n));
            let heard = self.heard.load(Relaxed);
            let since = (self.began.elapsed().as_millis() as usize).saturating_sub(heard);
            system::awake(heard > 0 && since < RESTS.as_millis() as usize);

            let mut s = self.lock();
            self.look_where(&mut s);
            // (a project of a DAW may have left a bank or a capture here: it is seen within 2 s)
            ticks = ticks.wrapping_add(1);
            if ticks % 4 == 0 && s.job.is_none() && !s.settings.version.is_empty() {
                let (banks, captures) = (self.store.banks(&s.settings.version), self.store.nams());
                if (&s.banks, &s.captures) != (&banks, &captures) {
                    (s.banks, s.captures) = (banks, captures);
                    self.tell(&mut s);
                }
            }
            let on = matches!(s.now, Now::On(_));
            let ready = s.firmware.is_some();
            let load = LINK.load_now();
            let f = LINK.figures();
            let now = if on {
                let load = (100. * load).round() as usize;
                Shown { delay: f.delay, card: f.card + s.real.delay, load, gaps: f.gaps }
            } else {
                Shown::default()
            };
            if s.figures != now {
                s.figures = now;
                self.tell(&mut s);
            }
            let choice = s.settings.sound.clone();
            // (it was unplugged while it was an interface, and it is back when something else is one)
            let through_pedal = s.through_pedal();
            let left = s.pedal.is_some() && !through_pedal;
            let unit = s.settings.units.get(&key(&choice.card)).is_some_and(|u| u.on);
            let still = s.unsaved.is_some_and(|t| t.elapsed() >= STILL);
            let looks = s.settings.check
                && s.firmware.is_some()
                && s.job.is_none()
                && self.began.elapsed() > SETTLES
                // (the clock may have been ahead that day)
                && seconds().abs_diff(s.settings.looked) > LOOKED;
            if looks {
                s.settings.looked = seconds(); // (whatever it finds: once is enough)
                self.keep(&mut s);
            }
            drop(s);

            if on && f.frames > WORKS {
                self.guard.over(CARD);
            }
            if left && !tried && !real::at_work() {
                self.give_back();
            }
            tried = left;
            self.hush();
            if self.line.is_none() {
                self.tend_units(); // (inside a DAW, `follow` does)
            }
            if still {
                self.save();
            }
            if looks {
                let _ = std::thread::Builder::new().name("novedades".into()).spawn(|| {
                    if let Err(e) = self.look_for_news() {
                        self.log(&e);
                    }
                });
            }
            if through != choice {
                (mute, through) = (None, choice.clone());
            }
            // (it is said once, so not while there is nothing installed to play with)
            match (on && ready && self.line.is_none(), &mute) {
                (false, _) => mute = None,
                (true, None) => mute = Some((Instant::now(), heard, false)),
                (true, Some((_, was, false))) if *was != heard => mute = Some((Instant::now(), heard, true)),
                (true, Some((t, _, false))) if t.elapsed() > MUTE => {
                    mute = Some((Instant::now(), heard, true));
                    self.note(&if through_pedal {
                        "No llega tu guitarra desde la pedalera. Comprueba su cable y su volumen.".into()
                    } else if unit {
                        format!(
                            "No llega sonido por la entrada {} de tu multiefectos. Si lo has callado en él, elige en \
                             Ajustes su entrada sin efectos (DI o «Dry»).",
                            choice.input + 1
                        )
                    } else {
                        nothing_comes_in(&choice)
                    });
                }
                _ => {}
            }
            tight = match tight {
                n if n > LOOKS => n,
                n if on && load > live::TIGHT => n + 1,
                _ => 0,
            };
            if tight == LOOKS {
                tight += 1;
                self.note(
                    "El equipo va al límite y el sonido puede cortarse. Enchufa el cargador, cierra \
                     otros programas, quita una pedalera o quita bloques del preset.",
                );
            }
        }
    }

    /// Silence, and everything is written: the program can end. (Its threads may be anywhere.)
    pub fn end(&self) {
        if self.over.swap(true, AcqRel) {
            return;
        }
        LINK.set_volume(live::SILENT);
        std::thread::sleep(Duration::from_millis(40));
        {
            let mut s = self.lock();
            s.pedals.iter().for_each(|p| p.stop.store(true, Relaxed));
            if let Some(job) = &s.job {
                job.stop.store(true, Relaxed);
            }
            self.tell(&mut s);
        }
        self.choice.fetch_add(1, Release);
        LINK.end();
        if let Some(Ok(rack)) = lock(&self.engine).take().map(JoinHandle::join) {
            rack.end(); // (each one leaves its bank as it is when it goes)
        }
        if let Some(janitor) = lock(&self.janitor).take() {
            let _ = janitor.join();
        }
        let _ = self.free(|_| true); // (those that couldn't be written, for the last time)
        self.log(&LINK.figures().report());
        self.lock().unsaved.get_or_insert_with(Instant::now);
        self.save();
        // (a driver that doesn't answer isn't waited for)
        let sound = lock(&self.sound).take();
        let began = Instant::now();
        while sound.as_ref().is_some_and(|t| !t.is_finished()) && began.elapsed() < LAST {
            std::thread::sleep(Duration::from_millis(5));
        }
        if sound.is_none_or(|t| t.is_finished()) {
            self.give_back(); // (a pedal that couldn't be played through is given back too)
        }
        self.save(); // (what this session with the card has taught)
        self.guard.end();
        // (the multi-effects are let go whatever the card does, and last: a MIDI that hangs keeps nothing of the user's)
        self.tend_units();
    }
}

fn nothing_comes_in(choice: &Choice) -> String {
    let right = guitar(&choice.card);
    let what = if choice.input == right {
        "Si ya estás tocando, sube su ganancia en la tarjeta, o elige otra entrada en Ajustes.".into()
    } else {
        format!("En esta tarjeta la guitarra va en la {}: elígela en Ajustes.", right + 1)
    };
    format!("No llega sonido por la entrada {}. {what}", choice.input + 1)
}

impl Owner for App {
    fn wanted(&self) -> (Choice, usize, usize) {
        let s = self.lock();
        (s.settings.sound.clone(), s.settings.reserve, self.choice.load(Acquire))
    }
    fn changed(&self, since: usize) -> bool {
        self.choice.load(Acquire) != since || self.over()
    }
    fn over(&self) -> bool {
        self.over.load(Acquire)
    }
    fn tell(&self, now: Now) {
        let line = match &now {
            Now::Off => "Sin tarjeta de sonido.".into(),
            Now::Starting => String::new(),
            Now::On(has) => format!("La tarjeta suena, con {} muestras.", has.buffer),
            Now::Error(e) => e.clone(),
        };
        if !line.is_empty() {
            self.log(&line);
        }
        let mut s = self.lock();
        if let Now::On(has) = &now {
            s.has = Some((s.settings.sound.card.clone(), has.clone()));
        }
        // (a cable that moved: the system said that it was back before anybody knew that it had gone)
        if matches!(now, Now::Error(_)) && s.plugged.take().is_some_and(|t| t.elapsed() < AGO) {
            self.choice.fetch_add(1, Release);
        }
        s.now = now;
        App::tell(self, &mut s);
    }
    fn may_open(&self, choice: &mut Choice) -> Result<(), String> {
        if !self.guard.begin(CARD, &choice.card) {
            return Err(format!(
                "La última vez, la app se cerró sin que «{}» llegara a sonar, así que ahora no la ha abierto. \
                 Pulsa «Volver a intentar», o elige otra tarjeta.",
                choice.card
            ));
        }
        if asio::pedal().as_ref() == Some(&choice.card) {
            choice.input = self.take_pedal().inspect_err(|_| self.guard.over(CARD))?;
            let mut s = self.lock();
            s.settings.sound.input = choice.input;
            self.keep(&mut s);
        } else {
            choice.unit = self.lock().settings.units.get(&key(&choice.card)).is_some_and(|u| u.on);
        }
        Ok(())
    }
    fn played(&self, choice: &Choice) {
        self.guard.over(CARD);
        self.give_back();
        let figures = LINK.figures();
        // (of a card that didn't open there are none: they would be those of the silence meanwhile)
        if figures.frames == 0 || !matches!(self.lock().now, Now::On(_)) {
            return;
        }
        self.log(&format!("{} {}\n{}", choice.card, asio::report(), figures.report()));
        let mut s = self.lock();
        let is = &s.settings.sound;
        if (&is.card, is.buffer) == (&choice.card, choice.buffer) {
            s.settings.reserve = figures.next();
            self.keep(&mut s);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The apps of a process share the link that their engines play on: one at a time, or the end of one is heard by
    /// another's engine.
    pub static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn the_likely_card_and_where_the_guitar_goes_in_it() {
        let cards = ["ASIO4ALL v2", "M-Audio AIR 192 4 ASIO"].map(String::from);
        assert_eq!(likely(&cards, None), Some(&cards[1]));
        assert_eq!(likely(&cards[..1], None), Some(&cards[0]));
        assert_eq!(likely(&cards[..1], Some(&cards[0])), None);
        assert_eq!(["2- UltraRig Audio", "UltraRig Audio", "- X", "7"].map(plain), ["UltraRig Audio", "UltraRig Audio", "- X", "7"]);
        for name in ["M-Audio AIR 192|4 ASIO", "M-Audio AIR 192 4", "AIR 192-4 Vocal Studio Pro"] {
            assert_eq!(guitar(name), 1, "{name}");
        }
        for name in ["M-Audio AIR 192|6", "M-Audio AIR 192|14 ASIO", "ASIO4ALL v2", ""] {
            assert_eq!(guitar(name), 0, "{name}");
        }
        assert!(nothing_comes_in(&first("M-Audio AIR 192|4")).contains("entrada 2. Si ya"));
        let other = Choice { input: 0, ..first("M-Audio AIR 192|4") };
        assert!(nothing_comes_in(&other).contains("entrada 1. En esta tarjeta la guitarra va en la 2"));
    }

    #[test]
    fn every_page_that_comes_is_asked_until_one_answers() {
        let _one = lock(&ONE);
        let folder = std::env::temp_dir().join(format!("js-ultrarig-cerrar-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let app = App::start(&folder).unwrap();
        let asked = |page| app.look(page, &mut 0).unwrap().contains(&json!({ "ask": "close" }));
        assert!(!app.ask_to_close(), "sin nadie a quien preguntar, se cierra");
        // (the computer has just woken up: nobody is at the end of this one any more)
        let old = app.new_page();
        assert!(!asked(old) && app.ask_to_close());
        assert!(asked(old) && !asked(old));
        let new = app.new_page();
        assert!(asked(new) && !asked(new));
        app.knows_it_closes();
        assert!(!asked(app.new_page()));
        app.end();
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
