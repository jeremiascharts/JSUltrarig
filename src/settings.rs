// What the app remembers from one time to the next: `datos/ajustes.json`.
use crate::{live, nam, port::At, rack, sound::Choice};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A pedal as it was left.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Left {
    pub bank: String,
    /// In dB, and from -100 (left) to 100.
    pub level: i32,
    pub pan: i32,
    /// Frames that it sounds later than the others, side by side.
    pub late: i32,
    /// Where it was. By itself, a pedal begins with its first preset.
    pub at: At,
    /// Its chain is that of the pedal before it, going on.
    pub chain: bool,
    /// The app's own NAM slots at its input, in order.
    pub nam: Vec<Nam>,
    /// What those do, and their gate, change with the preset and the scene.
    pub follow: bool,
    pub gate: PerPreset<nam::Gate>,
}

impl Left {
    /// A pedal that has `bank` and does with its captures and their gate, in each of its presets, what this one would
    /// do there: what goes with a bank from the app to a project of a DAW, and back.
    pub fn of(&self, bank: &str) -> Self {
        let nam = self.nam.iter().map(|n| {
            let picks = n.picks.all(self.follow, bank);
            let base = picks[&[0, 0]].clone();
            Nam { picks: PerPreset { base, banks: [(bank.into(), picks)].into() } }
        });
        let gates = self.gate.all(self.follow, bank);
        let gate = PerPreset { base: gates[&[0, 0]], banks: [(bank.into(), gates)].into() };
        Self { bank: bank.into(), nam: nam.collect(), follow: true, gate, ..Self::default() }
    }
}

/// A NAM slot at the input of a pedal: which capture is in it and what it does, in each preset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Nam {
    pub picks: PerPreset<Pick>,
}

impl Nam {
    /// Every file that it has anywhere.
    pub fn files(&self) -> BTreeSet<&str> {
        let its = self.picks.banks.values().flat_map(BTreeMap::values);
        its.chain([&self.picks.base]).map(|p| p.file.as_str()).collect()
    }
}

/// The capture that is in a slot, and what it does.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pick {
    /// The name of its file, in the folder of captures.
    pub file: String,
    pub set: nam::Set,
}

/// What may be another thing in each preset and scene of each bank, by the bank's name. `base` is what it is where
/// nothing else was set, and for a pedal that doesn't follow them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PerPreset<T> {
    pub base: T,
    pub banks: BTreeMap<String, BTreeMap<At, T>>,
}

impl<T: Clone> PerPreset<T> {
    /// What it is where the pedal is: what was set for the scene, or else for its preset (in the first scene),
    /// or else the base. (With no scenes, a preset is at its first.)
    pub fn get(&self, follow: bool, bank: &str, [preset, scene]: At) -> T {
        let its = self.banks.get(bank).filter(|_| follow);
        its.and_then(|b| b.get(&[preset, scene.max(0)]).or_else(|| b.get(&[preset, 0]))).unwrap_or(&self.base).clone()
    }
    /// It is set where the pedal is. With no preset, that is the base, unless the bank has something of its own for
    /// then, as one that came from elsewhere does.
    pub fn put(&mut self, follow: bool, bank: &str, [preset, scene]: At, value: T) {
        let own = preset >= 0 || self.banks.get(bank).is_some_and(|b| b.contains_key(&[-1, 0]));
        if follow && own {
            self.banks.entry(bank.into()).or_default().insert([preset, scene.max(0)], value);
        } else {
            self.base = value;
        }
    }
    /// What it is with no preset, in each preset of `bank`, and in each of its scenes with something of its own
    /// there, one by one.
    pub fn all(&self, follow: bool, bank: &str) -> BTreeMap<At, T> {
        let own = self.banks.get(bank).filter(|_| follow).into_iter().flat_map(BTreeMap::keys).copied();
        (-1..PRESETS).map(|p| [p, 0]).chain(own).map(|at| (at, self.get(follow, bank, at))).collect()
    }
    /// A bank goes by another name, or else a copy of it goes by that one (`stays`).
    pub fn rename(&mut self, from: &str, to: &str, stays: bool) {
        let its = if stays { self.banks.get(from).cloned() } else { self.banks.remove(from) };
        if let Some(its) = its {
            self.banks.insert(to.into(), its);
        }
    }
}

