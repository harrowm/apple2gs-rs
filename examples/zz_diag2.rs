//! Scratch: run the diagnostic's 'a' test until the CPU executes BRK; print the last PCs.
use apple2gs_rs::machine::{Gs, clock};
fn main() {
    let mut gs = Gs::new(std::fs::read("roms/ROM3.bin").unwrap(), 1024).unwrap();
    gs.insert_floppy(std::path::Path::new(
        "disks/Apple IIgs Dealer Diagnostics_v3.0.po",
    ))
    .unwrap();
    gs.run_ticks((15.0 * clock::MASTER_HZ) as u64);
    let keys = std::env::args()
        .nth(1)
        .unwrap_or("a\\r".into())
        .replace("\\r", "\r")
        .replace("\\e", "\x1b");
    let nkeys = keys.len();
    for (ki, k) in keys.bytes().enumerate() {
        gs.hw.adb.key_down(k);
        gs.run_ticks((0.1 * clock::MASTER_HZ) as u64);
        gs.hw.adb.key_up();
        if ki + 1 < nkeys {
            gs.run_ticks((4.0 * clock::MASTER_HZ) as u64);
        }
    }
    let mut ring: Vec<(u32, u16, u16, u8)> = Vec::new();
    let end = gs.hw.time + (150.0 * clock::MASTER_HZ) as u64;
    let snap = |g: &Gs| -> Vec<u8> {
        (0..0x20)
            .map(|i| g.hw.peek_ram(0xE0_0480 + i) ^ g.hw.peek_ram(0xE1_0480 + i))
            .collect()
    };
    let mut before = snap(&gs);
    while gs.hw.time < end {
        let now = snap(&gs);
        if now != before && std::env::var("WATCHROW").is_ok() {
            println!(
                "row1 changed at pc={:06X} t={:.2}",
                gs.cpu.regs.pc24(),
                gs.hw.time as f64 / clock::MASTER_HZ
            );
            for w in ring.windows(2).rev().take(2999).rev() {
                if [
                    0x20, 0x22, 0x4C, 0x5C, 0x60, 0x6B, 0x40, 0x6C, 0x7C, 0xFC, 0xDC, 0x00,
                ]
                .contains(&w[0].3)
                {
                    println!("  {:06X} op={:02X} -> {:06X}", w[0].0, w[0].3, w[1].0);
                }
            }
            return;
        }
        before = now;
        let r = &gs.cpu.regs;
        let pc = r.pc24();
        if pc >> 16 < 0xE0 {
            ring.push((pc, r.a, r.x, gs.hw.peek(pc)));
        }
        if ring.len() > 3000 {
            ring.remove(0);
        }
        if gs.hw.peek(pc) == 0 && !(0xC000..0xC100).contains(&pc) {
            println!(
                "BRK-ish at {pc:06X} t={:.2}s",
                gs.hw.time as f64 / clock::MASTER_HZ
            );
            for e in &ring {
                println!("{:06X} op={:02X} A={:04X} X={:04X}", e.0, e.3, e.1, e.2);
            }
            println!(
                "irq={} adb={} doc={} flags={:02X} inten={:02X} vgcen={:02X} vgcst={:02X}",
                gs.hw.irq.irq(),
                gs.hw.adb.irq(),
                gs.hw.sound.doc.irq(),
                gs.hw.irq.flags,
                gs.hw.irq.inten,
                gs.hw.irq.vgc_enable,
                gs.hw.irq.vgc_status
            );
            let r = &gs.cpu.regs;
            println!("S={:04X} stack:", r.s);
            for i in 1..24u32 {
                print!("{:02X} ", gs.hw.peek(r.s as u32 + i));
            }
            println!();
            return;
        }
        gs.step();
    }
    println!("no BRK; pc={:06X}", gs.cpu.regs.pc24());
}
