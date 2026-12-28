// A pedal's memory taken from one version of UltraRig to another whose program ends somewhere else.
//
// The memory is the flash from the end of the program (`vm_base`) to 0xFF000. All that the player
// saves (presets, captures, cabinets, settings, footswitches, paired phones) is from 0xBF000 on,
// at the same addresses in every version so far, so it stays where it is. What moves is the chip
// maker's own store of settings ("VM"), which always comes right after the program.
use std::collections::BTreeMap;

const TOP: usize = 0xff000;
/// From here on nothing moves. (Before the player's part there are two sectors of the SDK.)
const FIXED: usize = 0xbd000;
/// A store is two banks, and the smallest there is has them of this size.
const BANK: usize = 0x2000;
/// What goes in one at most. The SDK tidies up a bank that is more than 60 % full, and UltraRig
/// doesn't let it write there.
const ROOM: usize = BANK * 60 / 100;
/// A bank in use begins with this.
const MARK: [u8; 4] = [0x55, 0xaa, 0xaa, 0x55];
/// The radio's calibration, which goes first if there isn't room for all. (UltraRig's Bluetooth also
/// reads 62 to 71 at each start, but UltraRig can write none of them.)
const RADIO: std::ops::RangeInclusive<usize> = 106..=108;

/// Can a version whose program ends at `vm` be one of those? One that grows over the fixed part
/// has moved it, and where to can't be known.
pub fn knows(vm: usize) -> bool {
    vm + 2 * BANK <= FIXED
}

/// `old`: a memory of a version whose program ends at `old_vm`. The same for one whose program ends
/// at `new_vm`. (`knows` both.)
pub fn migrate(old: &[u8], old_vm: usize, new_vm: usize) -> Vec<u8> {
    if new_vm == old_vm {
        return old.into();
    }
    let mut new = vec![0xff; TOP - new_vm];
    new[FIXED - new_vm..].copy_from_slice(&old[FIXED - old_vm..]);
    let (radio, rest): (Vec<_>, Vec<_>) =
        entries(&old[..FIXED - old_vm]).into_iter().partition(|(id, _)| RADIO.contains(id));
    let mut at = MARK.len();
    for (_, entry) in radio.into_iter().chain(rest) {
        if at + entry.len() <= ROOM {
            new[at..at + entry.len()].copy_from_slice(entry);
            at += entry.len();
        }
    }
    // (with nothing in it, it stays blank, as the emulated pedal has it from new)
    if at > MARK.len() {
        new[..MARK.len()].copy_from_slice(&MARK);
    }
    new
}

/// What a store holds: the last entry of each number, whole. One bank is in use, and in it there is
/// an entry after another (the low byte of the CRC-16 of the data, 12 bits of number, 12 of length,
/// the data) up to something that isn't one.
fn entries(area: &[u8]) -> BTreeMap<usize, &[u8]> {
    let mut last = BTreeMap::new();
    // (the second bank is 8, 16 or 32 KB further on)
    let bank = [0, BANK, 2 * BANK, 4 * BANK].iter().find_map(|at| area.get(*at..)?.strip_prefix(&MARK));
    let mut rest = bank.unwrap_or_default();
    while let [sum, id, mix, len, ..] = *rest {
        let id = id as usize | (mix as usize & 15) << 8;
        let len = mix as usize >> 4 | (len as usize) << 4;
        let entry = rest.split_at_checked(4 + len).filter(|(e, _)| crc(&e[4..]) as u8 == sum);
        let Some((entry, more)) = entry else { break };
        // (the SDK's index has 256 places, and it doesn't check: a higher number would break it)
        if len > 0 && id < 256 {
            last.insert(id, entry);
        }
        rest = more;
    }
    last
}

