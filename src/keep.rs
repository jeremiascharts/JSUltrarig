// What a pedal has saved (settings, presets, captures) in a file of this computer: a bank. It is
// written while the pedal plays, a moment after the pedal saves something, on a thread of its own.
use crate::firmware::TOP;
use sha2::{Digest, Sha256};
use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError},
    thread::JoinHandle,
    time::Duration,
};

const MAGIC: &[u8; 8] = b"JSURIG\x00\x02";
/// The first of these files, all of them of Alpha 14.1: no start, its memory was always there.
const OLD: &[u8; 8] = b"JSUR141\x01";
const OLD_START: usize = 0xa4000;
/// Between two attempts at a file that something else (an antivirus, a copy) has open.
const RETRY: Duration = Duration::from_millis(150);
const TRIES: usize = 12;
/// And between two times it has been tried all those times.
pub const RETRY_LATER: Duration = Duration::from_secs(3);
/// And at a folder with files that have just been put in it: Windows doesn't rename it while any of
/// them is open, and an antivirus may take a minute to look at them all.
pub const LONG: usize = 400;

/// A pedal's memory: what its flash has from `start`, where its program ends, to `TOP`. That start
/// is all there is to know which layout it has.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    pub start: usize,
    pub bytes: Vec<u8>,
}

/// The file `path` with something more at the end of its name.
pub fn beside(path: &Path, what: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(what);
    name.into()
}

/// Again while it can't be done, for a while.
pub fn insist<T>(what: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    persist(TRIES, what)
}

/// The same, so many times at most.
pub fn persist<T>(tries: usize, mut what: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 1..tries {
        match what() {
            Err(e) if e.kind() != ErrorKind::NotFound => std::thread::sleep(RETRY),
            done => return done,
        }
    }
    what()
}

fn sum(m: &Memory) -> [u8; 32] {
    let start = (m.start as u32).to_le_bytes();
    Sha256::new().chain_update(start).chain_update(&m.bytes).finalize().into()
}

/// None: it isn't one of these files, or it is damaged.
pub fn decode(file: &[u8]) -> Option<Memory> {
    let (start, sum_of, body) = if let Some(f) = file.strip_prefix(OLD) {
        let (sum, body) = f.split_at_checked(32)?;
        (OLD_START, sum, body)
    } else {
        let (start, f) = file.strip_prefix(MAGIC)?.split_first_chunk::<4>()?;
        let (sum, body) = f.split_at_checked(32)?;
        (u32::from_le_bytes(*start) as usize, sum, body)
    };
    if start >= TOP || body.len() != TOP - start {
        return None;
    }
    let m = Memory { start, bytes: body.into() };
    let good = if file.starts_with(OLD) { Sha256::digest(body).into() } else { sum(&m) };
    (sum_of == good).then_some(m)
}

enum File {
    Missing,
    Damaged,
    Good(Memory),
}

fn read(path: &Path) -> Result<File, String> {
    match insist(|| std::fs::read(path)) {
        Ok(f) => Ok(decode(&f).map_or(File::Damaged, File::Good)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(File::Missing),
        Err(e) => Err(format!("No se pudo leer el banco «{}»: {e}", name(path))),
    }
}

/// All of it or nothing: a file beside it, then its name. An antivirus opens what has just been
/// written, and meanwhile it can't be given its name: that alone is tried again. (Written once more, it
/// would be opened once more.)
pub fn put(path: &Path, parts: &[&[u8]]) -> std::io::Result<()> {
    let new = beside(path, ".nuevo");
    insist(|| {
        let mut f = std::fs::File::create(&new)?;
        for p in parts {
            f.write_all(p)?;
        }
        f.sync_all()
    })?;
    insist(|| std::fs::rename(&new, path))
}

/// What a bank is called: its file's name.
fn name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_stem().unwrap_or_default().to_string_lossy()
}

pub fn save(path: &Path, m: &Memory) -> Result<(), String> {
    let (start, sum) = ((m.start as u32).to_le_bytes(), sum(m));
    put(path, &[MAGIC, &start, &sum, &m.bytes]).map_err(|e| match e.kind() {
        ErrorKind::StorageFull => format!("No se pudo guardar el banco «{}»: no queda sitio en el disco", name(path)),
        _ => format!("No se pudo guardar el banco «{}»: {e}", name(path)),
    })
}

