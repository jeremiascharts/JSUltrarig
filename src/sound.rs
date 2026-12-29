// What is played through: the sound card that was chosen, or none. Its thread is always at work, so
// a change of card, or one that is unplugged, never stops the pedals.
use crate::live::{self, LINK};

/// A Mac's own microphone and speakers, or what is chosen in its settings, joined in one card. It isn't
/// the one the app begins with: one beside the other, they howl.
pub const OWN: &str = "Entrada y salida del Mac (usa auriculares)";

/// What a card fails with when the Mac won't let the program hear: the page knows it by this.
pub const DEAF: &str = "macOS no deja que JS UltraRig oiga la guitarra. Actívalo en Ajustes del Sistema, \
                        «Privacidad y seguridad», «Micrófono», y abre la app otra vez.";

/// Where a Mac says who may hear.
pub fn privacy() {
    let at = "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";
    if std::process::Command::new("open").arg(at).spawn().is_err() {
        LINK.note("No se pudieron abrir los Ajustes del Sistema.");
    }
}

/// Channels from 0; `buffer` in frames, 0 for what the driver says.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    pub card: String,
    pub input: usize,
    /// The first of the two.
    pub output: usize,
    pub buffer: usize,
    /// It is a multi-effects of one's own: whether it gives back what it is given is tried first, as with a pedal.
    pub unit: bool,
}

/// What an open card is like.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Has {
    pub inputs: Vec<String>,
    /// Its outputs, two by two.
    pub outputs: Vec<String>,
    /// The frames it really plays with.
    pub buffer: usize,
}

impl Has {
    pub fn new(inputs: Vec<String>, outputs: Vec<String>) -> Self {
        let input = |(i, name): (usize, &String)| match &name[..] {
            "" => format!("Entrada {}", i + 1),
            name => format!("{}: {name}", i + 1),
        };
        let pair = |(i, two): (usize, &[String])| match two {
            [l, r] if !l.is_empty() && !r.is_empty() => format!("{} y {}: {l}, {r}", 2 * i + 1, 2 * i + 2),
            _ => format!("Salidas {} y {}", 2 * i + 1, 2 * i + 2),
        };
        Self {
            inputs: inputs.iter().enumerate().map(input).collect(),
            outputs: outputs.chunks_exact(2).enumerate().map(pair).collect(),
            buffer: 0,
        }
    }
    /// What there may be in a card that can't be asked: enough for `choice` to be there.
    pub fn guess(choice: &Choice) -> Self {
        let n = (choice.output / 2 + 1).max(1) * 2;
        Self::new(vec![String::new(); (choice.input + 1).max(2)], vec![String::new(); n])
    }
}

/// How the sound is.
#[derive(Debug, Clone, PartialEq)]
pub enum Now {
    /// No card was chosen.
    Off,
    Starting,
    On(Has),
    Error(String),
}

/// Whoever says what to play through, and wants to know how it goes.
pub trait Owner: Sync {
    /// What to play through, the reserve to begin with, and which time it is that this changes.
    fn wanted(&self) -> (Choice, usize, usize);
    /// `wanted` would say another number, or this is the end.
    fn changed(&self, since: usize) -> bool;
    fn over(&self) -> bool;
    fn tell(&self, now: Now);
    /// A card is about to be opened. An error: it isn't to be, and why. (Or it is by another input.)
    fn may_open(&self, choice: &mut Choice) -> Result<(), String>;
    /// A session with a card has ended, and `LINK` still has its figures.
    fn played(&self, choice: &Choice);
}

/// Until its owner says that it is over.
pub fn run(owner: &dyn Owner) {
    while !owner.over() {
        let (mut choice, reserve, since) = owner.wanted();
        let stop = || owner.changed(since);
        if choice.card.is_empty() {
            owner.tell(Now::Off);
            live::no_card(&LINK, guitar(), stop);
            continue;
        }
        owner.tell(Now::Starting);
        let played = owner.may_open(&mut choice).and_then(|()| {
            let played = asio::play(&choice, reserve, &stop, &|has| owner.tell(Now::On(has.clone())));
            owner.played(&choice);
            played
        });
        if let Err(e) = played {
            owner.tell(Now::Error(e));
            live::no_card(&LINK, guitar(), stop);
        }
    }
}

#[cfg(simulated)]
#[path = "asio.rs"]
pub mod asio;
#[cfg(all(windows, not(simulated)))]
#[path = "asio.rs"]
mod driver;

/// The cards with an ASIO driver, and a pedal, which has none.
#[cfg(all(windows, not(simulated)))]
pub mod asio {
    use super::{card, driver, Choice, Has};
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    /// What plays, or did the last time, has a driver.
    static HAS: AtomicBool = AtomicBool::new(true);

