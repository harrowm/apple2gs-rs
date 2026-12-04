//! Boot with a disk, run to `<seconds>`, then print `<n>` instructions with disassembly.
//! `cargo run --release --example disk_trace -- roms/ROM3.bin disk.po <seconds> <n>`
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let n: usize = a.next().unwrap().parse().unwrap();
    let kb: usize = std::env::var("RAM_KB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let mut gs = Gs::new(rom, kb).unwrap();
    gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
    for _ in 0..n {
        let r = gs.cpu.regs.clone();
        let l = &gs.disassemble(r.pc24(), 1)[0];
        let bytes: String = l.bytes.iter().map(|b| format!("{b:02X} ")).collect();
        println!(
            "{:06X} {bytes:<12} {:<22} A={:04X} X={:04X} Y={:04X} S={:04X} D={:04X} P={:02X}",
            l.addr, l.text, r.a, r.x, r.y, r.s, r.d, r.p
        );
        gs.step();
    }
}
