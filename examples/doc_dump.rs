//! Boot a disk, run to `seconds`, and print every running DOC oscillator's registers a few times.
//! `cargo run --release --example doc_dump -- rom disk seconds`
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let mut gs = Gs::new(rom, 1024).unwrap();
    if std::env::var("DRIVE35").is_ok() {
        gs.insert_disk35(std::path::Path::new(&disk)).unwrap();
    } else {
        gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    }
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
    for round in 0..4 {
        println!(
            "-- t={:.2}s  enable={:02X} master={}",
            gs.hw.time as f64 / clock::MASTER_HZ,
            gs.hw.sound.doc.read(0xE1),
            gs.hw.sound.doc.master
        );
        for n in 0..32u8 {
            let d = &mut gs.hw.sound.doc;
            let c = d.read(0xA0 + n);
            if c & 1 == 0 || std::env::var("ALL").is_ok() {
                println!(
                    "osc {n:2}: freq={:02X}{:02X} vol={:02X} ptr={:02X} ctl={c:02X} size/res={:02X} data={:02X}",
                    d.read(0x20 + n),
                    d.read(n),
                    d.read(0x40 + n),
                    d.read(0x80 + n),
                    d.read(0xC0 + n),
                    d.read(0x60 + n)
                );
            }
        }
        gs.run_ticks((0.37 * clock::MASTER_HZ) as u64);
        let _ = round;
    }
}
