// UltraRig goes into the app as it does into a pedal: its official packages are downloaded, or
// taken from this computer, tried in a pedal that nobody hears, and kept with a copy of the banks
// of the version before. That version stays as it was, to go back to it. One that was there already
// goes on with its own banks; and if with these other files it can't, it isn't installed, because
// there would be nothing to go back to.
use super::*;
use crate::{
    keep::Memory,
    packages,
    rig::Rig,
    store,
};
use pedals::{blank, carry, fit};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Where the packages wait to be read.
const ENTRY: &str = ".entrada";
/// What JS UltraRig Virtual 0.7.0 kept, all of it in one bank.
const BEFORE: &str = "JS-UltraRig.flash";

impl App {
    /// The installation begins, on a thread of its own. `web`: what its author publishes; or else,
    /// what was uploaded.
    pub fn install(&'static self, web: bool) -> Result<(), String> {
        let stop: Arc<AtomicBool> = Arc::default();
        let mut s = self.lock();
        if s.job.is_some() {
            return Err("Ya se está instalando.".into());
        }
        s.error.clear();
        s.job = Some(Job { text: "Preparando…".into(), part: 0., stop: stop.clone(), asks: false });
        self.tell(&mut s);
        let run = move || {
            let work = catch_unwind(AssertUnwindSafe(|| self.put_in(web, &stop)));
            let done = work.unwrap_or_else(|_| Err("Algo falló al instalar. Vuelve a intentarlo.".into()));
            self.forget_uploads();
            let mut s = self.lock();
            s.job = None;
            let wrong = done.err().filter(|_| !stop.load(Relaxed)).unwrap_or_default();
            let shown = s.firmware.is_none(); // (on the screen that asks for it)
            s.error = if shown { wrong.clone() } else { String::new() };
            self.tell(&mut s);
            drop(s);
            if shown {
                self.log(&wrong);
            } else {
                self.fail(&wrong);
            }
        };
        let thread = std::thread::Builder::new().name("instalar".into()).stack_size(8 << 20);
        if let Err(e) = thread.spawn(run) {
            s.job = None;
            return Err(format!("El sistema no deja empezar: {e}"));
        }
        Ok(())
    }

    /// The page says that nothing is left unsaved: the new version can take the pedals.
    pub fn go_on(&self) {
        let mut s = self.lock();
        if let Some(job) = &mut s.job {
            job.asks = false;
        }
        self.tell(&mut s);
    }

    /// Until then. With no page there is nobody to ask, nor anything unsaved.
    fn let_go(&self, stop: &AtomicBool) -> Result<(), String> {
        let mut s = self.lock();
        if let Some(job) = &mut s.job {
            job.asks = true;
        }
        self.tell(&mut s);
        while s.page != 0 && s.job.as_ref().is_some_and(|j| j.asks) {
            if stop.load(Relaxed) {
                return Err("Detenido.".into());
            }
            s = self.wait(s);
        }
        Ok(())
    }

    pub fn stop_install(&self) {
        let mut s = self.lock();
        if let Some(job) = &mut s.job {
            job.stop.store(true, Relaxed);
            job.text = "Cancelando…".into(); // (a connection that says nothing is given up after a while)
        }
        self.tell(&mut s);
    }

    /// A file for the installation to come. `first`: those of another time go.
    pub fn upload(&self, name: &str, first: bool) -> Result<std::fs::File, String> {
        if self.lock().job.is_some() {
            return Err("Ya se está instalando.".into());
        }
        if first {
            self.forget_uploads();
        }
        let folder = self.store.file(ENTRY);
        let name: String = name.chars().filter(|c| c.is_alphanumeric() || " .-_()".contains(*c)).collect();
        let name = Some(name.trim_matches(['.', ' '])).filter(|n| !n.is_empty()).unwrap_or("paquete");
        keep::insist(|| std::fs::create_dir_all(&folder).and_then(|()| std::fs::File::create(folder.join(name))))
            .map_err(|e| format!("No se pudo copiar {name}: {e}"))
    }

    pub(super) fn forget_uploads(&self) {
        let _ = std::fs::remove_dir_all(self.store.file(ENTRY));
    }

