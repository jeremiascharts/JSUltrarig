// UltraRig's program for the pedal as its author publishes it (a .bin, and the .json that describes
// it), and the emulated pedal with it inside. Any version is taken that says it is for this pedal,
// is whole and can be read: nothing here knows a release by its name, so the ones to come work the
// same.
use crate::image;
use fm1_soc::{
    fwsc::UsrLayout,
    machine::{Machine, Options},
    Board, Stock, XIP_BASE,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

const FLASH: usize = 1 << 20;
const SECTOR: usize = 0x1000;
/// Where a program starts in the flash. What goes from its end to `TOP` is the pedal's own memory:
/// settings, presets, captures and cabinets. (The last sector is the chip's.)
const APP: usize = 0x4000;
pub const TOP: usize = 0xff000;
/// The clock the pedal runs at, for a description that doesn't say.
const MHZ: u64 = 396;

pub struct Firmware {
    /// `M6.01`
    pub version: String,
    /// Where the pedal's memory starts.
    pub memory: usize,
    /// As it is in the flash, and as the CPU sees it: with the key between them, and its first
    /// instruction.
    image: Vec<u8>,
    plain: Vec<u8>,
    key: u16,
    code: usize,
    mhz: u64,
    /// Compiled as it runs. (Interpreted it gives the same, much later: the tests compare them.)
    pub jit: bool,
}

/// Is this .json the description of a program for a pedal? Which pedal: `tank-g v2`. (The oldest
/// ones don't say it: they were for no other.)
pub fn described(json: &[u8]) -> Option<(Value, String)> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let text = |name: &str, or: &str| v[name].as_str().unwrap_or(or).to_lowercase();
    v["sha256"].as_str()?;
    v["range"].as_array()?;
    let model = format!("{} {}", text("model", "tank-g"), text("board", "v2"));
    Some((v, model))
}

/// The pedal this program emulates, as those files name it.
pub const MODEL: &str = "tank-g v2";

/// `0xB0000`, or the number itself.
fn number(v: &Value) -> Option<usize> {
    let text = v.as_str().and_then(|s| s.strip_prefix("0x").or(s.strip_prefix("0X")));
    text.map_or(v.as_u64().map(|n| n as usize), |s| usize::from_str_radix(s, 16).ok())
}

impl Firmware {
    pub fn new(json: &[u8], image: Vec<u8>) -> Result<Self, String> {
        let (v, model) = described(json).ok_or("Ese archivo no describe un firmware de UltraRig.")?;
        if model != MODEL {
            return Err(format!(
                "Ese paquete es para otra pedalera ({model}). Descarga el de la Tank-G v2: su \
                 nombre lleva «-v2-»."
            ));
        }
        let sum = v["sha256"].as_str().unwrap_or_default();
        if !format!("{:x}", Sha256::digest(&image)).eq_ignore_ascii_case(sum) {
            return Err("El firmware de UltraRig está dañado o incompleto. Descárgalo otra vez.".into());
        }
        let new = "Esta versión de UltraRig está hecha de otra manera y JS UltraRig aún no sabe \
                   ejecutarla.";
        let (from, to) = (number(&v["range"][0]).ok_or(new)?, number(&v["range"][1]).ok_or(new)?);
        let memory = number(&v["vm_base"]).ok_or(new)?;
        let fits = from == APP && to == APP + image.len() && to % SECTOR == 0;
        if !fits || memory != to || memory >= TOP {
            return Err(new.into());
        }
        let (plain, key, code) = image::decode(&image).ok_or(new)?;
        let named = v["version"].as_str().unwrap_or_default();
        let version = named
            .split(|c: char| !(c.is_ascii_digit() || c == 'M' || c == '.'))
            .find(|w| w.len() > 1 && w.starts_with('M'))
            .unwrap_or(named);
        Ok(Self {
            version: version.into(),
            memory,
            image,
            plain,
            key,
            code,
            mhz: v["cpu_mhz"].as_u64().filter(|n| (100..=600).contains(n)).unwrap_or(MHZ),
            jit: true,
        })
    }

