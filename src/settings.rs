// What the app remembers from one time to the next: `datos/ajustes.json`.
use crate::{live, port::At, rack, sound::Choice};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// A pedal as it was left.
#[derive(Debug, Clone, PartialEq)]
pub struct Left {
    pub bank: String,
    /// In dB, and from -100 (left) to 100.
    pub level: i32,
    pub pan: i32,
    /// Frames that it sounds later than the others, side by side.
    pub late: i32,
    /// Where it was. By itself, a pedal begins with its first preset.
    pub at: At,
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
    /// What a real pedal has to be told to be as it was before it was made an interface.
    pub back: Vec<String>,
    /// Nobody has seen these settings yet.
    pub first: bool,
    /// New versions are looked for, and when they were for the last time (seconds since 1970).
    pub check: bool,
    pub looked: u64,
    pub window: Option<Place>,
}

pub const GAIN: std::ops::RangeInclusive<i32> = -20..=20;
pub const VOLUME: std::ops::RangeInclusive<i32> = -60..=0;
/// From its lowest down, silence.
pub const LEVEL: std::ops::RangeInclusive<i32> = -40..=12;
pub const PAN: std::ops::RangeInclusive<i32> = -100..=100;
pub const LATE: std::ops::RangeInclusive<i32> = 0..=rack::LATEST as i32;
const AT: std::ops::RangeInclusive<i32> = -1..=999;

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
            back: Vec::new(),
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

impl Settings {
    /// What isn't there, or makes no sense, is as at the start.
    pub fn read(file: &[u8]) -> Self {
        let v: Value = serde_json::from_slice(file).unwrap_or_default();
        let or = Self::default();
        let most = |name: &str, most: usize| v[name].as_u64().map(|n| n as usize).filter(|n| *n <= most);
        let left = |p: &Value| {
            Some(Left {
                bank: text(&p["bank"])?,
                level: within(&p["level"], &LEVEL).unwrap_or(0),
                pan: within(&p["pan"], &PAN).unwrap_or(0),
                late: within(&p["late"], &LATE).unwrap_or(0),
                at: [0, 1].map(|i| within(&p["at"][i], &AT).unwrap_or(0)),
            })
        };
        let known = |(name, k): (&String, &Value)| {
            let delay = k["delay"].as_u64().filter(|n| *n < 48_000).unwrap_or(0) as usize;
            (name.clone(), Known { delay, sum: text(&k["sum"]).unwrap_or_default() })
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
            },
            chosen: v["chosen"].as_bool().unwrap_or(or.chosen),
            reserve: most("reserve", live::RESERVE).unwrap_or(or.reserve),
            gain: within(&v["gain"], &GAIN).unwrap_or(or.gain),
            volume: within(&v["volume"], &VOLUME).unwrap_or(or.volume),
            midi: text(&v["midi"]).unwrap_or_default(),
            back: v["back"].as_array().into_iter().flatten().filter_map(text).collect(),
            first: v["first"].as_bool().unwrap_or(or.first),
            check: v["check"].as_bool().unwrap_or(or.check),
            looked: v["looked"].as_u64().unwrap_or(0),
            window: window(),
        }
    }

    pub fn file(&self) -> Vec<u8> {
        let known = |(name, k): (&String, &Known)| (name.clone(), json!({ "delay": k.delay, "sum": k.sum }));
        let left = |p: &Left| json!({ "bank": p.bank, "level": p.level, "pan": p.pan, "late": p.late, "at": p.at });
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
            "back": self.back,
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
    fn they_come_back_as_they_were_written() {
        let s = Settings {
            version: "alpha15".into(),
            versions: [("alpha15".into(), Known { delay: 192, sum: "ab".into() })].into(),
            pedals: vec![
                Left { bank: "Ñandú «1»".into(), level: -40, pan: 100, late: 64, at: [12, 3] },
                Left { bank: "b\\\"".into(), level: 12, pan: -100, late: 0, at: [-1, 0] },
            ],
            side: true,
            sound: Choice { card: "M-Audio AIR 192|4".into(), input: 1, output: 2, buffer: 128 },
            chosen: true,
            reserve: 320,
            gain: -20,
            volume: -60,
            midi: "FootCtrl".into(),
            back: vec!["FSA 0 0 1 0 255".into(), "USBA dry 0".into()],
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
        let odd = r#"{"version":3,"versions":[],"pedals":[{"level":0},7,{"bank":"a","level":99,"late":-1}],"side":"sí",
            "card":null,"input":-3,"output":9999,"buffer":99999,"reserve":-1,"gain":21,"volume":"alto",
            "midi":[],"back":[3],"first":0,"check":2,"looked":-4,"window":[1,2,3,4]}"#;
        let but = Settings { pedals: vec![Left { bank: "a".into(), level: 0, pan: 0, late: 0, at: [0; 2] }], ..Default::default() };
        assert_eq!(Settings::read(odd.as_bytes()), but);
        for no in ["[5,0,1,9,1]", "[0,0,9,9,0]", "[0,0,9,9,3]", "[0,0,9,9]", "[]", "3"] {
            assert_eq!(Settings::read(format!("{{\"window\":{no}}}").as_bytes()).window, None, "{no}");
        }
    }
}
