// The engine played live: a sound driver's callback on one side, the emulated pedals on a thread of
// their own on the other, and two lock-free queues between them. Nothing here knows about ASIO, nor
// what a pedal is.
//
// The output is the input a fixed number of frames later (`Link::delay`), from the first second on
// (`SETTLED`). A block that is late sounds as a short silence with soft edges and is dropped when
// it comes, but for a part of it: the reserve grows by that much, so what broke the sound once has
// more room the next time. What is late while the pedals are silent is missed by nobody: UltraRig
// is, for some tens of milliseconds, when it loads a preset, which is also when a computer has the
// most to do. After a silence of 50 ms both queues are emptied and the sound begins again from there.
use crate::meter;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering::*},
        Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

/// Frames the pedal takes and gives at a time.
pub const BLOCK: usize = 64;
/// The largest driver buffer played live.
pub const MOST: usize = 2048;
/// The largest reserve, and the one to begin with.
pub const RESERVE: usize = 1024;
pub const FIRST: usize = 128;
/// The most the reserve grows for one break of the sound.
const GROWTH: usize = 128;
/// Frames before anything is heard. At the very start everything is slower, and a driver asks for
/// its first buffers all at once: what is missing then breaks no sound, and says nothing of what
/// the reserve should be.
const SETTLED: usize = 48_000;
/// Frames of silence in a row after which what is missing breaks no sound (1 ms).
const HUSH: usize = 48;
/// A session this long without a break and with this much to spare may do with less.
const LONG: usize = 5 * 60 * 48_000;
const AMPLE: usize = 192;
/// Above this load, a moment busier than the others is a break.
pub const TIGHT: f64 = 0.85;
/// The engine this far behind (half a second) had better begin again.
const LOST: usize = 24_000;
/// And with nothing to play for this long (50 ms), however little it is behind: one that has just
/// the time it needs would take seconds to catch up, all of them silent.
const STUCK: usize = 2_400;
/// The volume at which nothing is heard, in dB.
pub const SILENT: f32 = -60.;
/// Words a queue holds: all of `LOST`, the largest buffers and delay, in stereo.
const WORDS: usize = 1 << 16;
/// Frames a fade takes, from nothing to all (5 ms).
const FADE: f32 = 240.;
const FULL: f32 = 8_388_608.;

/// One writer, one reader.
struct Queue {
    words: [AtomicI32; WORDS],
    /// Words ever written and ever read.
    put: AtomicUsize,
    got: AtomicUsize,
}

impl Queue {
    const fn new() -> Self {
        Self {
            words: [const { AtomicI32::new(0) }; WORDS],
            put: AtomicUsize::new(0),
            got: AtomicUsize::new(0),
        }
    }
    /// Only while neither side runs. (What was taken last stays `before` both places.)
    fn clear(&self) {
        let last = self.before(&self.got);
        self.put.store(0, Release);
        self.got.store(0, Release);
        self.words[WORDS - 1].store(last, Relaxed);
    }
    fn len(&self) -> usize {
        let got = self.got.load(Acquire);
        self.put.load(Acquire).wrapping_sub(got)
    }
    /// All of them, or none (false).
    fn push(&self, words: impl ExactSizeIterator<Item = i32>) -> bool {
        let (put, n) = (self.put.load(Relaxed), words.len());
        if put.wrapping_sub(self.got.load(Acquire)) + n > WORDS {
            return false;
        }
        for (i, w) in words.enumerate() {
            self.words[put.wrapping_add(i) % WORDS].store(w, Relaxed);
        }
        self.put.store(put.wrapping_add(n), Release);
        true
    }
    /// The word `i` from the oldest. The reader's, below `len`.
    fn peek(&self, i: usize) -> i32 {
        self.words[self.got.load(Relaxed).wrapping_add(i) % WORDS].load(Relaxed)
    }
    fn skip(&self, n: usize) {
        self.got.fetch_add(n, Release);
    }
    /// The word before that place, `put` or `got`: the last one that was put in, or taken out.
    fn before(&self, place: &AtomicUsize) -> i32 {
        self.words[place.load(Relaxed).wrapping_sub(1) % WORDS].load(Relaxed)
    }
}

/// What plays: the emulated pedals, or a test's stand-in.
pub trait Pedal {
    /// Takes `BLOCK` frames of L/R and gives as many. 24 bits, sign-extended.
    fn block(&mut self, input: &[i32], out: &mut Vec<i32>);
}

/// A session's figures so far.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Figures {
    pub frames: usize,
    /// Times the sound broke, and frames of silence in all.
    pub gaps: usize,
    pub silent: usize,
    /// Fewest frames that were ready beyond what the driver took, once it had settled: what the
    /// delay had to spare.
    pub spare: usize,
    /// The furthest behind, in frames.
    pub worst: usize,
    /// Seconds of computing per second of sound.
    pub load: f64,
    pub clips: usize,
    /// The reserve as it is now, and the delay of the queues with it.
    pub reserve: usize,
    pub delay: usize,
    /// Times the queues were emptied to begin again.
    pub lost: usize,
    /// What the sound card itself takes, in and out, as it declares it.
    pub card: usize,
}

pub struct Link {
    input: Queue,
    output: Queue,
    engine: Mutex<Option<std::thread::Thread>>,
    /// What there is to tell whoever plays.
    notes: Mutex<String>,
    ending: AtomicBool,
    /// Times the queues had to be put in order: by the callback, too far behind, or by a session
    /// that begins. And the last of them that the engine did. While they aren't the same, the
    /// callback leaves the queues to the engine.
    asked: AtomicUsize,
    done: AtomicUsize,
    /// The gain of what goes in and of what comes out, f32s as their bits.
    boost: AtomicU32,
    volume: AtomicU32,
    // The callback's own (f32s as their bits).
    /// The driver's buffer, and the frames of delay beyond the least it needs.
    size: AtomicUsize,
    reserve: AtomicUsize,
    /// The frames the sound card declares for itself.
    card: AtomicUsize,
    /// Somebody hears it: there is a card.
    heard: AtomicBool,
    /// Whoever takes the sound waits for it (`open_waiting`), so there is no reserve to grow.
    waits: AtomicBool,
    waiting: Mutex<Option<std::thread::Thread>>,
    /// Frames to drop when they come, and of silence to play before the next one.
    late: AtomicUsize,
    hold: AtomicUsize,
    /// 0: the last buffer ended with sound. Else, 1 and what the reserve grew in this gap.
    gap: AtomicUsize,
    /// Frames in a row for which there was nothing to play.
    quiet: AtomicUsize,
    /// Frames in a row that the pedals gave in silence, up to the last one played.
    hush: AtomicUsize,
    /// Frames left of the silence the output begins with. The sound doesn't rise over them: what comes
    /// next would be there all at once.
    blank: AtomicUsize,
    fade: AtomicU32,
    /// What went in last before a cut in it, and how much there is already of what came after.
    cut: AtomicU32,
    rise: AtomicU32,
    gains: [AtomicU32; 2],
    last: [AtomicU32; 2],
    // Figures.
    frames: AtomicUsize,
    gaps: AtomicUsize,
    silent: AtomicUsize,
    spare: AtomicUsize,
    worst: AtomicUsize,
    clips: AtomicUsize,
    peaks: [AtomicU32; 2],
    begun: AtomicUsize,
    /// The engine's own, since it last began.
    blocks: AtomicUsize,
    busy_us: AtomicUsize,
    /// `blocks` and `busy_us` at the last `load_now`.
    seen: [AtomicUsize; 2],
}

