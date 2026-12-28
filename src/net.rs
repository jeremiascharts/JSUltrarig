// Files from the internet, over HTTPS, as the system itself does it, with its certificates and its proxy:
// WinHTTP on Windows and `net.m` on a Mac. Elsewhere, for the tests, `curl` does.

/// Reads `url` from its start to its end: `take` gets its bytes as they come.
pub fn get(url: &str, take: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let (host, path) = url
        .strip_prefix("https://")
        .and_then(|u| u.split_once('/'))
        .filter(|(h, _)| !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)))
        .ok_or_else(|| format!("{url} no es una dirección segura."))?;
    system::get(host, &format!("/{path}"), take)
}

/// What to do about an answer that isn't the file.
fn refused(host: &str, status: u32) -> String {
    match status {
        403 | 429 => format!("{host} pide esperar un rato antes de volver a preguntar. Prueba más tarde."),
        404 => format!("{host} ya no tiene ese archivo. Prueba más tarde."),
        _ => format!("{host} no funciona bien en este momento (error {status}). Prueba más tarde."),
    }
}

/// Why there was no answer at all.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
enum Cut {
    Silent,
    Away,
    Unsafe,
    Other(i32),
}

fn cut(host: &str, why: Cut) -> String {
    match why {
        Cut::Silent => format!("{host} no contesta. Comprueba tu conexión a internet y vuelve a intentarlo."),
        Cut::Away => {
            format!("No hay conexión con {host}. Comprueba tu conexión a internet y vuelve a intentarlo.")
        }
        Cut::Unsafe => format!(
            "La conexión con {host} no es segura. Comprueba la fecha y la hora del ordenador, y abre \
             cualquier página en el navegador: hay redes que piden entrar antes de dejar pasar."
        ),
        Cut::Other(code) => format!("Falló la conexión con {host} (error {code}). Vuelve a intentarlo."),
    }
}

#[cfg(windows)]
mod system {
    use super::{cut, Cut};
    use std::ffi::c_void;
    type Handle = *mut c_void;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> Handle;
        fn WinHttpSetTimeouts(of: Handle, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
        fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
        fn WinHttpOpenRequest(
            connection: Handle,
            verb: *const u16,
            object: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept: *const *const u16,
            flags: u32,
        ) -> Handle;
        fn WinHttpSendRequest(
            request: Handle,
            headers: *const u16,
            length: u32,
            body: *const c_void,
            body_length: u32,
            total: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: Handle, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: Handle,
            what: u32,
            name: *const u16,
            out: *mut c_void,
            length: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(request: Handle, out: *mut c_void, length: u32, read: *mut u32) -> i32;
        fn WinHttpCloseHandle(handle: Handle) -> i32;
    }

    /// One of its handles, closed when it goes.
    struct Open(Handle);
    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: a handle WinHTTP gave (`open`), closed once.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn failed(host: &str) -> String {
        let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        let why = match code {
            12002 => Cut::Silent,
            12007 | 12029 | 12030 => Cut::Away,
            12175 | 12157 | 12037 => Cut::Unsafe,
            _ => Cut::Other(code),
        };
        cut(host, why)
    }

    pub fn get(
        host: &str,
        path: &str,
        take: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
        let none = std::ptr::null();
        let open = |h: Handle| if h.is_null() { Err(failed(host)) } else { Ok(Open(h)) };
        let done = |ok: i32| if ok == 0 { Err(failed(host)) } else { Ok(()) };
        let (agent, server) = (wide(super::AGENT), wide(host));
        let (verb, object) = (wide("GET"), wide(path));
        // SAFETY: every text ends in a 0 and lives through its call, every handle comes from the
        // call before it and is closed after those made from it (they are dropped backwards), and
        // each buffer is as long as it is said to be.
        unsafe {
            // (4: the proxy that Windows is set to use, if there is one)
            let session = open(WinHttpOpen(agent.as_ptr(), 4, none, none, 0))?;
            done(WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000))?;
            let connection = open(WinHttpConnect(session.0, server.as_ptr(), 443, 0))?;
            // (0x0080_0000: HTTPS, also wherever it is sent on to)
            let request = open(WinHttpOpenRequest(
                connection.0,
                verb.as_ptr(),
                object.as_ptr(),
                none,
                none,
                std::ptr::null(),
                0x0080_0000,
            ))?;
            done(WinHttpSendRequest(request.0, none, 0, std::ptr::null(), 0, 0, 0))?;
            done(WinHttpReceiveResponse(request.0, std::ptr::null_mut()))?;
            let (mut status, mut length) = (0u32, 4u32);
            done(WinHttpQueryHeaders(
                request.0,
                19 | 0x2000_0000, // (the status code, as a number)
                none,
                (&raw mut status).cast(),
                &mut length,
                std::ptr::null_mut(),
            ))?;
            if status != 200 {
                return Err(super::refused(host, status));
            }
            let mut page = vec![0u8; 64 << 10];
            loop {
                let mut n = 0;
                done(WinHttpReadData(request.0, page.as_mut_ptr().cast(), page.len() as u32, &mut n))?;
                if n == 0 {
                    return Ok(());
                }
                take(&page[..n as usize])?;
            }
        }
    }
}

