// All input formats in this host are little endian. The ASIO driver owns the
// underlying page. Keep conversion allocation-free and independent of Win32.
pub fn peak(page: &[u8], format: usize) -> f32 {
    let width = match format {
        16 => 2,
        24 => 3,
        32 | 124 | 132 => 4,
        _ => return 0.,
    };
    let mut max = 0f32;
    for b in page.chunks_exact(width) {
        let sample = match format {
            16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.,
            24 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.,
            32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2147483648.,
            124 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 8388608.,
            _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        };
        if sample.is_finite() {
            max = max.max(sample.abs());
        }
    }
    max
}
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
