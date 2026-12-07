//! Debugger support: breakpoints, running to a stop, and disassembly. Used by the UI and by tests.

use super::Gs;
use super::memory::Hw;
use std::collections::BTreeSet;

/// Why a run stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// The requested time elapsed.
    Time,
    /// The CPU is about to execute the instruction at this 24-bit address.
    Breakpoint(u32),
}

/// One disassembled instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub addr: u32,
    pub bytes: Vec<u8>,
    pub text: String,
}

impl Gs {
    /// Run for at least `ticks` of the 14M clock, or until a breakpoint address is reached. The first
    /// instruction always runs, so you can continue from a breakpoint.
    pub fn run_until(&mut self, ticks: u64, breakpoints: &BTreeSet<u32>) -> Stop {
        let end = self.hw.time + ticks;
        self.step();
        while self.hw.time < end {
            let pc = self.cpu.regs.pc24();
            if breakpoints.contains(&pc) {
                return Stop::Breakpoint(pc);
            }
            self.step();
        }
        Stop::Time
    }

    /// Disassemble `count` instructions starting at `addr` using the CPU's current register widths,
    /// following REP/SEP as it goes.
    pub fn disassemble(&self, addr: u32, count: usize) -> Vec<Line> {
        disassemble(
            &self.hw,
            addr,
            count,
            self.cpu.regs.m8(),
            self.cpu.regs.x8(),
        )
    }
}

/// Disassemble `count` instructions from `addr`, starting with the given register widths.
pub fn disassemble(hw: &Hw, mut addr: u32, count: usize, mut m8: bool, mut x8: bool) -> Vec<Line> {
    let mut lines = Vec::with_capacity(count);
    for _ in 0..count {
        let (text, len) = m65c816::disasm::disassemble(|a| hw.peek(a), addr, m8, x8);
        let bytes: Vec<u8> = (0..u32::from(len)).map(|i| hw.peek(addr + i)).collect();
        if let [op @ (0xC2 | 0xE2), imm] = bytes[..] {
            let on = op == 0xE2;
            if imm & 0x20 != 0 {
                m8 = on;
            }
            if imm & 0x10 != 0 {
                x8 = on;
            }
        }
        lines.push(Line { addr, bytes, text });
        // Instructions do not cross a bank in the program counter.
        addr = addr & 0xFF_0000 | (addr as u16).wrapping_add(u16::from(len)) as u32;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gs_with_program(program: &[u8]) -> Gs {
        let mut rom = vec![0u8; 0x40000];
        rom[0x3FFFC] = 0x00;
        rom[0x3FFFD] = 0x02; // reset vector $0200
        let mut gs = Gs::new(rom, 1024).unwrap();
        for (i, b) in program.iter().enumerate() {
            gs.hw.poke(0x200 + i as u32, *b);
        }
        gs
    }

    #[test]
    fn disassembly_follows_rep_and_sep() {
        // REP #$30 / LDA #$1234 / SEP #$20 / LDA #$56
        let gs = gs_with_program(&[0xC2, 0x30, 0xA9, 0x34, 0x12, 0xE2, 0x20, 0xA9, 0x56]);
        let lines = disassemble(&gs.hw, 0x200, 4, true, true);
        assert_eq!(lines[1].bytes, vec![0xA9, 0x34, 0x12]);
        assert!(lines[1].text.contains("$1234"), "{}", lines[1].text);
        assert_eq!(lines[3].bytes, vec![0xA9, 0x56]);
        assert_eq!(lines[3].addr, 0x207);
    }

    #[test]
    fn run_stops_at_a_breakpoint_and_resumes_past_it() {
        // NOP x4, then BRA to itself
        let mut gs = gs_with_program(&[0xEA, 0xEA, 0xEA, 0xEA, 0x80, 0xFE]);
        let bp: BTreeSet<u32> = [0x202].into();
        assert_eq!(gs.run_until(1_000_000, &bp), Stop::Breakpoint(0x202));
        assert_eq!(gs.cpu.regs.pc24(), 0x202);
        // Continuing runs the instruction at the breakpoint first.
        assert_eq!(gs.run_until(1_000, &bp), Stop::Time);
        assert!(gs.hw.time > 0);
    }

    #[test]
    fn run_for_time_only() {
        let mut gs = gs_with_program(&[0x80, 0xFE]);
        let t = gs.hw.time;
        assert_eq!(gs.run_until(10_000, &BTreeSet::new()), Stop::Time);
        assert!(gs.hw.time - t >= 10_000);
    }

    #[test]
    fn the_machine_disassembles_with_its_own_register_widths() {
        let gs = gs_with_program(&[0xA9, 0x12, 0xEA]);
        let lines = gs.disassemble(0x200, 2);
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0].bytes,
            vec![0xA9, 0x12],
            "emulation mode: 8-bit accumulator"
        );
        assert_eq!(lines[1].addr, 0x202);
    }

    #[test]
    fn run_until_stops_when_the_time_is_up_and_not_before() {
        let mut gs = gs_with_program(&[0xEA; 32]);
        gs.run_ticks(2_000); // so the clock is well away from zero
        let start = gs.hw.time;
        assert_eq!(gs.run_until(5_000, &BTreeSet::new()), Stop::Time);
        let elapsed = gs.hw.time - start;
        assert!((5_000..5_200).contains(&elapsed), "{elapsed} ticks");
        // Exactly one instruction's worth of time runs exactly one instruction.
        let mut gs = gs_with_program(&[0xEA; 32]);
        gs.step(); // the reset
        let (t0, pc0) = (gs.hw.time, gs.cpu.regs.pc);
        gs.step();
        let one = gs.hw.time - t0;
        let mut gs = gs_with_program(&[0xEA; 32]);
        gs.step();
        gs.run_until(one, &BTreeSet::new());
        assert_eq!(gs.cpu.regs.pc, pc0 + 1);
    }

    #[test]
    fn rep_and_sep_change_only_the_widths_they_name() {
        // SEP #$30; LDA #1; LDX #2; REP #$20; LDA #$1234; LDX #2; REP #$10; LDX #$1234; SEP #$10; LDX #2;
        // LDA #$1234 (SEP #$10 did not touch the accumulator's width)
        let program = [
            0xE2, 0x30, 0xA9, 0x01, 0xA2, 0x02, 0xC2, 0x20, 0xA9, 0x34, 0x12, 0xA2, 0x02, 0xC2,
            0x10, 0xA2, 0x34, 0x12, 0xE2, 0x10, 0xA2, 0x02, 0xA9, 0x34, 0x12,
        ];
        let gs = gs_with_program(&program);
        let lines = gs.disassemble(0x200, 11);
        let lens: Vec<usize> = lines.iter().map(|l| l.bytes.len()).collect();
        assert_eq!(lens, [2, 2, 2, 2, 3, 2, 2, 3, 2, 2, 3], "{lines:?}");
    }
}
