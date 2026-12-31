// The pedals there are, played together: one after another, or side by side with the guitar going
// into all of them. The engine's thread plays the first one, and each of the others has a thread of
// its own. One after another they work at the same time too, each on what the one before it gave in
// the block before: that is `BLOCK` frames more of delay for each, and as many pedals as the
// computer has processors.
use crate::{
    live::{self, BLOCK, LINK},
    nam,
    port::{Device, Port},
    system,
};
use std::{
    collections::VecDeque,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::*},
        mpsc::{Receiver, Sender},
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
    },
    thread::Thread,
    time::{Duration, Instant},
};

const FULL: i32 = 1 << 23;
/// Blocks a fade takes (5 ms), and those of silence between the two of a change for each pedal the
/// sound goes through: more than any version takes to give what it was given (448 frames), so that
/// what is left of the sound before, and the hard start of what comes, are over when it is heard.
const FADE: usize = 4;
const QUIET: usize = 8;
/// The most frames that a pedal may sound later than the others: 30 ms.
pub const LATEST: usize = 1440;
/// How long the engine looks for the others without sleeping.
const LOOK: Duration = Duration::from_micros(150);

/// What a place holds: `Rig`, or a test's stand-in.
pub trait Player: Device + Send + 'static {
    /// Takes `BLOCK` frames of L/R and gives as many. An error, and it plays no more.
    fn block(&mut self, input: &[i32], out: &mut Vec<i32>) -> Result<(), String>;
    /// It has something that isn't kept yet.
    fn owes(&self) -> bool;
}

/// How a place sounds: what its output is multiplied by, left and right.
pub type Gains = [f32; 2];

pub enum Order<P> {
    /// Into a place, instead of what it has. The number is whoever's who asks: it comes back.
    Put(usize, usize, Box<P>),
    Take(usize),
    Gains(usize, Gains),
    /// Side by side, it sounds this many frames later than it would.
    Late(usize, usize),
    /// Side by side (true), or one after another.
    Side(bool),
    /// The NAM captures at a place's input, instead of those it has.
    Nam(usize, Box<nam::Chain>),
    /// What one of them does: the place, its number and the rest.
    NamSet(usize, usize, nam::Set),
    /// What their gate does.
    NamGate(usize, nam::Gate),
}

/// (The first number is the place. Only the tests look at it.)
#[cfg_attr(not(test), allow(dead_code))]
pub enum News<P> {
    /// It plays from now on.
    Plays(usize, usize),
    /// It is out of its place: nobody plays it.
    Out(usize, Box<P>),
    /// The same, because of itself.
    Failed(usize, usize, Box<P>, String),
    /// NAM captures that are out of their place.
    Nam(Box<nam::Chain>),
    /// Somewhere else is a followed pedal (`Port::at`).
    Moved,
}

struct Cell<P> {
    pedal: Option<Box<P>>,
    turn: usize,
    input: [i32; 2 * BLOCK],
    out: Vec<i32>,
    error: Option<String>,
    /// The NAM captures the input goes through, and how much of it is let through, now and from the
    /// next block on. (The fade goes after them: a capture of a loud amp would undo it.)
    nam: Box<nam::Chain>,
    taken: [Gains; 2],
    moved: bool,
}

struct Place<P> {
    /// Whoever plays it has it, and between blocks the engine. Nobody ever waits for it: the two
    /// numbers say whose it is.
    cell: Mutex<Cell<P>>,
    port: &'static Port,
    /// Blocks its thread was asked for, and those it has done.
    asked: AtomicUsize,
    done: AtomicUsize,
    /// Its thread has processors enough to wait for the next block awake.
    awake: AtomicBool,
    owes: AtomicBool,
    over: AtomicBool,
    engine: OnceLock<Thread>,
}

