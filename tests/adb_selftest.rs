//! The ROM's own ADB microcontroller self-test (the routine the Dealer Diagnostics ADB Keyboard Test
//! calls): it reads the micro's ROM through command `$09` and checks a word sum. With no dump of the
//! real ROM the emulator serves a stand-in that passes.
mod common;

use apple2gs_rs::machine::clock;

#[test]
fn the_roms_micro_self_test_passes() {
    let Some(mut gs) = common::boot(6.0) else {
        return;
    };
    // JSL $FF6F11 in native mode, then record the carry flag (clear = passed) and stop.
    let code = [
        0x22, 0x11, 0x6F, 0xFF, // JSL $FF6F11
        0xE2, 0x30, // SEP #$30 (the routine returns with 16-bit registers; the carry is kept)
        0xA9, 0x01, // LDA #1
        0x90, 0x02, // BCC +2
        0xA9, 0x02, // LDA #2 on failure
        0x8D, 0x10, 0x03, // STA $0310
        0x4C, 0x0F, 0x03, // spin
    ];
    for (i, b) in code.iter().enumerate() {
        gs.hw.poke(0x300 + i as u32, *b);
    }
    gs.cpu.regs.e = false;
    gs.cpu.regs.pc = 0x0300;
    gs.cpu.regs.pbr = 0;
    gs.cpu.regs.p &= !0x30; // 16-bit registers are set by the routine itself; start 8-bit-safe
    gs.cpu.regs.p |= 0x30;
    gs.run_ticks((12.0 * clock::MASTER_HZ) as u64);
    assert_eq!(
        gs.hw.peek(0x310),
        1,
        "carry clear: the self-test passed (pc={:06X})",
        gs.cpu.regs.pc24()
    );
}
