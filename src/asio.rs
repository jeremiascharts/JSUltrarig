// Short, input-only measurement. Never forward the dry signal as processed output.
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
static PTR: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static PEAK: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
static INVALID: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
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
    let width = match k {
        16 => 2,
        24 => 3,
        32 | 124 | 132 => 4,
        _ => return,
    };
    // The negotiated channel supplies n contiguous samples until this callback returns.
    let peak = crate::meter::peak(std::slice::from_raw_parts(p, n * width), k);
    PEAK.fetch_max((peak * 1e7) as usize, Relaxed);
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
pub fn check(index: usize, ch: i32, want: i32) -> Result<String, String> {
    let _guard = BUSY.try_lock().map_err(|_| "ASIO ocupado")?;
    STOP.store(false, Release);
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
    let k = match info.sample_type {
        SampleType::PCM_I16_LSB => 16,
        SampleType::PCM_I24_LSB => 24,
        SampleType::PCM_I32_LSB => 32,
        SampleType::PCM_I32_LSB_24 => 124,
        SampleType::PCM_F32_LSB => 132,
        _ => return Ok(r + "Formato de entrada no admitido."),
    };
    r += &format!("Entrada {} · {:?}  |  {} muestras\n", ch + 1, info.name, n);
    INVALID.store(false, Release);
    CALLS.store(0, Relaxed);
    PEAK.store(0, Relaxed);
    // The driver owns both input pages until stop and dispose_buffers.
    let pages = unsafe { d.create_buffers([id], n, &raw const CALLBACKS) }
        .map_err(err)?
        .next()
        .ok_or("Sin búfer de entrada")?;
    for (i, p) in pages.into_iter().enumerate() {
        if p.is_null() {
            let _ = d.dispose_buffers();
            return Err("Página ASIO nula".into());
        }
        PTR[i].store(p as usize, Relaxed)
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
        for _ in 0..100 {
            if INVALID.load(Acquire) || STOP.load(Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50))
        }
    }
    FRAMES.store(0, Release);
    let stop = if run.is_ok() { d.stop() } else { Ok(()) };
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
    } else if STOP.load(Acquire) {
        r += "Medición detenida.\n"
    }
    Ok(r + "Sólo entrada. No se grabó audio ni se activaron las salidas.")
}
