// UltraRig out of the packages its author publishes, read as they are downloaded: the ZIP for
// Windows (program and editor), the .tar.gz for Linux (program) and the .apk for Android (editor).
// Nothing is known beforehand of any version: which program is for this pedal is what its own
// description says, and every file is checked against the sums it comes with.
use crate::{
    firmware::{self, Firmware},
    keep,
};
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};

/// The most that is ever unpacked at once. (The .tar.gz of alpha 15 has 36 MB inside.)
const MOST: usize = 256 << 20;
/// Under which terms the rest can be used: it stays with it.
const PAPERS: [&str; 3] = ["LICENSE.md", "NOTICE.md", "THIRD_PARTY_LICENSES.md"];
const WHICH: &str = "Hace falta el de la Tank-G v2: el que acaba en «-v2-win.zip».";

pub type Files = Vec<(String, Vec<u8>)>;

/// What there is of UltraRig in some files.
#[derive(Debug, Default)]
pub struct Found {
    /// Its program for the pedal and what describes it, `c15i_g_app.bin` and `c15i_g_app.json`,
    /// with their licence. Or nothing.
    pub program: Files,
    /// `M6.01`: (6, 1). The program's, and the newest one that the editor knows.
    pub number: (u32, u32),
    knows: (u32, u32),
    /// Its editor: `index.html` and the scripts it asks for. Or nothing.
    pub editor: Files,
    /// `alpha15`, as the editor says it.
    pub release: String,
}

impl Found {
    /// What to call this version: as its author does, or else by its program's number.
    pub fn name(&self) -> String {
        match &self.release[..] {
            "" => format!("M{}.{:02}", self.number.0, self.number.1),
            release => release.into(),
        }
    }
    /// Its program, read and checked.
    pub fn firmware(&self) -> Result<Firmware, String> {
        let file = |end: &str| self.program.iter().find(|(name, _)| name.ends_with(end)).map(|(_, data)| data);
        let (json, image) = file(".json").zip(file(".bin")).ok_or("Falta el programa de UltraRig.")?;
        Firmware::new(json, image.clone())
    }
    /// All of it, each file in its folder.
    pub fn files(self) -> Files {
        let editor = self.editor.into_iter().map(|(name, data)| (format!("editor/{name}"), data));
        self.program.into_iter().chain(editor).collect()
    }
}

