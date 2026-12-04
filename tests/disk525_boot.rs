//! Boot a synthetic 5.25" disk through the real ROM's slot-6 firmware and the Disk II drive model.
//! The ROM's own decoder is the oracle for the 6-and-2 encoding: the sector it loads at `$0800`
//! must equal the bytes in the image.
mod common;

use apple2gs_rs::machine::{Gs, clock, gcr525};

/// A 140K image whose boot sector (track 0 sector 0) is a recognisable pattern that loops forever.
fn pattern_image() -> Vec<u8> {
    let mut img = vec![0u8; gcr525::DISK_BYTES];
    for (i, b) in img[..256].iter_mut().enumerate() {
        *b = (i * 5 + 3) as u8;
    }
    img[0] = 1; // one sector to load
    img[1..4].copy_from_slice(&[0x4C, 0x01, 0x08]); // $0801: JMP $0801
    img
}

fn boots(image: Vec<u8>, ext: &str) -> Option<Vec<u8>> {
    let rom = common::rom3()?;
    let mut gs = Gs::new(rom, 1024).unwrap();
    let path = std::env::temp_dir().join(format!("a2gs_boot525.{ext}"));
    std::fs::write(&path, &image).unwrap();
    gs.insert_disk525(&path, 0).unwrap();
    gs.run_ticks((12.0 * clock::MASTER_HZ) as u64);
    let _ = std::fs::remove_file(&path);
    Some((0..256).map(|i| gs.hw.peek(0x800 + i)).collect())
}

#[test]
fn rom3_boots_a_dos_ordered_5_25_inch_disk() {
    let Some(loaded) = boots(pattern_image(), "dsk") else {
        return;
    };
    assert_eq!(
        loaded,
        pattern_image()[..256],
        "boot sector as loaded at $0800"
    );
}

#[test]
fn rom3_boots_a_prodos_ordered_5_25_inch_disk() {
    let Some(loaded) = boots(pattern_image(), "po") else {
        return;
    };
    assert_eq!(loaded, pattern_image()[..256]);
}
