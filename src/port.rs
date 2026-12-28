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

/// What the computer tells the pedal.
#[derive(Debug, Clone, PartialEq)]
pub enum Say {
    /// A program opens the console, or closes it.
    Open(bool),
    Bytes(Vec<u8>),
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
        self.news.notify_all();
    }

    /// Where the pedal is, once its editor has asked for it.
    pub fn at(&self) -> Option<At> {
        self.lock().at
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
    /// else at it: the next block will do.
    pub fn exchange(&self, pedal: &mut impl Device) {
        let mut s = match self.state.try_lock() {
            Ok(s) => s,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        while let Some(say) = s.to.pop_front() {
            pedal.hear(say);
        }
        s.waiting = 0;
        let had = s.from.len();
        pedal.said(&mut s.from);
        let State { from, line, at, .. } = &mut *s;
        for b in &from[had..] {
            if *b == b'\n' {
                *at = place(line).or(*at);
                line.clear();
            } else if line.len() < LINE {
                line.push(*b);
            }
        }
        if s.user == 0 || s.from.len() > MOST {
            // (more than is kept: whoever is cut can't go on from before it)
            s.gave += s.from.len();
            s.given.clear();
            s.from.clear();
        } else if s.from.len() > had {
            self.news.notify_all();
        }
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

    /// Repeats what it is told, while its console is open.
    #[derive(Default)]
    struct Echo {
        heard: Vec<Say>,
        text: Vec<u8>,
    }
    impl Device for Echo {
        fn hear(&mut self, say: Say) {
            if let Say::Bytes(b) = &say {
                self.text.extend(b);
            }
            self.heard.push(say);
        }
        fn said(&mut self, to: &mut Vec<u8>) {
            to.append(&mut self.text);
        }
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
