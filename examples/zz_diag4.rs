//! Scratch: after a key string, log the first-visit order of code addresses and the I/O touched.
use apple2gs_rs::machine::{Gs, clock};
use std::collections::{BTreeMap, BTreeSet};
fn main() {
    let mut a = std::env::args().skip(1);
    let keys = a
        .next()
        .unwrap()
        .replace("\\r", "\r")
        .replace("\\e", "\x1b");
    let last = keys.len() - 1;
    let mut gs = Gs::new(std::fs::read("roms/ROM3.bin").unwrap(), 1024).unwrap();
    gs.insert_floppy(std::path::Path::new(
        "disks/Apple IIgs Dealer Diagnostics_v3.0.po",
    ))
    .unwrap();
    gs.run_ticks((15.0 * clock::MASTER_HZ) as u64);
    for (i, k) in keys.bytes().enumerate() {
        gs.hw.adb.key_down(k);
        gs.run_ticks((0.1 * clock::MASTER_HZ) as u64);
        gs.hw.adb.key_up();
        if i == last {
            break;
        }
        gs.run_ticks((3.0 * clock::MASTER_HZ) as u64);
    }
    let skip: f64 = std::env::var("SKIP")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    gs.run_ticks((skip * clock::MASTER_HZ) as u64);
    gs.hw.io_trace = Some(Vec::new());
    let mut seen = BTreeSet::new();
    let mut order: Vec<u32> = Vec::new();
    for _ in 0..3_000_000 {
        let pc = gs.cpu.regs.pc24();
        if seen.insert(pc) {
            order.push(pc);
        }
        gs.step();
    }
    // compress into ranges of consecutive first-visits
    let mut out = String::new();
    let mut start = order[0];
    let mut prev = order[0];
    for &p in &order[1..] {
        if p > prev && p - prev <= 4 {
            prev = p;
        } else {
            out += &format!("{start:06X}-{prev:06X} ");
            start = p;
            prev = p;
        }
    }
    out += &format!("{start:06X}-{prev:06X}");
    println!("code: {out}");
    let mut io: BTreeMap<(u16, bool), u32> = BTreeMap::new();
    for &(_, a, _, w) in gs.hw.io_trace.as_ref().unwrap() {
        *io.entry((a, w)).or_default() += 1;
    }
    for ((a, w), n) in io {
        print!("{}{a:04X}x{n} ", if w { "W" } else { "R" });
    }
    println!();
}
