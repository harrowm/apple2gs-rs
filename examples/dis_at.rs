//! Boot with a disk, run `<seconds>`, then disassemble `<n>` lines from `<hex address>` (RAM_KB env sets RAM).
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let at = u32::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let n: usize = a.next().unwrap().parse().unwrap();
    let kb: usize = std::env::var("RAM_KB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let mut gs = Gs::new(rom, kb).unwrap();
    gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
    for l in gs.disassemble(at, n) {
        let b: String = l.bytes.iter().map(|b| format!("{b:02X} ")).collect();
        println!("{:06X} {b:<12} {}", l.addr, l.text);
    }
}