#[cfg(not(windows))]
mod system {
    use super::{cut, Cut};

    pub fn get(
        host: &str,
        path: &str,
        take: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        // (tests put what the internet has in a folder)
        if let Some(folder) = std::env::var_os("JSUR_WEB") {
            let name = path.split('?').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
            let file = std::fs::read(std::path::Path::new(&folder).join(name));
            let file = file.map_err(|_| super::refused(host, 404))?;
            return file.chunks(64 << 10).try_for_each(take);
        }
        ask(host, path, take)
    }

    #[cfg(all(target_os = "macos", not(simulated)))]
    fn ask(
        host: &str,
        path: &str,
        take: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        use std::ffi::{c_char, c_int, c_void, CString};
        type Taking = extern "C" fn(*mut c_void, *const u8, usize) -> c_int;
        extern "C" {
            fn web_get(url: *const c_char, agent: *const c_char, take: Taking, with: *mut c_void) -> c_int;
        }
        struct With<'a>(&'a mut dyn FnMut(&[u8]) -> Result<(), String>, Result<(), String>);
        extern "C" fn piece(with: *mut c_void, bytes: *const u8, n: usize) -> c_int {
            // SAFETY: the `With` below, which waits, for one piece at a time; `bytes` has `n` of them.
            let (with, bytes) = unsafe { (&mut *with.cast::<With>(), std::slice::from_raw_parts(bytes, n)) };
            with.1 = (with.0)(bytes);
            with.1.is_ok().into()
        }
        let text = |s: &str| CString::new(s).map_err(|e| e.to_string());
        let (url, agent) = (text(&format!("https://{host}{path}"))?, text(super::AGENT)?);
        let mut with = With(take, Ok(()));
        // SAFETY: both texts and `with` live until it comes back, and by then nobody has them.
        let end = unsafe { web_get(url.as_ptr(), agent.as_ptr(), piece, (&raw mut with).cast()) };
        with.1?;
        let why = match end {
            0 => return Ok(()),
            1.. => return Err(super::refused(host, end as u32)),
            -1001 => Cut::Silent,
            -1009 | -1006..=-1003 => Cut::Away,
            -1206..=-1200 | -1022 => Cut::Unsafe,
            _ => Cut::Other(end),
        };
        Err(cut(host, why))
    }

    #[cfg(not(all(target_os = "macos", not(simulated))))]
    fn ask(
        host: &str,
        path: &str,
        take: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        use std::{
            io::Read,
            process::{Command, Stdio},
        };
        let mut curl = Command::new("curl")
            .args(["-fsSL", "--proto", "=https", "--connect-timeout", "15", "-A", super::AGENT])
            .arg(format!("https://{host}{path}"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut out = curl.stdout.take().ok_or("sin salida")?;
        let mut page = vec![0; 64 << 10];
        let read = loop {
            match out.read(&mut page) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    if let Err(e) = take(&page[..n]) {
                        break Err(e);
                    }
                }
                Err(e) => break Err(e.to_string()),
            }
        };
        drop(out);
        let end = curl.wait().map_err(|e| e.to_string())?;
        read?;
        match end.code() {
            Some(0) => Ok(()),
            Some(22) => Err(super::refused(host, 404)),
            _ => Err(cut(host, Cut::Away)),
        }
    }
}

/// GitHub wants every program to say a name.
const AGENT: &str = "ultrarig-launcher";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_is_asked_for() {
        for url in ["http://github.com/x", "https:///x", "https://a b/x", "https://user@x/y", "file:///x", ""] {
            let e = get(url, &mut |_| Ok(())).unwrap_err();
            assert!(e.contains("no es una dirección segura"), "{url}: {e}");
        }
    }

    #[test]
    #[ignore = "asks the internet"]
    fn github_answers() {
        let mut n = 0;
        let mut ask = |url| get(url, &mut |piece| { n += piece.len(); Ok(()) });
        ask("https://github.com/robots.txt").unwrap();
        assert!(ask("https://github.com/robots.txt/no").unwrap_err().contains("ya no tiene"));
        assert!(ask("https://no.github.invalid/").unwrap_err().contains("No hay conexión"));
        assert!(n > 100);
        assert_eq!(get("https://github.com/robots.txt", &mut |_| Err("basta".into())).unwrap_err(), "basta");
    }
}
