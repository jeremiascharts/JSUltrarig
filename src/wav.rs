// PCM WAV files at the pedal's rate, in and out. Samples are interleaved stereo, 24 bits in an i32.
pub const RATE: u32 = 48_000;

/// 16, 24 or 32-bit PCM or 32-bit float, mono (to both sides) or stereo, at 48 kHz.
pub fn decode(file: &[u8]) -> Result<Vec<i32>, String> {
    if file.get(..4) != Some(b"RIFF") || file.get(8..12) != Some(b"WAVE") {
        return Err("El archivo no es un WAV.".into());
    }
    let (mut at, mut format) = (12, None);
    while let Some(head) = file.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let body = at + 8;
        // (a recorder that was cut off leaves the data's size too large: what there is, then)
        let chunk = &file[body..body.saturating_add(size).min(file.len())];
        match &head[..4] {
            b"fmt " if chunk.len() >= 16 => {
                let half = |i: usize| u16::from_le_bytes([chunk[i], chunk[i + 1]]);
                let rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                // WAVE_FORMAT_EXTENSIBLE: the format is the start of its GUID
                let tag = match half(0) {
                    0xfffe if chunk.len() >= 26 => half(24),
                    t => t,
                };
                if rate != RATE {
                    return Err(format!("El WAV está a {rate} Hz. Conviértelo a {RATE} Hz."));
                }
                format = Some((tag, half(2) as usize, half(14)));
            }
            b"data" => {
                let (tag, channels, bits) = format.ok_or("El WAV no declara su formato.")?;
                if !(1..=2).contains(&channels) {
                    return Err("Sólo se admiten WAV mono o estéreo.".into());
                }
                let one: fn(&[u8]) -> i32 = match (tag, bits) {
                    (1, 16) => |b| (i16::from_le_bytes([b[0], b[1]]) as i32) << 8,
                    (1, 24) => |b| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8,
                    (1, 32) => |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 8,
                    (3, 32) => |b| {
                        let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 * 8_388_608.;
                        v.round().clamp(-8_388_608., 8_388_607.) as i32 // (NaN: 0)
                    },
                    _ => return Err("Usa PCM de 16, 24 o 32 bits, o coma flotante de 32.".into()),
                };
                let width = bits as usize / 8;
                return Ok(chunk
                    .chunks_exact(width * channels)
                    .flat_map(|f| [one(&f[..width]), one(&f[width * (channels - 1)..])])
                    .collect());
            }
            _ => {}
        }
        at = body.saturating_add(size).saturating_add(size & 1);
    }
    Err("El WAV no contiene audio.".into())
}

/// Stereo, 24 bits.
pub fn encode(samples: &[i32]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 3;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend(b"RIFF");
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 2, 0]);
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 6).to_le_bytes());
    out.extend([6, 0, 24, 0]);
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    for s in samples {
        out.extend(&s.to_le_bytes()[..3]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(tag: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut f = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0".to_vec();
        f.extend(tag.to_le_bytes());
        f.extend(channels.to_le_bytes());
        f.extend(rate.to_le_bytes());
        f.extend([0; 6]);
        f.extend(bits.to_le_bytes());
        f.extend(b"data");
        f.extend((data.len() as u32).to_le_bytes());
        f.extend(data);
        f
    }

    #[test]
    fn what_is_written_reads_back() {
        let s = [0, 1, -1, 8_388_607, -8_388_608, 1234];
        assert_eq!(decode(&encode(&s)).unwrap(), s);
    }

    #[test]
    fn formats_and_channels() {
        assert_eq!(
            decode(&wav(1, 1, RATE, 16, &[0, 0x80, 1, 0])).unwrap(),
            [-8_388_608, -8_388_608, 256, 256]
        );
        assert_eq!(
            decode(&wav(1, 2, RATE, 32, &[0, 1, 0, 0, 0, 0, 0, 0x80])).unwrap(),
            [1, -8_388_608]
        );
        let f: Vec<u8> = [0.5f32, 2.0, f32::NAN, -1.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(
            decode(&wav(3, 2, RATE, 32, &f)).unwrap(),
            [4_194_304, 8_388_607, 0, -8_388_608]
        );
    }

    #[test]
    fn refuses_what_it_cannot_play_right() {
        assert!(decode(&wav(1, 1, 44_100, 16, &[0, 0]))
            .unwrap_err()
            .contains("44100"));
        assert!(decode(&wav(1, 6, RATE, 16, &[0; 12])).is_err());
        assert!(decode(&wav(1, 1, RATE, 8, &[0])).is_err());
        assert!(decode(b"RIFF").is_err());
        assert!(decode(&wav(1, 1, RATE, 16, &[])[..50]).is_err());
    }
}
