// The app's own page: the bar over the editors, the settings, the screen that installs UltraRig.
// It is served to this computer alone. It is told what there is as soon as it changes (`live`, a
// line of JSON each time) and says what to do (`do/...`).
use crate::{
    app::App,
    http::{self, Talk, Then},
    keep,
    live::LINK,
    settings::{self, within},
    window,
};
use serde_json::{json, Value};
use std::{
    io::{Result, Write},
    time::{Duration, Instant},
};

/// Always the same, if it can be: what a page remembers goes by its address.
const PORTS: std::ops::Range<u16> = 48_190..48_200;
/// Between two looks at the levels: 25 a second.
const LOOK: Duration = Duration::from_millis(40);
/// A page that is told nothing for this long may have gone.
const SILENT: Duration = Duration::from_secs(2);
/// What it says at a time, and a bank's file, at most.
const BODY: usize = 64 << 10;
const BANK: usize = 2 << 20;
/// A NAM capture's file, at most.
const NAM: usize = 16 << 20;

/// Serves it from now until the program ends. Its address.
pub fn start(app: &'static App) -> std::result::Result<String, String> {
    http::serve("app", PORTS, &http::new_key(), false, move |t| answer(t, app))
}

fn answer(t: &mut Talk, app: &'static App) -> Result<Then> {
    let (method, path) = (t.method.clone(), t.path.clone());
    match (&method[..], &path[..]) {
        ("GET", "") => t.ok(http::PAGE, include_bytes!("ui/app.html"))?,
        ("GET", "app.js") => t.ok(http::SCRIPT, include_bytes!("ui/app.js"))?,
        ("GET", "app.css") => t.ok(http::STYLE, include_bytes!("ui/app.css"))?,
        ("GET", "app.ico") => t.ok("image/x-icon", include_bytes!("app.ico"))?, // (for a browser's window)
        ("GET", "live") => {
            live(t, app)?;
            return Ok(Then::Close);
        }
        ("POST", "upload") => {
            let done = upload(t, app)?;
            said(t, done)?
        }
        ("POST", "bank/import") => {
            let (id, name) = (t.number("pedal"), t.query("name").unwrap_or_default());
            let file = t.body(BANK)?;
            let done = keep::decode(&file)
                .ok_or(format!("«{name}» no es un banco de JS UltraRig, o está dañado."))
                .and_then(|m| {
                    let stem = name.rsplit_once('.').map_or(&name[..], |(stem, _)| stem);
                    app.new_bank(id.unwrap_or(0), stem, Some(m), true, None)
                });
            said(t, done.map(|()| json!({})))?
        }
        ("POST", "nam/load") => {
            let (id, name) = (t.number("pedal"), t.query("name").unwrap_or_default());
            let slot = t.number("slot"); // (the one it takes the place of; none: one more)
            let listed = t.query("list").is_some(); // (into no slot)
            let file = t.body(NAM)?;
            let done = if listed { app.list_nam(&name, &file) } else { app.add_nam(id.unwrap_or(0), &name, &file, slot) };
            said(t, done.map(|()| json!({})))?
        }
        ("POST", what) if what.starts_with("do/") => {
            let body = t.body(BODY)?;
            let body: Value = serde_json::from_slice(&body).unwrap_or_default();
            let done = act(app, &what[3..], &body);
            said(t, done)?
        }
        // the plugin's: its sound, from then on by this same connection, and what its project keeps
        ("GET", "sound") if app.connect(t.socket)? => return Ok(Then::Close),
        ("GET", "project") => t.ok("application/octet-stream", &app.pack())?,
        ("GET", _) => t.missing()?,
        _ => t.answer("405 Method Not Allowed", http::TEXT, b"")?,
    }
    Ok(Then::Next)
}

/// How it went: `{"ok":true}` and what else there is to say, or `{"error":"..."}`.
fn said(t: &mut Talk, done: std::result::Result<Value, String>) -> Result<()> {
    let mut v = done.unwrap_or_else(|e| json!({ "error": e }));
    if v.get("error").is_none() {
        v["ok"] = true.into();
    }
    t.ok(http::JSON, v.to_string().as_bytes())
}

/// All there is to tell, for as long as this page is the one in front.
fn live(t: &mut Talk, app: &App) -> Result<()> {
    let page = app.new_page();
    let mut turn = 0;
    let mut last = Instant::now();
    // looks since anything was heard: with nothing to show, there is nothing to say
    let mut still = 0;
    t.stream("application/x-ndjson", "")?;
    while let Some(mut all) = app.look(page, &mut turn) {
        let peaks = LINK.peaks();
        app.heard(peaks[0]);
        still = if peaks.iter().all(|p| *p < 0.001) { still + 1 } else { 0 };
        if still < 60 {
            let db = peaks.map(|p| (200. * p.max(1e-6).log10()).round() / 10.);
            all.push(json!({ "now": db }));
        }
        if !all.is_empty() {
            let lines: String = all.iter().map(|v| format!("{v}\n")).collect();
            t.part(lines.as_bytes())?;
            last = Instant::now();
        } else if last.elapsed() > SILENT {
            if t.gone() {
                break;
            }
            last = Instant::now();
        }
        std::thread::sleep(LOOK);
    }
    Ok(())
}

