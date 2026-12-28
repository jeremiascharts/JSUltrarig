// A small web server for this computer alone (127.0.0.1): the app's interface and the editor of
// each pedal are web pages. It answers only those who know the key in its address, so no other
// page a browser has open can reach it.
use std::{
    hash::{BuildHasher, RandomState},
    io::{Error, ErrorKind, Read, Result, Write},
    net::{TcpListener, TcpStream},
    ops::Range,
    sync::{
        atomic::{AtomicUsize, Ordering::*},
        Arc,
    },
    time::Duration,
};

/// A request's head at most.
const HEAD: usize = 32 << 10;
/// Connections at a time to one site. A browser opens six for each window at most.
const MOST: usize = 48;
/// A connection with nothing to say is closed after this.
const IDLE: Duration = Duration::from_secs(90);

pub const TEXT: &str = "text/plain; charset=utf-8";
pub const PAGE: &str = "text/html; charset=utf-8";
pub const SCRIPT: &str = "text/javascript; charset=utf-8";
pub const STYLE: &str = "text/css; charset=utf-8";
pub const JSON: &str = "application/json";

/// A key nobody can guess.
pub fn new_key() -> String {
    // (the standard library's only source of randomness: the system's, through a keyed hash)
    let random = RandomState::new();
    format!("{:016x}{:016x}", random.hash_one(1), random.hash_one(2))
}

struct Site {
    /// `127.0.0.1:48190`
    host: String,
    /// `/0123456789abcdef0123456789abcdef/`
    root: String,
    /// Another site of this computer shows it inside its own page.
    framed: bool,
}

/// One request, and its answer.
pub struct Talk<'a> {
    pub socket: &'a mut TcpStream,
    /// What has come and isn't read, and how much of the request's body is still to read.
    held: &'a mut Vec<u8>,
    left: usize,
    framed: bool,
    pub method: String,
    /// What goes after the key.
    pub path: String,
    query: String,
}

fn bad(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what)
}

/// `%C3%B1` is ñ.
fn plain(text: &str) -> String {
    let (mut out, mut rest) = (Vec::new(), text.as_bytes());
    while let Some((&b, more)) = rest.split_first() {
        let coded = (b == b'%').then(|| more.get(..2)).flatten();
        let coded = coded.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(coded.unwrap_or(b));
        rest = if coded.is_some() { &more[2..] } else { more };
    }
    String::from_utf8_lossy(&out).into()
}

impl Talk<'_> {
    /// The value of `name` in the address.
    pub fn query(&self, name: &str) -> Option<String> {
        let mut pairs = self.query.split('&').filter_map(|p| p.split_once('='));
        Some(plain(pairs.find(|(n, _)| *n == name)?.1))
    }
    pub fn number(&self, name: &str) -> Option<usize> {
        self.query(name)?.parse().ok()
    }

    /// The next part of the body. Empty: that was all.
    pub fn more(&mut self) -> Result<Vec<u8>> {
        if self.left == 0 {
            return Ok(Vec::new());
        }
        if self.held.is_empty() {
            let mut page = vec![0; 64 << 10];
            let n = self.socket.read(&mut page)?;
            if n == 0 {
                return Err(bad("cuerpo a medias"));
            }
            page.truncate(n);
            *self.held = page;
        }
        let n = self.left.min(self.held.len());
        self.left -= n;
        Ok(self.held.drain(..n).collect())
    }

    /// The whole of it, up to `most` bytes.
    pub fn body(&mut self, most: usize) -> Result<Vec<u8>> {
        if self.left > most {
            return Err(bad("cuerpo"));
        }
        let mut all = Vec::with_capacity(self.left);
        while self.left > 0 {
            all.append(&mut self.more()?);
        }
        Ok(all)
    }

    /// An answer's head, up to where its length goes.
    fn head(&self, status: &str, kind: &str) -> String {
        let inside = if self.framed { "http://127.0.0.1:*" } else { "'none'" };
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
             Cross-Origin-Resource-Policy: same-origin\r\n\
             Content-Security-Policy: frame-ancestors {inside}\r\n"
        )
    }

    pub fn answer(&mut self, status: &str, kind: &str, body: &[u8]) -> Result<()> {
        // (what is left of a body nobody wanted: or the answer would be lost with it)
        while !self.more()?.is_empty() {}
        let head = self.head(status, kind);
        let mut all = format!("{head}Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        all.extend_from_slice(body);
        self.socket.write_all(&all)
    }
    pub fn ok(&mut self, kind: &str, body: &[u8]) -> Result<()> {
        self.answer("200 OK", kind, body)
    }
    pub fn missing(&mut self) -> Result<()> {
        self.answer("404 Not Found", TEXT, b"")
    }

    /// An answer that comes in parts (`part`), for as long as it lasts. `more`: other lines for
    /// its head. The connection closes after it.
    pub fn stream(&mut self, kind: &str, more: &str) -> Result<()> {
        let head = self.head("200 OK", kind);
        let head = format!("{head}{more}Transfer-Encoding: chunked\r\n\r\n");
        self.socket.write_all(head.as_bytes())
    }
    pub fn part(&mut self, bytes: &[u8]) -> Result<()> {
        let mut part = format!("{:x}\r\n", bytes.len()).into_bytes();
        part.extend(bytes);
        part.extend(b"\r\n");
        self.socket.write_all(&part)
    }

    /// The other end has closed.
    pub fn gone(&self) -> bool {
        let _ = self.socket.set_nonblocking(true);
        let gone = match self.socket.peek(&mut [0]) {
            Ok(n) => n == 0,
            Err(e) => e.kind() != ErrorKind::WouldBlock,
        };
        let _ = self.socket.set_nonblocking(false);
        gone
    }
}

