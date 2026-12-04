//! Boot a synthetic ProDOS-style disk through the real ROM's slot scan and the slot-7 firmware.
mod common;

use apple2gs_rs::machine::{Gs, clock};

/// An 800 KB image whose boot block prints "HELLO" on the first text line, then spins.
fn hello_image() -> Vec<u8> {
    let mut img = vec![0u8; 1600 * 512];
    #[rustfmt::skip]
    let code: [u8; 0x18] = [
        0x01,                   // $0800: first byte of a ProDOS boot block
        0xA2, 0x00,             // $0801 LDX #0
        0xBD, 0x12, 0x08,       // $0803 LDA $0812,X
        0xF0, 0x06,             // $0806 BEQ done
        0x9D, 0x00, 0x04,       // $0808 STA $0400,X
        0xE8,                   // $080B INX
        0xD0, 0xF5,             // $080C BNE $0803
        0x4C, 0x0E, 0x08,       // $080E done: JMP done
        0xEA,                   // $0811
        0xC8, 0xC5, 0xCC, 0xCC, 0xCF, 0x00, // $0812 "HELLO"
    ];
    img[..code.len()].copy_from_slice(&code);
    img
}

#[test]
fn rom3_boots_block_zero_of_a_slot_7_disk() {
    let Some(rom) = common::rom3() else { return };
    let mut gs = Gs::new(rom, 1024).unwrap();
    gs.hw.smartport.insert(hello_image(), false, None);
    gs.run_ticks((8.0 * clock::MASTER_HZ) as u64);
    let screen = gs.hw.text_page1();
    assert!(screen[0].starts_with("HELLO"), "{:#?}", screen);
}

#[test]
fn without_a_disk_the_rom_still_asks_for_one() {
    let Some(gs) = common::boot(5.0) else { return };
    assert!(
        gs.hw
            .text_page1()
            .join("\n")
            .contains("Check startup device")
    );
}

/// The "Tour of the Apple IIGS" disk (not distributed; put it in `disks/`) turns on language-card RAM
/// and then takes VBL interrupts. They must still reach the ROM's handlers (vectors read from ROM until
/// the program overwrites them) and the CPU must keep running through the loader.
#[test]
fn tour_disk_survives_language_card_and_interrupts() {
    let path = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/disks/Tour of the Apple IIGS 2.0.po"
    ));
    if !path.exists() {
        eprintln!("SKIPPED: disks/Tour of the Apple IIGS 2.0.po not found");
        return;
    }
    let Some(rom) = common::rom3() else { return };
    let mut gs = apple2gs_rs::machine::Gs::new(rom, 1024).unwrap();
    gs.insert_disk(path, false).unwrap();
    gs.run_ticks((6.0 * apple2gs_rs::machine::clock::MASTER_HZ) as u64);
    assert!(
        gs.cpu.regs.pc24() > 0x200 || gs.cpu.regs.pc24() >> 16 != 0,
        "pc {:06X}",
        gs.cpu.regs.pc24()
    );
    // The loader has switched to Super Hi-Res and the welcome box has been drawn (not the green stripes
    // of a runaway CPU): look for the white box background.
    assert_eq!(
        gs.hw.video_mode(),
        apple2gs_rs::machine::video::Mode::SuperHiRes
    );
    let frame = gs.hw.render_frame(false);
    let white = frame.pixels.iter().filter(|&&p| p == 0xFFFFFF).count();
    assert!(white > 5000, "white pixels: {white}");
}