/// The presets of a bank.
pub const PRESETS: i32 = 32;

/// A name that a capture's file can have: of no folder but that of the captures.
pub fn nam_file(name: &str) -> bool {
    name.len() > 4 && name.ends_with(".nam") && !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0'])
}

/// A multi-effects of one's own, whose card is played through: the guitar is plugged into it (`app/units.rs`).
#[derive(Debug, Clone, PartialEq)]
pub struct Unit {
    pub on: bool,
    /// The input by which its guitar comes without effects.
    pub input: usize,
    /// The MIDI output by which it is told. Empty: none.
    pub midi: String,
    /// From 1.
    pub channel: u8,
    /// What it is told when it is taken and when it is let go: a program, and a value for the controller `cc`.
    // shortcut: no bank select; for one with more than 128 presets, CC 0 and 32 go before the program.
    pub take_program: Option<u8>,
    pub leave_program: Option<u8>,
    pub cc: Option<u8>,
    pub take_value: Option<u8>,
    pub leave_value: Option<u8>,
}

impl Default for Unit {
    fn default() -> Self {
        Self {
            on: false,
            input: 0,
            midi: String::new(),
            channel: 1,
            take_program: None,
            leave_program: None,
            cc: None,
            take_value: None,
            leave_value: None,
        }
    }
}

impl Unit {
    /// One of its things, by its name in the file and in the page. None: there is no such one, or it doesn't serve.
    pub fn set(&mut self, name: &str, v: &Value) -> Option<()> {
        // (an empty box is null: nothing is told for it)
        let number = || match v {
            Value::Null => Some(None),
            v => v.as_u64().filter(|n| *n <= 127).map(|n| Some(n as u8)),
        };
        match name {
            "on" => self.on = v.as_bool()?,
            "input" => self.input = v.as_u64().filter(|n| *n <= 255)? as usize,
            "midi" => self.midi = text(v)?,
            "channel" => self.channel = v.as_u64().filter(|n| (1..=16).contains(n))? as u8,
            "take_program" => self.take_program = number()?,
            "leave_program" => self.leave_program = number()?,
            "cc" => self.cc = number()?,
            "take_value" => self.take_value = number()?,
            "leave_value" => self.leave_value = number()?,
            _ => return None,
        }
        Some(())
    }

    pub fn json(&self) -> Value {
        json!({
            "on": self.on, "input": self.input, "midi": self.midi, "channel": self.channel,
            "take_program": self.take_program, "leave_program": self.leave_program,
            "cc": self.cc, "take_value": self.take_value, "leave_value": self.leave_value,
        })
    }
}

/// What is known of an installed version since it was tried.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Known {
    /// Frames from its input to its output.
    pub delay: usize,
    /// The SHA-256 of its package, if it was downloaded from here.
    pub sum: String,
}

/// Where the window was: left, top, right and bottom, and 1; or 2, if it was maximised.
pub type Place = ([i32; 4], i32);

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The version in use. Empty: none yet.
    pub version: String,
    pub versions: BTreeMap<String, Known>,
    pub pedals: Vec<Left>,
    /// The pedals side by side, and not one after another.
    pub side: bool,
    pub sound: Choice,
    /// Somebody chose the card, or that there is none.
    pub chosen: bool,
    /// The reserve that served the last time, with this card and buffer.
    pub reserve: usize,
    /// In dB.
    pub gain: i32,
    pub volume: i32,
    /// The MIDI input's name. Empty: none.
    pub midi: String,
    /// The multi-effects, by the name of their card (`app::key`).
    pub units: BTreeMap<String, Unit>,
    /// Nobody has seen these settings yet.
    pub first: bool,
    /// New versions are looked for, and when they were for the last time (seconds since 1970).
    pub check: bool,
    pub looked: u64,
    pub window: Option<Place>,
}

