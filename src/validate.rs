// Offline reports never open the driver or claim a verified guest.
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path};
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c)
            }
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
fn save(path: &Path, body: &str) -> std::io::Result<()> {
    let mut f = std::fs::File::create_new(path)?;
    f.write_all(body.as_bytes())?;
    f.sync_all()
}
fn run() -> std::io::Result<i32> {
    let args: Vec<_> = std::env::args_os().skip(2).collect();
    if args.is_empty() || args.len() > 3 {
        return Ok(2);
    }
    let dir = Path::new(&args[0]);
    std::fs::create_dir(dir)?;
    let exe = std::fs::read(std::env::current_exe()?)?;
    let hash = format!("{:x}", Sha256::digest(exe));
    let version = env!("CARGO_PKG_VERSION");
    let mut tests = vec![
        ("cpu", crate::bench()),
        ("wl82", crate::wl82::verify()),
        ("dma", crate::dma_check()),
        ("pcm", crate::meter::self_test()),
    ];
    if let Some(path) = args.get(1) {
        tests.push((
            "probe",
            crate::boot::probe(Path::new(path), args.get(2).map(Path::new)),
        ))
    }
    let mut txt=format!("JS UltraRig Virtual {version}\nSHA-256 {hash}\nUltraRig sin verificar. Sin audio físico.\n");
    let mut entries = Vec::new();
    let mut code = 0;
    for (id, result) in tests {
        let ok = result.is_ok();
        if !ok {
            code = 1
        }
        let detail = result.unwrap_or_else(|e| e);
        txt += &format!(
            "\n{id} · {}\n{detail}\n",
            if ok {
                "diagnóstico ejecutado"
            } else {
                "error"
            }
        );
        entries.push(format!(
            r#"{{"id":"{id}","completed":{ok},"detail":{}}}"#,
            quote(&detail)
        ));
    }
    let json = format!(
        r#"{{"version":"{version}","sha256":"{hash}","ultrarig_verified":false,"physical_audio":false,"checks":[{}]}}"#,
        entries.join(",")
    );
    save(&dir.join("report.txt"), &txt)?;
    save(&dir.join("report.json"), &json)?;
    Ok(code)
}
pub fn dispatch() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--validate")) {
        std::process::exit(run().unwrap_or(2))
    }
}
