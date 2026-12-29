// JS UltraRig's own NAM slots: before it reaches a pedal, the guitar goes through captures of Neural
// Amp Modeler (.nam), one after another. They are the app's, not UltraRig's, and as many as the
// processor can play in time. The engine that plays a capture is `nam-rs`. Nothing here allocates or
// waits as it plays.
use crate::live::BLOCK;
use nam_rs::{Model, NamModel};

const FULL: f32 = 8_388_608.;
/// How loud the official NAM plugin makes a capture that says how loud it is.
const LOUD: f32 = -18.;
/// What is left of a sample one later, of what stands still (the official plugin takes it out of a
/// capture's output, below 5 Hz).
const DC: f32 = 1. - std::f32::consts::TAU * 5. / 48_000.;
/// The gate hears the level of what goes in, that falls by this from one sample to the next (10 ms). It stays
/// open this many samples once the level has fallen, and takes these to open and to close.
const FALLS: f32 = 0.998;
const HOLD: u32 = 2400;
const OPENS: f32 = 48.;
const CLOSES: f32 = 4800.;

/// The noise gate of the captures: whether it works, and under which level the guitar counts as not played, in
/// dB of full scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gate {
    pub on: bool,
    pub db: i32,
}

impl Default for Gate {
    fn default() -> Self {
        Self { on: false, db: -60 }
    }
}

/// What a slot does: whether it plays, and how loud what goes into it and what comes out, in dB.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Set {
    pub on: bool,
    pub input: i32,
    pub output: i32,
}

/// A capture in its place, ready to play.
pub struct Slot {
    id: usize,
    model: Model,
    /// What makes it as loud as the others.
    level: f32,
    /// What goes in and what comes out are multiplied by these, and how much of it is heard: from
    /// the next block on, and in the last one.
    to: [f32; 3],
    was: [f32; 3],
    /// The last sample of the capture, and the last of what was left of it.
    dc: [f32; 2],
}

impl Slot {
    /// Reads a .nam file. (It takes its time and its memory: never where the sound is.)
    pub fn load(id: usize, file: &[u8], set: Set) -> Result<Self, String> {
        let wrong = |e| format!("No es una captura NAM que aquí se pueda tocar ({e}).");
        let model = NamModel::from_slice(file).and_then(|file| Model::from_nam(&file)).map_err(wrong)?;
        let rate = model.expected_sample_rate();
        // (-1: it doesn't say)
        if rate > 0. && rate != 48_000. {
            // shortcut: no resampling, add it when somebody has one of another rate
            return Err(format!("Esa captura es de {rate} Hz y aquí hacen falta de 48 000."));
        }
        let level = model.loudness().map_or(1., |is| 10f32.powf((LOUD - is) / 20.));
        let mut slot = Self { id, model, level, to: [0.; 3], was: [0.; 3], dc: [0.; 2] };
        slot.set(set);
        slot.was = slot.to;
        Ok(slot)
    }

    pub fn set(&mut self, Set { on, input, output }: Set) {
        let gain = |db: i32| 10f32.powf(db as f32 / 20.);
        self.to = [gain(input), gain(output) * self.level, if on { 1. } else { 0. }];
    }

    fn silent(&self) -> bool {
        self.to[2] == 0. && self.was[2] == 0.
    }

    /// From one setting to another within the block, so that nothing clicks.
    fn run(&mut self, sound: &mut [f32; BLOCK]) {
        if self.silent() {
            // (off, it costs nothing)
            self.was = self.to;
            return;
        }
        let (was, to) = (self.was, self.to);
        if was[2] == 0. {
            // (nothing of what it heard before it was switched off)
            self.model.reset();
            self.dc = [0.; 2];
        }
        let at = |i: usize, of: usize| was[of] + (to[of] - was[of]) * (i + 1) as f32 / BLOCK as f32;
        let mut through = [0.; BLOCK];
        for (i, v) in through.iter_mut().enumerate() {
            *v = sound[i] * at(i, 0);
        }
        self.model.process_buffer(&mut through);
        for v in &mut through {
            let left = *v - self.dc[0] + DC * self.dc[1];
            self.dc = [*v, left];
            *v = left;
        }
        for (i, v) in sound.iter_mut().enumerate() {
            *v += (through[i] * at(i, 1) - *v) * at(i, 2);
        }
        self.was = to;
    }
}