/// What the answer to a request leaves the connection as.
#[derive(PartialEq)]
pub enum Then {
    Next,
    /// It was a stream, and it ended: without its end, so the browser knows that it was cut.
    Close,
}

/// Answers `answer` to those who come with `key`, from now until the program ends, on the first
/// free port of `ports`: always the same if it can be, since a browser keeps what a page remembers
/// (its language, its tour) by it. If something has them all, on any other. Its address.
pub fn serve(
    name: &str,
    ports: Range<u16>,
    key: &str,
    framed: bool,
    answer: impl Fn(&mut Talk) -> Result<Then> + Send + Sync + 'static,
) -> std::result::Result<String, String> {
    let ports = if cfg!(test) { 0..1 } else { ports };
    let listener = ports
        .chain([0]) // (whichever the system gives)
        .find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok())
        .ok_or("No hay un puerto local libre. Reinicia el equipo.")?;
    let host = listener.local_addr().map_err(|e| e.to_string())?.to_string();
    let site = Arc::new(Site { root: format!("/{key}/"), host, framed });
    let url = format!("http://{}{}", site.host, site.root);
    let answer = Arc::new(answer);
    let open = Arc::new(AtomicUsize::new(0));
    /// A connection less, however it ended.
    struct Less(Arc<AtomicUsize>);
    impl Drop for Less {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Relaxed);
        }
    }
    let its = name.to_string();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || loop {
            let Ok((socket, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(250));
                continue;
            };
            let full = open.fetch_add(1, Relaxed) >= MOST;
            let less = Less(open.clone());
            if full {
                continue;
            }
            let (site, answer) = (site.clone(), answer.clone());
            let _ = std::thread::Builder::new().name(its.clone()).spawn(move || {
                let _less = less;
                let _ = talk(&site, socket, &*answer); // (whatever it was, the browser asks again)
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(url)
}

fn talk(
    site: &Site,
    mut socket: TcpStream,
    answer: &dyn Fn(&mut Talk) -> Result<Then>,
) -> Result<()> {
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(IDLE))?;
    socket.set_write_timeout(Some(IDLE))?;
    let mut held = Vec::new();
    loop {
        let end = loop {
            if let Some(i) = held.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            if held.len() > HEAD {
                return Err(bad("cabecera"));
            }
            let mut page = [0; 4096];
            let n = socket.read(&mut page)?;
            if n == 0 {
                return Ok(());
            }
            held.extend_from_slice(&page[..n]);
        };
        let head = held.drain(..end + 4).collect();
        let head = String::from_utf8(head).map_err(|_| bad("cabecera"))?;
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target), Some(version), None) =
            (first.next(), first.next(), first.next(), first.next())
        else {
            return Err(bad("petición"));
        };
        let (mut length, mut last) = (0, version != "HTTP/1.1");
        // `from`, `Sec-Fetch-Site`: where the browser says it comes from
        let (mut host, mut origin, mut from) = (None, None, None);
        for line in lines.filter(|l| !l.is_empty()) {
            let (name, value) = line.split_once(':').ok_or_else(|| bad("cabecera"))?;
            let value = value.trim();
            match &name.to_ascii_lowercase()[..] {
                "host" => host = Some(value),
                "origin" => origin = Some(value),
                "sec-fetch-site" => from = Some(value),
                "connection" => last |= value.eq_ignore_ascii_case("close"),
                "content-length" => length = value.parse().map_err(|_| bad("longitud"))?,
                "transfer-encoding" => return Err(bad("cuerpo por partes")),
                _ => {}
            }
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let path = path.strip_prefix(&site.root);
        let mut t = Talk {
            socket: &mut socket,
            held: &mut held,
            left: length,
            framed: site.framed,
            method: method.into(),
            path: plain(path.unwrap_or_default()),
            query: query.into(),
        };
        // (another name for this address, or another page: somebody else's doing. The page a
        // framed site begins with is asked for by the one that shows it)
        let near = from == Some("same-site") && site.framed && path == Some("");
        if host != Some(&site.host)
            || origin.is_some_and(|o| o.strip_prefix("http://") != Some(&site.host))
            || from.is_some_and(|f| !near && !matches!(f, "same-origin" | "none"))
        {
            return t.answer("403 Forbidden", TEXT, b"");
        }
        if path.is_none() {
            t.answer("404 Not Found", TEXT, "Esta dirección ya no sirve. Abre JS UltraRig.".as_bytes())?;
        } else if answer(&mut t)? == Then::Close {
            return Ok(());
        }
        if last {
            return Ok(());
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Browser {
        pub host: String,
        pub root: String,
    }
    impl Browser {
        pub fn new(url: &str) -> Self {
            let (host, root) = url["http://".len()..].split_once('/').unwrap();
            Self { host: host.into(), root: format!("/{root}") }
        }
        pub fn send(&self, head: &str, body: &str) -> TcpStream {
            let mut s = TcpStream::connect(&self.host).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let text = format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            s.write_all(text.as_bytes()).unwrap();
            s
        }
        /// The status and the body.
        pub fn ask(&self, method: &str, name: &str, body: &str) -> (u16, String) {
            let (root, host) = (&self.root, &self.host);
            let head = format!(
                "{method} {root}{name} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
                 Sec-Fetch-Site: same-origin\r\nConnection: close"
            );
            read(self.send(&head, body))
        }
    }
    pub fn read(mut s: TcpStream) -> (u16, String) {
        let mut all = String::new();
        s.read_to_string(&mut all).unwrap();
        let (head, body) = all.split_once("\r\n\r\n").unwrap();
        (head[9..12].parse().unwrap(), body.into())
    }
    /// The next part of a chunked answer, without waiting for its end.
    pub fn part(s: &mut TcpStream) -> String {
        let mut line = |end: &[u8]| {
            let mut text = Vec::new();
            while !text.ends_with(end) {
                let mut b = [0];
                s.read_exact(&mut b).unwrap();
                text.push(b[0]);
            }
            String::from_utf8(text).unwrap()
        };
        let size = usize::from_str_radix(line(b"\r\n").trim(), 16).unwrap();
        let text = line(b"\r\n");
        assert_eq!(text.len(), size + 2);
        text.trim_end().into()
    }

    /// Says what it was asked.
    fn mirror(framed: bool) -> Browser {
        let key = "0123456789abcdef0123456789abcdef";
        let url = serve("espejo", 1..2, key, framed, |t| {
            let name = t.query("name").unwrap_or_default();
            let body = if t.path == "big" { t.body(4)? } else { t.body(1 << 20)? };
            let body = String::from_utf8_lossy(&body).to_string();
            t.ok(TEXT, format!("{} {} {name} {body}", t.method, t.path).as_bytes())?;
            Ok(Then::Next)
        });
        Browser::new(&url.unwrap())
    }

    #[test]
    fn only_the_page_that_has_the_key_gets_an_answer() {
        let b = mirror(false);
        assert_eq!(b.ask("GET", "", ""), (200, "GET   ".into()));
        assert_eq!(b.ask("POST", "a%20b?x=1&name=%C3%B1%", "uno"), (200, "POST a b ñ% uno".into()));
        let (root, host) = (&b.root, &b.host);
        for (head, status) in [
            (format!("GET / HTTP/1.1\r\nHost: {host}"), 404),
            (format!("GET /{}/ HTTP/1.1\r\nHost: {host}", "0".repeat(32)), 404),
            (format!("GET {root} HTTP/1.1\r\nHost: otra.example:48190"), 403),
            (format!("GET {root} HTTP/1.1"), 403),
            (format!("GET {root} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://otra.example"), 403),
            (format!("GET {root} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://127.0.0.1:1"), 403),
            (format!("GET {root} HTTP/1.1\r\nHost: {host}\r\nOrigin: null"), 403),
            (format!("GET {root} HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: cross-site"), 403),
            (format!("GET {root} HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: same-site"), 403),
        ] {
            let head = format!("{head}\r\nConnection: close");
            assert_eq!(read(b.send(&head, "")).0, status, "{head}");
        }
        // nonsense gets nothing
        for text in ["hola\r\n\r\n", "GET /\r\n\r\n", "GET / HTTP/1.1\r\nx\r\n\r\n"] {
            let mut s = TcpStream::connect(host).unwrap();
            s.write_all(text.as_bytes()).unwrap();
            assert_eq!(s.read(&mut [0; 9]).unwrap_or(0), 0);
        }
        // nor does more than what is wanted
        let mut s = b.send(&format!("POST {root}big HTTP/1.1\r\nHost: {host}"), "cinco");
        assert_eq!(s.read(&mut [0; 9]).unwrap_or(0), 0);
    }

    #[test]
    fn a_framed_page_is_shown_by_its_neighbours_and_the_rest_is_its_own() {
        let ask = |b: &Browser, name: &str| {
            let (root, host) = (&b.root, &b.host);
            let head = format!(
                "GET {root}{name} HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: same-site\r\n\
                 Connection: close"
            );
            let mut s = b.send(&head, "");
            let mut all = String::new();
            s.read_to_string(&mut all).unwrap();
            (all[9..12].to_string(), all.contains("frame-ancestors http://127.0.0.1:*"))
        };
        assert_eq!(ask(&mirror(true), ""), ("200".into(), true));
        assert_eq!(ask(&mirror(true), "?v=2"), ("200".into(), true));
        assert_eq!(ask(&mirror(true), "serial"), ("403".into(), true));
        assert_eq!(ask(&mirror(false), ""), ("403".into(), false));
    }

    #[test]
    fn a_connection_serves_for_several_and_a_body_nobody_reads_is_no_trouble() {
        let url = serve("dos", 1..2, "k", false, |t| {
            let name = t.path.clone();
            t.ok(TEXT, name.as_bytes())?;
            Ok(Then::Next)
        });
        let b = Browser::new(&url.unwrap());
        let mut s = TcpStream::connect(&b.host).unwrap();
        let head = |name: &str, n: usize| {
            format!("POST /k/{name} HTTP/1.1\r\nHost: {}\r\nContent-Length: {n}\r\n", b.host)
        };
        let big = "x".repeat(300_000);
        let text = format!(
            "{}\r\n{big}{}\r\n{}Connection: close\r\n\r\n",
            head("uno", big.len()),
            head("dos", 0),
            head("tres", 0)
        );
        let mut its = s.try_clone().unwrap();
        std::thread::spawn(move || its.write_all(text.as_bytes()));
        let mut all = String::new();
        s.read_to_string(&mut all).unwrap();
        let said: Vec<_> = all.split("\r\n\r\n").skip(1).map(|t| &t[..t.len().min(4)]).collect();
        assert_eq!(said, ["unoH", "dosH", "tres"]);
    }

    #[test]
    fn keys_are_not_alike() {
        assert_ne!(new_key(), new_key());
        assert_eq!(new_key().len(), 32);
    }
}