/// CRC-16/XMODEM.
fn crc(data: &[u8]) -> u16 {
    data.iter().fold(0, |c, b| {
        (0..8).fold(c ^ (*b as u16) << 8, |c, _| c << 1 ^ if c >> 15 == 1 { 0x1021 } else { 0 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: usize = 0xa4000;
    const NEW: usize = 0xb0000;

    fn entry(id: usize, data: &[u8]) -> Vec<u8> {
        let head = [crc(data) as u8, id as u8, (data.len() << 4 | id >> 8) as u8, (data.len() >> 4) as u8];
        [&head, data].concat()
    }
    /// A memory with something different in each place that has to stay, and `store` at `at` in the
    /// part that hasn't.
    fn memory(vm: usize, at: usize, store: &[Vec<u8>]) -> Vec<u8> {
        let mut m = vec![0xff; TOP - vm];
        for (i, b) in m[FIXED - vm..].iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        if !store.is_empty() {
            let bytes = [MARK.to_vec(), store.concat()].concat();
            m[at..at + bytes.len()].copy_from_slice(&bytes);
        }
        m
    }

    #[test]
    fn what_the_player_saved_stays_at_its_address() {
        let old = memory(OLD, 0, &[]);
        let new = migrate(&old, OLD, NEW);
        assert_eq!(new, memory(NEW, 0, &[]));
        assert_eq!(new[0xbf000 - NEW..], old[0xbf000 - OLD..]);
        assert!(new[..FIXED - NEW].iter().all(|b| *b == 0xff));
        // back, and to where it already is
        assert_eq!(migrate(&new, NEW, OLD), old);
        let any: Vec<u8> = (0..TOP - NEW).map(|i| (i * 7 % 256) as u8).collect();
        assert_eq!(migrate(&any, NEW, NEW), any);
    }

    #[test]
    fn a_store_takes_the_last_of_each_to_a_smaller_one() {
        let used = [
            entry(107, &[1; 7]), entry(1, b"uno"), entry(106, &[2; 2]), entry(1, b"dos"),
            entry(108, &[3; 20]), entry(255, &[4; 300]), entry(107, &[5; 7]), entry(256, b"no"), entry(3, b""),
        ];
        let new = [entry(106, &[2; 2]), entry(107, &[5; 7]), entry(108, &[3; 20]), entry(1, b"dos"), entry(255, &[4; 300])];
        // in its first bank or in the second, of 32 KB, of 16 or of 8
        for at in [0, 0x8000, 0x4000, 0x2000] {
            assert_eq!(migrate(&memory(OLD, at, &used), OLD, NEW), memory(NEW, 0, &new), "{at:#x}");
        }
        assert_eq!(migrate(&memory(NEW, 0x2000, &used), NEW, OLD), memory(OLD, 0, &new));
    }

    #[test]
    fn it_reads_up_to_what_is_not_an_entry() {
        let mut bad = entry(108, &[3; 20]);
        bad[9] ^= 1;
        let new = migrate(&memory(OLD, 0, &[entry(106, b"si"), bad, entry(107, b"no")]), OLD, NEW);
        assert_eq!(new, memory(NEW, 0, &[entry(106, b"si")]));
        // whatever there is, it says something: nothing here can fail
        let mut x = 1u32;
        let mut noise = memory(OLD, 0, &[]);
        for round in 0..64 {
            for b in &mut noise[4..FIXED - OLD] {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                *b = (x >> 24) as u8 & [0xff, 0x0f, 0x11, 0][round % 4];
            }
            noise[..4].copy_from_slice(&MARK);
            let new = migrate(&noise, OLD, NEW);
            assert!(new[ROOM..FIXED - NEW].iter().all(|b| *b == 0xff));
            assert_eq!(entries(&new), entries(&migrate(&new, NEW, OLD)));
        }
    }

    #[test]
    fn if_it_does_not_fit_the_radio_goes_first() {
        let radio = [entry(106, &[2; 2]), entry(107, &[5; 7]), entry(108, &[3; 20])];
        let big: Vec<_> = (1..=9).map(|i| entry(i, &[i as u8; 1000])).collect();
        let new = migrate(&memory(OLD, 0, &[&big[..], &radio].concat()), OLD, NEW);
        assert_eq!(new, memory(NEW, 0, &[&radio, &big[..4]].concat()));
        // the last byte that fits, and one more
        let left = ROOM - 4 - radio.concat().len() - 4;
        for (len, fits) in [(left, true), (left + 1, false)] {
            let big = [entry(9, &vec![7; len.min(4095)]), entry(10, &vec![8; len.saturating_sub(4099)])];
            let new = migrate(&memory(OLD, 0, &[&big[..], &radio].concat()), OLD, NEW);
            assert_eq!(entries(&new).len() == 5, fits, "{len}");
        }
    }

    #[test]
    fn a_program_that_reaches_the_fixed_part_is_not_one_of_those() {
        assert!([0x7b000, OLD, NEW, 0xb9000].into_iter().all(knows));
        assert!(!knows(0xba000) && !knows(0xc0000));
    }
}