/// The gate as it plays.
#[derive(Default)]
struct Gating {
    set: Gate,
    /// The level of what goes in, the samples it stays open, and how shut it is (0: open).
    level: f32,
    held: u32,
    shut: f32,
}

impl Gating {
    /// How much of what the captures give is to be heard, sample by sample, for what goes into them. None: all
    /// of it, to the last bit.
    fn hear(&mut self, sound: &[f32; BLOCK]) -> Option<[f32; BLOCK]> {
        if !self.set.on && self.shut == 0. {
            return None;
        }
        // (it opens above the level, and only what is 6 dB under it counts down: no chattering between)
        let level = 10f32.powf(self.set.db as f32 / 20.);
        Some(sound.map(|v| {
            self.level = v.abs().max(self.level * FALLS);
            if self.level < 1e-9 {
                self.level = 0.; // (no numbers too small for the processor to be quick with)
            }
            if self.level >= level {
                self.held = HOLD;
            } else if self.level < level / 2. {
                self.held = self.held.saturating_sub(1);
            }
            let step = if !self.set.on || self.held > 0 { -1. / OPENS } else { 1. / CLOSES };
            self.shut = (self.shut + step).clamp(0., 1.);
            1. - self.shut
        }))
    }
}

/// The slots at a pedal's input, in order, and their gate.
#[derive(Default)]
pub struct Chain(pub Vec<Slot>, Gating);

impl Chain {
    pub fn set(&mut self, id: usize, set: Set) {
        self.0.iter_mut().filter(|s| s.id == id).for_each(|s| s.set(set));
    }

    pub fn gate(&mut self, set: Gate) {
        self.1.set = set;
    }

    /// None of them plays any more.
    pub fn off(&mut self) {
        for s in &mut self.0 {
            (s.to[2], s.was[2]) = (0., 0.);
        }
    }

