//! The IWM's 3.5" write path with the real ROM: a boot block asks the ROM's own slot-5 driver to
//! write a block, and the bytes it shifts out must end up in the image and its file.
mod common;

use apple2gs_rs::machine::{Gs, clock};

/// A boot block that fills `$2000-$21FF` with 0,1,..,255,0,1,..,255, has the slot-5 driver write it
/// to block 100, stores the driver's result (A) at `$0300`, then spins.
fn writer_image() -> Vec<u8> {
    let mut img = vec![0u8; 1600 * 512];
    #[rustfmt::skip]
    let code: Vec<u8> = vec![
        0x01,                   // $0800
        0xA2, 0x00,             // $0801 LDX #0
        0x8A,                   // $0803 TXA
        0x9D, 0x00, 0x20,       // $0804 STA $2000,X
        0x9D, 0x00, 0x21,       // $0807 STA $2100,X
        0xE8,                   // $080A INX
        0xD0, 0xF6,             // $080B BNE $0803
        0xA9, 0x02, 0x85, 0x42, // command: write
        0xA9, 0x50, 0x85, 0x43, // unit: slot 5 drive 1
        0xA9, 0x00, 0x85, 0x44, // buffer $2000
        0xA9, 0x20, 0x85, 0x45,
        0xA9, 0x64, 0x85, 0x46, // block 100
        0xA9, 0x00, 0x85, 0x47,
        0x20, 0x0A, 0xC5,       // JSR $C50A
        0x8D, 0x00, 0x03,       // STA $0300
        0xA9, 0x01, 0x8D, 0x01, 0x03, // done flag at $0301
        0x4C, 0x2F, 0x08,       // spin
    ];
    img[..code.len()].copy_from_slice(&code);
    img
}

#[test]
fn the_roms_driver_can_write_a_block_to_the_3_5_inch_drive() {
    let Some(rom) = common::rom3() else { return };
    let dir = std::env::temp_dir().join(format!("a2gs-w35-rom-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.po");
    std::fs::write(&path, writer_image()).unwrap();
    let mut gs = Gs::new(rom, 1024).unwrap();
    gs.insert_disk35(&path).unwrap();
    gs.reset();
    gs.run_ticks((20.0 * clock::MASTER_HZ) as u64);
    assert_eq!(gs.hw.peek(0x301), 1, "the boot block reached the end");
    assert_eq!(gs.hw.peek(0x300), 0, "the driver reported no error");
    let file = std::fs::read(&path).unwrap();
    let block = &file[100 * 512..101 * 512];
    let expect: Vec<u8> = (0..512).map(|i| i as u8).collect();
    assert_eq!(block, &expect[..], "block 100 in the file");
    assert_eq!(&file[..8], &writer_image()[..8], "block 0 is untouched");
    std::fs::remove_dir_all(&dir).ok();
}
