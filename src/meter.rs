pub fn width(k: usize) -> usize {
    match k {
        16 => 2,
        24 => 3,
        32 | 124 | 132 => 4,
        _ => 0,
    }
}
fn read(b: &[u8], k: usize) -> f32 {
    match k {
        16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.,
        24 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.,
        32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2147483648.,
        124 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 8388608.,
        _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
    }
}
fn encode(b: &mut [u8], k: usize, x: f32) {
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
#[derive(Default, Debug)]
pub struct Stats {
    pub peak: f32,
    pub clips: usize,
    pub invalid: usize,
}
// Explicit dry diagnostic. No guest or driver calls, locking or allocation.
pub fn route(
    input: &[u8],
    k: usize,
    output: Option<(&mut [u8], &mut [u8], usize)>,
    offset: usize,
    mute: bool,
) -> Stats {
    let mut stats = Stats::default();
    let w = width(k);
    let mut out = output.and_then(|(left, right, fmt)| {
        let size = width(fmt);
        if mute
            || w == 0
            || size == 0
            || input.len() % w != 0
            || left.len() != input.len() / w * size
            || left.len() != right.len()
        {
            left.fill(0);
            right.fill(0);
            return None;
        }
        Some((
            left.chunks_exact_mut(size)
                .zip(right.chunks_exact_mut(size)),
            fmt,
        ))
    });
    if w == 0 {
        return stats;
    }
    for (i, s) in input.chunks_exact(w).enumerate() {
        let x = read(s, k);
        let v = if x.is_finite() {
            x
        } else {
            stats.invalid += 1;
            0.
        };
        stats.peak = stats.peak.max(v.abs());
        stats.clips += usize::from(v.abs() >= 1.);
        if let Some((pages, fmt)) = &mut out {
            if let Some((l, r)) = pages.next() {
                let ramp = offset.saturating_add(i).min(960) as f32 / 960.;
                encode(l, *fmt, v.clamp(-1., 1.) * 0.125 * ramp);
                r.copy_from_slice(l);
            }
        }
    }
    stats
}
pub fn self_test() -> Result<String, String> {
    let formats = [16, 24, 32, 124, 132];
    for src in formats {
        for dst in formats {
            let mut a = [0; 16];
            let mut l = [0; 16];
            let mut r = [0; 16];
            let w = width(src);
            let z = width(dst);
            let vals = [0., -1., 0.5, 0.];
            for (b, x) in a.chunks_exact_mut(w).zip(vals) {
                encode(b, src, x)
            }
            let m = route(
                &a[..4 * w],
                src,
                Some((&mut l[..4 * z], &mut r[..4 * z], dst)),
                960,
                false,
            );
            if m.clips != 1
                || l != r
                || l.chunks_exact(z)
                    .zip(vals)
                    .any(|(b, v)| read(b, dst) != v * 0.125)
            {
                return Err(format!("Fallo de conversión {src} -> {dst}"));
            }
        }
    }
    Ok("ASIO sin dispositivo · 25 conversiones numéricas mono a estéreo verificadas.".into())
}
#[cfg(test)]
fn peak(page: &[u8], k: usize) -> f32 {
    route(page, k, None, 0, false).peak
}
#[test]
fn matrix() {
    self_test().unwrap();
}
#[test]
fn ramp_mute_and_bad_samples() {
    let mut l = [255; 12];
    let mut r = l;
    let a = [1f32, f32::NAN, -2.].map(f32::to_le_bytes).concat();
    let s = route(&a, 132, Some((&mut l, &mut r, 132)), 0, false);
    assert_eq!((s.invalid, s.clips), (1, 2));
    assert_eq!(l, r);
    assert_eq!(&l[..8], &[0; 8]);
    assert!(read(&l[8..], 132) < 0.);
    route(&a, 132, Some((&mut l, &mut r, 132)), 960, true);
    assert_eq!((l, r), ([0; 12], [0; 12]));
}
#[test]
fn invalid_lengths_silenced() {
    let mut l = [255; 3];
    let mut r = [255; 4];
    route(&[1; 4], 16, Some((&mut l, &mut r, 16)), 960, false);
    assert_eq!((l, r), ([0; 3], [0; 4]));
}
#[cfg(any(windows, test))]
pub fn period_ms(samples: usize) -> f64 {
    samples as f64 / 48.
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_minima() {
        assert_eq!(peak(&[0, 0, 0, 128], 16), 1.);
        assert_eq!(peak(&[0, 0, 128], 24), 1.);
        assert_eq!(peak(&[0, 0, 0, 128], 32), 1.);
        assert_eq!(peak(&[0, 0, 128, 255], 124), 1.);
    }
    #[test]
    fn float_peak() {
        assert_eq!(peak(&(-0.75f32).to_le_bytes(), 132), 0.75);
        assert_eq!(peak(&f32::NAN.to_le_bytes(), 132), 0.);
        assert_eq!(peak(&f32::INFINITY.to_le_bytes(), 132), 0.);
    }
    #[test]
    fn callback_period() {
        assert_eq!(period_ms(48), 1.);
        assert!((period_ms(128) - 2.666667).abs() < 0.000001);
    }
}