/// All that is needed, out of these files. The error says what is missing or wrong, and what to do.
/// `chosen`: somebody chose them, so they may not go together; or else they are of one release.
pub fn read(paths: &[PathBuf], chosen: bool) -> Result<Found, String> {
    let (mut all, mut loose) = (Found::default(), Vec::new());
    let mut add = |new: Found| {
        if all.program.is_empty() || (!new.program.is_empty() && new.number > all.number) {
            (all.program, all.number) = (new.program, new.number);
        }
        if all.editor.is_empty() || (!new.editor.is_empty() && new.knows > all.knows) {
            (all.editor, all.knows, all.release) = (new.editor, new.knows, new.release);
        }
    };
    for path in paths {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bad = |e: std::io::Error| format!("No se puede leer {name}: {e}");
        let damaged = || format!("{name} está incompleto o dañado. Descárgalo otra vez.");
        let mut file = keep::insist(|| File::open(path)).map_err(bad)?;
        let size = file.metadata().map_err(bad)?.len();
        let mut head = [0; 16];
        let n = file.read(&mut head).map_err(bad)?;
        let mut whole = || -> Result<Vec<u8>, String> {
            let mut data = Vec::new();
            file.rewind().map_err(bad)?;
            (&mut file).take(MOST as u64).read_to_end(&mut data).map_err(bad)?;
            Ok(data)
        };
        let new = match &head[..n] {
            [b'P', b'K', 3, 4, ..] => {
                let mut zip = Zip::open(file, size).ok_or_else(damaged)?;
                let names = zip.names();
                found(&names, &mut |i| zip.file(i))
            }
            [0x1f, 0x8b, 8, ..] => {
                let tar = gunzip(&whole()?).ok_or_else(damaged)?;
                let files = untar(&tar).ok_or_else(damaged)?;
                let names: Vec<_> = files.iter().map(|(n, _)| n.clone()).collect();
                found(&names, &mut |i| Some(files[i].1.to_vec()))
            }
            // (a program and its description, taken out of their package)
            _ if name.ends_with(".bin") || name.ends_with(".json") => {
                loose.push((name.to_string(), whole()?));
                continue;
            }
            other => Some(Err(foreign(other, &mut file, size).into())),
        };
        add(new.ok_or_else(damaged)?.map_err(|e| format!("{name} {e}"))?);
    }
    if !loose.is_empty() {
        let names: Vec<_> = loose.iter().map(|(n, _)| n.clone()).collect();
        let new = found(&names, &mut |i| Some(loose[i].1.clone()));
        add(new.ok_or("El .bin no es el que describe su .json. Descárgalos otra vez.")?
            .map_err(|e| format!("Lo que has elegido {e}"))?);
    }
    if all.program.is_empty() {
        return Err("Ahí está el editor de UltraRig, pero falta su firmware. Elige sólo el paquete de \
                    Windows, que acaba en «-v2-win.zip» y lo trae todo; o éste y el de Linux, que \
                    acaba en «-v2-linux-x64.tar.gz», los dos a la vez.".into());
    }
    if all.editor.is_empty() {
        return Err("Ahí está el firmware de UltraRig, pero falta su editor. Elige sólo el paquete de \
                    Windows, que acaba en «-v2-win.zip» y lo trae todo; o éste y el de Android de la \
                    misma versión, que acaba en «-android.apk», los dos a la vez.".into());
    }
    if chosen && all.knows != (0, 0) && all.knows < all.number {
        return Err(format!(
            "El firmware y el editor son de versiones distintas: el editor es el de {}. Elige los \
             dos de la misma.",
            all.release
        ));
    }
    Ok(all)
}

/// What to say of a file that is no package of files at all.
fn foreign(head: &[u8], file: &mut File, size: u64) -> &'static str {
    let mut end = [0; 4];
    let mac = size > 512
        && file.seek(SeekFrom::End(-512)).is_ok()
        && file.read_exact(&mut end).is_ok()
        && &end == b"koly";
    let text = head.trim_ascii_start().to_ascii_lowercase();
    match head {
        _ if mac => "es el paquete para Mac. Descarga el de Windows, que acaba en «-v2-win.zip».",
        [b'M', b'Z', ..] | [0x7f, b'E', b'L', b'F', ..] => {
            "es un programa, no un paquete de UltraRig. Descarga el que acaba en «-v2-win.zip»."
        }
        _ if text.starts_with(b"<!doctype") || text.starts_with(b"<html") => {
            "es una página web y no la descarga. Descárgalo otra vez."
        }
        _ => "no es un paquete de UltraRig. Descarga el que acaba en «-v2-win.zip».",
    }
}

type Get<'a> = &'a mut dyn FnMut(usize) -> Option<Vec<u8>>;

