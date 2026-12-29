// UltraRig's own editor, which is a web page, with an emulated pedal at the other end of its serial
// port. The page is the one of the version installed, as its author publishes it; the one served
// before it (`ui/editor.html`) gives it that serial port.
use crate::{
    http::{self, Talk, Then},
    port::Port,
};
use std::{io::Result, time::Duration};

/// How often somebody who waits is looked at: it may have gone.
const LOOK: Duration = Duration::from_millis(250);
/// How long the answer about the pedal waits for news.
const NEWS: Duration = Duration::from_secs(20);
/// How long a console waits for its page if their connection is cut, in looks: it is the time that
/// the computer is awake that counts.
const BACK: usize = if cfg!(test) { 6 } else { 80 };
/// What the page sends at a time, at most.
const BODY: usize = 256 << 10;
/// What says nothing, and the page leaves out (`ui/editor.html`). A console's connection begins with
/// it: before macOS 26, WebKit doesn't tell the page that it is there until something comes, and a
/// pedal waits to be asked. And one of them follows whatever is said: now and then, WebKit keeps a
/// part that comes right after another until there is more.
const BLANK: [u8; 1024] = [0; 1024];
/// How long nothing else is said before that one goes.
const SOON: Duration = Duration::from_millis(10);

/// Serves the editor of the pedal number `n` (from 0), from now until the program ends. `page`: a
/// file of the page, by its name. Its address.
pub fn start(
    n: usize,
    key: &str,
    port: &'static Port,
    page: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> std::result::Result<String, String> {
    // (each pedal its own port: what its page remembers, it alone does)
    let first = 48_200 + 10 * n as u16;
    http::serve("editor", first..first + 10, key, true, move |t| answer(t, port, &page))
}

fn kind(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or_default() {
        "html" => http::PAGE,
        "js" | "mjs" => http::SCRIPT,
        "css" => http::STYLE,
        "json" => http::JSON,
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn answer(t: &mut Talk, port: &Port, page: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Then> {
    let (method, path) = (t.method.clone(), t.path.clone());
    match (&method[..], &path[..]) {
        ("GET", "") => t.ok(http::PAGE, include_bytes!("ui/editor.html"))?,
        // the pedal's console: what it says, for as long as it lasts
        ("GET", "serial") => {
            // (`got`: it was cut, and that is how much it has)
            let user = match (t.number("user"), t.number("got")) {
                (Some(user), Some(got)) => port.resume(user, got),
                _ => port.open(),
            };
            match user {
                Some(user) => {
                    listen(t, port, user);
                    return Ok(Then::Close);
                }
                None => t.answer("503 Service Unavailable", http::TEXT, b"")?,
            }
        }
        // and what it is told
        ("POST", "serial") => {
            let (user, at, bytes) = (t.number("user"), t.number("at"), t.body(BODY)?);
            let sent = user.is_some_and(|user| port.send(user, at, &bytes));
            t.answer(if sent { "200 OK" } else { "410 Gone" }, http::TEXT, b"")?
        }
        // it is closed on purpose
        ("DELETE", "serial") => {
            port.close(t.number("user").unwrap_or(0));
            t.ok(http::TEXT, b"")?
        }
        // which time it is that the pedal is on, once it isn't the one it was
        ("GET", "pedal") => {
            let than = t.number("than").unwrap_or(0);
            let mut now = than;
            for _ in 0..NEWS.as_millis() / LOOK.as_millis() {
                now = port.session_after(than, LOOK);
                if now != than {
                    break;
                }
                if t.gone() {
                    return Ok(Then::Close);
                }
            }
            t.ok(http::TEXT, now.to_string().as_bytes())?
        }
        ("GET", name) => match page(name) {
            Some(file) => t.ok(kind(name), &file)?,
            None => t.missing()?,
        },
        _ => t.answer("405 Method Not Allowed", http::TEXT, b"")?,
    }
    Ok(Then::Next)
}

/// Everything the console says, as it says it, until one of the two goes. If it is the pedal, the
/// answer is left without its end: the browser takes it for a cable that was pulled out.
fn listen(t: &mut Talk, port: &Port, user: usize) {
    struct Shut<'a>(&'a Port, usize);
    impl Drop for Shut<'_> {
        fn drop(&mut self) {
            self.0.close(self.1);
        }
    }
    let _shut = Shut(port, user);
    let begun = t.stream("application/octet-stream", &format!("X-User: {user}\r\n"));
    let mut cut = begun.and_then(|()| t.part(&BLANK)).is_err();
    let mut wait = LOOK;
    while !cut {
        (cut, wait) = match port.receive(user, wait) {
            None => return,
            Some(said) if said.is_empty() => (t.gone() || t.part(&BLANK[..1]).is_err(), LOOK),
            Some(said) => (t.part(&said).is_err(), SOON),
        };
    }
    // (a browser cuts its connections when the computer goes to sleep: the page comes back, and goes
    // on where it was)
    let _ = (0..BACK).all(|_| port.keeps(user, LOOK));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        http::tests::{part, Browser},
        port::{Device, Say},
    };
    use std::io::Read;

    /// Says back what it hears.
    #[derive(Default)]
    struct Echo {
        open: bool,
        text: Vec<u8>,
    }
    impl Device for Echo {
        fn hear(&mut self, say: Say) {
            match say {
                Say::Open(open) => self.open = open,
                Say::Bytes(b) => self.text.extend(b),
                Say::Midi(_) | Say::Foot(..) | Say::Where => {}
            }
        }
        fn said(&mut self, to: &mut Vec<u8>) {
            to.append(&mut self.text);
        }
    }

    fn browser(port: &'static Port) -> Browser {
        let page = |name: &str| (name == "index.html").then(|| "página".into());
        Browser::new(&start(0, "llave", port, page).unwrap())
    }

    /// The console's connection, and which user it is.
    fn open(b: &Browser, how: &str) -> (std::net::TcpStream, String) {
        let head = format!("GET {}serial{how} HTTP/1.1\r\nHost: {}", b.root, b.host);
        let mut s = b.send(&head, "");
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            s.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.contains("chunked") && head.contains("nosniff"));
        assert_eq!(part(&mut s).as_bytes(), BLANK);
        let user = head.split("X-User: ").nth(1).unwrap().lines().next().unwrap();
        (s, user.to_string())
    }

    #[test]
    fn it_gives_its_page_and_nothing_else() {
        static PORT: Port = Port::new();
        PORT.plug(true);
        let b = browser(&PORT);
        let (status, page) = b.ask("GET", "", "");
        assert!(status == 200 && page.contains("navigator"));
        assert_eq!(b.ask("GET", "?v=alpha15", "").0, 200);
        assert_eq!(b.ask("GET", "index.html", ""), (200, "página".into()));
        assert_eq!(b.ask("GET", "ctl.json?1", "").0, 404);
        assert_eq!(b.ask("PUT", "serial", "x").0, 405);
        assert_eq!(b.ask("POST", "log", "[]").0, 405);
        assert_eq!(PORT.session(), 1);
    }

    #[test]
    fn the_console_goes_both_ways_until_one_of_them_leaves() {
        static PORT: Port = Port::new();
        let b = browser(&PORT);
        assert_eq!(b.ask("GET", "serial", "").0, 503);
        PORT.plug(true);
        let mut pedal = Echo::default();
        let open = |how: &str| open(&b, how);
        let (mut one, user) = open("");
        let say = |user: &str, text: &str| b.ask("POST", &format!("serial?user={user}"), text).0;
        assert_eq!(say(&user, "PING\n"), 200);
        PORT.exchange(&mut pedal);
        assert!(pedal.open);
        assert_eq!(part(&mut one), "PING");
        assert_eq!(part(&mut one), "\0"); // (or WebKit could keep that)
        // another window takes it, and the first one is cut
        let (mut two, other) = open("");
        assert!(one.read(&mut [0; 9]).unwrap_or(0) == 0);
        assert_eq!((say(&user, "x"), say("", "x"), say("0", "x")), (410, 410, 410));
        assert_eq!(say(&other, "INFO\n"), 200);
        PORT.exchange(&mut pedal);
        assert_eq!((part(&mut two), part(&mut two)), ("INFO".into(), "\0".into()));
        // that one closes it: the pedal knows at once
        assert_eq!(b.ask("DELETE", &format!("serial?user={other}"), "").0, 200);
        PORT.exchange(&mut pedal);
        assert!(!pedal.open && two.read(&mut [0; 9]).unwrap_or(0) == 0);
        // and the pedal leaves
        let (mut three, _) = open("");
        PORT.plug(false);
        assert_eq!(three.read(&mut [0; 9]).unwrap_or(0), 0);
    }

    #[test]
    fn a_console_that_is_cut_waits_for_its_page() {
        static PORT: Port = Port::new();
        let b = browser(&PORT);
        PORT.plug(true);
        let mut pedal = Echo::default();
        let (one, user) = open(&b, "");
        let say = |user: &str, at: usize, text: &str| b.ask("POST", &format!("serial?user={user}&at={at}"), text).0;
        assert_eq!(say(&user, 0, "PING\n"), 200);
        PORT.exchange(&mut pedal);
        // the computer goes to sleep before that comes, and the browser cuts what it had
        drop(one);
        std::thread::sleep(LOOK * 3);
        assert_eq!(say(&user, 5, "INFO\n"), 200);
        PORT.exchange(&mut pedal);
        assert!(pedal.open);
        let (mut two, next) = open(&b, &format!("?user={user}&got=0"));
        assert_eq!(part(&mut two), "PING\nINFO");
        assert_eq!((say(&user, 10, "x"), say(&next, 10, "x")), (410, 200));
        // it was all of what it had, or none of it
        assert_eq!(b.ask("GET", &format!("serial?user={next}&got=99"), "").0, 503);
        // and one that doesn't come back is closed
        drop(two);
        let began = std::time::Instant::now();
        while pedal.open {
            assert!(began.elapsed() < Duration::from_secs(9));
            std::thread::sleep(Duration::from_millis(5));
            PORT.exchange(&mut pedal);
        }
        assert!(began.elapsed() > LOOK * 4);
    }

    #[test]
    fn it_says_when_the_pedal_comes_and_goes() {
        static PORT: Port = Port::new();
        let b = browser(&PORT);
        PORT.plug(true);
        assert_eq!(b.ask("GET", "pedal?than=0", ""), (200, "1".into()));
        std::thread::scope(|s| {
            let ask = s.spawn(|| b.ask("GET", "pedal?than=1", ""));
            std::thread::sleep(Duration::from_millis(400));
            assert!(!ask.is_finished());
            PORT.plug(false);
            assert_eq!(ask.join().unwrap(), (200, "0".into()));
        });
        PORT.plug(true);
        assert_eq!(b.ask("GET", "pedal?than=1", ""), (200, "2".into()));
    }
}
