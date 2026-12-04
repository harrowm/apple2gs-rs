//! Writing to a 5.25" disk with the real ROM: it boots a sector that streams a whole new track to the
//! drive with a cycle-counted loop (a byte every 32 cycles, as DOS does). That only works at
//! 1 MHz, so this also checks that the machine slows down while the drive motor is on.
mod common;

use apple2gs_rs::machine::{Gs, clock, gcr525};

/// The boot sector: waits for `$0302` to go non-zero, then writes `$2000` up to the address in
/// `$0304/$0305` to the disk with the 32-cycle protocol, and sets `$0300` to 1 (2 if the disk is
/// write protected). Boot ROM entry: `$0801`, X = slot * 16.
#[rustfmt::skip]
const BOOT: [u8; 98] = [
    0x01, 0xA9, 0x00, 0x8D, 0x00, 0x03, 0xAD, 0x02, 0x03, 0xF0, 0xFB, 0x78, 0x18, 0xFB, 0xC2, 0x10,
    0xAD, 0xED, 0xC0, 0xAD, 0xEE, 0xC0, 0x30, 0x42, 0xA2, 0x00, 0x20, 0xBF, 0x00, 0x00, 0x00, 0x8D,
    0xEF, 0xC0, 0xCD, 0xEC, 0xC0, 0xE8, 0xEC, 0x04, 0x03, 0xF0, 0x1E, 0xEA, 0xEA, 0xC5, 0x00, 0x4C,
    0x32, 0x08, 0xBF, 0x00, 0x00, 0x00, 0x8D, 0xED, 0xC0, 0xCD, 0xEC, 0xC0, 0xE8, 0xEC, 0x04, 0x03,
    0xF0, 0x07, 0xEA, 0xEA, 0xC5, 0x00, 0x4C, 0x32, 0x08, 0xA0, 0x14, 0x00, 0x88, 0xD0, 0xFD, 0xAD,
    0xEE, 0xC0, 0xA9, 0x01, 0x8D, 0x00, 0x03, 0x4C, 0x57, 0x08, 0xA9, 0x02, 0x8D, 0x00, 0x03, 0x4C,
    0x5F, 0x08,
];

fn run(path: &std::path::Path, writable: bool) -> (Gs, Vec<u8>) {
    let rom = common::rom3().expect("ROM");
    let mut original = vec![0u8; gcr525::DISK_BYTES];
    original[..BOOT.len()].copy_from_slice(&BOOT);
    // The track to write: logical sector 5 of track 0 changed.
    let mut edited = original.clone();
    for (i, b) in edited[5 * 256..6 * 256].iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(3) ^ 0x5A;
    }
    std::fs::write(path, &original).unwrap();
    if !writable {
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(path, perms).unwrap();
    }
    let mut gs = Gs::new(rom, 1024).unwrap();
    gs.insert_floppy(path).unwrap();
    gs.run_ticks((14.0 * clock::MASTER_HZ) as u64);
    let bits = gcr525::build_track(&edited, gcr525::Order::Dos, 0, 254);
    let bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |a, &b| a << 1 | u8::from(b)) << (8 - c.len()))
        .collect();
    for (i, b) in bytes.iter().enumerate() {
        gs.hw.poke(0x2000 + i as u32, *b);
    }
    let end = 0x2000 + bytes.len() as u32;
    gs.hw.poke(0x304, end as u8);
    gs.hw.poke(0x305, (end >> 8) as u8);
    gs.hw.poke(0x302, 1);
    gs.run_ticks((4.0 * clock::MASTER_HZ) as u64);
    (gs, edited)
}

#[test]
fn a_boot_sector_can_write_a_track_to_the_5_25_inch_drive() {
    if common::rom3().is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("a2gs-w525-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.dsk");
    let (gs, edited) = run(&path, true);
    assert_eq!(
        gs.hw.peek(0x300),
        1,
        "the write loop finished (pc={:06X} b800={:02X} fa={:02X}{:02X} speed={:02X})",
        gs.cpu.regs.pc24(),
        gs.hw.peek(0x800),
        gs.hw.peek(0xFB),
        gs.hw.peek(0xFA),
        gs.hw.speed
    );
    let file = std::fs::read(&path).unwrap();
    assert_eq!(file.len(), gcr525::DISK_BYTES);
    let differing: Vec<usize> = (0..gcr525::TRACK_BYTES)
        .filter(|&i| file[i] != edited[i])
        .collect();
    assert!(
        differing.is_empty(),
        "track 0 as written: {} bytes differ, first at {:?}, last at {:?}",
        differing.len(),
        differing.first(),
        differing.last()
    );
    assert!(
        file[gcr525::TRACK_BYTES..].iter().all(|&b| b == 0),
        "other tracks untouched"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_read_only_file_is_write_protected_and_left_alone() {
    if common::rom3().is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("a2gs-w525ro-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ro.dsk");
    let (gs, _) = run(&path, false);
    let can_write = std::fs::OpenOptions::new().write(true).open(&path).is_ok();
    if !can_write {
        assert_eq!(
            gs.hw.peek(0x300),
            2,
            "the boot sector saw the write-protect tab"
        );
        let file = std::fs::read(&path).unwrap();
        assert_eq!(&file[..BOOT.len()], &BOOT);
        assert!(file[BOOT.len()..].iter().all(|&b| b == 0));
    }
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&path, perms).unwrap();
    std::fs::remove_dir_all(&dir).ok();
}