/// What an earlier session left, if there was one, and what to say about it. A damaged file is set
/// aside, and the copy of the session before takes its place.
pub fn open(path: &Path) -> Result<(Option<Memory>, String), String> {
    match read(path)? {
        File::Good(m) => return Ok((Some(m), String::new())),
        File::Missing => return Ok((None, String::new())),
        File::Damaged => {}
    }
    let aside = beside(path, ".danado");
    insist(|| std::fs::rename(path, &aside))
        .map_err(|e| format!("El banco «{}» está dañado y no se pudo apartar: {e}", name(path)))?;
    let copy = match read(&beside(path, ".copia")) {
        Ok(File::Good(m)) => Some(m),
        _ => None,
    };
    // (its pedal may have nothing to save today, and the next time there has to be a bank)
    if let Some(m) = &copy {
        let _ = save(path, m);
    }
    let note = format!(
        "El banco estaba dañado: queda aparte como {}. {}",
        aside.file_name().unwrap_or_default().to_string_lossy(),
        if copy.is_some() {
            "Se usa la copia de la sesión anterior."
        } else {
            "Empieza vacío."
        }
    );
    Ok((copy, note))
}

#[derive(Default)]
struct Slot {
    memory: Vec<u8>,
    /// There is something in `memory` to write, or it is being written.
    full: bool,
    working: bool,
    over: bool,
    /// Nobody wants what is left to write.
    vain: bool,
    saves: usize,
    error: Option<String>,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    news: Condvar,
    /// Where to. Whoever writes has it meanwhile.
    path: Mutex<PathBuf>,
}

