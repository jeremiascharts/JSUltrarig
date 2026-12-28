// What another's code can do to this program: a driver and WebView2 run inside it, and if they crash
// it goes with them, each time it is opened. So what is about to be tried is written down, and
// crossed out once it has worked. Found there the next time, it was the end of the last one: this
// time it is left alone. And after twice, until somebody says so or it is another version of it.
use crate::keep;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const TWICE: u64 = 2;
/// Closed this soon, whatever was being tried isn't to blame.
const SOON: Duration = Duration::from_secs(10);

pub struct Guard {
    path: PathBuf,
    its: Mutex<Vec<Try>>,
}

struct Try {
    what: String,
    with: String,
    /// Times that it was the end, one after another.
    ends: u64,
    /// Since when it is being tried.
    since: Option<Instant>,
    barred: bool,
}

impl Guard {
    pub fn new(path: PathBuf) -> Self {
        let read = |v: &Value| {
            let ends = v["ends"].as_u64()?.saturating_add(v["trying"].as_bool()?.into());
            let barred = v["trying"] == true || ends >= TWICE;
            Some(Try { what: v["what"].as_str()?.into(), with: v["with"].as_str()?.into(), ends, since: None, barred })
        };
        let file = keep::insist(|| std::fs::read(&path)).ok();
        let file: Value = file.and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
        let its = file.as_array().into_iter().flatten().filter_map(read).collect();
        Self { path, its: Mutex::new(its) }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Try>> {
        self.its.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, its: &[Try]) {
        let file = its.iter().map(|t| json!({ "what": t.what, "with": t.with, "ends": t.ends, "trying": t.since.is_some() }));
        let file = Value::from(file.collect::<Vec<_>>()).to_string();
        // (a folder it can't write in: then there is no guard)
        let _ = keep::put(&self.path, &[file.as_bytes()]);
    }

    /// `with` is about to be tried. False: it was the end of the program, and it isn't to be.
    pub fn begin(&self, what: &str, with: &str) -> bool {
        let mut its = self.lock();
        its.retain(|t| t.what != what || t.with == with);
        let i = its.iter().position(|t| t.what == what).unwrap_or_else(|| {
            its.push(Try { what: what.into(), with: with.into(), ends: 0, since: None, barred: false });
            its.len() - 1
        });
        if its[i].barred {
            self.save(&its); // (that it was the end is known now)
            return false;
        }
        its[i].since = Some(Instant::now());
        self.save(&its);
        true
    }

    /// It worked, or it failed as things do. Or somebody wants it tried whatever happened.
    pub fn over(&self, what: &str) {
        let mut its = self.lock();
        let n = its.len();
        its.retain(|t| t.what != what);
        if its.len() != n {
            self.save(&its);
        }
    }

    /// The program ends, and not because of them.
    pub fn end(&self) {
        let mut its = self.lock();
        let n = its.len();
        its.retain(|t| t.since.is_none_or(|t| t.elapsed() > SOON));
        if its.len() != n {
            self.save(&its);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keep::tests::Dir;

    #[test]
    fn what_ended_the_program_is_left_alone_the_next_time() {
        let folder = Dir::new("guard");
        let open = || Guard::new(folder.0.join("arranque.json"));
        // what works, or fails without a crash, leaves no trace
        for _ in 0..3 {
            let g = open();
            assert!(g.begin("tarjeta", "A") && g.begin("tarjeta", "A"));
            g.over("tarjeta");
        }
        // a crash: once without it, and then once more with it
        assert!(open().begin("tarjeta", "A"));
        let g = open();
        assert!(!g.begin("tarjeta", "A") && !g.begin("tarjeta", "A"));
        assert!(g.begin("ventana", "1"), "cada cosa por su lado");
        g.over("ventana");
        g.end();
        assert!(open().begin("tarjeta", "A"));
        // twice: never again by itself
        for _ in 0..3 {
            let g = open();
            assert!(!g.begin("tarjeta", "A"));
            g.end();
        }
        // unless it is another one, or somebody wants it
        assert!(open().begin("tarjeta", "B"));
        assert!(!open().begin("tarjeta", "B"));
        let g = open();
        assert!(g.begin("tarjeta", "B"));
        let g = open();
        g.over("tarjeta");
        assert!(g.begin("tarjeta", "B"));
        g.over("tarjeta");
        assert!(open().begin("tarjeta", "B"));
    }

    #[test]
    fn one_that_is_closed_at_once_is_not_to_blame() {
        let folder = Dir::new("guard-end");
        let open = || Guard::new(folder.0.join("arranque.json"));
        let g = open();
        assert!(g.begin("ventana", "1"));
        g.end();
        assert!(open().begin("ventana", "1"));
        // but one that hasn't answered in all this time is
        let g = open();
        assert!(!g.begin("ventana", "1"));
        let g = open();
        assert!(g.begin("ventana", "1"));
        g.lock()[0].since = Some(Instant::now() - 2 * SOON);
        g.end();
        assert!(!open().begin("ventana", "1"));
    }

    #[test]
    fn a_file_that_makes_no_sense_is_no_file() {
        let folder = Dir::new("guard-bad");
        let path = folder.0.join("arranque.json");
        for bad in ["", "{", "[1,{}]", "{\"what\":1}", "[{\"what\":\"a\",\"with\":\"b\",\"ends\":-1,\"trying\":true}]"] {
            std::fs::write(&path, bad).unwrap();
            assert!(Guard::new(path.clone()).begin("a", "b"), "{bad}");
        }
        // nor is there a guard where nothing can be written, but it doesn't get in the way
        let g = Guard::new(folder.0.join("no/hay/arranque.json"));
        assert!(g.begin("a", "b"));
        g.over("a");
    }
}
