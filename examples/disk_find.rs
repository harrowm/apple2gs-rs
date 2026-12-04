//! Boot with a disk; stop at the first instruction fetched from bank 0 below `$0200`, then show the
//! preceding instructions. `cargo run --release --example disk_find -- rom disk <max seconds> [K]`
use apple2gs_rs::machine::{Gs, clock};
use std::collections::VecDeque;

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let k: usize = a.next().map(|v| v.parse().unwrap()).unwrap_or(40);
    let target = u32::from_str_radix(&std::env::var("AT").unwrap(), 16).unwrap();
    let kb: usize = std::env::var("RAM_KB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let mut gs = Gs::new(rom, kb).unwrap();
    gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    let end = (secs * clock::MASTER_HZ) as u64;
    let mut ring: VecDeque<String> = VecDeque::new();
    while gs.hw.time < end {
        let r = gs.cpu.regs.clone();
        let pc = r.pc24();
        if (target == 0 && gs.hw.peek(pc) == 0 && pc < 0xC000 && gs.hw.peek(pc + 1) == 0)
            || pc == target
        {
            for l in &ring {
                println!("{l}");
            }
            let v = |a: u32| format!("{:02X}{:02X}", gs.hw.peek(a + 1), gs.hw.peek(a));
            println!(
                "vectors: BRK {} IRQ {} NMI {} RESET {}  state {:02X}",
                v(0xFFE6),
                v(0xFFEE),
                v(0xFFEA),
                v(0xFFFC),
                gs.hw.sw.state_register()
            );
            println!(
                "--- first fetch at {pc:06X}, t={:.3}s",
                gs.hw.time as f64 / clock::MASTER_HZ
            );
            return;
        }
        let l = &gs.disassemble(pc, 1)[0];
        let bytes: String = l.bytes.iter().map(|b| format!("{b:02X} ")).collect();
        if ring.len() == k {
            ring.pop_front();
        }
        ring.push_back(format!("{pc:06X} {bytes:<12} {:<22} A={:04X} X={:04X} Y={:04X} S={:04X} D={:04X} P={:02X} E={}", l.text, r.a, r.x, r.y, r.s, r.d, r.p, r.e as u8));
        gs.step();
    }
    println!("never");
}
