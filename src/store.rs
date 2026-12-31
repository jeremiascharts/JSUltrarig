// What there is of UltraRig in this computer, in the app's own folder:
//
//   datos/alpha15/ultrarig/   the author's files as they come: the program, its licence, the editor
//   datos/alpha15/bancos/     the banks: what the pedals have saved with that version
//   datos/nam/                the NAM captures of the app's own slots, for every version
//   datos/papelera/           what was taken away
//
// Each version has banks of its own, so going back to one finds them as they were left.
use crate::{
    firmware::Firmware,
    keep::{self, Memory},
};
use std::path::{Path, PathBuf};

const FILES: &str = "ultrarig";
const BANKS: &str = "bancos";
const TRASH: &str = "papelera";
const NAMS: &str = "nam";
/// A bank's file.
const KIND: &str = "banco";
/// Added to a bank's file's name: what the captures do in its presets, for a bank that came with them and that no
/// pedal has had yet (`captures_of`).
const CAPTURES: &str = ".capturas";
/// What a version's folder is called while it isn't all there, and while another one with its name
/// takes its place.
const HALF: &str = ".a-medias";
const OLD: &str = ".antes";
/// The first bank's name.
pub const FIRST: &str = "Principal";

pub struct Store {
    root: PathBuf,
    /// Where UltraRig is: here, but for a project of a DAW, which has only the banks. Its is the app's.
    app: PathBuf,
}

/// For sorting: `Banco 2` goes before `Banco 10`, and alpha9.1 before alpha15.
pub fn natural(name: &str) -> String {
    let (mut out, mut digits) = (String::new(), String::new());
    for c in name.chars().flat_map(char::to_lowercase).chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out += &format!("{digits:0>12}");
            digits.clear();
        }
        out.push(c);
    }
    out
}

/// The names of what is in a folder, in order. None there: none.
fn inside(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort_by_cached_key(|n| natural(n));
    names
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A name a file can have, in Windows too.
fn name(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 40 {
        return Err("Escribe un nombre de hasta 40 letras.".into());
    }
    if text.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) || text.contains(char::is_control) {
        return Err("Un nombre no puede llevar ninguno de estos signos: \\ / : * ? \" < > |".into());
    }
    let stem = text.split('.').next().unwrap_or_default().trim().to_uppercase();
    let device = matches!(&stem[..], "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if device || text.starts_with('.') || text.ends_with('.') {
        return Err(format!("Windows no deja llamar «{text}» a un archivo. Elige otro nombre."));
    }
    Ok(text)
}

fn failed(what: &str) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("No se pudo {what}: {e}")
}