    /// The pedal with this program in it, ready to run, and in its memory what an earlier time
    /// left. None: as the installer leaves it, with nothing saved.
    pub fn machine(&self, memory: Option<&[u8]>) -> Result<Machine, String> {
        // (a chip with nothing else in it: what a pedal has there from its factory changes neither
        // how it starts nor, bit for bit, how it sounds)
        let mut flash = vec![0xff; FLASH];
        flash[APP..self.memory].copy_from_slice(&self.image);
        if let Some(m) = memory {
            flash
                .get_mut(self.memory..TOP)
                .filter(|f| f.len() == m.len())
                .ok_or("Lo guardado no es de esta versión de UltraRig.")?
                .copy_from_slice(m);
        }
        let stock = Stock {
            entry: XIP_BASE + self.code as u32,
            xip: self.plain.clone(),
            flash,
            board: Board::Fm1,
            identity: String::new(),
            key: self.key,
            app_end: self.memory,
            usr: None,
            usr_layout: UsrLayout::FM1,
        };
        let how = Options { mhz: self.mhz, jit: self.jit, sfc: true, ..Default::default() };
        Ok(Machine::from_stock(stock, &how))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// A program of our own, and its description.
    pub fn synthetic(code: &[u8]) -> (Value, Vec<u8>) {
        let mut plain = image::tests::synthetic(code);
        plain.resize(plain.len().next_multiple_of(SECTOR), 0xff);
        let stored = image::unscramble(&plain, 0x4321);
        let end = format!("{:#X}", APP + stored.len()).replace("0X", "0x");
        let v = json!({
            "file": "a_app.bin", "sha256": format!("{:x}", Sha256::digest(&stored)),
            "size": stored.len(), "range": ["0x4000", end], "vm_base": end,
            "version": "tankg_fw M7.02abc rel ble", "board": "v2", "model": "tank-g", "cpu_mhz": 396,
        });
        (v, stored)
    }

    fn read(v: &Value, image: &[u8]) -> Result<Firmware, String> {
        Firmware::new(v.to_string().as_bytes(), image.to_vec())
    }

    #[test]
    fn any_version_for_this_pedal_is_read_without_being_told_its_key() {
        let (v, stored) = synthetic(&[0x5a; 9000]);
        let f = read(&v, &stored).unwrap();
        assert_eq!((&f.version[..], f.memory, f.key, f.code), ("M7.02", APP + stored.len(), 0x4321, 64));
        assert_eq!(f.plain, image::unscramble(&stored, 0x4321));
        // its memory is what goes after it, and of that length only
        assert!(f.machine(None).is_ok());
        assert!(f.machine(Some(&vec![1; TOP - f.memory])).is_ok());
        assert!(f.machine(Some(&vec![1; TOP - f.memory + 1])).is_err());
    }

    #[test]
    fn what_is_not_for_it_is_told_apart() {
        let (v, stored) = synthetic(&[0x5a; 100]);
        let change = |name: &str, to: Value| {
            let mut v = v.clone();
            v[name] = to;
            read(&v, &stored).err().unwrap()
        };
        assert!(change("model", json!("tank-b")).contains("otra pedalera (tank-b v2)"));
        assert!(change("board", json!("v1")).contains("-v2-"));
        assert!(change("sha256", json!("00")).contains("dañado"));
        assert!(change("range", json!(["0x8000", "0x9000"])).contains("aún no sabe"));
        assert!(change("vm_base", json!("0xC0000")).contains("aún no sabe"));
        assert!(change("vm_base", json!(null)).contains("aún no sabe"));
        assert!(change("range", json!(null)).contains("no describe"));
        assert!(Firmware::new(b"{}", stored.clone()).err().unwrap().contains("no describe"));
        assert!(Firmware::new(b"\x00", stored.clone()).is_err());
        // (one that is whole, but isn't scrambled the way it is known)
        let odd = vec![7; SECTOR];
        let mut v = v.clone();
        v["sha256"] = json!(format!("{:x}", Sha256::digest(&odd)));
        assert!(read(&v, &odd).err().unwrap().contains("aún no sabe"));
    }
}