/// The one of this program.
pub static LINK: Link = Link::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
fn get(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Relaxed))
}
fn set(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Relaxed)
}

/// The engine's thread, for each block: working, or waiting for the next without sleeping (three
/// quarters of the time a block lasts). A processor left to rest between blocks slows down, and
/// then takes over twice as long for each (measured: 0.49 s a second of audio against 0.20).
/// Windows takes the priority from an audio thread that is awake for over four fifths of the time.
pub const AWAKE: Duration = Duration::from_nanos(BLOCK as u64 * 1_000_000_000 / 48_000 * 3 / 4);

impl Link {
    pub const fn new() -> Self {
        const ZERO: AtomicUsize = AtomicUsize::new(0);
        const NIL: AtomicU32 = AtomicU32::new(0);
        Self {
            input: Queue::new(),
            output: Queue::new(),
            engine: Mutex::new(None),
            notes: Mutex::new(String::new()),
            ending: AtomicBool::new(false),
            asked: ZERO,
            done: ZERO,
            boost: AtomicU32::new(1f32.to_bits()),
            volume: NIL,
            size: ZERO,
            reserve: ZERO,
            card: ZERO,
            heard: AtomicBool::new(false),
            waits: AtomicBool::new(false),
            waiting: Mutex::new(None),
            late: ZERO,
            hold: ZERO,
            gap: ZERO,
            quiet: ZERO,
            hush: ZERO,
            blank: ZERO,
            fade: NIL,
            cut: NIL,
            rise: NIL,
            gains: [NIL; 2],
            last: [NIL; 2],
            frames: ZERO,
            gaps: ZERO,
            silent: ZERO,
            spare: ZERO,
            worst: ZERO,
            clips: ZERO,
            peaks: [NIL; 2],
            blocks: ZERO,
            busy_us: ZERO,
            begun: ZERO,
            seen: [ZERO; 2],
        }
    }

    /// The frames the queues delay the sound, for a driver's buffer of `n` and `reserve` more. The
    /// input a buffer brings is played in the next one at the soonest, and the pedal waits for
    /// whole blocks: `n` and `BLOCK` meet every so often (their greatest common divisor), and
    /// what is left of a block waits.
    pub fn delay(n: usize, reserve: usize) -> usize {
        n + reserve + BLOCK - (1 << (n | BLOCK).trailing_zeros())
    }

    /// A session from its start, with a driver's buffers of `n`. No callback may be running. The
    /// engine, whenever it is there, puts the queues in order.
    pub fn open(&self, n: usize, reserve: usize) {
        *lock(&self.waiting) = None;
        self.start(n, reserve, false);
    }

    /// The same for a project of a DAW, that has time for what it asks: this thread has each block computed
    /// before it takes what comes out (`answer`). The sound is all there from its first frame, and no later
    /// than the pedals', whatever the blocks are: they give it here a `BLOCK` early (`Rig::early`), and that
    /// much is queued, so what is short of a whole block in what comes in is never missed. `most`: the frames
    /// that a block of the DAW's lasts, or 0 for a file, that has no hurry.
    pub fn open_waiting(&self, most: usize) {
        *lock(&self.waiting) = Some(std::thread::current());
        self.start(most, 0, true);
    }

    fn start(&self, n: usize, reserve: usize, waits: bool) {
        // (awake between blocks, the engines of a project's many tracks would leave no processor free)
        self.heard.store(!waits, Relaxed);
        self.waits.store(waits, Relaxed);
        self.size.store(n, Relaxed);
        self.reserve.store(reserve.min(RESERVE), Relaxed);
        self.frames.store(if waits { SETTLED } else { 0 }, Relaxed);
        for a in [
            &self.card,
            &self.gaps,
            &self.silent,
            &self.worst,
            &self.clips,
            &self.begun,
        ] {
            a.store(0, Relaxed);
        }
        self.spare.store(usize::MAX, Relaxed);
        for a in [&self.peaks[0], &self.peaks[1]] {
            set(a, 0.);
        }
        self.gains[0].store(self.boost.load(Relaxed), Relaxed);
        set(&self.gains[1], if waits { get(&self.volume) } else { 0. });
        self.asked.fetch_add(1, Release);
        self.wake();
    }

    /// The queues aren't in order: they are the engine's until they are.
    fn lost(&self) -> bool {
        self.asked.load(Acquire) != self.done.load(Acquire)
    }

    /// (The lock is only ever taken when the engine begins or ends.)
    fn wake(&self) {
        if let Ok(engine) = self.engine.try_lock() {
            if let Some(t) = &*engine {
                t.unpark();
            }
        }
    }

    /// The queues as at the start of a session. The engine's, which has both of them to itself.
    fn begin(&self) {
        set(&self.cut, self.input.before(&self.input.got) as f32 / FULL);
        self.input.clear();
        self.output.clear();
        for a in [
            &self.late,
            &self.hold,
            &self.gap,
            &self.quiet,
            &self.hush,
            &self.blocks,
            &self.busy_us,
        ] {
            a.store(0, Relaxed);
        }
        let waits = self.waits.load(Relaxed);
        for a in [&self.fade, &self.rise] {
            set(a, if waits { 1. } else { 0. });
        }
        for a in &self.last {
            set(a, 0.);
        }
        let delay = if waits { BLOCK } else { Self::delay(self.size.load(Relaxed), self.reserve.load(Relaxed)) };
        self.output.push(std::iter::repeat_n(0, 2 * delay));
        self.blank.store(if waits { 0 } else { delay }, Relaxed);
    }

    /// A block of a project: its frames go in (f32s), and as many come out once they are computed, or
    /// silence if that takes more than `time`. (After `open_waiting`, its thread.)
    pub fn answer(&self, input: &[u8], out: [&mut [u8]; 2], time: Duration) {
        let end = Instant::now() + time;
        self.wait(0, end); // (a session that begins: in order first)
        let (began, n) = (Instant::now(), input.len() / 4);
        let given = self.give(input, 132);
        self.wait(n, end);
        let came = self.output.len() >= 2 * (self.late.load(Relaxed) + n);
        self.take(given, out, 132, false);
        // (the DAW waits no longer than its block lasts: with one that took more its sound broke, though it is
        // all here. What didn't come `take` has counted.)
        // shortcut: only the time here is seen, not what the plugin and the other tracks take of that block; and a
        // DAW's block of more than 256 comes in pieces, each timed by itself, so one can count that came in time
        let lasts = Duration::from_micros(self.size.load(Relaxed) as u64 * 1_000_000 / 48_000);
        if came && !lasts.is_zero() && began.elapsed() > lasts && self.hush.load(Relaxed) < HUSH {
            self.gaps.fetch_add(1, Relaxed);
        }
    }

