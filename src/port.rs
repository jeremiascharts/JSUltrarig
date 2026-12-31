// The emulated pedal's USB port as the programs of this computer see it: the console its editor
// talks to, and MIDI. The thread that makes the sound looks at it once per block (`exchange`)
// and never waits for anybody.
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, MutexGuard, PoisonError, TryLockError},
    time::{Duration, Instant},
};

/// Bytes kept each way for a side that isn't listening. More than any reply or upload.
const MOST: usize = 1 << 20;
/// What is looked at of a line of its console.
const LINE: usize = 1 << 10;
/// Blocks of 1 s that nobody has to talk to a followed pedal for the program to ask where it is, and of 100 ms
/// between two of its questions.
const SILENT: u32 = 750;
const ASK: u32 = 75;
/// An editor in sight has the pedal push its levels, at least every 2 s: for this long after the last one it is
/// taken to be there.
const PUSHING: u32 = 2250;
/// Blocks of 30 s that a pedal that is on has to answer where it was asked to go (`go`): more, and that is
/// let go.
const WANTED: u32 = 30 * 750;

/// What the computer tells the pedal.
#[derive(Debug, Clone, PartialEq)]
pub enum Say {
    /// A program opens the console, or closes it.
    Open(bool),
    Bytes(Vec<u8>),
    /// `LVL`, that the program asks by itself. (Not `Bytes`: the sound's thread can't ask for memory.)
    Where,
    /// One whole message.
    Midi(Vec<u8>),
    /// Somebody steps on a footswitch (0: A), or takes the foot off it.
    Foot(usize, bool),
}

/// What is at the other end of the cable.
pub trait Device {
    fn hear(&mut self, say: Say);
    /// What its console said since the last call, after what `to` has.
    fn said(&mut self, to: &mut Vec<u8>);
}

struct State {
    /// The pedal is on: which time since the program started. 0: it is off.
    session: usize,
    sessions: usize,
    /// Who has the console open. 0: nobody.
    user: usize,
    users: usize,
    to: VecDeque<Say>,
    waiting: usize,
    from: Vec<u8>,
    /// For its user to go on where it was if its connection is cut: the last of what it was given,
    /// how much that is in all, and how much has come from it.
    given: VecDeque<u8>,
    gave: usize,
    came: usize,
    /// The line of its console that isn't whole yet, and where the pedal is, as the last one said.
    line: Vec<u8>,
    at: Option<At>,
    /// When somebody last told it something.
    told: Option<Instant>,
    /// The program asks where it is while nobody else does.
    follow: bool,
    /// What it was last told: to open its console or close it, and whether it was left in the middle of a line.
    open: bool,
    partial: bool,
    /// Blocks since it was last told something, and since it last pushed its levels.
    quiet: u32,
    pushed: u32,
    /// Where it was asked to go, until it is there.
    go: Option<Go>,
}

struct Go {
    /// The preset and the scene, from 0; below that, as it is.
    to: At,
    /// The lines that take it to each, made beforehand: the sound's thread can't ask for memory.
    lines: [Vec<u8>; 2],
    step: Step,
    blocks: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// It has to be asked where it is, for only what differs to be said.
    Ask,
    Asked,
    /// It has said so: the lines go.
    Say,
    /// They have gone, and it has been asked again.
    Said,
}

/// Its preset and its scene, from 0. Below that, none.
pub type At = [i32; 2];

/// Where the pedal is, if this is the line of its console that says it. Its editor asks for it several times a
/// second.
pub fn place(line: &[u8]) -> Option<At> {
    let line = std::str::from_utf8(line).ok()?.strip_prefix("LVL ")?;
    let number = |name| line.split_whitespace().find_map(|w| w.strip_prefix(name)?.parse().ok());
    Some([number("p=")?, number("s=")?])
}

pub struct Port {
    state: Mutex<State>,
    news: Condvar,
}