fn lock(s: &Shared) -> MutexGuard<'_, Slot> {
    s.slot.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Keeper {
    shared: Arc<Shared>,
    start: usize,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Keeper {
    /// Keeps in `path` a memory that begins at `start`. `tell`: says what goes wrong, when it does, and
    /// that it is all right again.
    pub fn new(path: &Path, start: usize, tell: impl Fn(Result<&str, &str>) + Send + 'static) -> Self {
        let shared = Arc::new(Shared { path: Mutex::new(path.into()), ..Default::default() });
        let its = shared.clone();
        let thread = std::thread::Builder::new()
            .name("guardado".into())
            .spawn(move || run(&its, start, tell));
        if let Err(e) = &thread {
            lock(&shared).error = Some(format!("No se podrán guardar los presets: {e}"));
        }
        Self {
            shared,
            start,
            thread: Mutex::new(thread.ok()),
        }
    }

    /// Takes a copy to write. It doesn't wait, unless it is told to: false, it was busy.
    pub fn take(&self, memory: &[u8], wait: bool) -> bool {
        let mut s = match self.shared.slot.try_lock() {
            Ok(s) => s,
            Err(TryLockError::WouldBlock) if !wait => return false,
            Err(_) => lock(&self.shared),
        };
        s.memory.clear();
        s.memory.extend_from_slice(memory);
        s.full = true;
        self.shared.news.notify_one();
        true
    }

    /// All it was given is written.
    pub fn settled(&self) -> bool {
        let s = lock(&self.shared);
        !s.full && !s.working && s.error.is_none()
    }

    /// Its file goes somewhere else: `how` moves it, while nobody writes it, and says where.
    pub fn move_to(&self, how: impl FnOnce(&Path) -> Result<PathBuf, String>) -> Result<(), String> {
        let mut path = self.shared.path.lock().unwrap_or_else(PoisonError::into_inner);
        *path = how(&path)?;
        Ok(())
    }

    /// Everything it was given is written. How many times it wrote, or why it couldn't.
    pub fn finish(&self) -> Result<usize, String> {
        lock(&self.shared).over = true;
        self.shared.news.notify_one();
        let thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(t) = thread {
            let _ = t.join();
        }
        let s = lock(&self.shared);
        s.error.clone().map_or(Ok(s.saves), Err)
    }

    /// What it couldn't write when it finished, once more. What there is to say of it.
    pub fn again(&self) -> Result<String, String> {
        let bytes = lock(&self.shared).memory.clone();
        let path = self.shared.path.lock().unwrap_or_else(PoisonError::into_inner);
        save(&path, &Memory { start: self.start, bytes })?;
        lock(&self.shared).error = None;
        Ok(written(&path))
    }

    /// Nobody wants what it couldn't write.
    pub fn forget(&self) {
        lock(&self.shared).vain = true;
    }
    pub fn in_vain(&self) -> bool {
        lock(&self.shared).vain
    }
}

fn written(path: &Path) -> String {
    format!("Ya está guardado el banco «{}».", name(path))
}

impl Drop for Keeper {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn run(shared: &Shared, start: usize, tell: impl Fn(Result<&str, &str>)) {
    let mut m = Memory { start, bytes: Vec::new() };
    let mut first = true;
    loop {
        let mut s = lock(shared);
        while !s.full && !s.over {
            s = shared.news.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        if !s.full {
            return;
        }
        std::mem::swap(&mut s.memory, &mut m.bytes);
        (s.full, s.working) = (false, true);
        drop(s);
        let path = shared.path.lock().unwrap_or_else(PoisonError::into_inner);
        // (what the session before left, once this one changes it)
        if std::mem::take(&mut first) && path.exists() {
            let _ = insist(|| std::fs::copy(&*path, beside(&path, ".copia")));
        }
        let result = save(&path, &m);
        let done = written(&path);
        drop(path);
        let mut s = lock(shared);
        s.working = false;
        match result {
            Ok(()) => {
                s.saves += 1;
                if s.error.take().is_some() {
                    drop(s);
                    tell(Ok(&done));
                }
            }
            Err(e) => {
                s.error = Some(e.clone());
                drop(s);
                tell(Err(&format!("{e}. Se sigue intentando: no cierres la app.")));
                s = lock(shared);
                if !s.full {
                    // (once more with the same, unless there is something newer by then. If it is over,
                    // that is `again`'s)
                    s.full = !s.over;
                    std::mem::swap(&mut s.memory, &mut m.bytes);
                    let _ = shared.news.wait_timeout_while(s, RETRY_LATER, |s| !s.over);
                }
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Dir(pub PathBuf);
    impl Dir {
        pub fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("jsur-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// What `run` gives while somebody else has that file, or that folder, for a moment: `mode` is what
    /// can be done with it meanwhile.
    #[cfg(unix)]
    pub fn while_taken<T>(path: &Path, mode: u32, run: impl FnOnce() -> T) -> T {
        use std::os::unix::fs::PermissionsExt;
        let let_it = |mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        let_it(mode);
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(2 * RETRY);
                let_it(0o755);
            });
            run()
        })
    }
    const START: usize = 0xb0000;
    fn memory(seed: usize) -> Memory {
        let bytes = (0..TOP - START).map(|i| (i * seed % 251) as u8).collect();
        Memory { start: START, bytes }
    }
    fn kept(path: &Path) -> Option<Memory> {
        match read(path).unwrap() {
            File::Good(m) => Some(m),
            _ => None,
        }
    }

    #[test]
    fn a_damaged_file_is_set_aside_and_the_copy_takes_its_place() {
        let dir = Dir::new("open");
        let path = dir.0.join("a.banco");
        assert!(open(&path).unwrap() == (None, String::new()));
        save(&path, &memory(1)).unwrap();
        assert!(open(&path).unwrap() == (Some(memory(1)), String::new()));
        let file = std::fs::read(&path).unwrap();
        let but = |at: usize| {
            let mut f = file.clone();
            f[at] ^= 1;
            f
        };
        // (its last byte, its start, its version; nothing; a part)
        for bad in [&but(file.len() - 1)[..], &but(9), &but(7), b"", &file[..100]] {
            std::fs::write(&path, bad).unwrap();
            let (m, note) = open(&path).unwrap();
            assert!(m.is_none() && note.contains("vacío"), "{note}");
            assert!(!path.exists());
            assert_eq!(std::fs::read(beside(&path, ".danado")).unwrap(), bad);
        }
        save(&beside(&path, ".copia"), &memory(2)).unwrap();
        std::fs::write(&path, b"roto").unwrap();
        let (m, note) = open(&path).unwrap();
        assert!(m == Some(memory(2)) && note.contains("copia"), "{note}");
        // (and there it is the next time, with nothing to say)
        assert!(open(&path).unwrap() == (Some(memory(2)), String::new()));
    }

    /// An antivirus opens each file that has just been written, and until it has seen it, it can't be
    /// given its name. (Here a folder has that name, for a moment.) Nor is it written again: it would be
    /// opened again, and so for ever.
    #[test]
    fn what_is_written_waits_for_its_name_as_it_is() {
        let dir = Dir::new("nombre");
        let path = dir.0.join("a.banco");
        std::fs::create_dir(&path).unwrap();
        let written = || std::fs::read(beside(&path, ".nuevo")).ok().filter(|f| f == b"uno, dos");
        std::thread::scope(|s| {
            let put = s.spawn(|| put(&path, &[b"uno, ", b"dos"]));
            while written().is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::fs::write(beside(&path, ".nuevo"), b"visto").unwrap();
            std::thread::sleep(3 * RETRY);
            assert!(!put.is_finished() && written().is_none(), "se ha escrito otra vez");
            std::fs::remove_dir(&path).unwrap();
            put.join().unwrap().unwrap();
        });
        assert_eq!(std::fs::read(&path).unwrap(), b"visto");
    }

    #[test]
    fn the_first_of_these_files_are_still_read() {
        let bytes: Vec<u8> = (0..TOP - OLD_START).map(|i| (i % 7) as u8).collect();
        let file = [&OLD[..], &Sha256::digest(&bytes), &bytes].concat();
        assert!(decode(&file) == Some(Memory { start: OLD_START, bytes }));
        assert!(decode(&file[..file.len() - 1]).is_none());
        let mut bad = file;
        bad[50] ^= 1;
        assert!(decode(&bad).is_none());
    }

    #[test]
    fn it_writes_what_it_is_given_and_leaves_a_copy_of_the_session_before() {
        let dir = Dir::new("keep");
        let path = dir.0.join("a.banco");
        let keeper = Keeper::new(&path, START, |e| panic!("{e:?}"));
        assert_eq!(keeper.finish(), Ok(0));
        assert!(!path.exists());
        for session in 1..=2 {
            let keeper = Keeper::new(&path, START, |e| panic!("{e:?}"));
            for i in 1..=3 {
                assert!(keeper.take(&memory(10 * session + i).bytes, true));
            }
            assert!(keeper.finish().unwrap() >= 1);
            assert!(kept(&path) == Some(memory(10 * session + 3)));
        }
        assert!(kept(&beside(&path, ".copia")) == Some(memory(13)));
        assert!(!beside(&path, ".nuevo").exists());
    }

    #[test]
    fn its_file_can_change_its_name_while_it_is_used() {
        let dir = Dir::new("move");
        let [one, two] = ["uno.banco", "dos.banco"].map(|n| dir.0.join(n));
        let keeper = Keeper::new(&one, START, |e| panic!("{e:?}"));
        keeper.take(&memory(1).bytes, true);
        while !keeper.settled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(kept(&one) == Some(memory(1)));
        assert_eq!(keeper.move_to(|_| Err("no".into())), Err("no".into()));
        keeper
            .move_to(|from| {
                assert_eq!(from, one);
                std::fs::rename(from, &two).unwrap();
                Ok(two.clone())
            })
            .unwrap();
        keeper.take(&memory(2).bytes, true);
        assert!(keeper.finish().is_ok());
        assert!(!one.exists() && kept(&two) == Some(memory(2)));
    }

    #[test]
    fn it_says_when_it_can_not_write() {
        let dir = Dir::new("fail");
        let path = dir.0.join("falta").join("a.banco");
        let (told, heard) = std::sync::mpsc::channel();
        let keeper = Keeper::new(&path, START, move |e| told.send(format!("{e:?}")).unwrap());
        keeper.take(&memory(1).bytes, true);
        assert!(heard.recv().unwrap().starts_with("Err(\"No se pudo guardar"));
        assert!(!keeper.settled());
        // what it was given is not lost when it ends, and it does once it can
        assert!(keeper.take(&memory(2).bytes, true));
        assert!(keeper.finish().is_err() && keeper.again().is_err() && !keeper.settled());
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        assert_eq!(keeper.again(), Ok("Ya está guardado el banco «a».".into()));
        assert!(kept(&path) == Some(memory(2)) && keeper.settled());
        // by itself, while it isn't over
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        let (told, heard) = std::sync::mpsc::channel();
        let keeper = Keeper::new(&path, START, move |e| told.send(format!("{e:?}")).unwrap());
        keeper.take(&memory(1).bytes, true);
        assert!(heard.recv().unwrap().starts_with("Err"));
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        keeper.take(&memory(3).bytes, true);
        assert_eq!(heard.recv().unwrap(), "Ok(\"Ya está guardado el banco «a».\")");
        assert!(keeper.finish().is_ok());
        assert!(kept(&path) == Some(memory(3)));
    }
}
