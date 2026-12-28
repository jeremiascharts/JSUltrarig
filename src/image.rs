// The application partition as the flash chip holds it, and as the CPU sees it.
//
// The chip stores the partition scrambled, in blocks of 32 bytes, and its flash controller
// undoes that on the way to the CPU. A .bin made to be written to a pedal is the stored form:
// run as it is, its fourth "instruction" is noise. This does in memory what the controller does,
// and checks the result against the CRCs of the image's own directory. The file is never changed,
// nor is the decoded form written out.

/// A 32-byte directory head: CRC of the head, CRC of the data, offset, size, flags, name.
const HEAD: usize = 32;
const BLOCK: usize = 32;

fn keystream(block: &mut [u8], mut key: u16) {
    for b in block {
        *b ^= key as u8;
        key = (key << 1) ^ if key & 0x8000 != 0 { 0x1021 } else { 0 };
    }
}

/// Scrambled and back: the operation is its own inverse. The partition starts at the origin of
/// the key's address count.
pub fn unscramble(stored: &[u8], key: u16) -> Vec<u8> {
    let mut plain = stored.to_vec();
    for (i, block) in plain.chunks_mut(BLOCK).enumerate() {
        keystream(block, key ^ ((i * BLOCK) >> 2) as u16);
    }
    plain
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, &b| {
        (0..8).fold(crc ^ (b as u16) << 8, |c, _| {
            (c << 1) ^ if c & 0x8000 != 0 { 0x1021 } else { 0 }
        })
    })
}

/// Offset of the code in a plain partition, with every file of the directory that lies in the
/// partition checked. None: not a plain partition (the key is another board's, or it is damaged).
pub fn code_offset(plain: &[u8]) -> Option<usize> {
    let mut code = None;
    for i in 0..8 {
        let head = plain.get(i * HEAD..(i + 1) * HEAD)?;
        let half = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
        let word = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|k| head[at + k])) as usize;
        if half(0) != crc16(&head[2..]) {
            return None;
        }
        let name = head[16..].split(|b| *b == 0).next()?;
        let (offset, size) = (word(4), word(8));
        if name.ends_with(b".bin") {
            if half(2) != crc16(plain.get(offset..offset.checked_add(size)?)?) {
                return None;
            }
            if name == b"app.bin" {
                code = Some(offset);
            }
        }
        if half(14) != 0 {
            break; // the last of the directory
        }
    }
    code
}

/// A stored partition as the CPU sees it, the key it was stored with, and where its code starts.
/// Nobody has to say the key: only the right one gives a directory whose CRCs are all good, and
/// nearly every other falls at the first head, so few are tried whole.
pub fn decode(stored: &[u8]) -> Option<(Vec<u8>, u16, usize)> {
    let first: [u8; HEAD] = stored.get(..HEAD)?.try_into().ok()?;
    (0..=u16::MAX).find_map(|key| {
        let mut head = first;
        keystream(&mut head, key);
        if u16::from_le_bytes([head[0], head[1]]) != crc16(&head[2..]) {
            return None;
        }
        let plain = unscramble(stored, key);
        let code = code_offset(&plain)?;
        Some((plain, key, code))
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A partition of our own with the real layout: two directory entries and `code`.
    pub fn synthetic(code: &[u8]) -> Vec<u8> {
        let at = 2 * HEAD;
        let mut out = vec![0xff; at];
        for (i, (name, offset, size, data)) in [
            (&b"app_area_head"[..], at, code.len(), 0),
            (&b"app.bin"[..], at, code.len(), crc16(code)),
        ]
        .into_iter()
        .enumerate()
        {
            let h = &mut out[i * HEAD..(i + 1) * HEAD];
            h[2..4].copy_from_slice(&data.to_le_bytes());
            h[4..8].copy_from_slice(&(offset as u32).to_le_bytes());
            h[8..12].copy_from_slice(&(size as u32).to_le_bytes());
            h[14..16].copy_from_slice(&(i as u16).to_le_bytes());
            h[16..16 + name.len()].copy_from_slice(name);
            h[16 + name.len()] = 0;
            let crc = crc16(&h[2..]);
            h[..2].copy_from_slice(&crc.to_le_bytes());
        }
        out.extend_from_slice(code);
        out
    }

    #[test]
    fn crc_is_xmodem() {
        assert_eq!(crc16(b"123456789"), 0x31c3);
    }

    #[test]
    fn stored_form_is_not_code_and_the_plain_one_is() {
        let plain = synthetic(&[0x5a; 100]);
        let stored = unscramble(&plain, 0x1234);
        assert_ne!(stored, plain);
        assert_eq!(unscramble(&stored, 0x1234), plain);
        assert_eq!(code_offset(&plain), Some(64));
        assert_eq!(code_offset(&stored), None);
        assert_eq!(code_offset(&unscramble(&stored, 0x1235)), None);
    }

    #[test]
    fn damage_is_noticed() {
        let mut plain = synthetic(&[0x5a; 100]);
        *plain.last_mut().unwrap() ^= 1;
        assert_eq!(code_offset(&plain), None);
        assert_eq!(code_offset(&plain[..40]), None);
        assert_eq!(code_offset(&[]), None);
    }
}