impl Port {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                session: 0,
                sessions: 0,
                user: 0,
                users: 0,
                to: VecDeque::new(),
                waiting: 0,
                from: Vec::new(),
                given: VecDeque::new(),
                gave: 0,
                came: 0,
                line: Vec::new(),
                at: None,
                told: None,
                follow: false,
                open: false,
                partial: false,
                quiet: 0,
                pushed: PUSHING,
                go: None,
            }),
            news: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pedal is ready to talk (true), or is switched off.
    pub fn plug(&self, on: bool) {
        let mut s = self.lock();
        if on {
            s.sessions += 1;
        }
        s.session = if on { s.sessions } else { 0 };
        s.user = 0;
        s.to.clear();
        s.waiting = 0;
        s.from.clear();
        s.line.clear();
        s.at = None;
        (s.open, s.partial, s.quiet, s.pushed) = (false, false, 0, PUSHING);
        // (where it was asked to go is for the next one too, unless that has been said already)
        s.go = s.go.take().filter(|go| go.step != Step::Said).map(|go| Go { step: Step::Ask, ..go });
        self.news.notify_all();
    }

    /// Where the pedal is, once somebody has asked it.
    pub fn at(&self) -> Option<At> {
        self.lock().at
    }

    /// Whether the program asks where it is while its editor doesn't.
    pub fn follow(&self, on: bool) {
        let mut s = self.lock();
        s.follow = on;
        s.go = s.go.take().filter(|_| on);
    }

    /// Takes a followed pedal to a preset and a scene (below 0: as it is) by its console: once it is on, between
    /// its editor's lines, and only what differs.
    pub fn go(&self, to: At) {
        let mut s = self.lock();
        if s.follow {
            s.ask_for(to); // (else there is no pedal in that place)
        }
    }

    /// The same for one that is on, whether it is followed or not.
    pub fn jump(&self, to: At) {
        self.lock().ask_for(to);
    }
    /// It is on, and still on its way to where it was asked to go.
    pub fn going(&self) -> bool {
        let s = self.lock();
        s.session != 0 && s.go.is_some()
    }

    /// Somebody has told it something in this time: its editor, that is in sight, or a controller.
    pub fn in_use(&self, time: Duration) -> bool {
        self.lock().told.is_some_and(|t| t.elapsed() < time)
    }

    /// The pedal wasn't switched off after all. For whoever had let go of it: as if it had been
    /// unplugged for a moment.
    pub fn again(&self) {
        let mut s = self.lock();
        if s.session == 0 {
            return;
        }
        s.sessions += 1;
        s.session = s.sessions;
        if s.user != 0 {
            s.user = 0;
            s.to.push_back(Say::Open(false));
        }
        s.from.clear();
        self.news.notify_all();
    }

    /// Which time it is that the pedal is on. 0: it is off.
    #[cfg(test)]
    pub fn session(&self) -> usize {
        self.lock().session
    }

    /// Which time it is that the pedal is on (0: it is off), as soon as it isn't `than`, or after
    /// `wait`.
    pub fn session_after(&self, than: usize, wait: Duration) -> usize {
        let began = Instant::now();
        let mut s = self.lock();
        loop {
            let left = wait.saturating_sub(began.elapsed());
            if s.session != than || left.is_zero() {
                return s.session;
            }
            s = self
                .news
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Opens the console. Whoever had it loses it. None: the pedal is off.
    pub fn open(&self) -> Option<usize> {
        let mut s = self.lock();
        if s.session == 0 {
            return None;
        }
        if s.user != 0 {
            s.to.push_back(Say::Open(false));
        }
        s.users += 1;
        s.user = s.users;
        s.to.push_back(Say::Open(true));
        s.from.clear();
        s.given.clear();
        (s.gave, s.came) = (0, 0);
        self.news.notify_all();
        Some(s.user)
    }

    /// A user whose connection was cut goes on where it was, with `got` bytes of what it was given:
    /// it is given the rest again, and the pedal knows nothing. Its number from now on. None: it
    /// can't be.
    pub fn resume(&self, user: usize, got: usize) -> Option<usize> {
        let mut s = self.lock();
        let kept = s.given.len().checked_sub(s.gave.checked_sub(got)?)?;
        if s.user != user || user == 0 {
            return None;
        }
        let mut rest: Vec<u8> = s.given.drain(kept..).collect();
        rest.append(&mut s.from);
        s.from = rest;
        s.gave = got;
        s.users += 1;
        s.user = s.users;
        self.news.notify_all();
        Some(s.user)
    }

    pub fn close(&self, user: usize) {
        let mut s = self.lock();
        if s.user == user && user != 0 {
            s.user = 0;
            s.to.push_back(Say::Open(false));
            self.news.notify_all();
        }
    }

    /// Whether the console is still this user's, as soon as it isn't, or after `wait`.
    pub fn keeps(&self, user: usize, wait: Duration) -> bool {
        let began = Instant::now();
        let mut s = self.lock();
        loop {
            let left = wait.saturating_sub(began.elapsed());
            if s.user != user || left.is_zero() {
                return s.user == user;
            }
            s = self
                .news
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// `at`: how much it had sent before. (It says it again if the answer never got to it.) False:
    /// the console isn't this user's, or the pedal doesn't take any more.
    pub fn send(&self, user: usize, at: Option<usize>, bytes: &[u8]) -> bool {
        let mut s = self.lock();
        if s.user != user || user == 0 {
            return false;
        }
        match s.came.checked_sub(at.unwrap_or(s.came)) {
            Some(0) if s.waiting + bytes.len() <= MOST => {}
            Some(had) if had > 0 && had >= bytes.len() => return true,
            _ => return false,
        }
        s.came += bytes.len();
        s.waiting += bytes.len();
        s.told = Some(Instant::now());
        s.to.push_back(Say::Bytes(bytes.into()));
        true
    }

    pub fn midi(&self, message: &[u8]) {
        self.push(message.len(), Say::Midi(message.into()));
    }

    pub fn foot(&self, which: usize, down: bool) {
        self.push(1, Say::Foot(which, down));
    }

    fn push(&self, size: usize, say: Say) {
        let mut s = self.lock();
        if s.session != 0 && s.waiting < MOST {
            s.waiting += size;
            s.to.push_back(say);
        }
    }

    /// What the console says, as soon as it says something. Nothing: it was silent for as long
    /// as `wait`. None: the console is no longer this user's.
    pub fn receive(&self, user: usize, wait: Duration) -> Option<Vec<u8>> {
        let began = Instant::now();
        let mut s = self.lock();
        loop {
            if s.user != user {
                return None;
            }
            let left = wait.saturating_sub(began.elapsed());
            if !s.from.is_empty() || left.is_zero() {
                let said = std::mem::take(&mut s.from);
                s.gave += said.len();
                s.given.extend(&said);
                let old = s.given.len().saturating_sub(MOST);
                s.given.drain(..old);
                return Some(said);
            }
            s = self
                .news
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The pedal's side, once per block: takes what is for it and leaves what it said. Somebody
    /// else at it: the next block will do. True: a followed pedal is somewhere else than it was.
    pub fn exchange(&self, pedal: &mut impl Device) -> bool {
        let mut s = match self.state.try_lock() {
            Ok(s) => s,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return false,
        };
        while let Some(say) = s.to.pop_front() {
            match &say {
                // (it forgets what it had of a line, and closed it pushes nothing)
                Say::Open(open) => {
                    (s.open, s.partial, s.quiet) = (*open, false, 0);
                    s.pushed = if *open { s.pushed } else { PUSHING };
                }
                Say::Bytes(b) => {
                    if let Some(&last) = b.last() {
                        (s.partial, s.quiet) = (last != b'\n', 0);
                    }
                }
                _ => {}
            }
            pedal.hear(say);
        }
        s.waiting = 0;
        (s.quiet, s.pushed) = (s.quiet.saturating_add(1), s.pushed.saturating_add(1));
        // In sight, its editor asks where it is, or has the pedal push its levels and asks when something changes.
        // Out of it, or with none, the program asks. (What is answered is left among the rest, for whoever has the
        // console: a page that is hidden asks nothing, and drops a line that it isn't waiting for.)
        if s.follow && s.quiet >= SILENT && s.pushed >= PUSHING && !s.partial {
            s.quiet = SILENT - ASK;
            if !s.open {
                s.open = true;
                pedal.hear(Say::Open(true));
            }
            pedal.hear(Say::Where);
        } else if !s.follow && s.open && s.user == 0 && s.go.is_none() {
            s.open = false;
            pedal.hear(Say::Open(false));
        }
        s.take_there(pedal);
        let had = s.from.len();
        pedal.said(&mut s.from);
        let State { from, line, at, pushed, go, .. } = &mut *s;
        let was = *at;
        for b in &from[had..] {
            if *b == b'\n' {
                if let Some(here) = place(line) {
                    *at = Some(here);
                    // (its answer: what it was asked for next, or nothing more)
                    match go.as_ref().map(|go| go.step) {
                        Some(Step::Asked) => go.iter_mut().for_each(|go| go.step = Step::Say),
                        Some(Step::Said) => *go = None,
                        _ => {}
                    }
                }
                if line.starts_with(b"@L ") {
                    *pushed = 0;
                }
                line.clear();
            } else if line.len() < LINE {
                line.push(*b);
            }
        }
        let moved = s.follow && s.at != was;
        if s.user == 0 || s.from.len() > MOST {
            // (more than is kept: whoever is cut can't go on from before it)
            s.gave += s.from.len();
            s.given.clear();
            s.from.clear();
        } else if s.from.len() > had {
            self.news.notify_all();
        }
        moved
    }
}

impl State {
    fn ask_for(&mut self, to: At) {
        // (what is still to be said is asked for with it)
        let was = self.go.as_ref().filter(|go| go.step != Step::Said).map_or([-1; 2], |go| go.to);
        let to = [0, 1].map(|i| if to[i] >= 0 { to[i] } else { was[i] });
        let lines = [("PLOAD", to[0]), ("SNAP", to[1])].map(|(what, n)| format!("{what} {n}\n").into_bytes());
        self.go = Some(Go { to, lines, step: Step::Ask, blocks: 0 });
    }

    /// The next step towards where it was asked to go (`go`), between its editor's lines and never inside one.
    fn take_there(&mut self, pedal: &mut impl Device) {
        let Some(go) = &mut self.go else { return };
        go.blocks += 1;
        if go.blocks > WANTED {
            self.go = None;
            return;
        }
        if self.partial || !matches!(go.step, Step::Ask | Step::Say) {
            return;
        }
        if !self.open {
            self.open = true;
            pedal.hear(Say::Open(true));
        }
        if go.step == Step::Say {
            let at = self.at.unwrap_or([-1; 2]);
            let preset = go.to[0] >= 0 && go.to[0] != at[0];
            // (a preset comes with a scene of its own: the one that was asked for is said after it)
            let scene = go.to[1] >= 0 && (preset || go.to[1] != at[1]);
            if !preset && !scene {
                self.go = None;
                return;
            }
            for (say, line) in [preset, scene].into_iter().zip(&mut go.lines) {
                if say {
                    pedal.hear(Say::Bytes(std::mem::take(line)));
                }
            }
        }
        go.step = if go.step == Step::Ask { Step::Asked } else { Step::Said };
        self.quiet = 0;
        pedal.hear(Say::Where);
    }
}

/// The short messages in `bytes`, whole. A "still here" several times a second, a long one or a piece
/// of it, and what is no message aren't for the pedals.
pub fn messages(mut bytes: &[u8], mut each: impl FnMut(&[u8])) {
    while let Some((&status, more)) = bytes.split_first() {
        let n = match status {
            0xc0..=0xdf | 0xf1 | 0xf3 => 2,
            0x80..=0xef | 0xf2 => 3,
            0xf6 | 0xf8 | 0xfa..=0xfc | 0xff => 1,
            _ => 0,
        };
        let whole = bytes.get(..n).filter(|m| n > 0 && m[1..].iter().all(|b| *b < 0x80));
        whole.into_iter().for_each(&mut each);
        bytes = if whole.is_some() { &bytes[n..] } else { more };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: Duration = Duration::ZERO;

    #[test]
    fn whole_messages_are_taken_from_what_comes() {
        let all = |bytes: &[u8]| {
            let mut out = Vec::new();
            messages(bytes, |m| out.push(m.to_vec()));
            out
        };
        assert_eq!(all(&[0x90, 60, 100, 0]), [vec![0x90, 60, 100]], "as Windows gives one");
        assert_eq!(all(&[0xc3, 5, 0, 0]), [vec![0xc3, 5]]);
        assert_eq!(all(&[0xb0, 7, 1, 0xc0, 2, 0xf8]), [vec![0xb0, 7, 1], vec![0xc0, 2], vec![0xf8]]);
        assert_eq!(all(&[0xf0, 0x7e, 1, 0xf8, 2, 0xf7, 0x80, 1, 2]), [vec![0xf8], vec![0x80, 1, 2]]);
        assert_eq!(all(&[1, 2, 0xf7, 0xfe, 0x90, 60]), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn where_it_is_goes_by_among_the_rest() {
        let (port, mut pedal) = (Port::new(), Echo::default());
        port.plug(true);
        let user = port.open().unwrap();
        let mut says = |what: &[u8]| {
            port.send(user, None, what);
            port.exchange(&mut pedal);
            port.at()
        };
        assert_eq!(says(b"PONG p=9 s=9\nLVL in=-3 cp=7 s=2 a=1 p"), None);
        assert_eq!(says(b"=12 tu=0\r\nLVL "), Some([12, 2]));
        assert_eq!(says(b"x\nLVL s=-1 p=-1\n"), Some([-1, -1]));
        port.plug(true);
        assert_eq!(port.at(), None);
    }

    /// Repeats what it is told, while its console is open. Asked where it is, it says `at`.
    #[derive(Default)]
    struct Echo {
        heard: Vec<Say>,
        text: Vec<u8>,
        at: i32,
        mute: bool,
    }
    impl Device for Echo {
        fn hear(&mut self, say: Say) {
            match &say {
                Say::Bytes(b) => self.text.extend(b),
                Say::Where if !self.mute => self.text.extend(format!("LVL p={} s=0\n", self.at).bytes()),
                _ => {}
            }
            self.heard.push(say);
        }
        fn said(&mut self, to: &mut Vec<u8>) {
            to.append(&mut self.text);
        }
    }

    #[test]
    fn a_followed_pedal_is_asked_where_it_is_while_nobody_else_does() {
        let (port, mut pedal) = (Port::new(), Echo { at: 3, ..Echo::default() });
        port.plug(true);
        // the block of those that go by in which it hears something, what, and those in which it has moved
        let until = |pedal: &mut Echo| {
            let (had, mut moves) = (pedal.heard.len(), 0);
            let block = (1..=5000).find(|_| {
                moves += usize::from(port.exchange(pedal));
                pedal.heard.len() > had
            });
            (block, pedal.heard.split_off(had), moves)
        };
        assert_eq!(until(&mut pedal), (None, vec![], 0), "si no se sigue, no se pregunta");
        port.plug(true);
        port.follow(true);
        assert_eq!(until(&mut pedal), (Some(750), vec![Say::Open(true), Say::Where], 1));
        assert_eq!((port.at(), until(&mut pedal)), (Some([3, 0]), (Some(75), vec![Say::Where], 0)));
        pedal.at = 4;
        assert_eq!(until(&mut pedal).2, 1);
        // an editor talks: nothing for a second after it, nor ever in the middle of its line
        let user = port.open().unwrap();
        assert!(port.send(user, None, b"PI"));
        assert_eq!(until(&mut pedal).1.len(), 2);
        assert_eq!(until(&mut pedal), (None, vec![], 0));
        assert!(port.send(user, None, b"NG\n"));
        assert_eq!(until(&mut pedal).1.len(), 1);
        assert_eq!(until(&mut pedal), (Some(749), vec![Say::Where], 0));
        // nor while its levels are pushed to it, as they are while it is in sight
        pedal.text = b"@L x\n".into();
        assert_eq!(until(&mut pedal).0, Some(2251));
        // it goes, and what it had open is opened again
        port.close(user);
        assert_eq!(until(&mut pedal).1, [Say::Open(false)]);
        assert_eq!(until(&mut pedal), (Some(749), vec![Say::Open(true), Say::Where], 0));
        // no longer followed: closed, as before
        port.follow(false);
        assert_eq!(until(&mut pedal), (Some(1), vec![Say::Open(false)], 0));
        assert_eq!(until(&mut pedal), (None, vec![], 0));
    }

    #[test]
    fn it_goes_where_it_is_asked_once_between_lines_and_not_for_ever() {
        let (port, mut pedal) = (Port::new(), Echo { at: 3, ..Echo::default() });
        let blocks = |pedal: &mut Echo, n| {
            (0..n).for_each(|_| _ = port.exchange(pedal));
            std::mem::take(&mut pedal.heard)
        };
        let line = |text: &str| Say::Bytes(text.into());
        // an empty place isn't asked for anything
        port.go([5, 2]);
        port.plug(true);
        assert!(!port.going() && blocks(&mut pedal, 5).is_empty());
        // one that is starting gets it when it is on: first where it is, then what differs, once
        port.plug(false);
        port.follow(true);
        port.go([5, -1]);
        assert!(!port.going());
        port.go([-1, 2]);
        port.plug(true);
        assert!(port.going());
        assert_eq!(blocks(&mut pedal, 1), [Say::Open(true), Say::Where]);
        assert_eq!(blocks(&mut pedal, 5), [line("PLOAD 5\n"), line("SNAP 2\n"), Say::Where]);
        assert!(!port.going());
        // where it is already, nothing; in another preset, only that one; and whatever it answers, no more
        port.go([3, 0]);
        assert_eq!((blocks(&mut pedal, 5), port.going()), (vec![Say::Where], false));
        port.go([4, -1]);
        assert_eq!(blocks(&mut pedal, 5), [Say::Where, line("PLOAD 4\n"), Say::Where]);
        port.go([-1, 1]);
        assert_eq!(blocks(&mut pedal, 5), [Say::Where, line("SNAP 1\n"), Say::Where]);
        // never inside its editor's line
        let user = port.open().unwrap();
        port.send(user, None, b"PI");
        blocks(&mut pedal, 1);
        port.go([1, -1]);
        assert!(blocks(&mut pedal, 100).is_empty());
        port.send(user, None, b"NG\n");
        assert_eq!(blocks(&mut pedal, 5), [line("NG\n"), Say::Where, line("PLOAD 1\n"), Say::Where]);
        // one that doesn't answer isn't waited for for ever, and what it says later moves nothing
        pedal.mute = true;
        port.go([2, -1]);
        assert!(blocks(&mut pedal, WANTED).iter().all(|s| *s == Say::Where));
        assert!(port.going());
        blocks(&mut pedal, 1);
        assert!(!port.going());
        pedal.mute = false;
        pedal.text = b"LVL p=0 s=0\n".into();
        assert!(!blocks(&mut pedal, 1000).iter().any(|s| matches!(s, Say::Bytes(_))));
        // and one that isn't followed any more forgets it
        port.go([2, -1]);
        port.follow(false);
        assert!(!port.going());
    }

    #[test]
    fn a_console_is_opened_used_and_closed() {
        let (port, mut pedal) = (Port::new(), Echo::default());
        assert_eq!((port.session(), port.open()), (0, None));
        port.plug(true);
        assert_eq!(port.session(), 1);
        assert!(!port.send(0, None, b"x"), "sin abrir");
        let user = port.open().unwrap();
        assert!(port.send(user, None, b"PING\n"));
        port.midi(&[0xc0, 3]);
        assert_eq!(port.receive(user, NOW), Some(vec![]));
        port.exchange(&mut pedal);
        assert_eq!(port.receive(user, NOW).unwrap(), b"PING\n");
        port.close(user);
        assert_eq!(port.receive(user, NOW), None);
        pedal.text = b"nadie lo oye".into();
        port.exchange(&mut pedal);
        let user = port.open().unwrap();
        assert_eq!(port.receive(user, NOW), Some(vec![]));
        port.exchange(&mut pedal);
        let say = [
            Say::Open(true),
            Say::Bytes(b"PING\n".into()),
            Say::Midi(vec![0xc0, 3]),
            Say::Open(false),
            Say::Open(true),
        ];
        assert_eq!(pedal.heard, say);
    }

    #[test]
    fn the_last_to_open_it_has_it() {
        let (port, mut pedal) = (Port::new(), Echo::default());
        port.plug(true);
        let (a, b) = (port.open().unwrap(), port.open().unwrap());
        assert_eq!(port.receive(a, NOW), None);
        port.close(a); // (it wasn't its own any more)
        assert!(port.send(b, None, b"b") && !port.send(a, None, b"a"));
        port.exchange(&mut pedal);
        assert_eq!(port.receive(b, NOW).unwrap(), b"b");
        assert_eq!(pedal.heard[..3], [true, false, true].map(Say::Open));
    }

    #[test]
    fn who_is_cut_off_goes_on_where_it_was() {
        let (port, mut pedal) = (Port::new(), Echo::default());
        port.plug(true);
        let user = port.open().unwrap();
        let mut say = |user, at, text: &str| {
            let sent = port.send(user, Some(at), text.as_bytes());
            port.exchange(&mut pedal);
            sent
        };
        assert!(say(user, 0, "uno"));
        assert_eq!(port.receive(user, NOW).unwrap(), b"uno");
        // the answer to that never came, and it says it again: the pedal hears it once
        assert!(say(user, 0, "uno"));
        assert_eq!(port.receive(user, NOW), Some(vec![]));
        assert!(!say(user, 4, "falta algo antes"));
        // half of this was on its way when the connection was cut, and more has been said since
        assert!(say(user, 3, "dos"));
        assert_eq!(port.receive(user, NOW).unwrap(), b"dos");
        assert!(say(user, 6, "tres"));
        assert_eq!(port.resume(user, 7), None, "más de lo que se le dio");
        let next = port.resume(user, 4).unwrap();
        assert_eq!((port.receive(user, NOW), say(user, 10, "x")), (None, false));
        assert_eq!(port.receive(next, NOW).unwrap(), b"ostres");
        assert!(say(next, 10, "x"));
        assert_eq!(port.resume(next, 10).and_then(|n| port.receive(n, NOW)).unwrap(), b"x");
        // somebody else has it, or the pedal is another one: there is nothing to go on with
        let other = port.open().unwrap();
        assert_eq!((port.resume(next, 10), port.resume(0, 0)), (None, None));
        port.plug(true);
        assert_eq!(port.resume(other, 0), None);
        port.exchange(&mut pedal);
        let opened = pedal.heard.iter().filter(|s| matches!(s, Say::Open(_))).count();
        assert_eq!(opened, 1, "la pedalera no se entera");
    }

    #[test]
    fn a_pedal_that_goes_on_is_there_again_for_who_had_let_go_of_it() {
        let (port, mut pedal) = (Port::new(), Echo::default());
        port.again();
        assert_eq!(port.session(), 0, "apagada, no vuelve");
        port.plug(true);
        port.again();
        assert_eq!((port.session(), port.keeps(0, NOW)), (2, true));
        let user = port.open().unwrap();
        assert!(port.keeps(user, NOW));
        port.again();
        assert_eq!((port.session(), port.keeps(user, Duration::from_secs(20))), (3, false));
        port.exchange(&mut pedal);
        assert_eq!(pedal.heard, [true, false].map(Say::Open));
    }

    #[test]
    fn who_waits_wakes_with_an_answer_and_with_the_end() {
        static PORT: Port = Port::new();
        PORT.plug(true);
        let user = PORT.open().unwrap();
        let long = Duration::from_secs(20);
        let reader = std::thread::spawn(move || {
            let first = PORT.receive(user, long);
            (first, PORT.receive(user, long))
        });
        let watcher = std::thread::spawn(move || PORT.session_after(1, long));
        PORT.send(user, None, b"hola");
        PORT.exchange(&mut Echo::default());
        std::thread::sleep(Duration::from_millis(50));
        PORT.plug(false);
        assert_eq!(reader.join().unwrap(), (Some(b"hola".to_vec()), None));
        assert_eq!(watcher.join().unwrap(), 0);
        assert_eq!(PORT.session_after(0, NOW), 0);
        PORT.plug(true);
        assert_eq!(PORT.session_after(0, long), 2);
    }

    #[test]
    fn nobody_fills_the_memory() {
        let (port, mut pedal) = (Port::new(), Echo::default());
        port.plug(true);
        let user = port.open().unwrap();
        assert!(port.send(user, None, &vec![0; MOST]));
        assert!(!port.send(user, None, b"x"));
        port.exchange(&mut pedal);
        pedal.text = vec![0; 2];
        port.exchange(&mut pedal);
        assert_eq!(port.receive(user, NOW), Some(vec![]));
        assert!(port.send(user, None, b"x"));
        // nor what is kept for who is cut off: only the last of it
        port.exchange(&mut pedal);
        for _ in 0..3 {
            pedal.text = vec![7; MOST - 1];
            port.exchange(&mut pedal);
            assert!(port.receive(user, NOW).is_some());
        }
        let s = port.lock();
        assert!(s.given.len() == MOST && s.gave > 3 * (MOST - 1));
        let gave = s.gave;
        drop(s);
        assert_eq!(port.resume(user, gave - MOST - 1), None);
        let user = port.resume(user, gave - MOST).unwrap();
        assert_eq!(port.receive(user, NOW).unwrap().len(), MOST);
    }
}
