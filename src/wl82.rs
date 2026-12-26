// This application is independent of proprietary images and uses a test-only ABI.
use fm1_core::Bus;
use fm1_soc::{
    machine::{Machine, Options, BOOT_PARAMS},
    Board, OVL_BASE, RAM_BASE, SRAM2_BASE, XIP_BASE,
};
pub fn board(m: &mut Machine) {
    m.soc.set_board(Board::TankGv2);
    m.usr = None;
    m.usr_layout = fm1_soc::fwsc::UsrLayout::of(Board::TankGv2);
}
pub fn check_boot(m: &mut Machine, prepared: bool) -> Result<(), String> {
    let r0 = m.cpu.regs[0];
    let expected = BOOT_PARAMS + if prepared { 24 } else { 64 };
    if m.soc.board != Board::TankGv2
        || m.soc.periph.board != Board::TankGv2
        || m.usr.is_some()
        || r0 != BOOT_PARAMS
        || m.soc.read32(r0) != expected
        || m.soc.flash.mem.len() != 1 << 20
        || m.cpu
            .pc
            .checked_sub(XIP_BASE)
            .is_none_or(|pos| pos % 2 != 0 || pos as usize + 2 > m.soc.xip.len())
    {
        return Err("Perfil Tank-G o parámetros de arranque incoherentes".into());
    }
    Ok(())
}
fn run(jit: bool) -> Result<[u32; 6], String> {
    let hex = include_str!("../lab/guest.hex").trim();
    let mut rom = vec![0; 0x120];
    if !hex.is_ascii() || hex.len() % 2 != 0 {
        return Err("Fixture inválida".into());
    }
    for i in (0..hex.len()).step_by(2) {
        rom.push(u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| "Hex inválido")?)
    }
    let mut m = Machine::from_image(
        rom,
        XIP_BASE + 0x120,
        &Options {
            mhz: 396,
            jit,
            user: false,
            skip_idle: false,
            ..Default::default()
        },
    );
    board(&mut m);
    check_boot(&mut m, false)?;
    m.cpu.sp = RAM_BASE + 0x38000;
    m.cpu.profile = jit;
    for (i, a) in [RAM_BASE, SRAM2_BASE, OVL_BASE].into_iter().enumerate() {
        m.soc.write32(a + 0x800, 0x12340000 + i as u32);
    }
    for (i, a) in [RAM_BASE, SRAM2_BASE, OVL_BASE].into_iter().enumerate() {
        if m.soc.read32(a + 0x800) != 0x12340000 + i as u32 {
            return Err(format!("Memoria {a:#x}"));
        }
    }
    for _ in 0..160 {
        m.run(100_000)?;
        if m.soc.read32(RAM_BASE + 0x1010) == 0x600d {
            break;
        }
    }
    let words = std::array::from_fn(|i| m.soc.read32(RAM_BASE + 0x1000 + 4 * i as u32));
    if words != [BOOT_PARAMS, 0x2222, 1, 3, 0x600d, BOOT_PARAMS + 64]
        || m.soc.resets != 0
        || m.cpu1.as_ref().is_none_or(|cpu| cpu.insn_count == 0)
        || !m.cpu.irq_levels.is_empty()
        || m.soc.tank_diag.irq != [(63, 1), (3, 3)]
        || m.soc.tank_diag.unknown != 0
        || (jit && m.cpu.jit_insns == 0)
    {
        eprintln!(
            "ie={} sreg={:x} pending={:?} cyc={} t={}",
            m.cpu.ie,
            m.cpu.sreg_store[0],
            m.soc.pending_irq(),
            m.soc.periph.cycles,
            m.soc.periph.irq_enabled(0, 63)
        );
        return Err(format!(
            "WL82 jit={jit} PC={:#x} estado={words:x?} IRQ={:?} reinicios={} {:?}",
            m.cpu.pc, m.cpu.irq_levels, m.soc.resets, m.soc.tank_diag
        ));
    }
    Ok(words)
}
pub fn verify() -> Result<String, String> {
    if run(false)? != run(true)? {
        return Err("Resultados WL82 diferentes".into());
    }
    Ok("Programa propio pi32v2 · memoria, r0, CPU1, TIMER5 y 3 ticks por interrupción verificados en intérprete y JIT. No ejecuta FreeRTOS ni UltraRig.".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guest() {
        verify().unwrap();
    }
    #[test]
    fn profile() {
        assert_eq!(Board::of_identity("TANK-Gv2_099"), Board::TankGv2);
        assert_eq!(Board::of_identity("FM-1_015"), Board::Fm1);
        let mut m = Machine::from_image(vec![0; 8], XIP_BASE, &Options::default());
        board(&mut m);
        check_boot(&mut m, false).unwrap();
        m.cpu.regs[0] = 0;
        assert!(check_boot(&mut m, false).is_err());
        for addr in [0x12e00, 0x15100, 0x12f00, 0x12f40, 0x13100] {
            m.soc.write32(addr, 0)
        }
        let d = &m.soc.tank_diag;
        assert_eq!((d.alnk, d.alnk1, d.dac, d.mic, d.adc), (1, 1, 1, 1, 1));
    }

    #[test]
    fn adc_delay_cancel_and_isolation() {
        let mut m = Machine::from_image(vec![0; 8], XIP_BASE, &Options::default());
        board(&mut m);
        let s = &mut m.soc;
        assert_eq!(s.periph.adc_value, [512; 16]);
        s.periph.tank_adc_delay = 100;
        s.write32(0x1eef10c, 3);
        s.write32(0x13100, 0x370);
        s.advance(99);
        assert_eq!(s.pending_irq(), None);
        s.advance(1);
        assert_eq!(s.pending_irq(), Some((24, 1)));
        assert_eq!(s.read32(0x13104), 512);
        s.write32(0x13100, 0x40);
        s.write32(0x13100, 0x870);
        s.write32(0x13100, 0x40);
        s.advance(101);
        assert_eq!(s.read32(0x13100) & 128, 0);
        assert_eq!(s.pending_irq(), None);
        assert_eq!((s.tank_diag.channels[3], s.tank_diag.channels[8]), (1, 1));
    }
    #[test]
    fn tank_duplex() {
        let mut m = Machine::from_image(vec![0; 8], XIP_BASE, &Options::default());
        board(&mut m);
        let s = &mut m.soc;
        let tx = RAM_BASE + 0x1000;
        let rx = RAM_BASE + 0x2000;
        for i in 0..256 {
            s.write32(tx + 4 * i, i << 8);
            s.write32(rx + 4 * i, 123);
        }
        for (a, b) in [
            (0x12e10, tx),
            (0x12e14, rx),
            (0x12e20, 128),
            (0x12e04, 0xd5),
            (0x12e00, 0x980),
        ] {
            s.write32(a, b)
        }
        s.tank_rx.extend([43, 87]);
        for i in 0..2 {
            s.advance(64 * 544 * 10);
            assert_eq!(s.read32(0x12e08), 0x30);
            s.write32(0x12e08, 3);
            assert_eq!(s.read32(rx + 512 * i), if i == 0 { 43 } else { 0 });
            assert_eq!(s.read32(rx + 512 * i + 4), if i == 0 { 87 } else { 0 });
            if i == 0 {
                assert_eq!(s.read32(rx + 512), 123)
            }
        }
        assert!(s.periph.audio.iter().copied().eq(0..256));
        assert_eq!(s.tank_diag.invalid_dma, 0);
        s.tank_rx.push_back(999);
        // Invalid device address, overlapping halves, end outside RAM, misalignment.
        for (i, bad) in [
            0x10008,
            tx + 512,
            RAM_BASE + s.ram.len() as u32 - 512,
            rx + 2,
        ]
        .into_iter()
        .enumerate()
        {
            s.write32(0x12e14, bad);
            s.advance(64 * 544 * 10);
            assert_eq!(s.tank_diag.invalid_dma, i as u64 + 1);
            assert_eq!(s.periph.audio_halves, 2);
            assert_eq!(s.tank_rx.front(), Some(&999));
            assert_eq!(s.periph.audio.len(), 256);
        }
    }
}