    /// Until the queues are in order with `n` frames to play beyond what came too late, or it is `end`.
    fn wait(&self, n: usize, end: Instant) {
        while self.lost() || self.output.len() < 2 * (self.late.load(Relaxed) + n) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::park_timeout(left);
        }
    }

    /// There is more to play.
    fn call(&self) {
        if let Ok(waiting) = self.waiting.try_lock() {
            if let Some(t) = &*waiting {
                t.unpark();
            }
        }
    }

    /// The driver starts again with buffers of `n`, with the engine at work and no callback
    /// running. The delay becomes the one those need.
    pub fn again(&self, n: usize) {
        let since = Instant::now();
        while self.lost() {
            if since.elapsed() > Duration::from_secs(2) {
                self.size.store(n, Relaxed); // (for when the engine puts them in order)
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let reserve = self.reserve.load(Relaxed);
        // (the engine takes whole blocks: what is left of one is completed with more of the last)
        let fill = self.input.len().wrapping_neg() % BLOCK;
        let last = self.input.before(&self.input.put);
        self.input.push(std::iter::repeat_n(last, fill));
        set(&self.cut, last as f32 / FULL);
        set(&self.rise, 0.);
        let was = Self::delay(self.size.swap(n, Relaxed), reserve) + self.late.load(Relaxed) + fill;
        let is = Self::delay(n, reserve) + self.hold.load(Relaxed);
        self.late.store(is.max(was) - is, Relaxed);
        self.hold.store(is.max(was) - was, Relaxed);
        set(&self.fade, 0.);
    }

    /// What goes in, in dB.
    pub fn set_gain(&self, db: f32) {
        set(&self.boost, 10f32.powf(db / 20.));
    }

    /// How many times what goes in is made.
    pub fn gain(&self) -> f32 {
        get(&self.boost)
    }

    /// What comes out, in dB, 0 at most. From `SILENT` down, nothing at all.
    pub fn set_volume(&self, db: f32) {
        let gain = 10f32.powf(db.min(0.) / 20.);
        set(&self.volume, if db > SILENT { gain } else { 0. });
    }

    /// Whether it is worth waiting for the next block awake.
    pub fn heard(&self) -> bool {
        self.heard.load(Relaxed)
    }

    pub fn set_card(&self, frames: usize) {
        self.card.store(frames, Relaxed);
    }

    pub fn note(&self, text: &str) {
        if !text.is_empty() {
            let mut notes = lock(&self.notes);
            *notes += text;
            notes.push('\n');
        }
    }

    /// The notes since the last call.
    pub fn notes(&self) -> String {
        std::mem::take(&mut lock(&self.notes))
    }

    /// The engine's thread ends after its block.
    pub fn end(&self) {
        self.ending.store(true, Release);
        self.wake();
    }

    /// Seconds of computing per second of sound since the last call.
    pub fn load_now(&self) -> f64 {
        let [blocks, busy] = [0, 1].map(|i| {
            let now = [&self.blocks, &self.busy_us][i].load(Relaxed);
            let seen = self.seen[i].swap(now, Relaxed);
            // (fewer than there were: the engine began again)
            if now < seen { now } else { now - seen }
        });
        busy as f64 / 1e6 / ((blocks.max(1) * BLOCK) as f64 / 48_000.)
    }

    pub fn figures(&self) -> Figures {
        let blocks = self.blocks.load(Relaxed);
        let spare = self.spare.load(Relaxed);
        Figures {
            frames: self.frames.load(Relaxed),
            gaps: self.gaps.load(Relaxed),
            silent: self.silent.load(Relaxed),
            spare: if spare == usize::MAX { 0 } else { spare },
            worst: self.worst.load(Relaxed),
            load: self.busy_us.load(Relaxed) as f64
                / 1e6
                / ((blocks.max(1) * BLOCK) as f64 / 48_000.),
            clips: self.clips.load(Relaxed),
            reserve: self.reserve.load(Relaxed),
            // (what a project has queued for it, its pedals are ahead)
            delay: if self.waits.load(Relaxed) { 0 } else { Self::delay(self.size.load(Relaxed), self.reserve.load(Relaxed)) },
            lost: self.begun.load(Relaxed),
            card: self.card.load(Relaxed),
        }
    }

    /// The peaks since the last call.
    pub fn peaks(&self) -> [f32; 2] {
        [0, 1].map(|i| f32::from_bits(self.peaks[i].swap(0, Relaxed)))
    }

    /// The driver's callback: a buffer in, a buffer out. It takes no lock it could wait for and
    /// allocates nothing. `mute` fades out and stays silent.
    pub fn turn(&self, input: &[u8], from: usize, out: [&mut [u8]; 2], to: usize, mute: bool) {
        let [left, right] = out;
        let (w, z) = (meter::width(from), meter::width(to));
        if w == 0 || z == 0 || left.len() != right.len() || left.len() / z != input.len() / w {
            left.fill(0);
            right.fill(0);
            return;
        }
        let given = self.give(input, from);
        self.take(given, [left, right], to, mute);
    }

    /// The first half of `turn`: a buffer in. None: the queues are the engine's, and it goes nowhere. Else,
    /// whether there was room for it.
    fn give(&self, input: &[u8], from: usize) -> Option<bool> {
        if self.lost() {
            self.wake();
            return None;
        }
        let w = meter::width(from);
        let (mut peak, mut clips) = (0f32, 0);
        let (boost, mut gain) = (get(&self.boost), get(&self.gains[0]));
        let (cut, mut rise) = (get(&self.cut), get(&self.rise));
        let took = self.input.push(input.chunks_exact(w).map(|b| {
            let v = meter::read(b, from);
            let v = if v.is_finite() { v } else { 0. };
            clips += usize::from(v.abs() >= 1.);
            gain += (boost - gain) * 0.002;
            let mut v = v * gain;
            peak = peak.max(v.abs());
            // (a jump in what goes in is one in what comes out, and again each time an echo gives it back)
            if rise < 1. {
                rise += 1. / FADE;
                v = cut + (v - cut) * rise.min(1.);
            }
            (v * FULL).round().clamp(-FULL, FULL - 1.) as i32
        }));
        set(&self.gains[0], gain);
        set(&self.rise, rise);
        self.peaks[0].store(get(&self.peaks[0]).max(peak).to_bits(), Relaxed);
        self.clips.fetch_add(clips, Relaxed);
        self.wake();
        Some(took)
    }

    /// The other half: a buffer out, after `give`, that said `given`.
    fn take(&self, given: Option<bool>, [left, right]: [&mut [u8]; 2], to: usize, mute: bool) {
        let z = meter::width(to);
        let n = left.len() / z;
        let settled = self.frames.fetch_add(n, Relaxed) >= SETTLED;
        let Some(took) = given else {
            left.fill(0);
            right.fill(0);
            self.silent.fetch_add(if settled { n } else { 0 }, Relaxed);
            return;
        };

        // what came too late for its place goes first; and what comes after it is a jump away from
        // the last that was heard, so not before that has faded out
        let mut late = self.late.load(Relaxed);
        let jumps = late > 0 && get(&self.fade) > 0.;
        let old = late.min(self.output.len() / 2);
        self.output.skip(2 * old);
        late -= old;
        let ready = if late == 0 && !jumps { self.output.len() / 2 } else { 0 };
        let blank = self.blank.load(Relaxed).saturating_sub(old);
        let hold = self.hold.load(Relaxed);
        let wait = hold.min(n);
        self.hold.store(hold - wait, Relaxed);
        let mut hush = self.hush.load(Relaxed);
        if settled && hush < HUSH {
            self.spare
                .fetch_min((wait + ready).saturating_sub(n), Relaxed);
        }
        let volume = get(&self.volume);
        let (mut fade, mut gain) = (get(&self.fade), get(&self.gains[1]));
        let mut last = [get(&self.last[0]), get(&self.last[1])];
        let mut peak = 0f32;
        let pages = left.chunks_exact_mut(z).zip(right.chunks_exact_mut(z));
        for (i, (l, r)) in pages.enumerate() {
            let sounds = i >= wait && i - wait < ready;
            if sounds {
                last = [0, 1].map(|c| self.output.peek(2 * (i - wait) + c) as f32 / FULL);
                hush = if last == [0.; 2] { hush + 1 } else { 0 };
            }
            fade = if sounds && i - wait >= blank && settled && !mute {
                (fade + 1. / FADE).min(1.)
            } else {
                (fade - 1. / FADE).max(0.)
            };
            gain += (volume - gain) * 0.002;
            let v = last.map(|v| v * fade * gain);
            peak = peak.max(v[0].abs()).max(v[1].abs());
            meter::encode(l, to, v[0]);
            meter::encode(r, to, v[1]);
        }
        let played = ready.min(n - wait);
        self.output.skip(2 * played);
        self.blank.store(blank.saturating_sub(played), Relaxed);
        let missing = (n - wait).saturating_sub(ready);
        let (mut gap, mut quiet) = (0, 0);
        if missing > 0 {
            late += missing;
            if settled {
                quiet = missing + if ready == 0 { self.quiet.load(Relaxed) } else { 0 };
            }
            if settled && hush < HUSH {
                let was = self.gap.load(Relaxed);
                let goes_on = was > 0 && ready == 0;
                self.silent.fetch_add(missing, Relaxed);
                self.worst.fetch_max(late, Relaxed);
                self.gaps.fetch_add(usize::from(!goes_on), Relaxed);
                let grown = if goes_on { was - 1 } else { 0 };
                let reserve = self.reserve.load(Relaxed);
                let most = if self.waits.load(Relaxed) { 0 } else { GROWTH - grown };
                let more = missing.min(most).min(RESERVE - reserve);
                self.reserve.store(reserve + more, Relaxed);
                late -= more;
                gap = 1 + grown + more;
            }
        }
        self.gap.store(gap, Relaxed);
        self.quiet.store(quiet, Relaxed);
        self.hush.store(hush, Relaxed);
        self.late.store(late, Relaxed);
        set(&self.fade, fade);
        set(&self.gains[1], gain);
        set(&self.last[0], last[0]);
        set(&self.last[1], last[1]);
        self.peaks[1].store(get(&self.peaks[1]).max(peak).to_bits(), Relaxed);
        if !took || late > LOST || quiet > STUCK {
            self.begun.fetch_add(1, Relaxed);
            self.asked.fetch_add(1, Release);
        }
    }

    /// The engine's side, on the calling thread, until `end`.
    pub fn play(&self, pedal: &mut impl Pedal) {
        *lock(&self.engine) = Some(std::thread::current());
        let mut input = [0; 2 * BLOCK];
        let mut out = Vec::with_capacity(8 * BLOCK);
        // (on two processors the other threads need theirs)
        let stays = std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4);
        let mut awake = Duration::ZERO;
        while !self.ending.load(Acquire) {
            let asked = self.asked.load(Acquire);
            if asked != self.done.load(Relaxed) {
                self.begin();
                self.done.store(asked, Release);
                self.call();
            }
            if self.input.len() < BLOCK {
                let since = Instant::now();
                while self.input.len() < BLOCK && since.elapsed() < awake {
                    std::hint::spin_loop();
                }
                awake = awake.saturating_sub(since.elapsed());
                if self.input.len() < BLOCK {
                    std::thread::park_timeout(Duration::from_millis(50));
                }
                continue;
            }
            for (i, frame) in input.chunks_exact_mut(2).enumerate() {
                frame.fill(self.input.peek(i));
            }
            self.input.skip(BLOCK);
            let clock = Instant::now();
            out.clear();
            pedal.block(&input, &mut out);
            // (the delay rests on a frame out for each one in, whatever the pedal did)
            out.resize(2 * BLOCK, 0);
            let busy = clock.elapsed();
            awake = if stays && self.heard() { (awake + AWAKE).saturating_sub(busy) } else { Duration::ZERO };
            self.busy_us.fetch_add(busy.as_micros() as usize, Relaxed);
            // (full: only if the driver stopped, and then nothing plays)
            self.output.push(out.iter().copied());
            self.blocks.fetch_add(1, Release);
            self.call();
        }
        *lock(&self.engine) = None;
        self.ending.store(false, Release);
    }
}

