// The sound of a project at 44.1 kHz, or at any rate that isn't the pedal's (48 kHz), there and back.
use std::f64::consts::PI;

/// How many of the samples that come make each one that goes, and as many times more as they are more:
/// flat up to 17 kHz at 44.1, and nothing of what doesn't fit.
const TAPS: usize = 64;

pub struct Rate {
    up: usize,
    down: usize,
    taps: usize,
    /// For each place between two samples, by how much each of the last `taps` is multiplied.
    table: Vec<f32>,
    /// The last samples, for the next time.
    held: Vec<f32>,
    /// Where the next one goes, from the first that comes next and in parts of 1/`up`.
    at: usize,
}

impl Rate {
    pub fn new(from: usize, to: usize) -> Self {
        let (mut a, mut b) = (from, to);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        let (up, down) = (to / a, from / a);
        let taps = 2 * Self::delay(from, to);
        // (a little under half the slower of the two)
        let cut = 0.92 * (to as f64 / from as f64).min(1.);
        let mut table = Vec::with_capacity(up * taps);
        for place in 0..up {
            let row = (0..taps).map(|k| {
                let x = k as f64 + place as f64 / up as f64;
                let t = PI * cut * (x - taps as f64 / 2.);
                let turn = |n: f64| (2. * PI * n * x / taps as f64).cos();
                // (Blackman-Harris)
                let window = 0.35875 - 0.48829 * turn(1.) + 0.14128 * turn(2.) - 0.01168 * turn(3.);
                window * if t == 0. { 1. } else { t.sin() / t }
            });
            let row: Vec<f64> = row.collect();
            let all: f64 = row.iter().sum();
            table.extend(row.iter().map(|v| (v / all) as f32));
        }
        Self { up, down, taps, table, held: vec![0.; taps - 1], at: 0 }
    }

    /// The samples of before (of `from`) that the sound comes later.
    pub fn delay(from: usize, to: usize) -> usize {
        TAPS * from.div_ceil(to) / 2
    }

    /// What comes, and what goes after what is in `out`: never less than what has come so far is worth.
    pub fn turn(&mut self, input: impl Iterator<Item = f32>, out: &mut Vec<f32>) {
        self.held.extend(input);
        let n = self.held.len() + 1 - self.taps;
        while self.at / self.up < n {
            let (i, place) = (self.at / self.up, self.at % self.up);
            let row = &self.table[place * self.taps..][..self.taps];
            out.push(self.held[i..][..self.taps].iter().rev().zip(row).map(|(v, w)| v * w).sum());
            self.at += self.down;
        }
        self.at -= n * self.up;
        self.held.drain(..n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back_it_is_the_same_later() {
        for rate in [44_100, 88_200, 96_000, 192_000, 22_050] {
            let back = Rate::delay(48_000, rate) as f64 * rate as f64 / 48_000.;
            let late = Rate::delay(rate, 48_000) as f64 + back;
            for tone in [100., 0.3 * rate.min(48_000) as f64] {
                let wave = |t: f64| if t < 0. { 0. } else { (2. * PI * tone * t / rate as f64).sin() as f32 };
                let (mut there, mut back) = (Rate::new(rate, 48_000), Rate::new(48_000, rate));
                let (mut now, mut all, mut most) = (0, Vec::new(), 0);
                for n in [1, 64, 511, 100, 4096, 7, 4096] {
                    let mut middle = Vec::new();
                    there.turn((now..now + n).map(|t| wave(t as f64)), &mut middle);
                    back.turn(middle.into_iter(), &mut all);
                    now += n;
                    assert!(all.len() >= now, "{rate}: faltan");
                    most = most.max(all.len() - now);
                }
                assert!(most <= 1 + rate.div_ceil(48_000), "{rate}: sobran {most}");
                let far = (4000..now).map(|t| (all[t] - wave(t as f64 - late)).abs()).fold(0., f32::max);
                assert!(far < 2e-3, "{rate}, {tone}: {far}");
            }
        }
    }
}
