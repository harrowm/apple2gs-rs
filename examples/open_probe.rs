//! Show the CPU's accesses to unmapped memory (RAM probing) during boot.
//! `cargo run --release --example open_probe -- rom seconds`
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let mut gs = Gs::new(rom, 1024).unwrap();
    if let Some(d) = a.next() {
        gs.insert_disk(std::path::Path::new(&d), false).unwrap();
    }
    gs.hw.open_trace = Some(Vec::new());
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
    let t = gs.hw.open_trace.take().unwrap();
    println!("{} accesses to unmapped memory", t.len());
    for (addr, w, v) in t.iter().skip(456).take(60) {
        println!("{} {addr:06X} {v:02X}", if *w { "W" } else { "R" });
    }
}