    /// `BLOCK` frames of 24 bits, both sides the same (the pedals hear only one).
    pub fn run(&mut self, block: &mut [i32]) {
        if self.0.iter().all(Slot::silent) {
            // (the gate is theirs: open for when one of them plays again)
            (self.1.level, self.1.held, self.1.shut) = (0., 0, 0.);
            return; // (to the last bit as it came)
        }
        let mut sound = [0.; BLOCK];
        for (v, f) in sound.iter_mut().zip(block.chunks_exact(2)) {
            *v = f[0] as f32 / FULL;
        }
        let heard = self.1.hear(&sound);
        self.0.iter_mut().for_each(|s| s.run(&mut sound));
        if let Some(heard) = heard {
            sound.iter_mut().zip(heard).for_each(|(v, by)| *v *= by);
        }
        for (f, v) in block.chunks_exact_mut(2).zip(sound) {
            // (not a number: silence)
            f.fill((v * FULL).clamp(-FULL, FULL - 1.) as i32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A capture that gives back what it is given.
    fn same(rate: u32, loudness: f32) -> String {
        format!(
            r#"{{"version":"0.5.4","architecture":"Linear","sample_rate":{rate},"metadata":{{"loudness":{loudness}}},
            "config":{{"receptive_field":1,"bias":false}},"weights":[1.0]}}"#
        )
    }

    #[test]
    fn a_slot_does_what_it_is_set_to() {
        let set = |on, input, output| Set { on, input, output };
        let slot = |id, loudness, s| Slot::load(id, same(48_000, loudness).as_bytes(), s).unwrap();
        // the highest note there is, left and right apart
        let given: Vec<i32> = (0..2 * BLOCK).map(|i| if i % 4 < 2 { 800_000 } else { -800_000 } / (1 + (i as i32 & 1))).collect();
        // (twice: the settings get where they are going within the first)
        let run = |chain: &mut Chain| {
            let mut block = given.clone();
            chain.run(&mut block);
            block.clone_from(&given);
            chain.run(&mut block);
            block
        };
        // none, or one that is off: not a bit is touched
        assert_eq!(run(&mut Chain::default()), given);
        let mut chain = Chain(vec![slot(1, -18., set(false, 6, 6))], Gating::default());
        assert_eq!(run(&mut chain), given);
        // on, what it is made of: and both sides get the left one
        let near = |out: &[i32], by: f32| {
            out.chunks_exact(2).zip(given.chunks_exact(2)).all(|(o, g)| o[0] == o[1] && (o[0] as f32 - g[0] as f32 * by).abs() < 2_000. * by)
        };
        for (s, by) in [(set(true, 0, 0), 1.), (set(true, 6, -6), 1.), (set(true, 0, -20), 0.1)] {
            chain.set(1, s);
            assert!(near(&run(&mut chain), by), "{s:?}");
        }
        // as loud as it says the official plugin would make it, one after another
        let mut chain = Chain(vec![slot(1, -12., set(true, 0, 0)), slot(2, -12., set(true, 0, 0))], Gating::default());
        assert!(near(&run(&mut chain), 0.251));
        // what can't be played says so
        assert!(Slot::load(1, same(44_100, -18.).as_bytes(), set(true, 0, 0)).is_err_and(|e| e.contains("44100")));
        assert!(Slot::load(1, b"{}", set(true, 0, 0)).is_err());
    }

    #[test]
    fn the_gate_shuts_the_captures_while_nothing_is_played() {
        let chain = |on| {
            let slot = Slot::load(1, same(48_000, -18.).as_bytes(), Set { on, input: 0, output: 0 }).unwrap();
            Chain(vec![slot], Gating::default())
        };
        // 50 blocks played (-18 dBFS), 250 of hum (-72 dBFS), and played again
        let given: Vec<i32> = (0..400 * BLOCK)
            .flat_map(|n| {
                let by = if (50 * BLOCK..300 * BLOCK).contains(&n) { 2_000. } else { 1e6 };
                [((n as f32 * 0.1).sin() * by) as i32; 2]
            })
            .collect();
        let play = |chain: &mut Chain| {
            let mut all = given.clone();
            all.chunks_exact_mut(2 * BLOCK).for_each(|block| chain.run(block));
            all
        };
        let free = play(&mut chain(true));
        let mut gated = chain(true);
        gated.gate(Gate { on: false, db: -60 });
        assert!(play(&mut gated) == free, "apagada, ni un bit");
        let mut gated = chain(true);
        gated.gate(Gate { on: true, db: -60 });
        let shut = play(&mut gated);
        let block = |k: usize| 2 * BLOCK * k..2 * BLOCK * (k + 1);
        // open while it is played, shut a while after (for its hold and its 100 ms), and open again within 2 ms
        assert!(shut[block(49)] == free[block(49)] && shut[block(80)] == free[block(80)]);
        assert!(shut[2 * BLOCK * 260..2 * BLOCK * 300].iter().all(|v| *v == 0));
        assert!(shut[block(302)] == free[block(302)], "se abre");
        // with no step that isn't in what is given
        let step = |all: &[i32]| all.windows(3).step_by(2).map(|w| (w[2] - w[0]).abs()).max().unwrap();
        assert!(step(&shut) < step(&given) * 5 / 4, "{} {}", step(&shut), step(&given));
        // none of them playing: the gate isn't there, shut as it may be
        let mut off = chain(false);
        off.gate(Gate { on: true, db: -20 });
        assert!(play(&mut off) == given);
    }
}