    pub use super::card::pedal;

    pub fn list() -> Vec<String> {
        driver::list().into_iter().chain(card::pedal()).collect()
    }
    pub fn panel() {
        if HAS.load(Relaxed) { driver::panel() } else { card::panel() }
    }
    pub fn play(
        choice: &Choice,
        reserve: usize,
        stop: &(dyn Fn() -> bool + Sync),
        tell: &(dyn Fn(&Has) + Sync),
    ) -> Result<(), String> {
        // shortcut: only `card.rs` tries for an echo, so a multi-effects with ASIO isn't tried (the pedals have no
        // ASIO today); when one howls in Windows, try it in `asio.rs` too.
        let has = driver::list().contains(&choice.card);
        HAS.store(has, Relaxed);
        (if has { driver::play } else { card::play })(choice, reserve, stop, tell)
    }
    pub fn report() -> String {
        if HAS.load(Relaxed) { driver::report() } else { card::report() }
    }
}

#[cfg(any(windows, simulated))]
fn guitar() -> &'static [i32] {
    &[]
}

#[cfg(all(any(windows, target_os = "macos"), not(simulated)))]
#[path = "card.rs"]
pub mod card;

/// Where there is no ASIO: a Mac's cards, or one that plays a file to nobody, at its pace, for the
/// program to be looked at (`main`: with a folder to look at).
#[cfg(not(any(windows, simulated)))]
pub mod asio {
    use super::{Choice, Has};
    use crate::live::{self, LINK};

    #[cfg(target_os = "macos")]
    use super::card as its;
    #[cfg(target_os = "macos")]
    fn looked_at() -> bool {
        // (the tests never touch a real card: one with a way in would be opened, and heard)
        cfg!(test) || std::env::args_os().nth(1).is_some_and(|what| what != "--plugin")
    }

    const NAME: &str = "Guitarra de prueba";
    pub fn list() -> Vec<String> {
        #[cfg(target_os = "macos")]
        if !looked_at() {
            return its::list();
        }
        vec![NAME.into()]
    }
    /// (`PEDALERA`: that one is a pedal, whose MIDI there is.)
    pub fn pedal() -> Option<String> {
        #[cfg(target_os = "macos")]
        if !looked_at() {
            return its::pedal();
        }
        std::env::var_os("PEDALERA").map(|_| NAME.into())
    }
    pub fn panel() {
        #[cfg(target_os = "macos")]
        if !looked_at() {
            return its::panel();
        }
        LINK.note("Esta tarjeta no tiene un panel propio.");
    }
    pub fn play(
        choice: &Choice,
        _reserve: usize,
        stop: &(dyn Fn() -> bool + Sync),
        tell: &(dyn Fn(&Has) + Sync),
    ) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        if !looked_at() {
            return its::play(choice, _reserve, stop, tell);
        }
        if choice.card != NAME {
            return Err(format!("«{}» ya no está en este equipo. Elige otra tarjeta.", choice.card));
        }
        let mut has = Has::new(vec!["Guitarra".into(), String::new()], vec!["Nada".into(); 2]);
        has.buffer = 240;
        tell(&has);
        live::no_card(&LINK, super::guitar(), stop);
        Ok(())
    }
    pub fn report() -> String {
        #[cfg(target_os = "macos")]
        if !looked_at() {
            return its::report();
        }
        String::new()
    }
}

/// The file that stands for a guitar: `GUITARRA`, a WAV.
#[cfg(not(any(windows, simulated)))]
fn guitar() -> &'static [i32] {
    static IT: std::sync::OnceLock<Vec<i32>> = std::sync::OnceLock::new();
    IT.get_or_init(|| {
        let file = std::env::var_os("GUITARRA").and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
        crate::wav::decode(&file).unwrap_or_default().chunks_exact(2).map(|f| f[0]).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_have_a_name_always() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let has = Has::new(names(&["Mic/Line 1", ""]), names(&["Monitor L", "Monitor R", "", "x", "sola"]));
        assert_eq!(has.inputs, ["1: Mic/Line 1", "Entrada 2"]);
        assert_eq!(has.outputs, ["1 y 2: Monitor L, Monitor R", "Salidas 3 y 4"]);
        let has = Has::guess(&Choice { input: 3, output: 2, ..Default::default() });
        assert_eq!((has.inputs.len(), has.outputs.len()), (4, 2));
        let has = Has::guess(&Choice::default());
        assert_eq!((has.inputs.len(), has.outputs.len()), (2, 1));
    }
}
