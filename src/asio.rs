// Input metering and opt-in dry diagnostics, isolated from guest execution.
use azo::{
    driver::{Driver, Metadata},
    dto::ChannelId,
    sys::*,
    Host,
};
use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::*},
    time::Duration,
};
static CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
static LAST_NS: AtomicUsize = AtomicUsize::new(0);
static MAX_GAP_NS: AtomicUsize = AtomicUsize::new(0);
static GAPS: AtomicUsize = AtomicUsize::new(0);
static FRAMES: AtomicUsize = AtomicUsize::new(0);
static KIND: AtomicUsize = AtomicUsize::new(0);
static PTR: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
static PEAK: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
static INVALID: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
static OUT: AtomicUsize = AtomicUsize::new(0);
static CLIPS: AtomicUsize = AtomicUsize::new(0);
static BAD: AtomicUsize = AtomicUsize::new(0);
static SLOW: AtomicUsize = AtomicUsize::new(0);
static MAX_NS: AtomicUsize = AtomicUsize::new(0);
pub fn reset() {
    STOP.store(false, Release)
}
pub fn cancel() {
    STOP.store(true, Release)
}
fn devices() -> &'static [Metadata] {
    static LIST: std::sync::OnceLock<Vec<Metadata>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| Metadata::enumerate().unwrap_or_default())
}
pub fn list() -> Vec<String> {
    devices()
        .iter()
        .map(|d| d.description.to_string_lossy().replace(['\r', '\n'], " "))
        .collect()
}
unsafe extern "system" fn input(idx: i32, _: Bool) {
    if !(0..=1).contains(&idx) {
        INVALID.store(true, Release);
        return;
    }
    let n = FRAMES.load(Acquire);
    if n == 0 {
        return;
    }
    let p = PTR[idx as usize].load(Relaxed) as *const u8;
    if p.is_null() {
        return;
    }
    let k = KIND.load(Relaxed);
    if let Some(clock) = CLOCK.get() {
        let now = clock.elapsed().as_nanos() as usize;
        let prev = LAST_NS.swap(now, Relaxed);
        if prev != 0 {
            let gap = now.saturating_sub(prev);
            MAX_GAP_NS.fetch_max(gap, Relaxed);
            if gap > n * 2_000_000_000 / 48_000 {
                GAPS.fetch_add(1, Relaxed);
            }
        }
    }
    let start = std::time::Instant::now();
    let fmt = OUT.load(Relaxed);
    let pages = if fmt != 0 {
        // Negotiated disjoint writable pages live through stop().
        let output = |channel: usize| {
            std::slice::from_raw_parts_mut(
                PTR[2 * channel + idx as usize].load(Relaxed) as *mut u8,
                n * crate::meter::width(fmt),
            )
        };
        Some((output(1), output(2), fmt))
    } else {
        None
    };
    let stats = crate::meter::route(
        std::slice::from_raw_parts(p, n * crate::meter::width(k)),
        k,
        pages,
        CALLS.load(Relaxed) * n,
        STOP.load(Acquire) || INVALID.load(Acquire),
    );
    PEAK.fetch_max((stats.peak * 1e7) as usize, Relaxed);
    CLIPS.fetch_add(stats.clips, Relaxed);
    BAD.fetch_add(stats.invalid, Relaxed);
    let ns = start.elapsed().as_nanos() as usize;
    MAX_NS.fetch_max(ns, Relaxed);
    if ns > n * 1_000_000_000 / 48000 {
        SLOW.fetch_add(1, Relaxed);
    }
    CALLS.fetch_add(1, Relaxed);
}
unsafe extern "system" fn timing(t: *mut Time, i: i32, b: Bool) -> *mut Time {
    input(i, b);
    t
}
unsafe extern "system" fn rate(_: SampleRate) {
    INVALID.store(true, Release)
}
unsafe extern "system" fn msg(s: MessageSelector, v: i32, _: *const c_void, _: *const f64) -> i32 {
    match s.0 {
        1 => matches!(v, 2..=6) as i32,
        2 => 2,
        3..=6 => {
            INVALID.store(true, Release);
            1
        }
        _ => 0,
    }
}
static CALLBACKS: Callbacks = Callbacks {
    buffer_switch: input,
    buffer_switch_time_info: timing,
    sample_rate_did_change: rate,
    asio_message: msg,
};
pub fn check(index: usize, selection: i32, want: i32, monitor: bool) -> Result<String, String> {
    let _guard = BUSY.try_lock().map_err(|_| "ASIO ocupado")?;
    let ch = selection & 255;
    let first = (selection >> 8) * 2;
    let h = Host::new();
    let all = devices();
    let meta = all.get(index).ok_or("Selecciona un controlador ASIO")?;
    let d = h.create_driver(&meta.clsid).map_err(|e| e.to_string())?;
    if !d.init(None) {
        return Err(format!("No se pudo iniciar ASIO. {:?}", d.last_error()));
    }
    let err = |e: azo::Error| format!("ASIO: {e}");
    let sr = d.get_sample_rate().map_err(err)?;
    let count = d.channel_counts().map_err(err)?;
    let buf = d.buffer_size().map_err(err)?;
    let mut r = format!(
        "{}  ·  {} Hz\n{} entradas / {} salidas   |   Búfer preferido {} ({} a {})\n",
        d.name().to_string_lossy(),
        sr,
        count.in_,
        count.out,
        buf.preferred,
        buf.min,
        buf.max
    );
    if sr != 48000. {
        r += "Configura 48 kHz en el panel de M-Audio y repite. No se ha cambiado la frecuencia.";
        return Ok(r);
    }
    let n = if want == 0 { buf.preferred } else { want };
    if n < buf.min || n > buf.max || !(1..=16384).contains(&n) || ch < 0 || ch >= count.in_ {
        return Ok(r + "Canal o búfer fuera de rango.");
    }
    let id = ChannelId {
        input: true,
        index: ch,
    };
    let info = d.channel_info(id).map_err(err)?;
    let format = |ty: SampleType| match ty {
        SampleType::PCM_I16_LSB => Ok(16),
        SampleType::PCM_I24_LSB => Ok(24),
        SampleType::PCM_I32_LSB => Ok(32),
        SampleType::PCM_I32_LSB_24 => Ok(124),
        SampleType::PCM_F32_LSB => Ok(132),
        _ => Err("Formato ASIO no admitido."),
    };
    let k = format(info.sample_type)?;
    let mut ids = vec![id];
    let mut out = 0;
    if monitor {
        if first < 0 || first + 1 >= count.out {
            return Err("Selecciona un par de salidas disponible.".into());
        }
        for index in first..=first + 1 {
            let port = ChannelId {
                input: false,
                index,
            };
            let details = d.channel_info(port).map_err(err)?;
            let f = format(details.sample_type)?;
            if out != 0 && out != f {
                return Err("El par requiere formatos iguales.".into());
            }
            out = f;
            ids.push(port);
            r += &format!("Salida {} · {:?}\n", index + 1, details.name);
        }
    }
    r += &format!("Entrada {} · {:?}  |  {} muestras\n", ch + 1, info.name, n);
    INVALID.store(false, Release);
    CALLS.store(0, Relaxed);
    PEAK.store(0, Relaxed);
    for counter in [&CLIPS, &BAD, &MAX_NS, &SLOW] {
        counter.store(0, Relaxed)
    }
    OUT.store(out, Relaxed);
    let expected = ids.len();
    let pages = unsafe { d.create_buffers(ids, n, &raw const CALLBACKS) }
        .map_err(err)?
        .collect::<Vec<_>>();
    let mut spans = Vec::new();
    if pages.len() != expected {
        let _ = d.dispose_buffers();
        return Err("Canales incompletos.".into());
    }
    for (j, page) in pages.iter().enumerate() {
        let bytes = n as usize * crate::meter::width(if j == 0 { k } else { out });
        for (i, &ptr) in page.iter().enumerate() {
            let lo = ptr as usize;
            let hi = lo.saturating_add(bytes);
            if lo == 0 || hi - lo != bytes || spans.iter().any(|&(a, b)| lo < b && hi > a) {
                let _ = d.dispose_buffers();
                return Err("Páginas ASIO inválidas o superpuestas.".into());
            }
            spans.push((lo, hi));
            PTR[j * 2 + i].store(lo, Relaxed);
        }
    }
    for page in pages.iter().skip(1) {
        for &ptr in page {
            unsafe {
                std::ptr::write_bytes(ptr.cast::<u8>(), 0, n as usize * crate::meter::width(out))
            }
        }
    }
    if let Ok(lat) = d.latencies() {
        if lat.in_ >= 0 && lat.out >= 0 {
            r += &format!(
                "ASIO declara entrada {:.2} ms y salida {:.2} ms. Sin medición de ida y vuelta.\n",
                crate::meter::period_ms(lat.in_ as usize),
                crate::meter::period_ms(lat.out as usize)
            );
        }
    }
    CLOCK.get_or_init(std::time::Instant::now);
    LAST_NS.store(0, Relaxed);
    MAX_GAP_NS.store(0, Relaxed);
    GAPS.store(0, Relaxed);
    KIND.store(k, Relaxed);
    FRAMES.store(n as usize, Release);
    let run = d.start();
    if run.is_ok() {
        for _ in 0..(if monitor { 600 } else { 100 }) {
            if INVALID.load(Acquire) || STOP.load(Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50))
        }
    }
    let cancelled = STOP.swap(true, AcqRel);
    let stop = if run.is_ok() { d.stop() } else { Ok(()) };
    FRAMES.store(0, Release);
    let dispose = d.dispose_buffers();
    run.map_err(err)?;
    stop.map_err(err)?;
    dispose.map_err(err)?;
    let pk = PEAK.load(Relaxed) as f64 / 1e7;
    r += &format!(
        "{} callbacks   |   Pico {}\n",
        CALLS.load(Relaxed),
        if pk > 0. {
            format!("{:.1} dBFS", 20. * pk.log10())
        } else {
            "sin señal".into()
        }
    );
    match CALLS.load(Relaxed) {
      0=> r+="Sin entregas del controlador. No se pudo medir la entrada.\n",
      1=> r+="Sólo llegó un búfer.\n",
      _=> r+=&format!("Período esperado {:.2} ms  |  intervalo máximo {:.2} ms  |  intervalos > 2 períodos {}\n",crate::meter::period_ms(n as usize),MAX_GAP_NS.load(Relaxed) as f64 / 1e6,GAPS.load(Relaxed)),
    }
    if INVALID.load(Acquire) {
        r += "Interrumpido por cambio de configuración.\n"
    } else if cancelled {
        r += "Medición detenida.\n"
    }
    r+=&format!("{} cuadros · {} muestras ≥ 0 dBFS · {} no finitas\nProceso máximo {:.3} ms · {} excesos de período\n",CALLS.load(Relaxed)*n as usize,CLIPS.load(Relaxed),BAD.load(Relaxed),MAX_NS.load(Relaxed) as f64/1e6,SLOW.load(Relaxed));
    if monitor {
        return Ok(r + "Monitor seco a −18 dB. Sin efectos ni grabación.");
    }
    Ok(r + "Sólo entrada. No se grabó audio ni se activaron las salidas.")
}
