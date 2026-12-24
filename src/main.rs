#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod asio;
#[cfg(any(windows, test))]
mod meter;
use fm1_core::Bus;
use fm1_soc::{
    machine::{Machine, Options},
    RAM_BASE, XIP_BASE,
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Instant};
const HASH: &str = "4ac3d8e719af9d454d3d7795b784972fb8cf9cf905d9ef09ba4089e5cc6f6ab9";
const SIZE: usize = 640 * 1024;
fn identify(b: &[u8]) -> Result<(), String> {
    if b.len() != SIZE {
        return Err(format!(
            "Tamaño incorrecto ({}). Se requieren {} bytes para Tank-G V2 alpha 14.1.",
            b.len(),
            SIZE
        ));
    }
    let actual = format!("{:x}", Sha256::digest(b));
    if actual != HASH {
        return Err(format!(
            "Imagen desconocida. No se ejecutó. SHA-256 {actual}"
        ));
    }
    Ok(())
}
fn probe(p: &Path) -> Result<String, String> {
    if fs::metadata(p).map_err(|e| e.to_string())?.len() != SIZE as u64 {
        return Err("Selecciona a141pub_g_app.bin de 655360 bytes.".into());
    }
    let b = fs::read(p).map_err(|e| e.to_string())?;
    identify(&b)?;
    let options = Options {
        mhz: 396,
        ..Default::default()
    };
    let pkg = match Machine::from_package(&b, None, &options) {
        Ok(_) => "Reconocido, falta validar la placa".to_owned(),
        Err(e) => format!("Rechazado por el lector de paquetes ({e})"),
    };
    let mut m = Machine::from_image(
        b,
        XIP_BASE,
        &Options {
            mhz: 396,
            ..Default::default()
        },
    );
    let status = match m.run(4096) {
        Err(e) if e.contains("UnknownInstruction") => {
            "Instrucción desconocida al decodificar el primer bloque.".into()
        }
        Err(e) => e,
        Ok(_) => "Se alcanzó el límite de la prueba, sin confirmar el arranque.".into(),
    };
    Ok(format!("Tank-G V2  ·  UltraRig Alpha 14.1\nSHA-256 verificado   {HASH}\nPartición de aplicación de 640 KiB, no es una captura de la placa completa.\n{pkg}\n\nPrueba directa desde el primer byte como XIP, sin cargador.\n{status}\nPC {:#010x}   |   Instrucciones {}   |   Medios búferes de salida {}\nArranque de UltraRig sin confirmar. Audio de firmware deshabilitado.",m.cpu.pc,m.cpu.insn_count,m.soc.periph.audio_halves))
}
fn bench() -> Result<String, String> {
    let mut code = vec![0xd5, 0xec, 0x10, 0x2e, 0x61, 0xff, 0x20, 0x20, 0xfb, 0xff];
    code.resize(512, 0);
    let mut m = Machine::from_image(
        code,
        XIP_BASE,
        &Options {
            jit: true,
            skip_idle: false,
            mhz: 396,
            ..Default::default()
        },
    );
    m.soc.loop_skip.enabled = false;
    m.cpu.regs[1] = RAM_BASE + 0x1000 + 544;
    m.soc.write32(RAM_BASE + 0x1000, 0x20);
    m.run(10000)?;
    let t = Instant::now();
    let start = m.cpu.insn_count;
    for _ in 0..200 {
        m.run(50000)?;
    }
    let rate = (m.cpu.insn_count - start) as f64 / t.elapsed().as_secs_f64() / 1e6;
    if m.cpu.regs[2] != 32 || m.cpu.pc != XIP_BASE {
        return Err("Fallo de lectura o salto en el núcleo.".into());
    }
    Ok(format!("Núcleo pi32v2  ·  lectura de RAM y salto verificados\n{rate:.1} millones de instrucciones/s en bucle sintético.\nJIT solicitado. El resultado no mide efectos ni predice la latencia de UltraRig."))
}
fn dma_check() -> Result<String, String> {
    let mut m = Machine::from_image(
        vec![0; 256],
        XIP_BASE,
        &Options {
            mhz: 396,
            ..Default::default()
        },
    );
    let a = RAM_BASE + 0x10000;
    let soc = &mut m.soc;
    for i in 0..256u32 {
        soc.write32(a + 4 * i, ((i as i32 - 128) * 256) as u32);
    }
    soc.write32(0x12e1c, a);
    soc.write32(0x12e20, 128);
    soc.write32(0x12e00, 0x800);
    for _ in 0..2 {
        soc.advance(64 * 544 * 396 / 24)
    }
    if soc.periph.audio.len() != 256 || !soc.periph.audio.iter().copied().eq(-128i16..128i16) {
        return Err("Fallo DMA de doble búfer".into());
    }
    Ok("DMA del FM-1 verificado con dos mitades de 64 cuadros.\nEl reloj y el cableado de audio de la Tank-G aún requieren validación.".into())
}
fn suite() -> Result<String, String> {
    Ok(format!("{}\n\n{}", bench()?, dma_check()?))
}
#[cfg(not(windows))]
fn main() {
    let arg = std::env::args_os().nth(1);
    let r = if let Some(p) = arg {
        probe(Path::new(&p))
    } else {
        suite()
    };
    match r {
        Ok(v) => println!("{v}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}
#[cfg(windows)]
mod panel {
    use super::*;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    extern "C" {
        pub fn panel_main();
    }
    #[no_mangle]
    pub unsafe extern "C" fn execute(
        op: i32,
        path: *const u16,
        len: usize,
        i: i32,
        c: i32,
        n: i32,
        out: *mut u16,
        cap: usize,
    ) {
        let result = std::panic::catch_unwind(|| match op {
            0 => suite(),
            1 => probe(Path::new(&OsString::from_wide(std::slice::from_raw_parts(
                path, len,
            )))),
            2 => Ok(asio::list().join("\n")),
            3 => asio::check(i as usize, c, n),
            4 => {
                asio::cancel();
                Ok(String::new())
            }
            _ => Err("Operación no disponible".into()),
        })
        .unwrap_or_else(|_| Err("La prueba se interrumpió.".into()));
        let text = result
            .unwrap_or_else(|e| format!("Error · {e}"))
            .replace('\n', "\r\n");
        let mut used = 0;
        for unit in text.encode_utf16().take(cap - 1) {
            out.add(used).write(unit);
            used += 1
        }
        out.add(used).write(0);
    }
}
#[cfg(windows)]
fn main() {
    unsafe { panel::panel_main() }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty() {
        assert!(identify(&[]).is_err())
    }
    #[test]
    fn wrong_build() {
        assert!(identify(&vec![0; SIZE]).is_err())
    }
    #[test]
    fn io() {
        assert!(probe(Path::new("no-existe.bin")).is_err())
    }
    #[test]
    fn core() {
        bench().unwrap();
    }
    #[test]
    fn double_buffer() {
        dma_check().unwrap();
    }
    #[test]
    fn official_if_supplied() {
        if let Some(p) = std::env::var_os("UR141") {
            let log = probe(Path::new(&p)).unwrap();
            assert!(log.contains("SHA-256 verificado"));
            assert!(log.contains("Instrucción desconocida"));
            assert!(log.contains("Instrucciones 0   |   Medios búferes de salida 0"));
        }
    }
}