pub const GAIN: std::ops::RangeInclusive<i32> = -20..=20;
/// Of a NAM slot's input and output.
pub const NAM: std::ops::RangeInclusive<i32> = -20..=20;
/// Of the level under which their gate shuts, in dB of full scale.
pub const GATE: std::ops::RangeInclusive<i32> = -90..=-20;
pub const VOLUME: std::ops::RangeInclusive<i32> = -60..=0;
/// From its lowest down, silence.
pub const LEVEL: std::ops::RangeInclusive<i32> = -40..=12;
pub const PAN: std::ops::RangeInclusive<i32> = -100..=100;
pub const LATE: std::ops::RangeInclusive<i32> = 0..=rack::LATEST as i32;
const AT: std::ops::RangeInclusive<i32> = -1..=999;
/// A preset or a scene that something is set for.
const PRESET: std::ops::RangeInclusive<i32> = 0..=999;

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: String::new(),
            versions: BTreeMap::new(),
            pedals: Vec::new(),
            side: false,
            sound: Choice::default(),
            chosen: false,
            reserve: live::FIRST,
            gain: 0,
            volume: -12,
            midi: String::new(),
            units: BTreeMap::new(),
            first: true,
            check: true,
            looked: 0,
            window: None,
        }
    }
}

/// A whole number of `v`, if it is one of those.
pub fn within(v: &Value, range: &std::ops::RangeInclusive<i32>) -> Option<i32> {
    let n = v.as_f64()?.round() as i32;
    range.contains(&n).then_some(n)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

/// What `v` says (`read`), and in its "presets" what each bank has of its own: {bank: [{"p": 0, "s": 1, ...}]}.
fn per_preset<T>(v: &Value, read: impl Fn(&Value) -> T) -> PerPreset<T> {
    // (preset -1 is none: a bank that came from elsewhere says what it does then)
    let one = |e: &Value| Some(([within(&e["p"], &AT)?, within(&e["s"], &PRESET)?], read(e)));
    let bank = |(name, all): (&String, &Value)| {
        (name.clone(), all.as_array().into_iter().flatten().filter_map(one).collect())
    };
    PerPreset { base: read(v), banks: v["presets"].as_object().into_iter().flatten().map(bank).collect() }
}

/// The other way round.
fn written<T>(value: &PerPreset<T>, write: impl Fn(&T) -> Value) -> Value {
    let one = |(&[preset, scene], its): (&At, &T)| {
        let mut v = write(its);
        (v["p"], v["s"]) = (preset.into(), scene.into());
        v
    };
    let bank = |(name, all): (&String, &BTreeMap<At, T>)| (name.clone(), all.iter().map(one).collect());
    let mut v = write(&value.base);
    v["presets"] = value.banks.iter().map(bank).collect::<Map<_, _>>().into();
    v
}

impl Settings {
    /// What isn't there, or makes no sense, is as at the start.
    pub fn read(file: &[u8]) -> Self {
        let v: Value = serde_json::from_slice(file).unwrap_or_default();
        let or = Self::default();
        let most = |name: &str, most: usize| v[name].as_u64().map(|n| n as usize).filter(|n| *n <= most);
        let set = |v: &Value| nam::Set {
            on: v["on"].as_bool().unwrap_or(true),
            input: within(&v["in"], &NAM).unwrap_or(0),
            output: within(&v["out"], &NAM).unwrap_or(0),
        };
        let gate = |v: &Value| nam::Gate {
            on: v["on"].as_bool().unwrap_or(false),
            db: within(&v["db"], &GATE).unwrap_or(nam::Gate::default().db),
        };
        let slot = |n: &Value| {
            let file = text(&n["file"]).filter(|f| nam_file(f))?;
            // (before 1.9 a slot had one file for all)
            let pick = |v: &Value| {
                let file = text(&v["file"]).filter(|f| nam_file(f)).unwrap_or_else(|| file.clone());
                Pick { file, set: set(v) }
            };
            Some(Nam { picks: per_preset(n, pick) })
        };
        let left = |p: &Value| {
            let nam: Vec<Nam> = p["nam"].as_array().into_iter().flatten().filter_map(slot).collect();
            let gate = per_preset(&p["gate"], gate);
            // (1.8 and before didn't say whether it had been chosen: with captures and nothing of its own in any
            // preset, they are of the preset from now on, and sound as they did)
            let follow = p["per_preset"].as_bool().unwrap_or_else(|| {
                let own = !gate.banks.is_empty() || nam.iter().any(|n| !n.picks.banks.is_empty());
                p["follow"].as_bool() == Some(true) || !nam.is_empty() && !own
            });
            Some(Left {
                bank: text(&p["bank"])?,
                level: within(&p["level"], &LEVEL).unwrap_or(0),
                pan: within(&p["pan"], &PAN).unwrap_or(0),
                late: within(&p["late"], &LATE).unwrap_or(0),
                at: [0, 1].map(|i| within(&p["at"][i], &AT).unwrap_or(0)),
                chain: p["chain"].as_bool().unwrap_or(false),
                nam,
                follow,
                gate,
            })
        };
        let known = |(name, k): (&String, &Value)| {
            let delay = k["delay"].as_u64().filter(|n| *n < 48_000).unwrap_or(0) as usize;
            (name.clone(), Known { delay, sum: text(&k["sum"]).unwrap_or_default() })
        };
        let unit = |(card, u): (&String, &Value)| {
            let mut unit = Unit::default();
            for (name, v) in u.as_object().into_iter().flatten() {
                let _ = unit.set(name, v); // (what makes no sense is as at the start)
            }
            (card.clone(), unit)
        };
        let window = || {
            let n: Vec<i32> = v["window"].as_array()?.iter().filter_map(|n| Some(n.as_i64()? as i32)).collect();
            let [a, b, c, d, how @ 1..=2] = n[..] else { return None };
            (a < c && b < d).then_some(([a, b, c, d], how))
        };
        Self {
            version: text(&v["version"]).unwrap_or_default(),
            versions: v["versions"].as_object().unwrap_or(&Map::new()).iter().map(known).collect(),
            pedals: v["pedals"].as_array().into_iter().flatten().filter_map(left).collect(),
            side: v["side"].as_bool().unwrap_or(or.side),
            sound: Choice {
                card: text(&v["card"]).unwrap_or_default(),
                input: most("input", 255).unwrap_or(0),
                output: most("output", 254).unwrap_or(0),
                buffer: most("buffer", live::MOST).unwrap_or(0),
                unit: false,
            },
            chosen: v["chosen"].as_bool().unwrap_or(or.chosen),
            reserve: most("reserve", live::RESERVE).unwrap_or(or.reserve),
            gain: within(&v["gain"], &GAIN).unwrap_or(or.gain),
            volume: within(&v["volume"], &VOLUME).unwrap_or(or.volume),
            midi: text(&v["midi"]).unwrap_or_default(),
            units: v["units"].as_object().unwrap_or(&Map::new()).iter().map(unit).collect(),
            first: v["first"].as_bool().unwrap_or(or.first),
            check: v["check"].as_bool().unwrap_or(or.check),
            looked: v["looked"].as_u64().unwrap_or(0),
            window: window(),
        }
    }

    pub fn file(&self) -> Vec<u8> {
        let known = |(name, k): (&String, &Known)| (name.clone(), json!({ "delay": k.delay, "sum": k.sum }));
        let slot = |n: &Nam| {
            written(&n.picks, |p| json!({ "file": p.file, "on": p.set.on, "in": p.set.input, "out": p.set.output }))
        };
        let left = |p: &Left| {
            let nam = p.nam.iter().map(slot).collect::<Vec<_>>();
            let gate = written(&p.gate, |g| json!({ "on": g.on, "db": g.db }));
            // ("follow" is for the versions before 1.9)
            json!({ "bank": p.bank, "level": p.level, "pan": p.pan, "late": p.late, "at": p.at, "chain": p.chain,
                    "nam": nam, "follow": p.follow, "per_preset": p.follow, "gate": gate })
        };
        let v = json!({
            "version": self.version,
            "versions": self.versions.iter().map(known).collect::<Map<_, _>>(),
            "pedals": self.pedals.iter().map(left).collect::<Vec<_>>(),
            "side": self.side,
            "card": self.sound.card,
            "input": self.sound.input,
            "output": self.sound.output,
            "buffer": self.sound.buffer,
            "chosen": self.chosen,
            "reserve": self.reserve,
            "gain": self.gain,
            "volume": self.volume,
            "midi": self.midi,
            "units": self.units.iter().map(|(card, u)| (card.clone(), u.json())).collect::<Map<_, _>>(),
            "first": self.first,
            "check": self.check,
            "looked": self.looked,
            "window": self.window.map(|([a, b, c, d], how)| [a, b, c, d, how]),
        });
        format!("{v:#}\n").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_pedal_does_in_a_bank_is_said_preset_by_preset() {
        let pick = |file: &str| Pick { file: file.into(), set: Default::default() };
        let mut picks = PerPreset { base: pick("a.nam"), ..Default::default() };
        picks.put(true, "Uno", [3, 0], pick("b.nam"));
        picks.put(true, "Uno", [3, 2], pick("c.nam"));
        let mut left = Left { bank: "Uno".into(), follow: true, nam: vec![Nam { picks }], ..Default::default() };
        let of = left.of("Uno");
        let at = |preset, scene| of.nam[0].picks.get(true, "Uno", [preset, scene]).file;
        assert_eq!([at(0, 0), at(3, 1), at(3, 2), at(4, 2)], ["a.nam", "b.nam", "c.nam", "a.nam"]);
        assert_eq!((of.nam[0].picks.banks["Uno"].len(), of.follow), (34, true));
        // (what it does with no preset goes too, whatever the pedal that takes it does then)
        let mut there = of.nam[0].picks.clone();
        there.base = pick("z.nam");
        assert_eq!(there.get(true, "Uno", [-1, 0]).file, "a.nam");
        there.put(true, "Uno", [-1, -1], pick("d.nam"));
        assert_eq!([there.get(true, "Uno", [-1, 0]).file, there.base.file], ["d.nam", "z.nam"]);
        // it is read as it is written
        let file = Settings { pedals: vec![of.clone()], ..Default::default() }.file();
        assert_eq!(Settings::read(&file).pedals, [of]);
        // (one that doesn't follow them does in all of them what its base says)
        left.follow = false;
        assert_eq!(left.of("Uno").nam[0].picks.get(true, "Uno", [3, 2]).file, "a.nam");
    }

    fn pick(file: &str, on: bool, input: i32, output: i32) -> Pick {
        Pick { file: file.into(), set: nam::Set { on, input, output } }
    }

    #[test]
    fn they_come_back_as_they_were_written() {
        let s = Settings {
            version: "alpha15".into(),
            versions: [("alpha15".into(), Known { delay: 192, sum: "ab".into() })].into(),
            pedals: vec![
                Left { bank: "Ñandú «1»".into(), level: -40, pan: 100, late: 64, at: [12, 3], ..Default::default() },
                Left {
                    bank: "b\\\"".into(),
                    level: 12,
                    pan: -100,
                    late: 0,
                    at: [-1, 0],
                    chain: true,
                    nam: vec![Nam {
                        picks: PerPreset {
                            base: pick("Plexi «lead».nam", false, -20, 20),
                            banks: [("Ñandú «1»".into(), [([31, 3], pick("Otra.nam", true, 1, 2))].into())].into(),
                        },
                    }],
                    follow: true,
                    gate: PerPreset {
                        base: nam::Gate { on: true, db: -90 },
                        banks: [("b".into(), [([0, 0], nam::Gate::default()), ([0, 1], nam::Gate { on: true, db: -20 })].into())]
                            .into(),
                    },
                },
            ],
            side: true,
            sound: Choice { card: "M-Audio AIR 192|4".into(), input: 1, output: 2, buffer: 128, unit: false },
            chosen: true,
            reserve: 320,
            gain: -20,
            volume: -60,
            midi: "FootCtrl".into(),
            units: [(
                "GT1000".into(),
                Unit {
                    on: true,
                    input: 2,
                    midi: "GT-1000 «DAW»".into(),
                    channel: 16,
                    take_program: Some(127),
                    leave_program: Some(0),
                    cc: Some(80),
                    take_value: Some(127),
                    leave_value: None,
                },
            )]
            .into(),
            first: false,
            check: false,
            looked: 1_766_850_000,
            window: Some(([-1200, 40, 80, 900], 2)),
        };
        assert_eq!(Settings::read(&s.file()), s);
        assert_eq!(Settings::read(&Settings::default().file()), Settings::default());
    }

    #[test]
    fn what_makes_no_sense_changes_nothing() {
        for file in [&b""[..], b"hola", b"[1,2]", b"{", b"null"] {
            assert_eq!(Settings::read(file), Settings::default());
        }
        let odd = r#"{"version":3,"versions":[],"pedals":[{"level":0},7,{"bank":"a","level":99,"late":-1,
            "nam":[7,{"file":"../x.nam"},{"file":"a.wav"},{"file":"b.nam","in":99,"presets":{"a":[7,{"s":0},
            {"p":-2,"s":0},{"p":1000,"s":0}],"z":3}}],"follow":1,"gate":{"on":"sí","db":-19,"presets":[1]}}],"side":"sí",
            "card":null,"input":-3,"output":9999,"buffer":99999,"reserve":-1,"gain":21,"volume":"alto",
            "midi":[],"first":0,"check":2,"looked":-4,"window":[1,2,3,4],
            "units":{"GT":{"on":1,"input":999,"midi":7,"channel":17,"take_program":128,"cc":-1,"bank":3},"x":3}}"#;
        let banks = ["a", "z"].map(|b| (b.into(), BTreeMap::new())).into();
        let b = Nam { picks: PerPreset { base: pick("b.nam", true, 0, 0), banks } };
        // (banks with nothing in them count as something of its own: nothing is followed by itself)
        let a = Left { bank: "a".into(), nam: vec![b], ..Default::default() };
        let units = ["GT", "x"].map(|card| (card.to_string(), Unit::default())).into();
        let but = Settings { pedals: vec![a], units, ..Default::default() };
        assert_eq!(Settings::read(odd.as_bytes()), but);
        for no in ["[5,0,1,9,1]", "[0,0,9,9,0]", "[0,0,9,9,3]", "[0,0,9,9]", "[]", "3"] {
            assert_eq!(Settings::read(format!("{{\"window\":{no}}}").as_bytes()).window, None, "{no}");
        }
    }

    #[test]
    fn those_of_1_6_sound_as_they_did_and_are_of_the_preset_from_now_on() {
        let old = r#"{"version":"alpha15","pedals":[{"bank":"Principal","level":-3,"pan":0,"late":0,"at":[4,1],
            "chain":false,"nam":[{"file":"Plexi.nam","on":false,"in":2,"out":-3}]}],"first":false}"#;
        let [pedal] = &Settings::read(old.as_bytes()).pedals[..] else { panic!() };
        let picks = PerPreset { base: pick("Plexi.nam", false, 2, -3), ..Default::default() };
        assert_eq!(pedal.nam, [Nam { picks }]);
        assert_eq!((pedal.at, pedal.follow, &pedal.gate), ([4, 1], true, &PerPreset::default()));
        // unticked in 1.8 with presets of their own, or unticked in this one: they stay the same in all
        let said = |pedal: &str| Settings::read(format!(r#"{{"pedals":[{{"bank":"a",{pedal}}}]}}"#).as_bytes()).pedals[0].follow;
        let nam = r#""nam":[{"file":"P.nam","presets":{"a":[{"p":1,"s":0}]}}]"#;
        assert!(!said(&format!(r#"{nam},"follow":false"#)) && said(&format!(r#"{nam},"follow":true"#)));
        assert!(!said(r#""nam":[{"file":"P.nam"}],"follow":false,"per_preset":false"#));
        assert!(!said(r#""follow":false"#), "with no captures there is nothing to follow");
    }

    #[test]
    fn a_preset_and_a_scene_have_their_own_once_something_is_set_there() {
        let mut v = PerPreset { base: 1, ..Default::default() };
        v.put(true, "A", [2, -1], 10); // (no scenes: as the first)
        v.put(true, "A", [2, 1], 11);
        v.put(true, "A", [-1, -1], 2); // (no preset: the base)
        v.put(false, "A", [2, 1], 3); // (not followed: the base)
        let at = |v: &PerPreset<i32>, bank, at| v.get(true, bank, at);
        assert_eq!([[2, -1], [2, 0], [2, 1], [2, 2], [3, 0], [-1, -1]].map(|a| at(&v, "A", a)), [10, 10, 11, 10, 3, 3]);
        assert_eq!((at(&v, "B", [2, 0]), v.get(false, "A", [2, 1])), (3, 3));
        v.rename("A", "B", true);
        assert_eq!((at(&v, "A", [2, 1]), at(&v, "B", [2, 1])), (11, 11));
        v.rename("A", "C", false);
        assert_eq!(["A", "B", "C"].map(|b| at(&v, b, [2, 1])), [3, 11, 11]);
        // (one with nothing of its own takes nothing from the name it gets)
        v.rename("Z", "C", false);
        assert_eq!(at(&v, "C", [2, 1]), 11);
    }
}