/// What there is among these files. None: some of it is damaged.
fn found(names: &[String], get: Get) -> Option<Result<Found, String>> {
    let at = |name: &str| names.iter().position(|n| n == name);
    let mut out = Found::default();
    // of all the programs that come, the newest for our pedal
    let (mut others, mut best) = (Vec::new(), None::<(usize, Value)>);
    let age = |v: &Value| {
        let text = |name: &str| v[name].as_str().unwrap_or_default().to_string();
        (number(&text("version")), text("date"))
    };
    for (i, name) in names.iter().enumerate().filter(|(_, n)| n.ends_with(".json")) {
        // (there may be others that describe something else)
        let size = name.ends_with("_app.json") || names.len() < 20;
        let Some((v, model)) = size.then(|| get(i)).flatten().and_then(|j| firmware::described(&j))
        else {
            continue;
        };
        if model != firmware::MODEL {
            others.push(model);
        } else if best.as_ref().is_none_or(|(_, b)| age(b) < age(&v)) {
            best = Some((i, v));
        }
    }
    if let Some((i, v)) = best {
        let folder = &names[i][..names[i].rfind('/').map_or(0, |s| s + 1)];
        let stem = names[i][folder.len()..].trim_end_matches(".json");
        let file = v["file"].as_str().unwrap_or_default();
        let image = at(&format!("{folder}{file}")).or(at(&format!("{folder}{stem}.bin")));
        let Some(image) = image else {
            return Some(Err("trae la descripción del firmware, pero no el firmware.".into()));
        };
        let image = get(image)?;
        if !format!("{:x}", Sha256::digest(&image)).eq_ignore_ascii_case(v["sha256"].as_str()?) {
            return None;
        }
        out.number = number(v["version"].as_str().unwrap_or_default());
        out.program = vec![(format!("{stem}.json"), get(i)?), (format!("{stem}.bin"), image)];
        for paper in PAPERS {
            if let Some(i) = at(&format!("{folder}{paper}")) {
                out.program.push((paper.into(), get(i)?));
            }
        }
    }
    // the editor: in the .apk as it is, in the ZIP inside its program's own archive. With all that
    // is beside it: nobody knows how the next one will ask for it
    let mut editor = |page: Vec<u8>, beside: Vec<String>, get: &mut dyn FnMut(&str) -> Option<Vec<u8>>| {
        let text = std::str::from_utf8(&page).ok()?;
        out.release = value(text, "PAGE_RELEASE").unwrap_or_default().into();
        out.knows = number(value(text, "FW_KNOWN").unwrap_or_default());
        out.editor = asked(text)
            .into_iter()
            .map(|name| Some((name.to_string(), get(name)?)))
            .collect::<Option<_>>()?;
        for name in beside {
            let good = name.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.contains(['\\', ':']));
            if good && name != "index.html" && !out.editor.iter().any(|(n, _)| *n == name) {
                out.editor.extend(get(&name).map(|data| (name, data)));
            }
        }
        out.editor.insert(0, ("index.html".into(), page));
        Some(())
    };
    if let Some(i) = at("assets/public/index.html") {
        let page = get(i)?;
        let beside = names.iter().filter_map(|n| n.strip_prefix("assets/public/")).map(String::from);
        editor(page, beside.collect(), &mut |name| get(at(&format!("assets/public/{name}"))?))?;
    } else if let Some(i) = names.iter().position(|n| n.ends_with("resources/app.asar")) {
        let asar = get(i)?;
        let asar = Asar::open(&asar)?;
        let page = asar.file("www/index.html").or_else(|| asar.file("www/tankg.html"));
        if let Some(page) = page {
            let mut beside = Vec::new();
            within(&asar.list["files"]["www"], "", &mut beside);
            editor(page, beside, &mut |name| asar.file(&format!("www/{name}")))?;
        }
    }
    if !out.program.is_empty() || (!out.editor.is_empty() && others.is_empty()) {
        return Some(Ok(out));
    }
    Some(Err(match others.first() {
        Some(model) => format!("es para otra pedalera ({model}). {WHICH}"),
        None => format!("no trae UltraRig. {WHICH}"),
    }))
}

/// The files in a folder of an `Asar`, each with its way from there.
fn within(folder: &Value, way: &str, out: &mut Vec<String>) {
    for (name, is) in folder["files"].as_object().into_iter().flatten() {
        let name = format!("{way}{name}");
        if is["files"].is_object() {
            within(is, &format!("{name}/"), out);
        } else {
            out.push(name);
        }
    }
}

/// The text a page's script gives to the constant `name`.
fn value<'a>(page: &'a str, name: &str) -> Option<&'a str> {
    page.match_indices(name).find_map(|(i, _)| {
        let rest = page[i + name.len()..].trim_start().strip_prefix('=')?.trim_start();
        let quote = rest.chars().next().filter(|c| "\"'`".contains(*c))?;
        rest[1..].split_once(quote).map(|(v, _)| v)
    })
}

