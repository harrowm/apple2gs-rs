//! Scratch: run a diagnostic test (key string) then sample the PC histogram and recent unknown IO.
use apple2gs_rs::machine::{Gs, clock};
use std::collections::BTreeMap;
fn main() {
    let mut a = std::env::args().skip(1);
    let keys = a
        .next()
        .unwrap()
        .replace("\\r", "\r")
        .replace("\\e", "\x1b");
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let mut gs = Gs::new(std::fs::read("roms/ROM3.bin").unwrap(), 1024).unwrap();
    gs.insert_floppy(std::path::Path::new(
        "disks/Apple IIgs Dealer Diagnostics_v3.0.po",
    ))
    .unwrap();
    gs.run_ticks((15.0 * clock::MASTER_HZ) as u64);
    for k in keys.bytes() {
        gs.hw.adb.key_down(k);
        gs.run_ticks((0.1 * clock::MASTER_HZ) as u64);
        gs.hw.adb.key_up();
        gs.run_ticks((3.0 * clock::MASTER_HZ) as u64);
    }
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
    let mut hist: BTreeMap<u32, u32> = BTreeMap::new();
    gs.hw.io_trace = Some(Vec::new());
    for _ in 0..200_000 {
        gs.step();
        *hist.entry(gs.cpu.regs.pc24()).or_default() += 1;
    }
    let mut v: Vec<_> = hist.into_iter().collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (pc, n) in v.iter().take(14) {
        println!("{pc:06X} x{n}");
    }
    let mut io: BTreeMap<(u16, bool), (u32, u8)> = BTreeMap::new();
    for &(_, a, val, w) in gs.hw.io_trace.as_ref().unwrap() {
        let e = io.entry((a, w)).or_default();
        e.0 += 1;
        e.1 = val;
    }
    for ((a, w), (n, v)) in io {
        println!("{} ${a:04X} x{n} last={v:02X}", if w { "W" } else { "R" });
    }
    for base in [0xB7C0u32, 0xB830u32, 0xB880u32, 0xB8D0u32] {
        println!("-- {base:06X}");
        for l in gs.disassemble(base, 26) {
            let b: String = l.bytes.iter().map(|b| format!("{b:02X} ")).collect();
            println!("{:06X} {b:<12} {}", l.addr, l.text);
        }
    }
    for base in (0xB7D0u32..0xB910).step_by(16) {
        print!("{base:04X}:");
        for i in 0..16 {
            print!(" {:02X}", gs.hw.peek(base + i));
        }
        println!();
    }
}
