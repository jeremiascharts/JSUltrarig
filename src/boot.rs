// Offline boot experiments. Each run owns a fresh machine. These profiles
// identify exact releases, never infer a board from an arbitrary file name.
use fm1_soc::{
    machine::{Machine, Options},
    XIP_BASE,
};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    fs::File,
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const APP: usize = 0x4000;
const END: usize = 0xa4000;
const APP_LEN: usize = END - APP;
const SLICE: u32 = 50_000;
const SLICES: u32 = 2000;
const HALF_GOAL: u64 = 16;
// Experimental setting between the 1 and 40 us trials. Not a measured conversion time.
pub const ADC_US: u64 = 10;
const TANK_MHZ: u64 = 396;
static CANCEL: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
pub fn cancel() {
    CANCEL.store(true, Ordering::Release);
}
#[cfg(windows)]
pub fn reset() {
    CANCEL.store(false, Ordering::Release);
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Kind {
    Fm,
    Tank,
    Ultra,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Fm => "FM-1 V015",
            Self::Tank => "Tank-G V2 V099",
            Self::Ultra => "UltraRig Alpha 14.1 · Tank-G V2",
        }
    }
    fn size(self) -> usize {
        match self {
            Self::Fm => 699956,
            Self::Tank => 529460,
            Self::Ultra => APP_LEN,
        }
    }
    fn digest(self) -> &'static str {
        match self {
            Self::Fm => "db1642b2b6fa5c2cccb11ffd13878068bb28601678d3644049f99dc40e7edb8a",
            Self::Tank => "7e2a77f5d6706a2acc7ea59ee73d5943ce8b022b2b99f81b8030241cfc4a5877",
            Self::Ultra => "4ac3d8e719af9d454d3d7795b784972fb8cf9cf905d9ef09ba4089e5cc6f6ab9",
        }
    }
}
struct Image {
    kind: Kind,
    data: Vec<u8>,
}
impl Image {
    fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("Se requiere un archivo normal.".into());
        }
        let kind = [Kind::Fm, Kind::Tank, Kind::Ultra]
            .into_iter()
            .find(|k| k.size() as u64 == meta.len())
            .ok_or("Tamaño desconocido. Admite FM-1 V015, Tank-G V2 V099 y Alpha 14.1 V2.")?;
        let mut data = Vec::with_capacity(kind.size());
        file.take(kind.size() as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        Self::verified(kind, data)
    }
    fn verified(kind: Kind, data: Vec<u8>) -> Result<Self, String> {
        if data.len() != kind.size() || format!("{:x}", Sha256::digest(&data)) != kind.digest() {
            return Err(
                "El archivo no coincide con una versión verificada. Ejecución cancelada.".into(),
            );
        }
        Ok(Self { kind, data })
    }
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Mode {
    Base,
    Entry,
    Prepared,
}
impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Base => "Primer byte",
            Self::Entry => "Sólo entrada",
            Self::Prepared => "Con estado inicial",
        }
    }
}
fn machine(
    image: &Image,
    source: Option<&Image>,
    mode: Mode,
    jit: bool,
) -> Result<Machine, String> {
    let mut m = construct(image, source, mode, jit)?;
    if image.kind != Kind::Fm {
        if mode != Mode::Prepared {
            crate::wl82::board(&mut m)
        }
        crate::wl82::check_boot(&mut m, mode == Mode::Prepared)?;
    }
    Ok(m)
}
fn construct(
    image: &Image,
    source: Option<&Image>,
    mode: Mode,
    jit: bool,
) -> Result<Machine, String> {
    let opt = Options {
        mhz: if image.kind == Kind::Fm {
            240
        } else {
            TANK_MHZ
        },
        jit,
        ..Default::default()
    };
    if image.kind != Kind::Ultra {
        let stock = fm1_soc::stock_from_package(&image.data, None)?;
        if image.kind == Kind::Tank && stock.identity != "TANK-Gv2_099" {
            return Err("Modelo de fábrica inesperado".into());
        }
        return Ok(match mode {
            Mode::Base => Machine::from_image(stock.xip, XIP_BASE, &opt),
            Mode::Entry => Machine::from_image(stock.xip, stock.entry, &opt),
            Mode::Prepared => Machine::from_stock(stock, &opt),
        });
    }
    if mode == Mode::Base {
        return Ok(Machine::from_image(image.data.clone(), XIP_BASE, &opt));
    }
    let tank = source
        .filter(|s| s.kind == Kind::Tank)
        .ok_or("Falta el paquete oficial TANK-Gv2.fwsc V099 para comparar el arranque.")?;
    let mut stock = fm1_soc::stock_from_package(&tank.data, None)?;
    if stock.identity != "TANK-Gv2_099"
        || stock.flash.len() != 1 << 20
        || !(XIP_BASE..XIP_BASE + APP_LEN as u32).contains(&stock.entry)
    {
        return Err("La geometría o la identidad de la placa no coincide.".into());
    }
    // Test the factory entry as a hypothesis. The .bin is copied verbatim.
    // No patched code, persistent image, or output from this machine is exported.
    if mode == Mode::Entry {
        return Ok(Machine::from_image(image.data.clone(), stock.entry, &opt));
    }
    stock.flash[APP..END].copy_from_slice(&image.data);
    stock.xip = image.data.clone();
    let m = Machine::from_stock(stock, &opt);
    if m.soc.xip != image.data || m.soc.flash.mem[APP..END] != image.data {
        return Err("Falló la comprobación de la copia en memoria.".into());
    }
    Ok(m)
}
#[derive(Debug, PartialEq, Eq)]
struct Trace {
    start: u32,
    pc: u32,
    cpu0: u64,
    cpu1: u64,
    halves: u64,
    pcm: usize,
    resets: u32,
    diag: fm1_soc::TankDiag,
    cycles: u64,
    reason: &'static str,
}
#[derive(Debug, Default, PartialEq, Eq, Clone)]
struct Sample {
    cpu0: (u32, u64, [u32; 16]),
    cpu1: Option<(u32, u64, [u32; 16])>,
    dma: (u64, usize),
    resets: u32,
}
fn compare(a: &[Sample], b: &[Sample]) -> String {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x != y {
            let field = if x.cpu0 != y.cpu0 {
                "CPU0"
            } else if x.cpu1 != y.cpu1 {
                "CPU1"
            } else if x.dma != y.dma {
                "DMA/PCM"
            } else {
                "reinicios"
            };
            return format!(
                "Primera diferencia observada en tanda {} · {} · PC CPU0 {:#010x} / {:#010x}",
                i + 1,
                field,
                x.cpu0.0,
                y.cpu0.0
            );
        }
    }
    if a.len() != b.len() {
        return format!("Duración distinta desde tanda {}", a.len().min(b.len()) + 1);
    }
    format!("{} controles de CPU, DMA y reinicios coinciden.", a.len())
}
fn execute(mut m: Machine) -> Result<(Trace, u64, Vec<Sample>), String> {
    let mut checkpoints = Vec::with_capacity(SLICES as usize);
    let start = m.cpu.pc;
    m.cpu.profile = m.cpu.jit_on;
    let mut reason = "Límite de ejecución";
    let mut epoch = (0, 0);
    for _ in 0..SLICES {
        if CANCEL.load(Ordering::Acquire) {
            return Err("Prueba detenida.".into());
        }
        let result = m.run(SLICE);
        if epoch.0 != m.soc.resets {
            epoch = (m.soc.resets, m.soc.periph.audio_halves);
        }
        checkpoints.push(Sample {
            cpu0: (m.cpu.pc, m.cpu.insn_count, m.cpu.regs),
            cpu1: m.cpu1.as_ref().map(|c| (c.pc, c.insn_count, c.regs)),
            dma: (m.soc.periph.audio_halves, m.soc.periph.audio.len()),
            resets: m.soc.resets,
        });
        if let Err(e) = result {
            reason = if e.contains("UnknownInstruction") {
                "Instrucción desconocida"
            } else if e.contains("Decode") {
                "Error de decodificación"
            } else {
                "CPU detenida por el emulador"
            };
            break;
        }
        if m.cpu1.as_ref().is_some_and(|c| c.insn_count > 0)
            && m.soc.periph.audio_halves.saturating_sub(epoch.1) >= HALF_GOAL
            && !m.soc.periph.audio.is_empty()
        {
            reason = "Segundo núcleo y DMA activos";
            break;
        }
    }
    Ok((
        Trace {
            start,
            pc: m.cpu.pc,
            cpu0: m.cpu.insn_count,
            cpu1: m.cpu1.as_ref().map_or(0, |c| c.insn_count),
            halves: m.soc.periph.audio_halves,
            pcm: m.soc.periph.audio.len(),
            resets: m.soc.resets,
            diag: m.soc.tank_diag,
            cycles: m.soc.periph.cycles,
            reason,
        },
        m.cpu.jit_insns,
        checkpoints,
    ))
}
pub fn long(path: &Path, delay: u64, fixture: bool) -> Result<String, String> {
    let image = Image::load(path)?;
    if image.kind != Kind::Tank {
        return Err("Este ensayo requiere V099.".into());
    }
    let mut m = machine(&image, None, Mode::Prepared, true)?;
    if delay > 1000 {
        return Err("SARADC fuera del rango experimental 0–1000 µs".into());
    }
    m.soc.periph.tank_adc_delay = delay * TANK_MHZ;
    let mut log = format!(
        "Tank-G V2 V099 · SARADC {delay} µs · {} · JIT · 396 MHz supuestos\n",
        image.kind.digest()
    );
    let mut next = 0;
    let mut injected = None;
    let mut resets_at_input = 0;
    let mut known = std::collections::BTreeMap::new();
    for _ in 0..50_000 {
        m.run(SLICE)?;
        if fixture
            && injected.is_none()
            && m.soc.periph.cycles >= 792_000_000
            && m.soc.periph.audio_halves > 0
        {
            // One finite numerical test vector after two simulated seconds.
            injected = Some(m.soc.periph.audio.len());
            resets_at_input = m.soc.resets;
            for i in 0..2048u32 {
                let x = if i == 0 { 0x10_0000 } else { (i % 257) * 4096 };
                m.soc.tank_rx.extend([x, x]);
            }
        }
        let d = &m.soc.tank_diag;
        let cycles = m.soc.periph.cycles;
        if cycles >= next {
            writeln!(log,"{:.3} ms · PC {:#x} · CPU1 {} · reinicios {} · ALNK0/1 {}/{} · DAC/ADC {}/{} · DMA {} · SARADC {} · desconocidos {} · IRQ {:?}",cycles as f64/396000.,m.cpu.pc,m.cpu1.as_ref().map_or(0,|c|c.insn_count),m.soc.resets,d.alnk,d.alnk1,d.dac,d.mic,m.soc.periph.audio_halves,d.adc,d.unknown,d.irq).unwrap();
            next += 99_000_000;
        }
        if cycles >= 1_980_000_000 {
            break;
        }
    }
    for a in m.soc.unknown_accesses() {
        *known.entry((a.addr, a.is_write)).or_insert(0usize) += 1
    }
    if fixture {
        let start = injected.ok_or("No hubo DMA para entregar el vector")?;
        if !m.soc.tank_rx.is_empty() {
            return Err("Vector incompleto".into());
        }
        let data = &m.soc.periph.audio;
        if data[..start].iter().any(|&x| x != 0)
            || data[start..].iter().all(|&x| x == 0)
            || m.soc.tank_diag.invalid_dma > 0
            || m.soc.resets != resets_at_input
            || m.soc.cpu1_fault.is_some()
        {
            return Err(format!(
                "{log}\nRespuesta al vector ausente, contaminada, reinicio, fallo de CPU1 o DMA inválido"
            ));
        }
        writeln!(log,"Vector numérico de 4096 palabras desde {start} · no nulos antes {} / después {} · primer cambio relativo {:?}",data[..start].iter().filter(|&&v|v!=0).count(),data[start..].iter().filter(|&&v|v!=0).count(),data[start..].iter().position(|&v|v!=0)).unwrap();
    }
    let d = &m.soc.tank_diag;
    writeln!(log,"Primera lectura de página cero (ciclos, dirección) {:?} · primer reinicio (ciclos, causa) {:?} · DMA inválido {} · PCM {} valores, {} distintos de cero",d.first_null,d.first_reset,d.invalid_dma,m.soc.periph.audio.len(),m.soc.periph.audio.iter().filter(|&&v|v!=0).count()).unwrap();
    writeln!(
        log,
        "Primera excepción (ciclos, DBG, EMU) {:?} · primeros registros ALNK0 {:x?}",
        m.soc.tank_diag.first_exception, m.soc.tank_diag.first_alnk
    )
    .unwrap();
    writeln!(log, "Canales SARADC 0–15 · {:?}", m.soc.tank_diag.channels).unwrap();
    writeln!(
        log,
        "Accesos desconocidos en ventana final de {} registros",
        m.soc.unknown_accesses().len()
    )
    .unwrap();
    for ((a, w), n) in known.into_iter().take(64) {
        writeln!(log, "{a:#010x} {} {n}", if w { "W" } else { "R" }).unwrap()
    }
    if m.soc.periph.cycles < 1_980_000_000 {
        return Err(format!("{log}\nPresupuesto agotado"));
    }
    Ok(log)
}