/// A sound card that isn't there: it takes `guitar` over and over (24 bits; empty: silence) at
/// its pace, or at the pedals' if that is slower, and what comes out is heard by nobody. For them to
/// be edited without one.
pub fn no_card(link: &Link, guitar: &[i32], mut stop: impl FnMut() -> bool) {
    const N: usize = 240;
    link.open(N, FIRST);
    link.heard.store(false, Relaxed);
    let page = |at: usize| -> Vec<u8> {
        let sample = |i| guitar.get(i % guitar.len().max(1)).copied().unwrap_or(0) << 8;
        (at..at + N).flat_map(|i| i32::to_le_bytes(sample(i))).collect()
    };
    let (mut l, mut r) = ([0; 4 * N], [0; 4 * N]);
    let (began, mut done) = (Instant::now(), 0);
    while !stop() {
        let due = (began.elapsed().as_nanos() * 48 / 1_000_000) as usize;
        if due > done + LOST {
            done = due - N; // (the computer was asleep)
        }
        while done + N <= due && link.output.len() >= 2 * N {
            link.turn(&page(done), 32, [&mut l, &mut r], 32, false);
            done += N;
        }
        std::thread::sleep(Duration::from_millis(if done + N <= due { 1 } else { 3 }));
    }
}

/// While `what` is done, which may take seconds and leaves no callback running, the pedals go on:
/// their editors are waiting for them.
pub fn idle<T>(link: &Link, what: impl FnOnce() -> T) -> T {
    let over = AtomicBool::new(false);
    /// However it ends.
    struct Over<'a>(&'a AtomicBool);
    impl Drop for Over<'_> {
        fn drop(&mut self) {
            self.0.store(true, Release);
        }
    }
    std::thread::scope(|s| {
        s.spawn(|| no_card(link, &[], || over.load(Acquire)));
        let _over = Over(&over);
        what()
    })
}

fn ms(frames: usize) -> f64 {
    frames as f64 / 48.
}

impl Figures {
    /// The reserve for the next session to begin with.
    pub fn next(&self) -> usize {
        if self.gaps == 0 && self.frames >= LONG && self.spare > AMPLE {
            self.reserve - ((self.spare - AMPLE) / 2).min(self.reserve)
        } else {
            self.reserve
        }
    }

