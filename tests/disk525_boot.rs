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

/// A boot sector that sets up hi-res, plots a lone pixel in a byte with the shift bit set, and
/// optionally clears AN3 (`$C05E`) as Prince of Persia does for its screen colour effect.
fn hires_image(clear_an3: bool) -> Vec<u8> {
    let mut code = vec![
        0x01, // sectors to load
        0x8D, 0x0C, 0xC0, // STA $C00C: 80 columns off
        0xAD, 0x50, 0xC0, // LDA $C050: graphics
        0xAD, 0x52, 0xC0, // LDA $C052: full screen
        0xAD, 0x54, 0xC0, // LDA $C054: page 1
        0xAD, 0x57, 0xC0, // LDA $C057: hi-res
        0xA9, 0x81, // LDA #$81
        0x8D, 0x00, 0x20, // STA $2000: pixel 0 alone, shift bit set
    ];
    code.extend_from_slice(&[0xAD, if clear_an3 { 0x5E } else { 0x5F }, 0xC0]);
    let here = 0x800 + code.len() as u16;
    code.extend_from_slice(&[0x4C, here as u8, (here >> 8) as u8]); // spin
    let mut img = vec![0u8; gcr525::DISK_BYTES];
    img[..code.len()].copy_from_slice(&code);
    img
}

fn hires_pixel(image: Vec<u8>) -> Option<u32> {
    let rom = common::rom3()?;
    let mut gs = Gs::new(rom, 1024).unwrap();
    let path = std::env::temp_dir().join("a2gs_hires525.dsk");
    std::fs::write(&path, &image).unwrap();
    gs.insert_disk525(&path, 0).unwrap();
    gs.run_ticks((14.0 * clock::MASTER_HZ) as u64);
    let _ = std::fs::remove_file(&path);
    // Apple II hi-res pixel 0 of line 0 is at canvas (40, 8).
    Some(gs.hw.render_frame(false).pixel(40, 8))
}

#[test]
fn an3_changes_the_colour_of_a_shifted_hires_pixel_in_a_booted_program() {
    use apple2gs_rs::machine::video::APPLE_COLORS;
    let (Some(normal), Some(effect)) = (
        hires_pixel(hires_image(false)),
        hires_pixel(hires_image(true)),
    ) else {
        return;
    };
    assert_eq!(normal, APPLE_COLORS[6], "blue with AN3 set");
    assert_eq!(effect, APPLE_COLORS[3], "violet with AN3 cleared");
}