impl Store {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&root).map_err(|e| {
            format!("No se puede escribir en {}: {e}. Mueve la carpeta de JS UltraRig a otro sitio, \
                     por ejemplo al Escritorio.", root.display())
        })?;
        let store = Self::app(root);
        store.tidy();
        Ok(store)
    }

    /// The app's, to look at: it may be open and changing it.
    pub fn app(root: PathBuf) -> Self {
        Self { app: root.clone(), root }
    }
    /// The same, from a project.
    pub fn of_app(&self) -> Self {
        Self::app(self.app.clone())
    }

    /// A project's, that has its own banks in `root`.
    pub fn project(root: PathBuf, app: PathBuf) -> Self {
        Self { root, app }
    }

    /// The banks of the app that the project doesn't have, for it to have them all.
    pub fn borrow(&self, version: &str) -> Result<(), String> {
        let app = Self::app(self.app.clone());
        std::fs::create_dir_all(self.banks_folder(version)).map_err(failed("crear la carpeta"))?;
        for bank in app.banks(version) {
            let to = self.bank(version, &bank);
            if !to.exists() {
                let file = keep::insist(|| std::fs::read(app.bank(version, &bank)));
                file.and_then(|f| std::fs::write(to, f)).map_err(failed("copiar un banco de la app"))?;
                // (most have none)
                let _ = std::fs::copy(app.captures_of(version, &bank), self.captures_of(version, &bank));
            }
        }
        Ok(())
    }

    /// Puts in order what an installation left when it was cut short.
    fn tidy(&self) {
        for n in inside(&self.root) {
            // (the log of before ends like that too)
            if let Some(version) = n.strip_suffix(OLD).filter(|_| self.root.join(&n).is_dir()) {
                let there = self.root.join(version);
                // (the new one had not come yet: this is the only one)
                let _ = if there.exists() {
                    self.retire(version)
                } else {
                    keep::insist(|| std::fs::rename(self.root.join(&n), &there)).map_err(|e| e.to_string())
                };
            }
        }
        for n in inside(&self.root).iter().filter(|n| n.ends_with(HALF)) {
            let _ = std::fs::remove_dir_all(self.root.join(n));
        }
    }

    /// The one that lost its place goes, and its banks to the trash, but for those that the new one
    /// has as they were.
    fn retire(&self, version: &str) -> Result<(), String> {
        let old = format!("{version}{OLD}");
        for bank in self.banks(&old) {
            let [was, is] = [&old, version].map(|v| keep::insist(|| std::fs::read(self.bank(v, &bank))).ok());
            if was.is_none() || was != is {
                self.put_away(&self.bank(&old, &bank), &bank, version)?;
            }
        }
        keep::insist(|| std::fs::remove_dir_all(self.root.join(&old))).map_err(failed("quitar la instalación anterior"))
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    /// The same, but of the app's, for a project too.
    pub fn apps(&self, name: &str) -> PathBuf {
        self.app.join(name)
    }

    /// The versions installed, the newest first.
    pub fn versions(&self) -> Vec<String> {
        let mut all = inside(&self.app);
        all.retain(|n| !n.ends_with(HALF) && !n.ends_with(OLD) && self.files(n).is_dir());
        all.reverse();
        all
    }

    fn files(&self, version: &str) -> PathBuf {
        self.app.join(version).join(FILES)
    }

    /// Its program for the pedal, read and checked.
    pub fn firmware(&self, version: &str) -> Result<Firmware, String> {
        let folder = self.files(version);
        let read = |name: &str| {
            keep::insist(|| std::fs::read(folder.join(name))).map_err(failed(&format!("leer {name}")))
        };
        let name = inside(&folder).into_iter().find(|n| n.ends_with(".json"));
        let name = name.ok_or("A la instalación de UltraRig le falta su programa. Instálalo otra vez.")?;
        Firmware::new(&read(&name)?, read(&name.replace(".json", ".bin"))?)
    }

    /// A file of its editor. None: it has no such file.
    pub fn page(&self, version: &str, name: &str) -> Option<Vec<u8>> {
        let good = name.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.contains(['\\', ':']));
        let path = self.files(version).join("editor").join(name);
        good.then(|| keep::insist(|| std::fs::read(&path)).ok()).flatten()
    }

    /// Puts a version together where nobody sees it until it is all there (`finish`).
    /// `files` go with their folders.
    pub fn begin(&self, version: &str, files: &[(String, Vec<u8>)]) -> Result<(), String> {
        let half = format!("{}{HALF}", name(version)?);
        let folder = self.root.join(&half);
        if folder.exists() {
            keep::insist(|| std::fs::remove_dir_all(&folder)).map_err(failed("borrar lo que quedó a medias"))?;
        }
        keep::insist(|| std::fs::create_dir_all(folder.join(BANKS))).map_err(failed("crear la carpeta"))?;
        for (name, data) in files {
            let path = self.files(&half).join(name);
            let made = path.parent().map_or(Ok(()), std::fs::create_dir_all);
            made.and_then(|()| std::fs::write(&path, data)).map_err(failed(&format!("guardar {name}")))?;
        }
        Ok(())
    }

    /// The name `begin` works under, for what is asked of a version until it is finished.
    pub fn half(version: &str) -> String {
        format!("{version}{HALF}")
    }

    /// It is all there. One that was there with that name goes (`retire`).
    /// (There is always one of the two, whenever this is cut short: see `tidy`.)
    pub fn finish(&self, version: &str) -> Result<(), String> {
        let [new, old] = [HALF, OLD].map(|end| self.root.join(format!("{version}{end}")));
        let place = self.root.join(version);
        let had = place.exists();
        let done = failed("terminar la instalación");
        if had {
            // (Windows doesn't let go of a folder while it is being looked at)
            keep::insist(|| std::fs::rename(&place, &old)).map_err(|e| {
                format!("{}. Si tienes abierta la carpeta de los bancos, ciérrala y vuelve a intentarlo.", done(e))
            })?;
        }
        if let Err(e) = keep::persist(keep::LONG, || std::fs::rename(&new, &place)) {
            if had {
                let _ = keep::insist(|| std::fs::rename(&old, &place));
            }
            return Err(done(e));
        }
        if had {
            let _ = self.retire(version); // (or the next time it starts)
        }
        Ok(())
    }

    pub fn give_up(&self, version: &str) {
        let _ = std::fs::remove_dir_all(self.root.join(Self::half(version)));
    }

    /// The names of the captures there are, the project's own and the app's, in order.
    pub fn nams(&self) -> Vec<String> {
        let mut all: Vec<_> = [&self.root, &self.app].iter().flat_map(|f| inside(&f.join(NAMS))).collect();
        all.retain(|n| crate::settings::nam_file(n));
        all.sort_by_cached_key(|n| (natural(n), n.clone()));
        all.dedup();
        all
    }

    /// A capture's file: the project's own, or else the app's.
    pub fn nam(&self, file: &str) -> PathBuf {
        let own = self.root.join(NAMS).join(file);
        if own.is_file() { own } else { self.app.join(NAMS).join(file) }
    }

    /// Keeps a capture under its name, or under the next free one. (The one there is, if it is the
    /// same.) Its name in the folder.
    pub fn add_nam(&self, file: &str, bytes: &[u8]) -> Result<String, String> {
        let stem: String = file.strip_suffix(".nam").unwrap_or(file).chars().take(36).collect();
        let stem = stem.replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "-");
        let stem = name(&stem).unwrap_or("Captura");
        let folder = self.root.join(NAMS);
        std::fs::create_dir_all(&folder).map_err(failed("crear la carpeta de capturas"))?;
        let mut names = std::iter::once(format!("{stem}.nam")).chain((2..).map(|n| format!("{stem} {n}.nam")));
        // What the name leads to now, which in a project may be the app's: nothing, the very same, or
        // another one. (One that can't be read isn't written over.)
        let kept = |n: &String| match std::fs::read(self.nam(n)) {
            Ok(had) => Some(had == bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => Some(false),
        };
        let free = names.by_ref().take(1000).find(|n| kept(n) != Some(false)).ok_or("No queda un nombre libre para la captura.")?;
        if kept(&free) != Some(true) {
            keep::put(&folder.join(&free), &[bytes]).map_err(failed("guardar la captura"))?;
        }
        Ok(free)
    }

    /// A capture that is only listed, in no slot: a project doesn't keep it, so the app has it too.
    pub fn list_nam(&self, file: &str, bytes: &[u8]) -> Result<(), String> {
        let name = self.add_nam(file, bytes)?;
        let app = self.app.join(NAMS);
        // (never over another one of that name)
        if !app.join(&name).is_file() {
            std::fs::create_dir_all(&app).map_err(failed("crear la carpeta de capturas"))?;
            keep::put(&app.join(&name), &[bytes]).map_err(failed("guardar la captura"))?;
        }
        Ok(())
    }

    /// Writes a capture under that very name, one that came from a project.
    pub fn put_nam(&self, file: &str, bytes: &[u8]) -> Result<(), String> {
        if !crate::settings::nam_file(file) {
            return Err(format!("«{file}» no es el nombre de una captura."));
        }
        let folder = self.root.join(NAMS);
        std::fs::create_dir_all(&folder).map_err(failed("crear la carpeta de capturas"))?;
        keep::put(&folder.join(file), &[bytes]).map_err(failed("guardar la captura"))
    }

    pub fn banks_folder(&self, version: &str) -> PathBuf {
        self.root.join(version).join(BANKS)
    }

    pub fn banks(&self, version: &str) -> Vec<String> {
        let end = format!(".{KIND}");
        let files = inside(&self.banks_folder(version)).into_iter();
        let mut names: Vec<_> = files.filter_map(|n| n.strip_suffix(&end).map(String::from)).collect();
        // (without the ending the order is another)
        names.sort_by_cached_key(|n| natural(n));
        names
    }

    pub fn bank(&self, version: &str, bank: &str) -> PathBuf {
        self.banks_folder(version).join(format!("{bank}.{KIND}"))
    }

    pub fn captures_of(&self, version: &str, bank: &str) -> PathBuf {
        keep::beside(&self.bank(version, bank), CAPTURES)
    }

    /// A name for a new bank: that one, if no other has it.
    fn free(&self, version: &str, bank: &str) -> Result<String, String> {
        let bank = name(bank)?;
        if self.banks(version).iter().any(|b| same(b, bank)) {
            return Err(format!("Ya hay un banco que se llama «{bank}»."));
        }
        Ok(bank.into())
    }

    /// Makes a bank with what is in `memory`. None: it is empty, and its file comes when the pedal
    /// first saves something, so what makes it be there is this one. Its name.
    pub fn create(&self, version: &str, bank: &str, memory: &Memory) -> Result<String, String> {
        let bank = self.free(version, bank)?;
        let _ = std::fs::remove_file(self.captures_of(version, &bank)); // (of a file that was deleted by hand)
        keep::save(&self.bank(version, &bank), memory)?;
        Ok(bank)
    }

    /// The same, with the first name like that one that is free.
    pub fn add(&self, version: &str, bank: &str, memory: &Memory) -> Result<String, String> {
        let bank = name(bank).unwrap_or("Banco");
        // (a long one leaves room for the number)
        let short: String = bank.chars().take(36).collect();
        let mut names = std::iter::once(bank.to_string()).chain((2..).map(|n| format!("{short} {n}")));
        let all = self.banks(version);
        let free = names.find(|n| !all.iter().any(|b| same(b, n))).unwrap_or_default();
        self.create(version, &free, memory)
    }

    /// Its new name.
    pub fn rename(&self, version: &str, bank: &str, to: &str) -> Result<String, String> {
        // (its own, with other capitals, is free)
        let to = if same(bank, to.trim()) { name(to)?.to_string() } else { self.free(version, to)? };
        for more in ["", ".copia", CAPTURES] {
            let [from, to] = [bank, &to].map(|b| keep::beside(&self.bank(version, b), more));
            if from.exists() {
                let done = keep::insist(|| std::fs::rename(&from, &to));
                // (with its new name already, the bank is that one: its copy follows if it can)
                if more.is_empty() {
                    done.map_err(failed("cambiar el nombre"))?;
                }
            }
        }
        Ok(to)
    }

    /// Takes a bank away, to the trash. What it is called there, if there was a file to take.
    pub fn trash(&self, version: &str, bank: &str) -> Result<Option<String>, String> {
        self.put_away(&self.bank(version, bank), bank, version)
    }

    fn put_away(&self, from: &Path, bank: &str, version: &str) -> Result<Option<String>, String> {
        let folder = self.root.join(TRASH);
        std::fs::create_dir_all(&folder).map_err(failed("crear la papelera"))?;
        let mut names = std::iter::once(format!("{bank} ({version})"))
            .chain((2..).map(|n| format!("{bank} ({version}) {n}")));
        let at = |n: &String| folder.join(format!("{n}.{KIND}"));
        let free = names.find(|n| !at(n).exists()).filter(|_| from.exists());
        if let Some(to) = free.as_ref().map(at) {
            keep::insist(|| std::fs::rename(from, &to)).map_err(failed("mover el banco a la papelera"))?;
        }
        for more in [".copia", CAPTURES] {
            let _ = std::fs::remove_file(keep::beside(from, more));
        }
        Ok(free)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        firmware::{tests::synthetic, TOP},
        keep::tests::Dir,
    };

    fn memory(with: u8) -> Memory {
        Memory { start: 0xf0000, bytes: vec![with; TOP - 0xf0000] }
    }
    impl Store {
        /// What the first bank is full of.
        fn keep_first(&self, version: &str) -> u8 {
            keep::open(&self.bank(version, FIRST)).unwrap().0.unwrap().bytes[0]
        }
    }
    fn files() -> Vec<(String, Vec<u8>)> {
        let (json, image) = synthetic(&[0x5a; 100]);
        vec![
            ("a_app.json".into(), json.to_string().into_bytes()),
            ("a_app.bin".into(), image),
            ("editor/index.html".into(), b"hola".to_vec()),
        ]
    }

    #[test]
    fn numbers_go_in_their_order() {
        let mut names = ["alpha15", "alpha9.1", "alpha14.1", "alpha15.1", "alpha13.1"];
        names.sort_by_cached_key(|n| natural(n));
        assert_eq!(names, ["alpha9.1", "alpha13.1", "alpha14.1", "alpha15", "alpha15.1"]);
        assert!(natural("Banco 2") < natural("banco 10"));
    }

    #[test]
    fn a_version_is_there_once_it_is_whole() {
        let dir = Dir::new("store");
        let s = Store::new(dir.0.join("datos")).unwrap();
        s.begin("alpha15", &files()).unwrap();
        assert!(s.versions().is_empty());
        assert!(s.firmware(&Store::half("alpha15")).is_ok());
        s.create(&Store::half("alpha15"), FIRST, &memory(1)).unwrap();
        s.finish("alpha15").unwrap();
        assert_eq!((s.versions(), s.banks("alpha15")), (vec!["alpha15".to_string()], vec![FIRST.to_string()]));
        assert_eq!(s.firmware("alpha15").unwrap().version, "M7.02");
        assert_eq!(s.page("alpha15", "index.html").as_deref(), Some(&b"hola"[..]));
        // (what has just been written may have somebody looking at it: it is waited for)
        #[cfg(unix)]
        {
            use crate::keep::tests::while_taken;
            let is = |name| s.files("alpha15").join(name);
            assert!(while_taken(&is("a_app.bin"), 0, || s.firmware("alpha15")).is_ok());
            assert!(while_taken(&is("editor/index.html"), 0, || s.page("alpha15", "index.html")).is_some());
        }
        for no in ["", "../a_app.bin", "a/../../a_app.bin", "..\\a_app.bin", "C:x", "otra.js", "/etc/passwd"] {
            assert_eq!(s.page("alpha15", no), None, "{no}");
        }
        // another one, given up
        s.begin("alpha16", &files()).unwrap();
        s.give_up("alpha16");
        assert_eq!(s.versions(), ["alpha15"]);
        // the same again: its banks before go to the trash
        s.begin("alpha15", &files()).unwrap();
        s.finish("alpha15").unwrap();
        assert!(s.banks("alpha15").is_empty());
        assert!(dir.0.join("datos/papelera/Principal (alpha15).banco").exists());
        // but not the one that the new one has too
        for has in [3, 3, 4] {
            s.begin("alpha15", &files()).unwrap();
            s.create(&Store::half("alpha15"), FIRST, &memory(has)).unwrap();
            s.finish("alpha15").unwrap();
        }
        assert_eq!((s.keep_first("alpha15"), inside(&dir.0.join("datos/papelera")).len()), (4, 2));
        s.begin("alpha9", &files()).unwrap();
        s.finish("alpha9").unwrap();
        assert_eq!(s.versions(), ["alpha15", "alpha9"]);
        assert!(s.begin("../x", &files()).is_err());
    }

    #[test]
    fn an_installation_cut_short_leaves_one_version_whole() {
        let dir = Dir::new("cut");
        let is = |name: &str| dir.0.join(name);
        let has = |s: &Store| s.keep_first("v");
        let s = Store::new(dir.0.clone()).unwrap();
        s.begin("v", &files()).unwrap();
        s.create(&Store::half("v"), FIRST, &memory(1)).unwrap();
        s.finish("v").unwrap();
        // while it was being put together
        s.begin("v", &files()).unwrap();
        s.create(&Store::half("v"), FIRST, &memory(2)).unwrap();
        let s = Store::new(dir.0.clone()).unwrap();
        assert_eq!((has(&s), is("v.a-medias").exists()), (1, false));
        // between the one that goes and the one that comes
        s.begin("v", &files()).unwrap();
        s.create(&Store::half("v"), FIRST, &memory(2)).unwrap();
        std::fs::rename(is("v"), is("v.antes")).unwrap();
        let s = Store::new(dir.0.clone()).unwrap();
        assert_eq!((has(&s), s.versions()), (1, vec!["v".to_string()]));
        assert!(!is("v.antes").exists() && !is("v.a-medias").exists());
        // (the same, with somebody looking into the folder)
        #[cfg(unix)]
        {
            std::fs::rename(is("v"), is("v.antes")).unwrap();
            let s = crate::keep::tests::while_taken(&dir.0, 0o555, || Store::new(dir.0.clone())).unwrap();
            assert_eq!((has(&s), s.versions()), (1, vec!["v".to_string()]));
        }
        // with the new one there, before the old one is gone
        s.begin("v", &files()).unwrap();
        s.create(&Store::half("v"), FIRST, &memory(2)).unwrap();
        std::fs::rename(is("v"), is("v.antes")).unwrap();
        std::fs::rename(is("v.a-medias"), is("v")).unwrap();
        assert_eq!(s.versions(), ["v"]);
        let s = Store::new(dir.0.clone()).unwrap();
        assert_eq!((has(&s), is("v.antes").exists()), (2, false));
        assert!(is("papelera/Principal (v).banco").exists());
        // (and a file with that ending is none of its business, nor a reason to wait)
        std::fs::write(is("registro.txt.antes"), "x").unwrap();
        let began = std::time::Instant::now();
        Store::new(dir.0.clone()).unwrap();
        assert!(is("registro.txt.antes").exists() && began.elapsed().as_millis() < 500);
    }

    #[test]
    fn banks_come_go_and_change_their_names() {
        let dir = Dir::new("banks");
        let s = Store::new(dir.0.clone()).unwrap();
        s.begin("v", &files()).unwrap();
        s.finish("v").unwrap();
        assert_eq!(s.create("v", " Limpios ", &memory(1)).unwrap(), "Limpios");
        assert!(s.create("v", "LIMPIOS", &memory(1)).unwrap_err().contains("Ya hay"));
        for no in ["", "  ", "a/b", "a:b", "nul", "COM1", "con.banco", ".x", "x.", "a\nb", &"x".repeat(41)] {
            assert!(s.create("v", no, &memory(1)).is_err(), "{no}");
        }
        assert_eq!(s.add("v", "limpios", &memory(2)).unwrap(), "limpios 2");
        assert_eq!(s.add("v", "a/b", &memory(2)).unwrap(), "Banco");
        assert_eq!(s.rename("v", "Banco", "Número 10").unwrap(), "Número 10");
        assert_eq!(s.rename("v", "Limpios", "LIMPIOS").unwrap(), "LIMPIOS");
        assert!(s.rename("v", "LIMPIOS", "limpios 2").is_err());
        assert_eq!(s.banks("v"), ["LIMPIOS", "limpios 2", "Número 10"]);
        assert_eq!(s.trash("v", "LIMPIOS"), Ok(Some("LIMPIOS (v)".into())));
        assert_eq!(s.trash("v", "LIMPIOS"), Ok(None), "no queda nada que llevar");
        s.create("v", "LIMPIOS", &memory(3)).unwrap();
        assert_eq!(s.trash("v", "LIMPIOS"), Ok(Some("LIMPIOS (v) 2".into())));
        assert_eq!(s.banks("v"), ["limpios 2", "Número 10"]);
        assert_eq!(inside(&dir.0.join(TRASH)).len(), 2);
        // (its copy can't follow it: it has its new name all the same)
        let copy = |bank: &str| keep::beside(&s.bank("v", bank), ".copia");
        std::fs::write(copy("Número 10"), "").unwrap();
        std::fs::create_dir_all(copy("Otro").join("algo")).unwrap();
        assert_eq!(s.rename("v", "Número 10", "Otro").unwrap(), "Otro");
        assert_eq!(s.banks("v"), ["limpios 2", "Otro"]);
        // (what a bank's captures still have to give goes with its name, and not to the bin)
        std::fs::write(s.captures_of("v", "Otro"), "x").unwrap();
        s.rename("v", "Otro", "Nuevo").unwrap();
        assert!(s.captures_of("v", "Nuevo").is_file() && !s.captures_of("v", "Otro").exists());
        s.trash("v", "Nuevo").unwrap();
        assert!(!s.captures_of("v", "Nuevo").exists());
        // (a long name leaves room for the number of one more like it)
        let long = "x".repeat(40);
        s.create("v", &long, &memory(1)).unwrap();
        assert_eq!(s.add("v", &long, &memory(1)).unwrap(), format!("{} 2", "x".repeat(36)));
    }

    #[test]
    fn the_captures_there_are_are_those_of_the_app_and_of_the_project() {
        let dir = Dir::new("nams");
        let app = Store::new(dir.0.join("app")).unwrap();
        assert_eq!(app.nams(), [""; 0]);
        for name in ["b 10.nam", "b 9.nam", "A.nam"] {
            app.add_nam(name, name.as_bytes()).unwrap();
        }
        std::fs::write(app.nam("nota.txt"), "").unwrap();
        let project = Store::project(dir.0.join("mine"), dir.0.join("app"));
        project.add_nam("b 9.nam", b"b 9.nam").unwrap();
        project.add_nam("c.nam", b"c").unwrap();
        assert_eq!(app.nams(), ["A.nam", "b 9.nam", "b 10.nam"]);
        assert_eq!(project.nams(), ["A.nam", "b 9.nam", "b 10.nam", "c.nam"]);
        // one that is only listed is the app's too; and another of a name that the app has doesn't take its place
        project.list_nam("d.nam", b"d").unwrap();
        project.list_nam("A.nam", b"otra").unwrap();
        assert_eq!(app.nams(), ["A 2.nam", "A.nam", "b 9.nam", "b 10.nam", "d.nam"]);
        assert_eq!(std::fs::read(app.nam("A.nam")).unwrap(), b"A.nam");
    }
}