    pub fn report(&self) -> String {
        let mut r = format!(
            "{:.1} s de audio. {:.2} s de cálculo por segundo de audio.\n\
             Retardo sin contar las pedaleras: colas {:.1} ms (con {} muestras de reserva), \
             tarjeta {:.1} ms según declara.\n",
            self.frames as f64 / 48_000.,
            self.load,
            ms(self.delay),
            self.reserve,
            ms(self.card),
        );
        r += &if self.gaps == 0 && self.spare == 0 {
            "Sin cortes, aunque alguna vez llegó justo a tiempo.\n".into()
        } else if self.gaps == 0 {
            format!(
                "Sin cortes. Siempre sobraron al menos {} muestras ({:.1} ms).\n",
                self.spare,
                ms(self.spare)
            )
        } else {
            format!(
                "{} cortes, {:.1} ms de silencio en total. Faltaron hasta {} muestras. \
                 {} veces se empezó de nuevo.\n",
                self.gaps,
                ms(self.silent),
                self.worst,
                self.lost
            )
        };
        if self.load >= 0.95 {
            r += "El cálculo tarda tanto como el audio: este equipo no alcanza el tiempo real.\n";
        }
        if self.clips > 0 {
            r += &format!(
                "{} muestras de entrada a 0 dBFS: baja la ganancia de la interfaz.\n",
                self.clips
            );
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver, Sender};
    const F32: usize = 132;

    /// Gives back what it takes, later if it is told so.
    struct Echo(Receiver<Duration>);
    impl Pedal for Echo {
        fn block(&mut self, input: &[i32], out: &mut Vec<i32>) {
            if let Ok(t) = self.0.try_recv() {
                std::thread::sleep(t);
            }
            out.extend(input);
        }
    }
    /// Gives back what it takes, each block when it is let through.
    struct Gate(Receiver<()>);
    impl Pedal for Gate {
        fn block(&mut self, input: &[i32], out: &mut Vec<i32>) {
            let _ = self.0.recv();
            out.extend(input);
        }
    }
    const STALL: Duration = Duration::from_millis(30);
    const SLEEP: Duration = Duration::from_millis(400);

    fn bytes(v: impl IntoIterator<Item = f32>) -> Vec<u8> {
        v.into_iter().flat_map(f32::to_le_bytes).collect()
    }
    /// One callback of `n` frames, the input counting up from `at`.
    fn turn(link: &Link, n: usize, at: usize, mute: bool) -> Vec<f32> {
        given(link, (at..at + n).map(value), mute)
    }
    /// One callback with that input.
    fn given(link: &Link, input: impl ExactSizeIterator<Item = f32>, mute: bool) -> Vec<f32> {
        let (n, input) = (input.len(), bytes(input));
        let (mut l, mut r) = (vec![255; 4 * n], vec![255; 4 * n]);
        link.turn(&input, F32, [&mut l, &mut r], F32, mute);
        assert_eq!(l, r);
        l.chunks_exact(4).map(|b| meter::read(b, F32)).collect()
    }
    fn value(i: usize) -> f32 {
        ((i % 1000) + 100) as f32 / 4096.
    }
    fn wait(what: impl Fn() -> bool) {
        let t = Instant::now();
        while !what() {
            assert!(t.elapsed() < Duration::from_secs(5), "sin respuesta");
            std::thread::yield_now();
        }
    }
    /// Runs `test` as the driver with an `Echo` on the other side, from the frame at which the
    /// sound begins.
    fn session(link: &'static Link, n: usize, reserve: usize, test: impl FnOnce(usize, Sender<Duration>)) {
        let (late, its) = channel();
        let engine = std::thread::spawn(|| link.play(&mut Echo(its)));
        test(begin(link, n, reserve), late);
        link.end();
        engine.join().unwrap();
    }
    fn begin(link: &Link, n: usize, reserve: usize) -> usize {
        link.set_volume(0.);
        link.open(n, reserve);
        wait(|| !link.lost());
        let turns = SETTLED.div_ceil(n);
        for t in 0..turns {
            assert!(turn(link, n, t * n, false).iter().all(|v| *v == 0.));
            settled(link);
        }
        turns * n
    }
    /// The engine has done all it can with what it was given.
    fn settled(link: &Link) {
        wait(|| link.blocks.load(Acquire) == link.input.put.load(Relaxed) / BLOCK);
    }

    /// One block of a project, `n` frames counting up from `at`, waited for no longer than `time`.
    fn asked(link: &Link, n: usize, at: usize, time: Duration) -> Vec<f32> {
        let (page, mut l, mut r) = (bytes((at..at + n).map(value)), vec![0; 4 * n], vec![0; 4 * n]);
        link.answer(&page, [&mut l, &mut r], time);
        assert_eq!(l, r);
        l.chunks_exact(4).map(|b| meter::read(b, F32)).collect()
    }

    /// (A pedal that isn't early, as this one, comes the `BLOCK` that is queued for those that are later.)
    #[test]
    fn a_project_has_it_all_whatever_it_asks_for_and_however_long_it_takes() {
        static LINK: Link = Link::new();
        let (late, its) = channel();
        let engine = std::thread::spawn(|| LINK.play(&mut Echo(its)));
        LINK.set_volume(0.);
        for most in [1, 64, 100, 256] {
            LINK.open_waiting(0);
            let mut out = Vec::new();
            for (k, n) in [1, 64, 7, 256, 255, 64, 100, 256, 256, 3].iter().cycle().take(200).enumerate() {
                if k == 20 {
                    late.send(STALL).unwrap();
                }
                out.extend(asked(&LINK, *n.min(&most), out.len(), Duration::from_secs(5)));
            }
            for (i, v) in out.iter().enumerate() {
                let right = if i < BLOCK { 0. } else { value(i - BLOCK) };
                assert!((v - right).abs() < 1e-5, "{most} {i}: {v} {right}");
            }
            let f = LINK.figures();
            assert_eq!((f.gaps, f.reserve, f.delay), (0, 0, 0));
        }
        // one that takes longer than it is waited for is silence, and the next ones are where they were
        LINK.open_waiting(0);
        let mut out = Vec::new();
        for k in 0..60 {
            if k == 20 {
                late.send(SLEEP).unwrap();
            }
            out.extend(asked(&LINK, 256, out.len(), SLEEP / 4));
        }
        assert!(out[21 * 256 + 64..23 * 256].iter().all(|v| v.abs() < 1e-5)); // (faded out by then)
        for i in 40 * 256..out.len() {
            assert!((out[i] - value(i - BLOCK)).abs() < 1e-5, "{i}: {}", out[i]);
        }
        let f = LINK.figures();
        assert!(f.gaps == 1 && f.silent >= 256 && f.lost == 0, "{f:?}");
        // one that comes, but later than its block lasts, is a cut too: the DAW didn't wait for it
        LINK.open_waiting(MOST);
        for k in 0..4 {
            if k == 2 {
                late.send(SLEEP / 4).unwrap();
            }
            asked(&LINK, 256, k * 256, Duration::from_secs(5));
        }
        let f = LINK.figures();
        assert_eq!((f.gaps, f.silent), (1, 0), "{f:?}");
        LINK.end();
        engine.join().unwrap();
    }

    #[test]
    fn the_output_is_the_input_a_fixed_delay_later() {
        static LINK: Link = Link::new();
        for (n, reserve) in [
            (64, 0),
            (128, 0),
            (128, 64),
            (32, 0),
            (96, 0),
            (50, 0),
            (480, 128),
            (1, 0),
            (2048, 0),
        ] {
            session(&LINK, n, reserve, |from, _| {
                let (delay, mut out) = (Link::delay(n, reserve), vec![0.; from]);
                while out.len() < from + 6_000 {
                    out.extend(turn(&LINK, n, out.len(), false));
                    settled(&LINK);
                }
                for i in from + FADE as usize..out.len() {
                    assert!(
                        (out[i] - value(i - delay)).abs() < 1e-5,
                        "{n} {reserve} {i}"
                    );
                }
                let f = LINK.figures();
                assert_eq!((f.gaps, f.silent, f.frames), (0, 0, out.len()));
                assert!(f.spare >= reserve, "{n}: {}", f.spare);
            });
        }
    }

    /// The engine comes late to the first buffers: nothing is heard yet, so nothing breaks, and
    /// then the sound begins with the delay it had to have.
    #[test]
    fn what_is_late_at_the_start_breaks_nothing() {
        static LINK: Link = Link::new();
        for n in [64, 256, 1024, 2048] {
            LINK.set_volume(0.);
            LINK.open(n, FIRST);
            let (_late, its) = channel();
            let engine = std::thread::spawn(|| LINK.play(&mut Echo(its)));
            wait(|| !LINK.lost());
            let mut out = Vec::new();
            for t in 0..8 {
                out.extend(turn(&LINK, n, t * n, false));
            }
            while out.len() < SETTLED + 4_000 {
                settled(&LINK);
                out.extend(turn(&LINK, n, out.len(), false));
            }
            let f = LINK.figures();
            assert_eq!((f.gaps, f.silent, f.worst, f.lost), (0, 0, 0, 0), "{n}: {f:?}");
            assert_eq!(f.delay, Link::delay(n, FIRST));
            assert!(out[..SETTLED].iter().all(|v| *v == 0.));
            for i in SETTLED.next_multiple_of(n) + FADE as usize..out.len() {
                assert!((out[i] - value(i - f.delay)).abs() < 1e-5, "{n}: {i}");
            }
            LINK.end();
            engine.join().unwrap();
        }
    }

    /// Another card, or another buffer: a session begins with the engine at work, and nothing of
    /// the one before is left.
    #[test]
    fn a_session_begins_after_another_with_the_engine_at_work() {
        static LINK: Link = Link::new();
        session(&LINK, 256, 300, |from, late| {
            late.send(STALL).unwrap();
            for t in 0..30 {
                turn(&LINK, 256, from + t * 256, false);
            }
            for (n, reserve) in [(96, 0), (480, 64)] {
                let from = begin(&LINK, n, reserve);
                let mut out = vec![0.; from];
                while out.len() < from + 3000 {
                    out.extend(turn(&LINK, n, out.len(), false));
                    settled(&LINK);
                }
                let f = LINK.figures();
                assert_eq!((f.gaps, f.lost, f.frames), (0, 0, out.len()), "{n}: {f:?}");
                assert_eq!(f.delay, Link::delay(n, reserve));
                for i in from + FADE as usize..out.len() {
                    assert!((out[i] - value(i - f.delay)).abs() < 1e-5, "{n}: {i}");
                }
            }
        });
    }

    /// At 0 dB what the pedal gets is what came in, to the last bit; and a change is no jump.
    #[test]
    fn the_gain_goes_before_the_pedal() {
        static LINK: Link = Link::new();
        struct Ear(Sender<i32>);
        impl Pedal for Ear {
            fn block(&mut self, input: &[i32], _: &mut Vec<i32>) {
                input.chunks_exact(2).for_each(|f| self.0.send(f[0]).unwrap());
            }
        }
        let (ear, heard) = channel();
        let engine = std::thread::spawn(|| LINK.play(&mut Ear(ear)));
        LINK.open(64, 0);
        wait(|| !LINK.lost());
        // (after a start it comes in little by little)
        (0..4).for_each(|_| drop(turn(&LINK, 64, 0, false)));
        assert!(heard.iter().take(256).count() == 256 && LINK.peaks()[0] > 0.);
        turn(&LINK, 64, 0, false);
        let first: Vec<i32> = heard.iter().take(64).collect();
        assert!(first.iter().enumerate().all(|(i, v)| *v == (value(i) * FULL) as i32));
        assert_eq!(LINK.peaks()[0], value(63));
        LINK.set_gain(6.);
        for t in 1..80 {
            turn(&LINK, 64, 100, false);
            settled(&LINK);
            let v: Vec<i32> = heard.iter().take(64).collect();
            let ratio = v[63] as f32 / (value(163) * FULL);
            assert!((1.0..1.996).contains(&ratio) && (t < 60 || ratio > 1.99), "{t}: {ratio}");
        }
        LINK.end();
        engine.join().unwrap();
    }

    /// `Link::delay` is the least that never runs out, with an engine that takes no time.
    #[test]
    fn the_delay_is_the_least_that_serves() {
        for n in 1..=300 {
            let short = |delay: usize| {
                (0..200).any(|k| {
                    let done = k * n / BLOCK * BLOCK;
                    done + delay < (k + 1) * n
                })
            };
            let delay = Link::delay(n, 0);
            assert!(!short(delay) && short(delay - 1), "{n}: {delay}");
        }
    }

    /// The biggest jump from one frame to the next. (The input itself falls by 999/4096 every
    /// 1000 frames, and by nothing more.)
    fn step(out: &[f32]) -> f32 {
        out.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0., f32::max)
    }

