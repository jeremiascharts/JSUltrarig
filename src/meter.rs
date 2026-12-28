// The sample formats of a sound card, by number: 16, 24 and 32 bits, 24 in the low part of 32
// (124), and floats (132). From the least significant byte on, all of them.
pub fn width(k: usize) -> usize {
    match k {
        16 => 2,
        24 => 3,
        32 | 124 | 132 => 4,
        _ => 0,
    }
}
pub fn read(b: &[u8], k: usize) -> f32 {
    match k {
        16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.,
        24 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.,
        32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2147483648.,
        124 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 8388608.,
        _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
    }
}
pub fn encode(b: &mut [u8], k: usize, x: f32) {
    let v = if x.is_finite() { x.clamp(-1., 1.) } else { 0. };
    match k {
        16 => b.copy_from_slice(&((v * 32768.).round() as i16).to_le_bytes()),
        24 | 124 => {
            let q = ((v * 8388608.).round() as i32).min(8388607);
            b.copy_from_slice(&q.to_le_bytes()[..width(k)])
        }
        32 => b.copy_from_slice(&((v * 2147483648.).round() as i32).to_le_bytes()),
        _ => b.copy_from_slice(&v.to_le_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FORMATS: [usize; 5] = [16, 24, 32, 124, 132];

    #[test]
    fn every_format_to_every_other() {
        for (from, to) in FORMATS.iter().flat_map(|&f| FORMATS.map(|t| (f, t))) {
            for x in [0., -1., 0.5, -0.0625, 1. / 32768.] {
                let (mut a, mut b) = ([0; 4], [0; 4]);
                let (a, b) = (&mut a[..width(from)], &mut b[..width(to)]);
                encode(a, from, x);
                encode(b, to, read(a, from));
                assert_eq!(read(b, to), x, "{from} -> {to}");
            }
        }
    }

    #[test]
    fn signed_minima() {
        assert_eq!(read(&[0, 128], 16), -1.);
        assert_eq!(read(&[0, 0, 128], 24), -1.);
        assert_eq!(read(&[0, 0, 0, 128], 32), -1.);
        assert_eq!(read(&[0, 0, 128, 255], 124), -1.);
    }

    #[test]
    fn what_does_not_fit_is_cut_and_what_is_no_number_is_silence() {
        for k in FORMATS {
            let mut b = [0; 4];
            let b = &mut b[..width(k)];
            for (x, y) in [(3., 1.), (-3., -1.), (f32::NAN, 0.), (f32::INFINITY, 0.)] {
                encode(b, k, x);
                assert!((read(b, k) - y).abs() < 1e-4, "{k}: {x}");
            }
        }
    }
}