    fn put_in(&'static self, web: bool, stop: &Arc<AtomicBool>) -> Result<(), String> {
        let step = |text: &str, part: f64| {
            if stop.load(Relaxed) {
                return Err(String::from("Detenido."));
            }
            let mut s = self.lock();
            if let Some(job) = &mut s.job {
                (job.text, job.part) = (text.into(), part);
            }
            self.tell(&mut s);
            Ok(())
        };
        let folder = self.store.file(ENTRY);
        let (mut sum, mut called) = (String::new(), None);
        if web {
            step("Buscando la última versión…", 0.01)?;
            let new = releases::newest()?;
            self.forget_uploads();
            keep::insist(|| std::fs::create_dir_all(&folder))
                .map_err(|e| format!("No se pudo crear la carpeta: {e}"))?;
            let (label, all) = (releases::label(&new.name), new.size().max(1) as f64);
            new.download(&folder, &|had| {
                let had = had as f64;
                let text = format!("Descargando UltraRig {label}: {:.0} de {:.0} MB", had / 1e6, all / 1e6);
                step(&text, 0.02 + 0.7 * had / all)
            })?;
            sum = new.sum();
            called = Some(new.name); // (what news are compared with: its page may say something else)
        }
        step("Leyendo el paquete…", 0.72)?;
        let entries = std::fs::read_dir(&folder).into_iter().flatten();
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
        paths.sort();
        let found = packages::read(&paths, !web)?;
        let (version, firmware) = (called.unwrap_or_else(|| found.name()), found.firmware()?);

        step("Encendiendo UltraRig por primera vez…", 0.8)?;
        let s = self.lock();
        let (in_use, was) = (s.firmware.is_some(), s.settings.version.clone());
        drop(s);
        // whose banks it gets: its own, or those of the one in use
        let again = self.store.versions().contains(&version);
        let from = if again { &version } else { &was };
        // (None: there is none, or it is damaged and that is why another one is installed)
        let source = self.store.firmware(from).ok();
        // (their names say it best: one day the program may be numbered in some other way)
        let older = match (releases::order(&version), releases::order(from), &source) {
            (Some(new), Some(had), _) => new < had,
            (_, _, Some(f)) => packages::number(&firmware.version) < packages::number(&f.version),
            _ => false,
        };
        // one bank is enough to know whether the new version understands them: the one with most in it
        let read = |bank: &String| keep::decode(&keep::insist(|| std::fs::read(self.store.bank(from, bank))).ok()?);
        let full = |m: &Memory| m.bytes.iter().filter(|b| **b != 0xff).count();
        let kept = self.store.banks(from).iter().filter_map(read).max_by_key(full);
        let mut sample = None;
        let mut empty = "";
        match kept.map(|kept| (carry(kept.clone(), firmware.memory), kept)) {
            _ if older && !again && !was.is_empty() => empty = "es anterior a la que tenías",
            Some((Err(_), _)) => empty = "guarda los presets en otro sitio",
            Some((Ok(new), kept)) => {
                let had = source.as_ref().and_then(|f| {
                    Rig::start(f, Some(&kept.bytes), stop.clone()).and_then(|mut r| r.finds()).ok()
                });
                sample = had.map(|had| (new, had));
            }
            None => {}
        }
        // (with nothing in it: one with presets loads the last of them by itself, at any moment)
        let mut rig = Rig::start(&firmware, None, stop.clone())?;
        if rig.command("INFO")?.contains("healthy=0") {
            return Err("Esta versión de UltraRig arranca con un fallo, así que no se ha instalado.".into());
        }
        // (it is only to be shown)
        let delay = rig.delay().inspect_err(|e| self.log(&format!("Retardo de {version}: {e}"))).unwrap_or(0);
        drop(rig);
        let mut memory = None;
        if let Some((new, had)) = sample {
            let now = Rig::start(&firmware, Some(&new.bytes), stop.clone()).and_then(|mut r| r.finds());
            // (it may bring some of its own)
            if now.is_ok_and(|now| now.iter().zip(&had).all(|(now, had)| now >= had)) {
                memory = Some(new.bytes);
            } else {
                empty = "no reconoce tus presets";
            }
        }
        // and as the pedals will be switched on, with what they will have in it, until it plays
        step("Comprobando que suena…", 0.87)?;
        let on = Rig::power_on(&firmware, memory.as_deref(), stop.clone()).and_then(|mut r| r.go_live(None));
        on.map_err(|e| {
            let label = releases::label(&version);
            format!("UltraRig {label} todavía no funciona en esta app, así que no se ha instalado. {e}")
        })?;
        if again && in_use && !empty.is_empty() {
            return Err(format!(
                "Con estos archivos, UltraRig {} {empty}. No se han instalado, y todo sigue como estaba.",
                releases::label(&version)
            ));
        }

        step("Guardándola en la app…", 0.92)?;
        self.store.begin(&version, &found.files())?;
        if in_use {
            self.let_go(stop).inspect_err(|_| self.store.give_up(&version))?;
        }
        let from = Some(&from[..]).filter(|_| empty.is_empty());
        let done = self.move_banks(&version, firmware.memory, from);
        if done.is_err() {
            self.store.give_up(&version);
        }
        let mut s = self.lock();
        if done.is_ok() {
            s.settings.versions.insert(version.clone(), settings::Known { delay, sum });
            s.again += usize::from(again);
            s.news = None;
        }
        drop(s);
        self.use_one(if done.is_ok() { &version } else { &was }, &was)?;
        if done.is_ok() && !was.is_empty() {
            let [new, old] = [&version, &was].map(|v| releases::label(v));
            self.note(&if again && !empty.is_empty() {
                // (it was damaged, so nobody could use them where they were)
                format!(
                    "UltraRig {new} {empty}, así que empieza con un banco vacío. Los que tenía están \
                     en la carpeta «papelera» de los datos."
                )
            } else if was == version {
                format!("UltraRig {new} se ha instalado otra vez, con tus bancos.")
            } else if empty.is_empty() {
                let whose = if again { "los bancos que tenía" } else { "tus bancos" };
                format!("Ya tienes UltraRig {new}, con {whose}. En Ajustes puedes volver a {old}.")
            } else {
                format!(
                    "UltraRig {new} {empty}, así que empieza con un banco vacío. Los tuyos siguen en \
                     {old}: puedes volver a ella en Ajustes."
                )
            });
        }
        done
    }