    #[test]
    fn a_late_block_is_one_soft_gap_and_the_delay_grows_once() {
        static LINK: Link = Link::new();
        for (reserve, more) in [(0, GROWTH), (RESERVE - 50, 50)] {
            session(&LINK, 128, reserve, |from, late| {
                let (at, mut out) = (from / 128 + 100, vec![0.; from]);
                for t in from / 128..at + 100 {
                    if t == at {
                        late.send(STALL).unwrap();
                    }
                    out.extend(turn(&LINK, 128, t * 128, false));
                    if t < at || t > at + 14 {
                        settled(&LINK);
                    }
                }
                let f = LINK.figures();
                assert_eq!((f.gaps, f.reserve), (1, reserve + more), "{f:?}");
                assert_eq!(f.delay, 128 + f.reserve);
                assert!(f.silent >= 128 && f.lost == 0, "{f:?}");
                let start = at * 128 + 128 + reserve + FADE as usize + 10;
                assert!(out[start..(at + 14) * 128].iter().all(|v| *v == 0.));
                for i in (at + 20) * 128..out.len() {
                    assert!((out[i] - value(i - f.delay)).abs() < 1e-5, "{i}");
                }
                assert!(step(&out) < 0.25);
            });
        }
    }

    /// The engine in the card's own time, for how busy this computer is to change nothing: a block takes
    /// `cost` (64: as long as it sounds). Its pedal is as late as a real one with what it is given.
    struct Slow<'a> {
        link: &'a Link,
        free: f64,
        /// How long it is left without a processor, once, just after the queues are put in order.
        nap: Option<f64>,
        doing: Option<(f64, Vec<i32>)>,
        inside: std::collections::VecDeque<i32>,
        out: Vec<f32>,
    }
    impl<'a> Slow<'a> {
        fn new(link: &'a Link, n: usize, reserve: usize) -> Self {
            link.set_volume(0.);
            link.open(n, reserve);
            let inside = vec![0; 2 * 192].into();
            Self { link, free: 0., nap: None, doing: None, inside, out: Vec::new() }
        }
        /// What it does until the frame `at` of what comes in.
        fn until(&mut self, at: usize, cost: usize) {
            let (link, now) = (self.link, at as f64);
            loop {
                if let Some((end, block)) = self.doing.take_if(|(end, _)| *end <= now) {
                    link.output.push(block.into_iter());
                    self.free = end;
                }
                if self.doing.is_some() {
                    break;
                }
                let asked = link.asked.load(Acquire);
                if asked != link.done.load(Relaxed) {
                    link.begin();
                    link.done.store(asked, Release);
                    if let Some(t) = self.nap.take() {
                        self.doing = Some((now + t, Vec::new()));
                        break;
                    }
                }
                if link.input.len() < BLOCK {
                    self.free = self.free.max(now);
                    break;
                }
                self.inside.extend((0..2 * BLOCK).map(|i| link.input.peek(i / 2)));
                link.input.skip(BLOCK);
                self.doing = Some((self.free + cost as f64, self.inside.drain(..2 * BLOCK).collect()));
            }
        }
        /// The card asks for `n` frames.
        fn turn(&mut self, n: usize, at: usize, cost: usize, mute: bool, input: impl Fn(usize) -> f32) {
            self.until(at, cost);
            let link = self.link;
            let (page, mut l, mut r) = (bytes((at..at + n).map(input)), vec![0; 4 * n], vec![0; 4 * n]);
            link.turn(&page, F32, [&mut l, &mut r], F32, mute);
            self.out.extend(l.chunks_exact(4).map(|b| meter::read(b, F32)));
        }
    }
    /// (Its own step is 0.016.)
    fn tone(i: usize) -> f32 {
        0.5 * (i as f32 * 0.0314).sin()
    }

    /// Only just too slow, it is heard in pieces: not a moment every so many seconds.
    #[test]
    fn a_computer_that_is_not_enough_is_heard_most_of_the_time() {
        static LINK: Link = Link::new();
        for (cost, least) in [(65, 0.9), (67, 0.8), (72, 0.65)] {
            let mut s = Slow::new(&LINK, 128, FIRST);
            (0..60 * 375).for_each(|t| s.turn(128, t * 128, cost, false, |_| 0.5));
            let heard = s.out[SETTLED..].iter().filter(|v| **v != 0.).count();
            let part = heard as f64 / (s.out.len() - SETTLED) as f64;
            assert!(part > least, "{cost}: {part}");
        }
    }

    /// However long a gap is, the sound goes and comes back with no step: neither its own nor, a moment
    /// later, that of what the pedal was given.
    #[test]
    fn a_gap_of_any_length_has_soft_edges() {
        static LINK: Link = Link::new();
        for reserve in [FIRST, RESERVE] {
            for (missing, nap) in (0..600)
                .step_by(40)
                .chain([3_000, 7_100, 30_000])
                .flat_map(|n| [(n, None), (n, Some(5_000.))])
            {
                let mut s = Slow::new(&LINK, 128, reserve);
                s.turn(128, 0, 13, false, tone);
                s.nap = nap;
                for t in 1..4 * 375 {
                    let cost = if t == 2 * 375 { reserve + missing + 64 } else { 13 };
                    s.turn(128, t * 128, cost, false, tone);
                }
                assert!(step(&s.out) < 0.025, "{reserve} {missing} {nap:?}: {}", step(&s.out));
            }
        }
    }

    /// Nor when it is the driver that begins again, in the middle of a note; and in one that the engine had
    /// lost too.
    #[test]
    fn a_driver_that_begins_again_makes_no_click() {
        static LINK: Link = Link::new();
        for (was, is, stops) in [(128, 128, 13), (128, 256, 13), (480, 128, 13), (128, 256, 6_000)] {
            let (mut s, mut at) = (Slow::new(&LINK, was, FIRST), 0);
            for (n, frames, mute) in [(was, 96_000, false), (was, 480, true), (is, 96_000, false)] {
                if at > 96_000 {
                    at += 19_300; // (while it is away)
                    s.until(at, 13);
                    LINK.again(is);
                }
                for _ in 0..frames / n {
                    let cost = if (92_000..92_000 + n).contains(&at) { stops } else { 13 };
                    s.turn(n, at, cost, mute, tone);
                    at += n;
                }
            }
            assert!(step(&s.out) < 0.025, "{was} {is} {stops}: {}", step(&s.out));
        }
    }

    /// What is late while the pedals are silent is missed by nobody: it is no break, and the delay
    /// doesn't grow for it.
    #[test]
    fn a_late_block_in_a_silence_breaks_nothing() {
        static LINK: Link = Link::new();
        session(&LINK, 128, 128, |from, late| {
            let at = from / 128 + 100;
            let quiet = at * 128 - 1_000..at * 128 + 4_000;
            let goes_in = |i: usize| if quiet.contains(&i) { 0. } else { value(i) };
            let mut out = vec![0.; from];
            for t in from / 128..at + 100 {
                if t == at {
                    late.send(STALL).unwrap();
                }
                out.extend(given(&LINK, (t * 128..(t + 1) * 128).map(goes_in), false));
                if t < at || t > at + 14 {
                    settled(&LINK);
                }
            }
            let f = LINK.figures();
            assert_eq!((f.gaps, f.silent, f.lost, f.reserve), (0, 0, 0, 128), "{f:?}");
            for i in from + FADE as usize..out.len() {
                assert!((out[i] - goes_in(i - f.delay)).abs() < 1e-5, "{i}");
            }
            assert!(f.spare > 0, "{f:?}");
        });
    }

    /// What comes a moment later than it had to finds the sound fading out: it isn't heard before
    /// the end of that, or it would be with a jump.
    #[test]
    fn after_a_short_gap_the_sound_comes_back_from_nothing() {
        static LINK: Link = Link::new();
        let (go, its) = channel();
        let engine = std::thread::spawn(|| LINK.play(&mut Gate(its)));
        let at = SETTLED / 128 + 50;
        // the engine stops for as long as the queue lasts: 128 frames are missing, or 64, and then
        // all of them come at once
        let stop = at..at + Link::delay(128, RESERVE) / 128;
        for (some, phase) in [(0, 0), (0, 500), (1, 0), (1, 500)] {
            // (up and down, a little in each frame)
            let sound = |i: usize| 0.1 + ((i + phase) % 2000).abs_diff(1000) as f32 / 4096.;
            LINK.set_volume(0.);
            LINK.open(128, RESERVE);
            wait(|| !LINK.lost());
            let (mut out, mut owes) = (Vec::new(), 0);
            for t in 0..at + 100 {
                owes += 2;
                out.extend(given(&LINK, (t * 128..(t + 1) * 128).map(sound), false));
                let lets = match t {
                    _ if t == stop.start => some,
                    _ if stop.contains(&t) => 0,
                    _ => owes,
                };
                (0..lets).for_each(|_| go.send(()).unwrap());
                owes -= lets;
                wait(|| LINK.blocks.load(Acquire) + owes == LINK.input.put.load(Relaxed) / BLOCK);
            }
            let f = LINK.figures();
            assert_eq!((f.gaps, f.lost, f.reserve), (1, 0, RESERVE), "{some}: {f:?}");
            assert!((240..=480).contains(&f.silent), "{some}: {f:?}");
            assert!(step(&out) < 0.003, "{some} {phase}: {}", step(&out));
            for i in out.len() - 3_000..out.len() {
                assert!((out[i] - sound(i - f.delay)).abs() < 1e-5, "{some}: {i}");
            }
        }
        LINK.end();
        engine.join().unwrap();
    }

    /// Nothing to play for 50 ms: the sound begins again, instead of waiting for an engine that
    /// catches up little by little. In a silence of the pedals it is no break either.
    #[test]
    fn a_silence_that_lasts_begins_again_from_there() {
        static LINK: Link = Link::new();
        for quiet in [false, true] {
            session(&LINK, 128, 128, |from, late| {
                let at = from / 128 + 100;
                let silence = at * 128 - 1_000..at * 128 + if quiet { 9_000 } else { 0 };
                let goes_in = |i: usize| if quiet && silence.contains(&i) { 0. } else { value(i) };
                let mut out = vec![0.; from];
                for t in from / 128..at + 150 {
                    if t == at {
                        late.send(SLEEP).unwrap();
                    }
                    out.extend(given(&LINK, (t * 128..(t + 1) * 128).map(goes_in), false));
                    if t < at || t > at + 40 {
                        wait(|| !LINK.lost() && LINK.input.len() < BLOCK);
                        wait(|| LINK.output.len() >= 2 * LINK.figures().delay - 256);
                    }
                }
                let f = LINK.figures();
                let grown = if quiet { 0 } else { GROWTH };
                assert_eq!((f.lost, f.gaps, f.reserve), (1, usize::from(!quiet), 128 + grown), "{f:?}");
                for i in (at + 80) * 128..out.len() {
                    assert!((out[i] - goes_in(i - f.delay)).abs() < 1e-4, "{quiet}: {i}");
                }
                assert!(step(&out) < 0.27);
            });
        }
    }

    /// Half a second behind, the sound begins again with nothing of what was waiting.
    #[test]
    fn a_long_stop_begins_again_from_there() {
        static LINK: Link = Link::new();
        session(&LINK, 256, 64, |from, late| {
            let (mut out, mut t) = (vec![0.; from], from / 256);
            let mut go = |out: &mut Vec<f32>, turns: usize| {
                for _ in 0..turns {
                    out.extend(turn(&LINK, 256, t * 256, false));
                    t += 1;
                }
            };
            for _ in 0..4 {
                go(&mut out, 1);
                settled(&LINK);
            }
            late.send(SLEEP).unwrap();
            go(&mut out, 120); // (over half a second of sound at once)
            assert!(LINK.lost());
            wait(|| !LINK.lost());
            assert!(LINK.input.len() == 0 && LINK.output.len() == 2 * LINK.figures().delay);
            let from = out.len();
            for _ in 0..40 {
                go(&mut out, 1);
                wait(|| LINK.input.len() < BLOCK && LINK.output.len() >= 2 * LINK.figures().delay);
            }
            let f = LINK.figures();
            assert_eq!((f.lost, f.gaps), (1, 1), "{f:?}");
            for i in from + 4000..out.len() {
                assert!((out[i] - value(i - f.delay)).abs() < 1e-4, "{i}");
            }
            assert!(step(&out) < 0.25);
        });
    }

    /// The sound card starts again with other buffers and the pedal goes on: nothing it was given
    /// is lost, and the delay is the one the new buffers need.
    #[test]
    fn a_new_buffer_size_changes_the_delay_and_nothing_else() {
        static LINK: Link = Link::new();
        for (a, b, reserve) in [
            (256, 128, 0),
            (128, 256, 0),
            (50, 480, 64),
            (480, 50, 64),
            (96, 96, 0),
            (33, 1, 7),
        ] {
            session(&LINK, a, reserve, |mut at, _| {
                let mut out = vec![0.; at];
                let mut go = |n: usize, frames: usize, mute: bool| {
                    let mut out = Vec::new();
                    while out.len() < frames {
                        out.extend(turn(&LINK, n, at, mute));
                        at += n;
                        settled(&LINK);
                    }
                    out
                };
                out.extend(go(a, 9000, false));
                out.extend(go(a, 300, true));
                let fill = LINK.input.len().wrapping_neg() % BLOCK;
                LINK.again(b);
                let from = out.len();
                out.extend(go(b, 9000, false));
                let f = LINK.figures();
                assert_eq!((f.gaps, f.silent, f.lost), (0, 0, 0), "{a} {b}: {f:?}");
                assert_eq!(f.delay, Link::delay(b, reserve));
                assert_eq!(LINK.late.load(Relaxed) + LINK.hold.load(Relaxed), 0);
                for i in from + 3000..out.len() {
                    assert!((out[i] - value(i - f.delay)).abs() < 1e-5, "{a} {b}: {i} {fill}");
                }
                assert!(step(&out) < 0.25);
            });
        }
    }

    #[test]
    fn stopping_fades_out_and_ends_silent() {
        static LINK: Link = Link::new();
        session(&LINK, 64, 0, |from, _| {
            for t in 0..100 {
                turn(&LINK, 64, from + t * 64, false);
                settled(&LINK);
            }
            let mut out = Vec::new();
            for t in 100..108 {
                out.extend(turn(&LINK, 64, from + t * 64, true));
                settled(&LINK);
            }
            assert!(out[0] > 0.02 && out[240..].iter().all(|v| *v == 0.));
        });
    }

    #[test]
    fn a_page_of_the_wrong_length_is_silenced() {
        static LINK: Link = Link::new();
        LINK.open(4, 0);
        let (mut l, mut r) = ([255; 8], [255; 12]);
        LINK.turn(&[0; 16], F32, [&mut l, &mut r], F32, false);
        assert_eq!((l, r), ([0; 8], [0; 12]));
        assert_eq!(LINK.figures().frames, 0);
    }

    #[test]
    fn the_figures_say_what_happened_and_what_to_do_next() {
        let mut f = Figures {
            frames: LONG,
            gaps: 0,
            silent: 0,
            spare: 448,
            worst: 0,
            load: 0.6,
            clips: 0,
            reserve: 512,
            delay: 768,
            lost: 0,
            card: 224,
        };
        assert!(f.report().contains("Sin cortes. Siempre sobraron al menos 448"));
        f.spare = 0;
        assert!(f.report().contains("Sin cortes, aunque"));
        f.spare = 448;
        assert_eq!(f.next(), 512 - 128);
        f.frames -= 1;
        assert_eq!(f.next(), 512);
        (f.frames, f.gaps, f.silent, f.worst) = (LONG, 2, 96, 90);
        assert!(f.report().contains("2 cortes"));
        assert_eq!(f.next(), 512);
        (f.gaps, f.reserve, f.spare) = (0, 100, 900);
        assert_eq!(f.next(), 0);
        f.load = 1.4;
        assert!(f.report().contains("no alcanza"));
    }
}