pub fn probe(path: &Path, base: Option<&Path>) -> Result<String, String> {
    let image = Image::load(path)?;
    let source = base.map(Image::load).transpose()?;
    if let Some(s) = &source {
        if image.kind != Kind::Ultra || s.kind != Kind::Tank {
            return Err("Selecciona primero Alpha 14.1 V2 y después la Tank-G V2 V099.".into());
        }
    }
    let mut log = format!(
        "{} · SHA-256 verificado\n{}\n",
        image.kind.name(),
        image.kind.digest()
    );
    if source.is_some() {
        writeln!(
            log,
            "Paquete Tank-G V2 V099 verificado. Estado de arranque experimental."
        )
        .unwrap();
    }
    let profile = if image.kind == Kind::Fm {
        "FM-1"
    } else {
        "Tank-G V2 experimental · reloj supuesto 396 MHz"
    };
    writeln!(log, "Perfil {profile}. Salida física desactivada.").unwrap();
    let mut trials = vec![(Mode::Base, 0), (Mode::Entry, 0), (Mode::Prepared, 0)];
    if image.kind == Kind::Tank {
        trials.push((Mode::Prepared, ADC_US));
    }
    for (mode, us) in trials {
        if image.kind == Kind::Ultra && mode != Mode::Base && source.is_none() {
            break;
        }
        let trial = |jit| {
            let mut m = machine(&image, source.as_ref(), mode, jit)?;
            m.soc.periph.tank_adc_delay = us * TANK_MHZ;
            execute(m)
        };
        let (a, _, left) = trial(false)?;
        let (b, compiled, right) = trial(true)?;
        writeln!(log, "\n{} · PC inicial {:#010x}", mode.name(), a.start).unwrap();
        if image.kind == Kind::Tank {
            writeln!(log, "Conversión SARADC simulada {us} µs").unwrap();
        }
        writeln!(log, "{}", compare(&left, &right)).unwrap();
        for (label, t) in [("Intérprete", &a), ("JIT solicitado", &b)] {
            writeln!(log,"{label} · {} · PC {:#010x}\nCPU0 {} / CPU1 {} · DMA {} mitades · PCM {} valores · reinicios {}",t.reason,t.pc,t.cpu0,t.cpu1,t.halves,t.pcm,t.resets).unwrap();
        }
        if image.kind != Kind::Fm {
            let d = &a.diag;
            writeln!(log,"Intérprete · {} ciclos · escrituras ALNK0 {} / ALNK1 {} / DAC {} / ADC audio {} / SARADC {} / temporizadores {} / tick {} / GPIO {}",a.cycles,d.alnk,d.alnk1,d.dac,d.mic,d.adc,d.timer,d.tick,d.gpio).unwrap();
            writeln!(
                log,
                "Accesos desconocidos {} · primero {:?} · MMIO JIT {}",
                d.unknown,
                d.first_unknown
                    .map(|(addr, w)| format!("{addr:#010x} {}", if w { "W" } else { "R" })),
                if a.diag == b.diag {
                    "igual"
                } else {
                    "diferente"
                }
            )
            .unwrap();
            for (addr, hits) in &d.writes {
                write!(log, "{addr:#x}×{hits} ").unwrap()
            }
            writeln!(log, " · sin detalle {}", d.dropped).unwrap();
        }
        writeln!(
            log,
            "Instrucciones JIT CPU0 {compiled} · contadores y PC {}",
            if a == b { "coinciden" } else { "difieren" }
        )
        .unwrap();
    }
    if image.kind == Kind::Ultra && source.is_none() {
        log += "\nUsa «Comparar V099» para probar la entrada y el estado inicial de fábrica.\n"
    }
    if image.kind == Kind::Ultra {
        log += "\nArranque de UltraRig sin confirmar. No hay procesamiento de guitarra.";
    } else {
        log += "\nPrueba de fábrica. La actividad de DMA no verifica efectos de UltraRig.";
    }
    Ok(log)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_digest() {
        for k in [Kind::Tank, Kind::Fm, Kind::Ultra] {
            assert!(Image::verified(k, vec![0; k.size()]).is_err())
        }
    }
    #[test]
    fn rejects_truncation() {
        assert!(Image::verified(Kind::Ultra, vec![]).is_err())
    }
    #[test]
    fn missing() {
        assert!(probe(Path::new("no-existe.bin"), None).is_err())
    }
    #[test]
    fn compare_transient() {
        let a = vec![Sample::default(); 3];
        let mut b = a.clone();
        b[1].cpu0.2[4] = 42;
        assert!(compare(&a, &b).contains("tanda 2 · CPU0"));
        assert!(compare(&a, &a[..1]).contains("desde tanda 2"));
        assert!(compare(&a, &a).contains("3 controles"));
    }
    fn input(key: &str) -> Image {
        Image::load(Path::new(&std::env::var_os(key).expect(key))).unwrap()
    }
    fn pair(image: &Image, source: Option<&Image>, mode: Mode) -> Trace {
        let (a, _, left) = execute(machine(image, source, mode, false).unwrap()).unwrap();
        let (b, compiled, right) = execute(machine(image, source, mode, true).unwrap()).unwrap();
        assert!(left == right, "{}", compare(&left, &right));
        assert_eq!(a, b);
        if a.cpu0 > 1_000_000 {
            assert!(compiled > 0);
        }
        a
    }
    #[test]
    #[ignore = "requiere FM1_V15"]
    fn fm_reference() {
        let fm = input("FM1_V15");
        assert_eq!(fm.kind, Kind::Fm);
        assert_eq!(pair(&fm, None, Mode::Base).cpu0, 0);
        assert_eq!(pair(&fm, None, Mode::Entry).halves, 0);
        let t = pair(&fm, None, Mode::Prepared);
        assert!(t.cpu1 > 0 && t.halves >= 16 && t.pcm > 0);
    }
    #[test]
    #[ignore = "requiere TANK_V99"]
    fn tank_reference() {
        let t = input("TANK_V99");
        assert_eq!(t.kind, Kind::Tank);
        assert_eq!(pair(&t, None, Mode::Base).cpu0, 0);
        let direct = pair(&t, None, Mode::Entry);
        assert!(direct.resets > 0 && direct.cpu1 == 0);
        let a = pair(&t, None, Mode::Prepared);
        assert_eq!(a.resets, 0);
        assert!(a.cpu1 > 0 && a.cpu0 > 1_000_000);
    }
    #[test]
    #[ignore = "requiere TANK_V99"]
    fn tank_timed_reference() {
        let t = input("TANK_V99");
        assert_eq!(t.kind, Kind::Tank);
        let run = |jit| {
            let mut m = machine(&t, None, Mode::Prepared, jit).unwrap();
            m.soc.periph.tank_adc_delay = ADC_US * TANK_MHZ;
            execute(m).unwrap()
        };
        let (a, _, l) = run(false);
        let (b, j, r) = run(true);
        assert!(l == r, "{}", compare(&l, &r));
        assert_eq!(a, b);
        assert!(j > 0 && a.cpu1 > 0 && a.halves >= 16 && a.pcm > 0 && a.resets <= 1);
        assert_eq!(a.diag.invalid_dma, 0);
        assert!(a.diag.irq.iter().any(|&(irq, n)| irq == 11 && n >= 15));
    }
    #[test]
    #[ignore = "requiere UR141 y TANK_V99"]
    fn ultra_historical_stop_regression() {
        let u = input("UR141");
        let t = input("TANK_V99");
        assert_eq!(u.kind, Kind::Ultra);
        assert!(machine(&u, None, Mode::Prepared, false).is_err());
        assert_eq!(pair(&u, None, Mode::Base).cpu0, 0);
        let a = pair(&u, Some(&t), Mode::Entry);
        let b = pair(&u, Some(&t), Mode::Prepared);
        assert_eq!(a.start, b.start);
        assert_eq!(a.cpu0, 3);
        assert_eq!(a, b);
        assert_eq!(b.pc, 0x02000126);
        assert_eq!(b.reason, "Instrucción desconocida");
        assert_eq!(b.halves, 0);
        assert_eq!(b.cpu1, 0);
        assert_eq!(b.diag, fm1_soc::TankDiag::default());
    }
}