/// A file of this computer, as it comes: they can be large.
fn upload(t: &mut Talk, app: &App) -> Result<std::result::Result<Value, String>> {
    let name = t.query("name").unwrap_or_default();
    let mut file = app.upload(&name, t.number("n") == Some(0));
    let mut wrong = None;
    loop {
        let part = t.more()?; // (to its end, whatever happens to the file)
        if part.is_empty() {
            break;
        }
        if let Ok(f) = &mut file {
            wrong = wrong.or(f.write_all(&part).err());
        }
    }
    Ok(match (file, wrong) {
        (Err(e), _) => Err(e),
        (_, Some(e)) => Err(format!("No se pudo copiar {name}: {e}. ¿Queda sitio en el disco?")),
        _ => Ok(json!({})),
    })
}

fn act(app: &'static App, what: &str, with: &Value) -> std::result::Result<Value, String> {
    let id = |name: &str| with[name].as_u64().unwrap_or(0) as usize;
    let text = |name: &str| with[name].as_str().unwrap_or_default();
    if what == "close" {
        app.knows_it_closes();
    }
    if app.in_daw() && ["install", "version", "check", "folder", "plugin"].contains(&what) {
        return Err("Eso se hace en la app JS UltraRig.".into());
    }
    match what {
        "sound" => app.set_sound(with)?,
        "retry" => app.retry(),
        "panel" => crate::sound::asio::panel(),
        "privacy" => crate::sound::privacy(),
        "mode" => app.set_side(text("mode") == "parallel"),
        "pedal/add" => return Ok(json!({ "id": app.add_pedal()? })),
        "pedal/continue" => return Ok(json!({ "id": app.continue_pedal(id("id"))? })),
        "pedal/remove" => app.remove_pedal(id("id"))?,
        "pedal/set" => {
            let its = |name: &str, range| within(&with[name], range);
            let pan = its("pan", &settings::PAN);
            app.set_pedal(id("id"), its("level", &settings::LEVEL), pan, its("late", &settings::LATE))?
        }
        "nam/set" => {
            let db = |name: &str| within(&with[name], &settings::NAM);
            app.set_nam(id("pedal"), id("slot"), with["on"].as_bool(), db("in"), db("out"))?
        }
        "nam/file" => app.use_nam(id("pedal"), id("slot"), text("file"))?,
        "nam/follow" => app.follow_nam(id("pedal"), with["on"] == true)?,
        "nam/gate" => app.set_gate(id("pedal"), with["on"].as_bool(), within(&with["db"], &settings::GATE))?,
        "nam/up" => app.up_nam(id("pedal"), id("slot"))?,
        "nam/remove" => app.remove_nam(id("pedal"), id("slot"))?,
        "bank/open" => app.open_bank(id("pedal"), text("bank"), None)?,
        "presets" => return Ok(app.presets()),
        "preset/open" => {
            let preset = with["preset"].as_u64().filter(|n| *n < 32).ok_or("No hay ese preset.")?;
            app.open_bank(id("pedal"), text("bank"), Some(preset as i32))?
        }
        "bank/new" => app.new_bank(id("pedal"), text("name"), None, false, None)?,
        "bank/copy" => app.copy_bank(id("pedal"), text("name"))?,
        "bank/rename" => app.rename_bank(id("pedal"), text("name"))?,
        "bank/trash" => app.trash_bank(id("pedal"))?,
        // (in a project: the app's banks, and one to or from there)
        "bank/app" => return Ok(json!({ "banks": app.apps_banks()? })),
        "bank/bring" => return Ok(json!({ "name": app.bring_bank(id("pedal"), text("bank"))? })),
        "bank/give" => return Ok(json!({ "name": app.give_bank(id("pedal"))? })),
        "folder" => app.show_banks()?,
        "plugin" => app.install_plugin()?,
        "install" => app.install(text("from") == "web")?,
        "install/go" => app.go_on(),
        "install/stop" => app.stop_install(),
        "version" => app.go_to(text("name"))?,
        "check" => match with["on"].as_bool() {
            Some(on) => app.set_check(on),
            None => return Ok(json!({ "news": app.look_for_news()? })),
        },
        "close" if with["wait"] == true => window::wait(),
        "close" if with["sure"] == true => window::quit(),
        "close" => window::stay(),
        _ => return Err("JS UltraRig no sabe hacer eso.".into()),
    }
    Ok(json!({}))
}