/// The scripts of its own that a page asks for.
fn asked(page: &str) -> Vec<&str> {
    let tags = page.split("<script ").skip(1).filter_map(|t| t.split_once('>'));
    let named = tags.filter_map(|(tag, _)| tag.split_once("src=\"")?.1.split_once('"'));
    named.map(|(name, _)| name).filter(|n| !n.contains(':') && !n.starts_with('/')).collect()
}

/// (6, 1) of `tankg_fw M6.01… rel ble`: what tells an older one from a newer one.
pub fn number(version: &str) -> (u32, u32) {
    let digits = |t: &str| -> (Option<u32>, usize) {
        let n = t.bytes().take_while(u8::is_ascii_digit).count();
        (t[..n].parse().ok(), n)
    };
    let mut words = version.match_indices('M').filter(|(i, _)| {
        version[..*i].bytes().next_back().is_none_or(|b| !b.is_ascii_alphanumeric())
    });
    let found = words.find_map(|(i, _)| {
        let (major, n) = digits(&version[i + 1..]);
        Some((major?, digits(version[i + 1 + n..].strip_prefix('.')?).0?))
    });
    found.unwrap_or_default()
}

fn half(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn word(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn crc32(data: &[u8]) -> usize {
    const TABLE: [u32; 256] = {
        let (mut table, mut i) = ([0; 256], 0);
        while i < 256 {
            let (mut c, mut k) = (i as u32, 0);
            while k < 8 {
                c = (c >> 1) ^ if c & 1 != 0 { 0xedb8_8320 } else { 0 };
                k += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    !data.iter().fold(!0, |c, b| (c >> 8) ^ TABLE[(c as u8 ^ b) as usize]) as usize
}

/// None: it is damaged.
fn inflate(data: &[u8], size: usize, crc: usize) -> Option<Vec<u8>> {
    let out = decompress_to_vec_with_limit(data, size).ok()?;
    (out.len() == size && crc32(&out) == crc).then_some(out)
}

/// A ZIP, of which only what is asked for is read. (The one for Windows has 162 MB.)
struct Zip<F> {
    file: F,
    list: Vec<Entry>,
}
struct Entry {
    name: String,
    method: usize,
    crc: usize,
    packed: usize,
    size: usize,
    at: u64,
}

impl<F: Read + Seek> Zip<F> {
    fn open(mut file: F, size: u64) -> Option<Self> {
        // the end record is the last thing in the file, but for a comment of up to 64 KB
        let tail = size.min(22 + 0xffff);
        let tail = part(&mut file, size - tail, tail as usize)?;
        let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06").filter(|e| e + 22 <= tail.len())?;
        let (count, long, at) = (half(&tail, end + 10)?, word(&tail, end + 12)?, word(&tail, end + 16)?);
        if long as u64 + at as u64 > size {
            return None;
        }
        let list = part(&mut file, at as u64, long)?;
        let (mut out, mut at) = (Vec::new(), 0);
        for _ in 0..count {
            let head = list.get(at..)?;
            if !head.starts_with(b"PK\x01\x02") {
                return None;
            }
            let n = half(head, 28)?;
            out.push(Entry {
                name: String::from_utf8_lossy(head.get(46..46 + n)?).replace('\\', "/"),
                method: half(head, 10)?,
                crc: word(head, 16)?,
                packed: word(head, 20)?,
                size: word(head, 24)?,
                at: word(head, 42)? as u64,
            });
            at += 46 + n + half(head, 30)? + half(head, 32)?;
        }
        Some(Self { file, list: out })
    }
    fn names(&self) -> Vec<String> {
        self.list.iter().map(|e| e.name.clone()).collect()
    }
    /// None: it is damaged, or packed in some other way.
    fn file(&mut self, i: usize) -> Option<Vec<u8>> {
        let e = self.list.get(i)?;
        // (its own head is as long as it likes: an .apk fills it to line its files up)
        let head = part(&mut self.file, e.at, 30)?;
        if !head.starts_with(b"PK\x03\x04") || e.packed > MOST || e.size > MOST {
            return None;
        }
        let at = e.at + 30 + half(&head, 26)? as u64 + half(&head, 28)? as u64;
        let data = part(&mut self.file, at, e.packed)?;
        match e.method {
            0 => (crc32(&data) == e.crc).then_some(data),
            8 => inflate(&data, e.size, e.crc),
            _ => None,
        }
    }
}

fn part(file: &mut (impl Read + Seek), at: u64, size: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut data = Vec::new();
    file.take(size as u64).read_to_end(&mut data).ok()?;
    (data.len() == size).then_some(data)
}

/// A .gz with one file in it. None: it is damaged.
fn gunzip(gz: &[u8]) -> Option<Vec<u8>> {
    let flags = *gz.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + half(gz, at)?; // extra
    }
    for text in [8, 16] {
        if flags & text != 0 {
            at += gz.get(at..)?.iter().position(|b| *b == 0)? + 1; // name, comment
        }
    }
    if flags & 2 != 0 {
        at += 2; // the head's own sum
    }
    let end = gz.len().checked_sub(8).filter(|e| *e >= at)?;
    let (crc, size) = (word(gz, end)?, word(gz, end + 4)?);
    // (deflate never makes anything less than a thousandth of its size)
    if size > MOST || size / 1100 > gz.len() {
        return None;
    }
    inflate(&gz[at..end], size, crc)
}

/// The plain files of a tar, whichever its flavour. None: it is damaged.
fn untar(tar: &[u8]) -> Option<Vec<(String, &[u8])>> {
    let (mut out, mut at, mut long) = (Vec::new(), 0, None::<String>);
    let text = |b: &[u8]| {
        String::from_utf8_lossy(b.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
    };
    let octal = |b: &[u8]| usize::from_str_radix(text(b).trim(), 8).ok();
    loop {
        // (two empty blocks end it, but a tar that just stops is whole too)
        let Some(head) = tar.get(at..at + 512).filter(|h| h.iter().any(|b| *b != 0)) else {
            return Some(out);
        };
        let bytes = head.iter().enumerate();
        let sum: usize = bytes.map(|(i, b)| if (148..156).contains(&i) { 32 } else { *b as usize }).sum();
        if octal(&head[148..156])? != sum {
            return None;
        }
        let size = octal(&head[124..136])?;
        let data = tar.get(at + 512..(at + 512).checked_add(size)?)?;
        match head[156] {
            // a name of more than 100 letters goes before, as a file of its own
            b'L' => long = Some(text(data)),
            b'x' => {
                // "27 path=folder/name\n", each with its length
                let mut rest = data;
                while let Some(space) = rest.iter().position(|b| *b == b' ') {
                    let n = std::str::from_utf8(&rest[..space]).ok()?.parse::<usize>().ok()?;
                    let line = rest.get(space + 1..n.checked_sub(1)?)?;
                    if let Some(path) = line.strip_prefix(b"path=") {
                        long = Some(String::from_utf8_lossy(path).into());
                    }
                    rest = rest.get(n..)?;
                }
            }
            b'g' | b'K' => {}
            kind => {
                // (what GNU's puts where the others have the name's first half is something else)
                let posix = &head[257..263] == b"ustar\0";
                let first = if posix { text(&head[345..500]) } else { String::new() };
                let mut name = text(&head[..100]);
                if !first.is_empty() {
                    name = format!("{first}/{name}");
                }
                let name = long.take().unwrap_or(name);
                if matches!(kind, b'0' | 0) {
                    out.push((name.strip_prefix("./").unwrap_or(&name).to_string(), data));
                }
            }
        }
        at += 512 + size.div_ceil(512) * 512;
    }
}

/// Electron's archive: a list in JSON, and after it the files one after another.
struct Asar<'a> {
    list: Value,
    data: &'a [u8],
}

impl<'a> Asar<'a> {
    fn open(asar: &'a [u8]) -> Option<Self> {
        // 4, the size of what follows; the size of what follows that, the length of the list
        let (four, head, rest, n) = (word(asar, 0)?, word(asar, 4)?, word(asar, 8)?, word(asar, 12)?);
        if four != 4 || rest.checked_add(4)? != head || n.checked_add(8)? > head {
            return None;
        }
        let list = serde_json::from_slice(asar.get(16..16 + n)?).ok()?;
        Some(Self { list, data: asar.get(8 + head..)? })
    }
    /// None: it isn't there, it lies outside (`unpacked`), or it is damaged.
    fn file(&self, path: &str) -> Option<Vec<u8>> {
        let entry = path.split('/').fold(&self.list, |at, name| &at["files"][name]);
        let start = entry["offset"].as_str()?.parse::<usize>().ok()?;
        let data = self.data.get(start..start.checked_add(entry["size"].as_u64()? as usize)?)?;
        let sum = entry["integrity"]["hash"].as_str();
        let good = sum.is_none_or(|s| format!("{:x}", Sha256::digest(data)) == s);
        good.then(|| data.to_vec())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{firmware::tests::synthetic, keep::tests::Dir};
    use miniz_oxide::deflate::compress_to_vec;
    use serde_json::json;

    pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut list) = (Vec::new(), Vec::new());
        for (i, (name, data)) in files.iter().enumerate() {
            let packed = if i % 2 == 0 { compress_to_vec(data, 6) } else { data.to_vec() };
            let mut head = Vec::new();
            head.extend([20, 0, 0, 0, if i % 2 == 0 { 8 } else { 0 }, 0, 0, 0, 0, 0]);
            for n in [crc32(data), packed.len(), data.len()] {
                head.extend((n as u32).to_le_bytes());
            }
            head.extend((name.len() as u16).to_le_bytes());
            let at = out.len() as u32;
            out.extend(b"PK\x03\x04");
            out.extend(&head);
            out.extend(3u16.to_le_bytes()); // (three bytes to line it up)
            out.extend(name.as_bytes());
            out.extend([0; 3]);
            out.extend(&packed);
            list.extend(b"PK\x01\x02\x14\0");
            list.extend(&head);
            list.extend([0; 12]);
            list.extend(at.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let (at, count) = (out.len() as u32, (files.len() as u16).to_le_bytes());
        out.extend(&list);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend([count, count].concat());
        out.extend((list.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    pub fn targz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (name, data) in files {
            let mut block = |name: &str, kind: u8, data: &[u8]| {
                let mut head = [0; 512];
                head[..name.len()].copy_from_slice(name.as_bytes());
                head[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
                head[156] = kind;
                head[257..263].copy_from_slice(b"ustar\0");
                let sum: usize = head.iter().map(|b| *b as usize).sum::<usize>() + 8 * 32;
                head[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
                tar.extend(head);
                tar.extend(data);
                tar.resize(tar.len().next_multiple_of(512), 0);
            };
            if name.len() > 99 {
                block("./@LongLink", b'L', name.as_bytes());
                block(&name[..99], b'0', data);
            } else {
                block(name, b'0', data);
            }
        }
        tar.extend([0; 1024]);
        let mut gz = vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3];
        gz.extend(b"a.tar\0");
        gz.extend(compress_to_vec(&tar, 6));
        gz.extend((crc32(&tar) as u32).to_le_bytes());
        gz.extend((tar.len() as u32).to_le_bytes());
        gz
    }

    fn asar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut list, mut data) = (json!({}), Vec::<u8>::new());
        for (name, d) in files {
            let sum = format!("{:x}", Sha256::digest(d));
            let (folders, name) = name.rsplit_once('/').unwrap_or(("", name));
            let folders = folders.split('/').filter(|f| !f.is_empty());
            let at = folders.fold(&mut list, |at, folder| &mut at[folder]["files"]);
            at[name] = json!({"size": d.len(), "offset": data.len().to_string(), "integrity": {"hash": sum}});
            data.extend(*d);
        }
        let list = json!({"files": {"www": {"files": list}}}).to_string();
        let n = list.len().next_multiple_of(4);
        let mut out: Vec<u8> = [4, n + 8, n + 4, list.len()].iter().flat_map(|w| (*w as u32).to_le_bytes()).collect();
        out.extend(list.as_bytes());
        out.resize(16 + n, 0);
        out.extend(data);
        out
    }

    pub const PAGE: &str = "<html><script>const PAGE_RELEASE = \"alpha16\", FW_KNOWN=\"M7.02\";</script>\
                            <script defer src=\"a.js\"></script><script src=\"https://x/y.js\"></script>";

    /// A program of our own for a pedal, with its description.
    pub fn program(model: &str, version: &str) -> (Vec<u8>, Vec<u8>) {
        let (mut v, image) = synthetic(version.as_bytes());
        (v["model"], v["version"]) = (json!(model), json!(format!("tankg_fw {version}x rel")));
        (v.to_string().into_bytes(), image)
    }

    #[test]
    fn each_of_the_packages_gives_what_it_has() {
        let dir = Dir::new("packages");
        let put = |name: &str, data: Vec<u8>| {
            let path = dir.0.join(name);
            std::fs::write(&path, data).unwrap();
            path
        };
        let (g, b, old) = (program("tank-g", "M7.02"), program("tank-b", "M7.02"), program("tank-g", "M7.01"));
        let deep = format!("UltraRig/{}/b_app.json", "x".repeat(120));
        let all: [(&str, &[u8]); 8] = [
            ("UltraRig/c_app.json", &old.0),
            ("UltraRig/a_app.json", &b.0),
            ("UltraRig/c_app.bin", &old.1),
            (&deep, &g.0),
            (&deep.replace(".json", ".bin"), &g.1),
            ("UltraRig/LICENSE.md", b"no es esta"),
            (&deep.replace("b_app.json", "LICENSE.md"), b"licencia"),
            ("UltraRig/otra.json", b"[1]"),
        ];
        let page: [(&str, &[u8]); 5] = [
            ("assets/public/index.html", PAGE.as_bytes()),
            ("assets/public/img/b.svg", b"2"),
            ("assets/public/a.js", b"1"),
            ("assets/public/../c.js", b"3"),
            ("assets/otra.js", b"4"),
        ];
        let linux = put("UltraRig-alpha16-v2-linux-x64.tar.gz", targz(&all));
        let apk = put("a.apk", zip(&page));
        let whole = asar(&[("index.html", PAGE.as_bytes()), ("img/b.svg", b"2"), ("a.js", b"1")]);
        let mut both = all.to_vec();
        both.push(("UltraRig/editor/resources/app.asar", &whole));
        let win = put("w.zip", zip(&both));
        let bin = put("a_app.bin", g.1.clone());
        let json = put("a_app.json", g.0.clone());
        for paths in [vec![linux.clone(), apk.clone()], vec![win], vec![bin, json, apk.clone()]] {
            let f = read(&paths, true).unwrap();
            assert_eq!((&f.release[..], f.number, f.knows), ("alpha16", (7, 2), (7, 2)));
            assert_eq!((&f.program[0].1, &f.program[1].1), (&g.0, &g.1));
            assert_eq!(f.program.iter().filter(|p| p.0 == "LICENSE.md" && p.1 == b"licencia").count(), usize::from(paths.len() != 3));
            let names: Vec<_> = f.editor.iter().map(|(n, _)| &n[..]).collect();
            assert_eq!(names, ["index.html", "a.js", "img/b.svg"]);
            assert_eq!((&f.editor[1].1[..], &f.editor[2].1[..]), (&b"1"[..], &b"2"[..]));
        }
        // (an antivirus has the last one to come, for a moment)
        #[cfg(unix)]
        assert!(keep::tests::while_taken(&apk, 0, || read(&[linux.clone(), apk.clone()], true)).is_ok());
        assert!(read(&[linux.clone()], true).unwrap_err().contains("falta su editor"));
        assert!(read(&[apk.clone()], true).unwrap_err().contains("falta su firmware"));
        let older = PAGE.replace("alpha16", "alpha15").replace("M7.02", "M7.01");
        let older = put("b.apk", zip(&[("assets/public/index.html", older.as_bytes()), page[2]]));
        let two = [older.clone(), linux.clone()];
        assert!(read(&two, true).unwrap_err().contains("el editor es el de alpha15"));
        // (its author may have put only one of them right)
        assert_eq!(read(&two, false).unwrap().release, "alpha15");
        // (and the newest of those there are)
        assert_eq!(read(&[older, linux, apk], true).unwrap().release, "alpha16");
    }

    #[test]
    fn what_is_no_good_is_told_apart() {
        let dir = Dir::new("bad-packages");
        let says = |data: &[u8]| {
            let path = dir.0.join("cosa");
            std::fs::write(&path, data).unwrap();
            read(&[path], true).unwrap_err()
        };
        let (b, g) = (program("tank-b", "M7.02"), program("tank-g", "M7.02"));
        let other = zip(&[("a/a_app.json", &b.0), ("a/a_app.bin", &b.1)]);
        assert!(says(&other).contains("cosa es para otra pedalera (tank-b v2)"));
        let mine: [(&str, &[u8]); 2] = [("a/a_app.json", &g.0), ("a/a_app.bin", &g.1)];
        assert!(says(&zip(&mine[..1])).contains("pero no el firmware"));
        let good = [zip(&mine), targz(&mine)];
        for good in &good {
            assert!(says(good).contains("falta su editor"));
            // cut short, or with a bit that is another: never a panic, never taken for good
            for n in [20, 40, good.len() / 2, good.len() - 30, good.len() - 1] {
                assert!(says(&good[..n]).contains("incompleto o dañado"), "{n}");
            }
            for at in (16..good.len() - 16).step_by(good.len() / 60) {
                let mut bad = good.clone();
                bad[at] ^= 0x10;
                assert!(!says(&bad).is_empty());
            }
        }
        let mut wrong = g.1.clone();
        wrong[100] ^= 1;
        assert!(says(&zip(&[mine[0], ("a/a_app.bin", &wrong)])).contains("dañado"));
        assert!(says(&zip(&[("a.txt", b"hola"), ("b.json", b"{}")])).contains("no trae UltraRig"));
        assert!(says(b"<!DOCTYPE html><html>").contains("página web"));
        assert!(says(b"MZ\x90\0").contains("es un programa"));
        let mut mac = vec![7; 2000];
        mac[1488..1492].copy_from_slice(b"koly");
        assert!(says(&mac).contains("para Mac"));
        assert!(says(b"").contains("no es un paquete"));
        assert!(read(&[dir.0.join("nada")], true).unwrap_err().contains("No se puede leer nada"));
    }

    #[test]
    fn versions_are_read_out_of_what_they_come_in() {
        for (text, n) in [
            ("tankg_fw M6.01yers rel ble", (6, 1)),
            ("M10.2", (10, 2)),
            ("TMM1.1 M6.00", (6, 0)),
            ("tankg_fw", (0, 0)),
            ("M", (0, 0)),
            ("Mx M7", (0, 0)),
        ] {
            assert_eq!(number(text), n, "{text}");
        }
    }

    /// `PACKAGES`: the official ones that were downloaded; `VECTORS`: what is in each, by its sum.
    #[test]
    #[ignore = "requiere PACKAGES y VECTORS"]
    fn the_official_packages_give_what_is_in_them() {
        let list = std::fs::read_to_string(std::env::var("VECTORS").unwrap()).unwrap();
        let sum = |b: &[u8]| format!("{:x}", Sha256::digest(b));
        for places in std::env::var("PACKAGES").unwrap().split(';') {
            let paths: Vec<_> = places.split(',').map(PathBuf::from).collect();
            let f = read(&paths, true).unwrap();
            assert!(f.release.starts_with("alpha") && f.number == f.knows && f.number.0 >= 6);
            for (name, data) in f.program.iter().chain(&f.editor) {
                let sum = sum(data);
                let known = list.lines().any(|l| l.ends_with(&sum) && l.contains(&name[..]));
                assert!(known || name == "THIRD_PARTY_LICENSES.md", "{name}");
            }
            println!("{places}: {} con {:?}", f.release, f.number);
        }
    }
}
