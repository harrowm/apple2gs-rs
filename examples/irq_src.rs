//! Boot with a disk and report, at the first fetch of `AT` (hex), which interrupt sources are asserted.
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let at = u32::from_str_radix(&std::env::var("AT").unwrap(), 16).unwrap();
    let kb: usize = std::env::var("RAM_KB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let mut gs = Gs::new(rom, kb).unwrap();
    gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    gs.hw.io_trace = Some(Vec::new());
    let end = (secs * clock::MASTER_HZ) as u64;
    while gs.hw.time < end {
        if gs.cpu.regs.pc24() == at {
            let h = &gs.hw;
            println!(
                "t={:.3}s PC={at:06X} inten={:02X} flags={:02X} vgc_en={:02X} vgc_st={:02X} adb_irq={} doc_irq={} P={:02X}",
                h.time as f64 / clock::MASTER_HZ,
                h.irq.inten,
                h.irq.flags,
                h.irq.vgc_enable,
                h.irq.vgc_status,
                h.adb.irq(),
                h.sound.doc.irq(),
                gs.cpu.regs.p
            );
            for (t, reg, v, w) in gs
                .hw
                .io_trace
                .as_ref()
                .unwrap()
                .iter()
                .filter(|e| e.1 == 0xC041 || e.1 == 0xC047 || e.1 == 0xC046)
            {
                println!(
                    "  t={:.3}s {} {reg:04X} {v:02X}",
                    *t as f64 / clock::MASTER_HZ,
                    if *w { "W" } else { "R" }
                );
            }
            for v in 0..32u32 {
                print!("{:02X} ", h.peek(0xFFE0 + v));
            }
            println!();
            return;
        }
        gs.step();
    }
    println!("never fetched");
}
