#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod asio;
mod meter;
use fm1_core::Bus;
use fm1_soc::{
    machine::{Machine, Options},
    RAM_BASE, XIP_BASE,
};
mod boot;
mod validate;
mod wl82;
use std::{path::Path, time::Instant};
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
    Ok(format!(
        "{}\n\n{}\n\n{}",
        bench()?,
        dma_check()?,
        meter::self_test()?
    ))
}
#[cfg(not(windows))]
fn main() {
    lab_cli();
    validate::dispatch();
    let arg = std::env::args_os().nth(1);
    let r = if let Some(p) = arg {
        boot::probe(
            Path::new(&p),
            std::env::args_os().nth(2).as_deref().map(Path::new),
        )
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
            1 => {
                let raw = std::slice::from_raw_parts(path, len);
                let mut names = raw.split(|u| *u == 0);
                let first = OsString::from_wide(names.next().unwrap_or_default());
                let second = names.next().map(OsString::from_wide);
                boot::probe(Path::new(&first), second.as_deref().map(Path::new))
            }
            5 => {
                boot::reset();
                asio::reset();
                Ok(String::new())
            }
            2 => Ok(asio::list().join("\n")),
            3 | 6 => asio::check(i as usize, c, n, op == 6),
            4 => {
                boot::cancel();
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
    lab_cli();
    validate::dispatch();
    unsafe { panel::panel_main() }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn core() {
        bench().unwrap();
    }
    #[test]
    fn double_buffer() {
        dma_check().unwrap();
    }
}

fn lab_cli() {
    let mut args = std::env::args_os().skip(1);
    let Some(cmd) = args.next() else { return };
    let result = if cmd == "--wl82" {
        wl82::verify()
    } else if cmd == "--tank-5s" || cmd == "--tank-vector" {
        args.next()
            .ok_or_else(|| "Falta V099".to_string())
            .and_then(|p| {
                boot::long(
                    Path::new(&p),
                    args.next()
                        .map(|v| {
                            v.to_string_lossy()
                                .parse()
                                .map_err(|_| "Demora no válida".to_string())
                        })
                        .transpose()?
                        .unwrap_or(boot::ADC_US),
                    cmd == "--tank-vector",
                )
            })
    } else {
        return;
    };
    match result {
        Ok(msg) => println!("{msg}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
    std::process::exit(0)
}