    /// The new version gets the banks of the one it comes `from`, and it is all there. From here on it
    /// isn't stopped: it is a moment.
    fn move_banks(&'static self, version: &str, start: usize, from: Option<&str>) -> Result<(), String> {
        let half = Store::half(version);
        self.all_off()?;
        let mut some = false;
        for (from, bank) in from.iter().flat_map(|v| self.store.banks(v).into_iter().map(move |b| (v, b))) {
            let (memory, note) = keep::open(&self.store.bank(from, &bank))?;
            self.fail(&note);
            if let Some(m) = memory {
                // (a file had that name: there is nothing to check in it)
                keep::save(&self.store.bank(&half, &bank), &carry(m, start)?)?;
                // (and the captures that it still has to give)
                let _ = std::fs::copy(self.store.captures_of(from, &bank), self.store.captures_of(&half, &bank));
                some = true;
            }
        }
        if !some {
            self.store.create(&half, store::FIRST, &self.before(start).unwrap_or_else(|| blank(start)))?;
        }
        self.store.finish(version)
    }

    /// What the program before this one left beside it, for the first installation.
    fn before(&self, start: usize) -> Option<Memory> {
        if !self.lock().installed.is_empty() {
            return None;
        }
        // (the program and its folder are called the same: beside either of them)
        let read = |f: &Path| keep::insist(|| std::fs::read(f.join(BEFORE))).ok();
        let file = self.folder.ancestors().take(2).find_map(read)?;
        let memory = keep::decode(&file).and_then(|m| fit(m, start).ok());
        if memory.is_none() {
            self.fail(&format!("{BEFORE} está dañado o incompleto, así que empiezas con un banco vacío."));
        }
        memory
    }

    // ---- The versions there are

    /// Is there a newer one, or the same with other files?
    pub fn look_for_news(&self) -> Result<bool, String> {
        let new = releases::newest()?;
        let mut s = self.lock();
        let newest = s.installed.iter().filter_map(|v| releases::order(v)).max();
        let changed = s.settings.versions.get(&new.name).is_some_and(|k| !k.sum.is_empty() && k.sum != new.sum());
        let there = s.installed.contains(&new.name);
        let is = if there { changed } else { releases::order(&new.name) > newest };
        s.news = is.then_some(new);
        s.settings.looked = seconds();
        self.keep(&mut s);
        Ok(is)
    }

    pub fn set_check(&self, on: bool) {
        let mut s = self.lock();
        s.settings.check = on;
        self.keep(&mut s);
    }

    /// Goes on with another of those installed, and with its banks as they were left.
    pub fn go_to(&'static self, version: &str) -> Result<(), String> {
        let s = self.lock();
        if s.job.is_some() {
            return Err("Espera a que termine la instalación.".into());
        }
        if s.settings.version == version {
            return Ok(());
        }
        let was = s.settings.version.clone();
        drop(s);
        // (if a bank takes too long to be written, those that are off come back)
        self.all_off().or_else(|e| self.use_version(&was).and(Err(e)))?;
        self.use_one(version, &was)
    }

    /// That version from now on; or if it can't be, the one before.
    fn use_one(&'static self, version: &str, was: &str) -> Result<(), String> {
        if version.is_empty() {
            return Ok(());
        }
        self.use_version(version).inspect_err(|_| {
            if version != was && !was.is_empty() {
                let _ = self.use_version(was);
            }
        })
    }
}
