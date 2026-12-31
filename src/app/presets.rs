// The presets of all the banks, by name. Those of a bank are read from its file, by switching a pedal on with it
// and asking (`PLIST`): a fraction of a second each, on a thread of its own, once for as long as the file is the
// same.
// shortcut: they are kept while the program runs; write them down if somebody has hundreds of banks.
use super::{lock, pedals::fit, App};
use crate::{firmware::Firmware, keep, rig::Rig};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{atomic::Ordering::Relaxed, Arc},
    time::SystemTime,
};

/// The presets of a bank, by number (from 0) and name.
type Presets = Vec<(usize, String)>;
/// Which file it was: when it was written, and how long it is.
type Stamp = (Option<SystemTime>, u64);

#[derive(Default)]
pub struct Index {
    /// By file. None: it couldn't be read.
    read: HashMap<PathBuf, (Stamp, Option<Presets>)>,
    /// Its thread is at work.
    busy: bool,
}

fn stamp(path: &Path) -> Stamp {
    std::fs::metadata(path).map_or((None, 0), |m| (m.modified().ok(), m.len()))
}

/// Those that a pedal says it has: a line each, `PRE 31 0 -1 -1 'Rock 2 (x)' t=- s=0`.
fn listed(said: &str) -> Presets {
    let one = |line: &str| {
        let (number, rest) = line.strip_prefix("PRE ")?.split_once(' ')?;
        let (_, name) = rest.split_once('\'')?;
        Some((number.parse().ok()?, name.rsplit_once('\'')?.0.to_owned()))
    };
    said.lines().filter_map(one).collect()
}

fn read(firmware: &Firmware, path: &Path) -> Option<Presets> {
    let file = keep::insist(|| std::fs::read(path)).ok()?;
    let memory = fit(keep::decode(&file)?, firmware.memory).ok()?;
    let mut rig = Rig::start(firmware, Some(&memory.bytes), Arc::default()).ok()?;
    Some(listed(&rig.command("PLIST").ok()?))
}

impl App {
    /// The banks and the presets of each, as far as they are known: the rest are being read, and the page asks
    /// again until they all are. (`null`: not yet. `false`: it can't be.)
    pub fn presets(&'static self) -> Value {
        let s = self.lock();
        let Some(firmware) = s.firmware.clone() else { return json!({ "banks": [] }) };
        let version = &s.settings.version;
        let banks: Vec<_> = s.banks.iter().map(|b| (b.clone(), self.store.bank(version, b))).collect();
        drop(s);
        let mut index = lock(&self.presets);
        let mut unread = Vec::new();
        let list: Vec<_> = banks.into_iter().map(|(bank, path)| {
            let now = stamp(&path);
            // (the old list is shown while it is read again)
            let known = index.read.get(&path);
            if known.is_none_or(|(was, _)| *was != now) {
                unread.push((path.clone(), now));
            }
            let presets = known.map(|(_, p)| p.as_ref().map_or(json!(false), |p| json!(p)));
            json!({ "bank": bank, "presets": presets })
        }).collect();
        if !unread.is_empty() && !index.busy {
            index.busy = true;
            let run = move || {
                for (path, stamp) in unread {
                    if self.over.load(Relaxed) {
                        break;
                    }
                    let presets = catch_unwind(AssertUnwindSafe(|| read(&firmware, &path))).unwrap_or_default();
                    lock(&self.presets).read.insert(path, (stamp, presets));
                }
                lock(&self.presets).busy = false;
            };
            // (as large as the one that switches a pedal on)
            index.busy = std::thread::Builder::new().name("presets".into()).stack_size(8 << 20).spawn(run).is_ok();
        }
        json!({ "banks": list, "reading": index.busy })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_taken_as_they_are_from_what_it_says() {
        let said = "PRE 0 0 -1 -1 'Uno' t=- s=0\nPRE 2 0 -1 -1 'It's \"q\"' t=- s=0\n\
                    PRE 31 0 -1 -1 'Rock 2 (x)' t=- s=0\nPLIST end current=2";
        let names = [(0, "Uno"), (2, "It's \"q\""), (31, "Rock 2 (x)")].map(|(n, name)| (n, name.to_owned()));
        assert_eq!(listed(said), names);
        assert_eq!(listed("PLIST end current=-1\nPRE x 'no'\nPRE 3 'half"), []);
    }
}