/// What a place gave, to be heard later.
struct Later {
    ring: Vec<[i32; 2]>,
    at: usize,
    /// How much, now and from the next block on.
    by: [usize; 2],
}
impl Later {
    fn new() -> Self {
        Self { ring: vec![[0; 2]; LATEST + 1], at: 0, by: [0; 2] }
    }
    fn forget(&mut self) {
        self.ring.fill([0; 2]);
    }
    /// The block that comes in, out as late as it has to be. From one lateness to another with no
    /// step: the first goes as the second comes.
    fn pass(&mut self, block: &mut [i32]) {
        let [was, is] = self.by;
        self.by[0] = is;
        let (n, all) = ((block.len() / 2) as f64, self.ring.len());
        for (k, frame) in block.chunks_exact_mut(2).enumerate() {
            self.ring[self.at] = [frame[0], frame[1]];
            let [old, new] = [was, is].map(|by| self.ring[(self.at + all - by) % all]);
            let part = (k + 1) as f64 / n;
            for c in 0..2 {
                frame[c] = old[c] + ((new[c] - old[c]) as f64 * part) as i32;
            }
            self.at = (self.at + 1) % all;
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<P: Player> Place<P> {
    /// A block of its pedal, on whichever thread.
    fn play(&self) {
        let mut cell = lock(&self.cell);
        let Cell { pedal, input, out, error, nam, taken, moved, .. } = &mut *cell;
        out.clear();
        if let Some(p) = pedal {
            // (one that goes wrong is left out: the pedal goes on without them)
            if catch_unwind(AssertUnwindSafe(|| nam.run(input))).is_err() {
                nam.off();
            }
            scale(input, *taken);
            // (all it does: the engine would wait for ever for a thread that is gone)
            let done = catch_unwind(AssertUnwindSafe(|| {
                *moved |= self.port.exchange(&mut **p);
                p.block(input, out)?;
                self.owes.store(p.owes(), Relaxed);
                Ok(())
            }));
            *error = done.unwrap_or_else(|_| Err("UltraRig hizo algo que no se esperaba.".into())).err();
        }
        out.resize(2 * BLOCK, 0);
    }

    /// Its own thread, for as long as there is a rack.
    fn work(&self) {
        let _audio = system::audio();
        let mut awake = Duration::ZERO;
        while !self.over.load(Acquire) {
            let asked = self.asked.load(Acquire);
            if asked == self.done.load(Relaxed) {
                let since = Instant::now();
                while since.elapsed() < awake && asked == self.asked.load(Acquire) {
                    std::hint::spin_loop();
                }
                awake = awake.saturating_sub(since.elapsed());
                if asked == self.asked.load(Acquire) {
                    std::thread::park();
                }
                continue;
            }
            let clock = Instant::now();
            self.play();
            awake = if self.awake.load(Relaxed) {
                (awake + live::AWAKE).saturating_sub(clock.elapsed())
            } else {
                Duration::ZERO
            };
            self.done.store(asked, Release);
            if let Some(t) = self.engine.get() {
                t.unpark();
            }
        }
    }
}

/// What the rest of the program sees of the places.
pub struct Places<P>(Vec<Arc<Place<P>>>);

impl<P> Clone for Places<P> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<P> Places<P> {
    /// A pedal has saved something that isn't in its bank yet.
    pub fn owes(&self, place: usize) -> bool {
        self.0[place].owes.load(Relaxed)
    }
}

pub struct Rack<P> {
    places: Vec<Arc<Place<P>>>,
    threads: Vec<Thread>,
    orders: Receiver<Order<P>>,
    news: Sender<News<P>>,
    /// The places with a pedal, in their order.
    on: Vec<usize>,
    side: bool,
    /// Changes that wait for silence.
    next: VecDeque<Order<P>>,
    /// How much is heard, in blocks of `FADE`; and the blocks of silence left.
    heard: usize,
    quiet: usize,
    /// How much of what goes in is let through, as `heard`.
    taken: usize,
    /// What each place's output is multiplied by, now and from the next block on.
    gains: Vec<[Gains; 2]>,
    later: Vec<Later>,
    /// What each place gave in the last block.
    gave: Vec<Vec<i32>>,
    /// The last frame that was heard.
    last: [i32; 2],
    processors: usize,
}

impl<P: Player> Rack<P> {
    /// A place for each of `ports`, all of them empty.
    pub fn new(ports: &[&'static Port], orders: Receiver<Order<P>>, news: Sender<News<P>>) -> Self {
        let places: Vec<_> = ports
            .iter()
            .map(|port| {
                Arc::new(Place {
                    cell: Mutex::new(Cell {
                        pedal: None,
                        turn: 0,
                        input: [0; 2 * BLOCK],
                        out: Vec::with_capacity(8 * BLOCK),
                        error: None,
                        nam: Box::default(),
                        taken: [[0.; 2]; 2],
                        moved: false,
                    }),
                    port,
                    asked: AtomicUsize::new(0),
                    done: AtomicUsize::new(0),
                    awake: AtomicBool::new(false),
                    owes: AtomicBool::new(false),
                    over: AtomicBool::new(false),
                    engine: OnceLock::new(),
                })
            })
            .collect();
        // (the engine always plays one of them itself)
        let threads = places
            .iter()
            .enumerate()
            .skip(1)
            .map_while(|(i, place)| {
                let place = place.clone();
                let thread = std::thread::Builder::new().name(format!("pedalera {}", i + 1));
                Some(thread.stack_size(8 << 20).spawn(move || place.work()).ok()?.thread().clone())
            })
            .collect();
        let n = places.len();
        Self {
            places,
            threads,
            orders,
            news,
            on: Vec::with_capacity(n),
            side: false,
            // shortcut: more than all of them can be asked at once, with their captures (some sixty files in each); beyond
            // that it grows on the sound's thread. Count them if anybody gets there.
            next: VecDeque::with_capacity(64 * n + 64),
            heard: 0,
            quiet: 0,
            taken: 0,
            gains: vec![[[1.; 2]; 2]; n],
            later: (0..n).map(|_| Later::new()).collect(),
            gave: vec![vec![0; 2 * BLOCK]; n],
            last: [0; 2],
            processors: system::threads(),
        }
    }

    /// Those that can be played at once.
    pub fn most(&self) -> usize {
        self.threads.len() + 1
    }

    pub fn places(&self) -> Places<P> {
        Places(self.places.clone())
    }

    /// Blocks until nothing that a change does to what goes in is heard at the end.
    fn settles(&self) -> usize {
        // (side by side, one that sounds later begins later too)
        let late = self.on.iter().map(|i| self.later[*i].by[1]).max().unwrap_or(0);
        if self.side { QUIET + late.div_ceil(BLOCK) } else { (QUIET + 1) * self.on.len().max(1) }
    }

    fn tell(&self, news: News<P>) {
        let _ = self.news.send(news); // (nobody there: the program is ending)
    }

    /// Takes the pedal out of a place, if there is one.
    fn out(&mut self, i: usize) -> Option<(usize, Box<P>)> {
        self.on.retain(|p| *p != i);
        self.later[i].forget();
        let place = &self.places[i];
        let mut cell = lock(&place.cell);
        let pedal = cell.pedal.take()?;
        place.port.plug(false);
        place.owes.store(false, Relaxed);
        Some((cell.turn, pedal))
    }

    /// Nothing is heard: what was asked for is done.
    fn change(&mut self, order: Order<P>) {
        match order {
            Order::Put(i, turn, pedal) => {
                if let Some((_, old)) = self.out(i) {
                    self.tell(News::Out(i, old));
                }
                let mut cell = lock(&self.places[i].cell);
                (cell.pedal, cell.turn, cell.error) = (Some(pedal), turn, None);
                drop(cell);
                self.on.push(i);
                self.on.sort_unstable();
                self.places[i].port.plug(true);
                self.tell(News::Plays(i, turn));
            }
            Order::Take(i) => {
                if let Some((_, old)) = self.out(i) {
                    self.tell(News::Out(i, old));
                }
            }
            Order::Side(side) => self.side = side,
            Order::Gains(i, g) => self.gains[i][1] = g,
            Order::Late(i, by) => self.later[i].by[1] = by.min(LATEST),
            Order::Nam(i, nam) => {
                let old = std::mem::replace(&mut lock(&self.places[i].cell).nam, nam);
                self.tell(News::Nam(old));
            }
            Order::NamSet(i, id, set) => lock(&self.places[i].cell).nam.set(id, set),
            Order::NamGate(i, gate) => lock(&self.places[i].cell).nam.gate(gate),
        }
        self.gave.iter_mut().for_each(|g| g.fill(0));
        self.later.iter_mut().for_each(Later::forget);
    }

    /// The pedals out of their places, when nobody plays them any more.
    pub fn end(mut self) -> Vec<(usize, Box<P>)> {
        // (those that never came to play too)
        while let Ok(order) = self.orders.try_recv() {
            self.next.push_back(order);
        }
        let mut all = Vec::new();
        for order in std::mem::take(&mut self.next) {
            if let Order::Put(i, _, pedal) = order {
                all.push((i, pedal));
            }
        }
        for i in 0..self.places.len() {
            all.extend(self.out(i).map(|(_, p)| (i, p)));
        }
        all
    }

    /// Every pedal does a block: the first on this thread, the others on theirs.
    fn play(&mut self) {
        let Some((first, others)) = self.on.split_first() else { return };
        for &i in others {
            let place = &self.places[i];
            place.engine.get_or_init(std::thread::current);
            place.awake.store(self.processors >= 2 * self.on.len() + 2 && LINK.heard(), Relaxed);
            place.asked.fetch_add(1, Release);
            self.threads[i - 1].unpark();
        }
        self.places[*first].play();
        let since = Instant::now();
        for &i in others {
            let place = &self.places[i];
            while place.done.load(Acquire) != place.asked.load(Relaxed) {
                if self.processors > self.on.len() && since.elapsed() < LOOK {
                    std::hint::spin_loop();
                } else {
                    std::thread::park();
                }
            }
        }
    }
}

impl<P> Drop for Rack<P> {
    fn drop(&mut self) {
        for place in &self.places {
            place.over.store(true, Release);
        }
        self.threads.iter().for_each(Thread::unpark);
    }
}

/// What `from` gives, louder or softer, going from the first of the two gains to the second. With
/// both at 1 it is what it was, to the last bit.
fn scale(from: &mut [i32], [was, is]: [Gains; 2]) {
    if was == [1.; 2] && is == [1.; 2] {
        return;
    }
    let n = (from.len() / 2) as f32;
    for (k, frame) in from.chunks_exact_mut(2).enumerate() {
        let part = (k + 1) as f32 / n;
        for c in 0..2 {
            let gain = was[c] + (is[c] - was[c]) * part;
            frame[c] = ((frame[c] as f32 * gain) as i32).clamp(-FULL, FULL - 1);
        }
    }
}

impl<P: Player> live::Pedal for Rack<P> {
    fn block(&mut self, input: &[i32], out: &mut Vec<i32>) {
        while let Ok(order) = self.orders.try_recv() {
            match order {
                Order::Gains(i, g) => self.gains[i][1] = g,
                Order::Late(i, by) => self.later[i].by[1] = by.min(LATEST),
                // (behind the captures it is for, if they are waiting)
                Order::NamSet(i, id, set) if self.next.is_empty() => lock(&self.places[i].cell).nam.set(id, set),
                Order::NamGate(i, gate) if self.next.is_empty() => lock(&self.places[i].cell).nam.gate(gate),
                other => self.next.push_back(other),
            }
        }
        if (self.heard, self.taken) == (0, 0) && !self.next.is_empty() {
            while let Some(order) = self.next.pop_front() {
                self.change(order);
            }
            self.quiet = self.settles();
        }

        // (what goes in ends and begins softly too: an echo gives a step back long after the silence)
        let was = self.taken;
        self.taken = if self.next.is_empty() { FADE.min(was + 1) } else { was.saturating_sub(1) };
        let taken = [was, self.taken].map(|t| [t as f32 / FADE as f32; 2]);
        for k in 0..self.on.len() {
            let i = self.on[k];
            let first = k == 0 || self.side;
            let from = if first { input } else { &self.gave[self.on[k - 1]] };
            let mut cell = lock(&self.places[i].cell);
            cell.input.copy_from_slice(from);
            if !first {
                // (a pedal hears only the left side: it gets both in it)
                cell.input.chunks_exact_mut(2).for_each(|f| f.fill((f[0] + f[1]) / 2));
            }
            cell.taken = taken;
        }
        self.play();
        out.resize(2 * BLOCK, 0);
        let (mut failed, mut moved) = (None, false);
        for (k, &i) in self.on.iter().enumerate() {
            let mut cell = lock(&self.places[i].cell);
            moved |= std::mem::take(&mut cell.moved);
            if let Some(why) = cell.error.take() {
                failed.get_or_insert((i, why));
            }
            scale(&mut cell.out, self.gains[i]);
            self.gains[i][0] = self.gains[i][1];
            self.gave[i].copy_from_slice(&cell.out[..2 * BLOCK]);
            if self.side {
                self.later[i].pass(&mut cell.out);
                // (over 24 bits it isn't cut here: there is still the volume)
                for (o, v) in out.iter_mut().zip(&cell.out) {
                    *o = o.saturating_add(*v);
                }
            } else if k + 1 == self.on.len() {
                out.copy_from_slice(&cell.out[..2 * BLOCK]);
            }
        }

        if moved {
            self.tell(News::Moved);
        }
        if let Some((i, why)) = failed {
            if let Some((turn, pedal)) = self.out(i) {
                self.tell(News::Failed(i, turn, pedal, why));
            }
            self.gave.iter_mut().for_each(|g| g.fill(0));
            // (from where the sound was left to nothing within the block, with no step)
            out.chunks_exact_mut(2).for_each(|f| f.copy_from_slice(&self.last));
            scale(out, [[1.; 2], [0.; 2]]);
            (self.heard, self.quiet, self.last) = (0, self.settles(), [0; 2]);
            return;
        }
        let was = self.heard;
        if !self.next.is_empty() {
            self.heard = was.saturating_sub(1);
        } else if self.quiet > 0 {
            self.quiet -= 1;
        } else if was < FADE {
            self.heard += 1;
        }
        scale(out, [was, self.heard].map(|h| [h as f32 / FADE as f32; 2]));
        self.last.copy_from_slice(&out[2 * BLOCK - 2..]);
    }
}

/// Frames of delay through `n` pedals of `each`. One after another, each but the first waits a block for
/// the one before. `daw`: it plays in a project, and its pedals are early (`rig::early`) or not: the block
/// that they give early makes up for those waits, and one that isn't comes late by the one queued for it.
pub fn delay(side: bool, n: usize, each: usize, daw: Option<bool>) -> usize {
    if n == 0 {
        return 0;
    }
    let (n, waits) = if side { (1, 0) } else { (n, n - 1) };
    let blocks = match daw {
        None => waits,
        Some(true) => 0,
        Some(false) => waits + 1,
    };
    n * each + blocks * BLOCK
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{live::Pedal, port::Say};
    use std::sync::mpsc::channel;

    /// Gives what it takes times `gain`, a block of its own later, on as many threads as it is told.
    struct Amp {
        gain: i32,
        last: Vec<i32>,
        slow: Duration,
        /// Blocks until it fails, and how.
        fails: Option<(usize, bool)>,
        said: Vec<u8>,
    }
    fn amp(gain: i32) -> Amp {
        Amp { gain, last: vec![0; 2 * BLOCK], slow: Duration::ZERO, fails: None, said: Vec::new() }
    }
    impl Device for Amp {
        fn hear(&mut self, say: Say) {
            match say {
                Say::Bytes(b) => self.said.extend(b),
                // (as if its gain were the preset it is at)
                Say::Where => self.said.extend(format!("LVL p={} s=0\n", self.gain).bytes()),
                _ => {}
            }
        }
        fn said(&mut self, to: &mut Vec<u8>) {
            to.append(&mut self.said);
        }
    }
    impl Player for Amp {
        fn block(&mut self, input: &[i32], out: &mut Vec<i32>) -> Result<(), String> {
            if let Some((left, panics)) = &mut self.fails {
                if *left == 0 {
                    assert!(!*panics, "a propósito");
                    return Err("se acabó".into());
                }
                *left -= 1;
            }
            std::thread::sleep(self.slow);
            out.extend(self.last.iter().map(|v| v * self.gain));
            self.last.copy_from_slice(input);
            Ok(())
        }
        fn owes(&self) -> bool {
            self.gain == 7
        }
    }

    struct Bench {
        rack: Rack<Amp>,
        orders: Sender<Order<Amp>>,
        news: Receiver<News<Amp>>,
        ports: Vec<&'static Port>,
        /// Blocks played, and all that came out.
        at: usize,
        out: Vec<i32>,
    }
    /// What goes in at a frame.
    fn guitar(frame: usize) -> i32 {
        (frame % 1000) as i32 + 1
    }
    impl Bench {
        fn new(places: usize) -> Self {
            let ports: Vec<&'static Port> = (0..places).map(|_| &*Box::leak(Box::new(Port::new()))).collect();
            let ((orders, its), (tell, news)) = (channel(), channel());
            Self { rack: Rack::new(&ports, its, tell), orders, news, ports, at: 0, out: Vec::new() }
        }
        fn put(&self, i: usize, amp: Amp) {
            self.orders.send(Order::Put(i, 10 + i, Box::new(amp))).unwrap();
        }
        fn run(&mut self, blocks: usize) {
            for _ in 0..blocks {
                let from = self.at * BLOCK;
                let input: Vec<i32> = (from..from + BLOCK).flat_map(|f| [guitar(f), 3 * guitar(f)]).collect();
                let mut out = Vec::new();
                self.rack.block(&input, &mut out);
                assert_eq!(out.len(), 2 * BLOCK);
                self.out.extend(out);
                self.at += 1;
            }
        }
        /// The last block is the guitar of `delay` blocks before, times these. (Its right side goes
        /// in three times as loud: from the second pedal on, both are twice the left one.)
        fn last_is(&self, delay: usize, left: i32, right: i32) {
            let from = (self.at - 1 - delay) * BLOCK;
            for (k, f) in self.out[self.out.len() - 2 * BLOCK..].chunks_exact(2).enumerate() {
                assert_eq!(f, [guitar(from + k) * left, guitar(from + k) * right], "{k}");
            }
        }
        fn names(&self) -> Vec<String> {
            let name = |n: News<Amp>| match n {
                News::Plays(i, turn) => format!("suena {i} {turn}"),
                News::Out(i, p) => format!("fuera {i} x{}", p.gain),
                News::Failed(i, turn, p, why) => format!("falla {i} {turn} x{}: {why}", p.gain),
                News::Nam(_) => "capturas".into(),
                News::Moved => "movida".into(),
            };
            self.news.try_iter().map(name).collect()
        }
    }
    /// Up to four of them in a row.
    const SETTLE: usize = 4 * (QUIET + 1) + FADE + 8;

    #[test]
    fn one_pedal_sounds_as_it_is() {
        let mut b = Bench::new(3);
        b.run(3);
        assert!(b.out.iter().all(|v| *v == 0));
        b.put(1, amp(5));
        b.run(SETTLE);
        b.last_is(1, 5, 15);
        assert_eq!(b.names(), ["suena 1 11"]);
        // it comes in from nothing, with no step on the way
        let steps = b.out.chunks_exact(2).map(|f| f[0]).collect::<Vec<_>>();
        assert!(steps.windows(2).all(|w| (w[1] - w[0]).abs() < 100 || w[1] <= 5 || w[0] >= 4900));
        assert!(b.ports[1].session() == 1 && b.ports[0].session() == 0);
        // another in its place: the first goes out, and its console with it
        b.put(1, amp(2));
        b.run(1);
        assert_eq!(b.names(), [""; 0]);
        b.run(SETTLE);
        b.last_is(1, 2, 6);
        assert_eq!(b.names(), ["fuera 1 x5", "suena 1 11"]);
        assert_eq!(b.ports[1].session(), 2);
        b.orders.send(Order::Take(1)).unwrap();
        b.run(SETTLE);
        assert!(b.out[b.out.len() - 128..].iter().all(|v| *v == 0));
        assert_eq!(b.names(), ["fuera 1 x2"]);
        assert_eq!(b.ports[1].session(), 0);
    }

    #[test]
    fn several_go_one_after_another_or_side_by_side() {
        let mut b = Bench::new(4);
        for (i, gain) in [(3, 7), (0, 2), (2, 3)] {
            b.put(i, amp(gain));
        }
        b.run(SETTLE);
        // each takes a block, and there is another between each two
        b.last_is(5, 84, 84);
        assert_eq!([None, Some(true), Some(false)].map(|daw| delay(false, 3, BLOCK, daw) / BLOCK), [5, 3, 6]);
        assert_eq!((0..4).map(|i| b.rack.places().owes(i)).collect::<Vec<_>>(), [false, false, false, true]);
        b.orders.send(Order::Side(true)).unwrap();
        b.run(SETTLE);
        b.last_is(1, 12, 36);
        assert_eq!((delay(true, 3, BLOCK, None), delay(true, 0, BLOCK, None), delay(false, 1, 9, None)), (BLOCK, 0, 9));
        assert_eq!([Some(true), Some(false)].map(|daw| delay(true, 3, BLOCK, daw) / BLOCK), [1, 2]);
        // one of them to the left, another silent; and no step while they change
        b.orders.send(Order::Gains(3, [1., 0.])).unwrap();
        b.orders.send(Order::Gains(0, [0., 0.])).unwrap();
        b.run(2);
        b.last_is(1, 10, 9);
        b.orders.send(Order::Side(false)).unwrap();
        b.orders.send(Order::Gains(3, [1., 1.])).unwrap();
        b.orders.send(Order::Take(2)).unwrap();
        b.orders.send(Order::Gains(0, [1., 1.])).unwrap();
        b.run(SETTLE);
        b.last_is(3, 28, 28);
        assert_eq!(b.rack.end().len(), 2);
    }

    #[test]
    fn a_capture_at_a_place_is_in_the_way_of_what_goes_in() {
        let mut b = Bench::new(2);
        b.put(0, amp(5));
        // (one that gives back nothing of what it is given)
        let mute = br#"{"version":"0.5.4","architecture":"Linear","config":{"receptive_field":1,"bias":false},"weights":[0.0]}"#;
        let set = |on| nam::Set { on, input: 0, output: 0 };
        let mut chain = nam::Chain::default();
        chain.0.push(nam::Slot::load(7, mute, set(true)).unwrap());
        b.orders.send(Order::Nam(0, Box::new(chain))).unwrap();
        b.run(SETTLE);
        b.last_is(1, 0, 0);
        b.orders.send(Order::NamSet(0, 7, set(false))).unwrap();
        b.run(SETTLE);
        b.last_is(1, 5, 15);
        // one that gives back all of it, whose gate is shut to a guitar as soft as this one (-78 dBFS), in time
        let same = br#"{"version":"0.5.4","architecture":"Linear","config":{"receptive_field":1,"bias":false},"weights":[1.0]}"#;
        let mut chain = nam::Chain::default();
        chain.0.push(nam::Slot::load(8, same, set(true)).unwrap());
        chain.gate(nam::Gate { on: true, db: -60 });
        b.orders.send(Order::Nam(0, Box::new(chain))).unwrap();
        b.run(200);
        b.last_is(1, 0, 0);
        b.orders.send(Order::NamGate(0, nam::Gate::default())).unwrap();
        b.run(SETTLE);
        assert!(b.out[b.out.len() - 2 * BLOCK..].iter().any(|v| *v != 0));
        b.names();
        // the ones that were there come back, to be let go of
        b.orders.send(Order::Nam(0, Box::default())).unwrap();
        b.run(SETTLE);
        assert_eq!(b.names(), ["capturas"]);
    }

    #[test]
    fn a_followed_pedal_that_moves_is_told_once() {
        let mut b = Bench::new(1);
        b.ports[0].follow(true);
        b.put(0, amp(5));
        b.run(2000);
        assert_eq!((b.names(), b.ports[0].at()), (vec!["suena 0 10".into(), "movida".into()], Some([5, 0])));
    }

    #[test]
    fn one_may_sound_later_than_the_others() {
        let mut b = Bench::new(2);
        b.put(0, amp(1));
        b.put(1, amp(1000));
        for order in [Order::Side(true), Order::Late(0, 100), Order::Late(1, 0)] {
            b.orders.send(order).unwrap();
        }
        b.run(SETTLE + 8);
        // (what the two gave in the last block, apart: the first is under a thousand)
        let two = |b: &Bench, k: usize| {
            let v = b.out[b.out.len() - 2 * BLOCK + 2 * k];
            [v % 1000, v / 1000]
        };
        let went = |b: &Bench, frames: usize, k: usize| guitar((b.at - 1) * BLOCK + k - BLOCK - frames) % 1000;
        for k in 0..BLOCK {
            assert_eq!(two(&b, k)[0], went(&b, 100, k), "{k}");
        }
        // from a lateness to another there is no step, and more than there may be is the most
        b.orders.send(Order::Late(0, usize::MAX)).unwrap();
        b.orders.send(Order::Gains(1, [0.; 2])).unwrap();
        b.run(3);
        for k in 0..BLOCK {
            assert_eq!(b.out[b.out.len() - 2 * BLOCK + 2 * k], guitar((b.at - 1) * BLOCK + k - BLOCK - LATEST), "{k}");
        }
        let mut later = Later::new();
        let tone = |f: usize| ((f as f64 * 0.0576).cos() * 1e6) as i32;
        let mut all = Vec::new();
        for block in 0..100 {
            if block % 10 == 9 {
                later.by[1] = block * 14;
            }
            let mut v: Vec<i32> = (block * BLOCK..(block + 1) * BLOCK).flat_map(|f| [tone(f); 2]).collect();
            later.pass(&mut v);
            all.extend(v.iter().step_by(2).copied());
        }
        let most = all[2 * LATEST..].windows(2).map(|w| (w[1] - w[0]).abs()).max().unwrap();
        assert!(most < 57_600 + 2_000_000 / BLOCK as i32, "{most}");
        // one after another it doesn't count, and what it had isn't heard afterwards
        b.orders.send(Order::Gains(1, [0.001; 2])).unwrap();
        b.orders.send(Order::Side(false)).unwrap();
        b.run(SETTLE);
        b.last_is(3, 2, 2);
    }

    #[test]
    fn one_that_fails_goes_and_the_others_go_on() {
        let mut b = Bench::new(3);
        b.put(0, amp(2));
        b.put(1, Amp { fails: Some((60, false)), ..amp(3) });
        b.put(2, Amp { fails: Some((120, true)), ..amp(5) });
        b.run(SETTLE);
        b.last_is(5, 60, 60);
        b.run(61 - SETTLE);
        b.run(SETTLE);
        b.last_is(3, 20, 20);
        assert_eq!(b.names()[3..], ["falla 1 11 x3: se acabó"]);
        b.run(121 - 61 - SETTLE);
        b.run(SETTLE);
        b.last_is(1, 2, 6);
        assert_eq!(b.names(), ["falla 2 12 x5: UltraRig hizo algo que no se esperaba."]);
        assert_eq!(b.ports.iter().map(|p| p.session()).collect::<Vec<_>>(), [1, 0, 0]);
        // and there may be another there afterwards
        b.put(2, amp(4));
        b.run(SETTLE);
        b.last_is(3, 16, 16);
    }

    /// Gives what it takes 448 frames later, as 14.1 does.
    struct Late(VecDeque<i32>, Option<usize>);
    fn late(fails: Option<usize>) -> Box<Late> {
        Box::new(Late(vec![0; 2 * 448].into(), fails))
    }
    impl Device for Late {
        fn hear(&mut self, say: Say) {
            assert!(!matches!(say, Say::Bytes(_)), "a propósito");
        }
        fn said(&mut self, _: &mut Vec<u8>) {}
    }
    impl Player for Late {
        fn block(&mut self, input: &[i32], out: &mut Vec<i32>) -> Result<(), String> {
            if let Some(left) = &mut self.1 {
                *left = left.checked_sub(1).ok_or("se acabó")?;
            }
            self.0.extend(input);
            out.extend(self.0.drain(..2 * BLOCK));
            Ok(())
        }
        fn owes(&self) -> bool {
            false
        }
    }
    /// The largest step from a frame to the next, in times those of the tone that goes in, with a
    /// change (what `then` asks for) at block 200.
    fn step<P: Player>(side: bool, pedals: Vec<Box<P>>, then: impl Fn(&Sender<Order<P>>, &[&'static Port])) -> f64 {
        let ports: Vec<&'static Port> = (0..4).map(|_| &*Box::leak(Box::new(Port::new()))).collect();
        let ((orders, its), (tell, _news)) = (channel(), channel());
        let mut rack = Rack::new(&ports, its, tell);
        orders.send(Order::Side(side)).unwrap();
        let n = if side { pedals.len() } else { 1 };
        for (i, p) in pedals.into_iter().enumerate() {
            orders.send(Order::Put(i, i, p)).unwrap();
        }
        let tone = |f: usize| ((f as f64 * 0.0576).cos() * 1e6) as i32;
        let mut all: Vec<i32> = Vec::new();
        for b in 0..400 {
            if b == 200 {
                then(&orders, &ports);
            }
            let input: Vec<i32> = (b * BLOCK..(b + 1) * BLOCK).flat_map(|f| [tone(f); 2]).collect();
            let mut out = Vec::new();
            rack.block(&input, &mut out);
            all.extend(out.iter().step_by(2));
        }
        let most = all.windows(2).map(|w| (w[1] - w[0]).abs()).max().unwrap();
        most as f64 / (57_600 * n) as f64
    }

    #[test]
    fn nothing_of_a_change_is_heard_late() {
        for side in [false, true] {
            for n in 1..=4 {
                for i in 0..n {
                    let row = || (0..n).map(|_| late(None)).collect::<Vec<_>>();
                    let put = step(side, row(), |o, _| o.send(Order::Put(i, 9, late(None))).unwrap());
                    let take = step(side, row(), |o, _| o.send(Order::Take(i)).unwrap());
                    let turn = step(side, row(), |o, _| o.send(Order::Side(!side)).unwrap());
                    // (side by side there are as many tones as pedals)
                    let most = if side { 1.1 } else { 1.1 * n as f64 };
                    assert!(put < 1.1 && take < 1.1 && turn < most, "{side} {n} {i}: {put} {take} {turn}");
                }
            }
        }
    }

    /// Gives it once more, half as loud, 100 ms after.
    struct Echo(Box<Late>, VecDeque<i32>);
    fn echo() -> Box<Echo> {
        Box::new(Echo(late(None), vec![0; 2 * 75 * BLOCK].into()))
    }
    impl Device for Echo {
        fn hear(&mut self, _: Say) {}
        fn said(&mut self, _: &mut Vec<u8>) {}
    }
    impl Player for Echo {
        fn block(&mut self, input: &[i32], out: &mut Vec<i32>) -> Result<(), String> {
            self.0.block(input, out)?;
            self.1.extend(&*out);
            out.iter_mut().zip(self.1.drain(..2 * BLOCK)).for_each(|(o, v)| *o += v / 2);
            Ok(())
        }
        fn owes(&self) -> bool {
            false
        }
    }

    #[test]
    fn an_echo_gives_no_step_of_a_change_back() {
        for side in [false, true] {
            for i in 0..2 {
                let row = || vec![echo(), echo()];
                let put = step(side, row(), |o, _| o.send(Order::Put(i, 9, echo())).unwrap());
                let take = step(side, row(), |o, _| o.send(Order::Take(i)).unwrap());
                let turn = step(side, row(), |o, _| o.send(Order::Side(!side)).unwrap());
                // (each makes the tone up to 1.5 times what it was, and a step would be 8 times)
                assert!(put < 3. && take < 3. && turn < 5., "{side} {i}: {put} {take} {turn}");
            }
        }
    }

    #[test]
    fn one_that_sounds_later_has_no_step_of_a_change_either() {
        for i in 0..2 {
            let most = step(true, vec![late(None), late(None)], |o, _| {
                o.send(Order::Late(0, LATEST)).unwrap();
                o.send(Order::Put(i, 9, late(None))).unwrap();
            });
            // (it takes a block to be later, a little steeper than the tone; a step would be 8 times)
            assert!(most < 2., "{i}: {most}");
        }
    }

    #[test]
    fn one_that_fails_goes_with_no_step() {
        for side in [false, true] {
            for i in 0..3 {
                let row = (0..3).map(|k| late((k == i).then_some(200))).collect();
                let most = step(side, row, |_, _| ());
                assert!(most < 1.1, "{side} {i}: {most}");
            }
        }
    }

    #[test]
    fn one_that_fails_at_its_port_goes_too() {
        for i in 0..2 {
            // (that it ends is what is looked for: the engine doesn't wait for a thread that is gone)
            step(false, vec![late(None), late(None)], |_, ports| {
                let user = ports[i].open().unwrap();
                assert!(ports[i].send(user, None, b"INFO"));
            });
        }
    }

    #[test]
    fn they_work_at_the_same_time() {
        let mut b = Bench::new(4);
        for i in 0..4 {
            b.put(i, Amp { slow: Duration::from_millis(4), ..amp(1) });
        }
        b.run(SETTLE);
        let since = Instant::now();
        b.run(20);
        let each = since.elapsed().as_secs_f64() * 1000. / 20.;
        assert!(each < 11., "{each} ms, y uno tras otro serían 16");
        b.last_is(7, 2, 2);
    }

    #[test]
    fn a_console_is_of_its_pedal() {
        let mut b = Bench::new(2);
        b.put(0, amp(1));
        b.put(1, amp(1));
        b.run(SETTLE);
        let users: Vec<_> = b.ports.iter().map(|p| p.open().unwrap()).collect();
        assert!(b.ports[0].send(users[0], None, b"uno") && b.ports[1].send(users[1], None, b"dos"));
        b.run(2);
        let said: Vec<_> = (0..2).map(|i| b.ports[i].receive(users[i], Duration::ZERO).unwrap()).collect();
        assert_eq!(said, [b"uno".to_vec(), b"dos".to_vec()]);
    }

    #[test]
    fn those_that_wait_come_out_at_the_end_too() {
        let mut b = Bench::new(2);
        b.put(0, amp(1));
        b.run(SETTLE);
        b.put(1, amp(2));
        b.put(0, amp(3));
        let mut all: Vec<_> = b.rack.end().into_iter().map(|(i, p)| (i, p.gain)).collect();
        all.sort_unstable();
        assert_eq!(all, [(0, 1), (0, 3), (1, 2)]);
    }

    #[test]
    fn too_loud_is_cut_and_no_more() {
        let mut v = vec![FULL - 1, -FULL, 100, -100];
        scale(&mut v, [[1.; 2]; 2]);
        assert_eq!(v, [FULL - 1, -FULL, 100, -100]);
        scale(&mut v, [[2.; 2]; 2]);
        assert_eq!(v, [FULL - 1, -FULL, 200, -200]);
        scale(&mut v, [[0.; 2], [1.; 2]]);
        assert_eq!(v, [FULL / 2 - 1, -FULL / 2, 200, -200]);
    }
}
