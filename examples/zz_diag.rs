//! Scratch: boot a floppy, type keys, print the text screen after each. KEYS uses \r and \e escapes.
use apple2gs_rs::machine::{Gs, clock};
fn dump(gs: &Gs, tag: &str) {
    println!("=== {tag}  PC={:06X}", gs.cpu.regs.pc24());
    let col80 = gs.hw.sw.col80;
    for line in 0..24usize {
        let base = 0x400 + (line % 8) * 0x80 + (line / 8) * 0x28;
        let mut t = String::new();
        for c in 0..(if col80 { 80 } else { 40 }) {
            let (aux, i) = if col80 {
                (c % 2 == 0, c / 2)
            } else {
                (false, c)
            };
            let b = gs
                .hw
                .peek_ram(if aux { 0xE1_0000 } else { 0xE0_0000 } + (base + i) as u32)
                & 0x7F;
            t.push(if b < 0x20 {
                (b + 0x40) as char
            } else {
                b as char
            });
        }
        if !t.trim().is_empty() {
            println!("|{t}|");
        }
    }
}
fn run(gs: &mut Gs, s: f64) {
    gs.run_ticks((s * clock::MASTER_HZ) as u64);
}
fn main() {
    let mut a = std::env::args().skip(1);
    let disk = a.next().unwrap();
    let boot: f64 = a.next().unwrap().parse().unwrap();
    let keys = a
        .next()
        .unwrap_or_default()
        .replace("\\r", "\r")
        .replace("\\e", "\x1b");
    let wait: f64 = a.next().map(|s| s.parse().unwrap()).unwrap_or(3.0);
    let mut gs = Gs::new(std::fs::read("roms/ROM3.bin").unwrap(), 1024).unwrap();
    gs.insert_floppy(std::path::Path::new(&disk)).unwrap();
    run(&mut gs, boot);
    dump(&gs, "boot");
    for k in keys.bytes() {
        gs.hw.adb.key_down(k);
        run(&mut gs, 0.1);
        gs.hw.adb.key_up();
        run(&mut gs, wait);
        dump(&gs, &format!("after {:?}", k as char));
    }
    let watch: usize = std::env::var("WATCH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    for n in 0..watch {
        run(&mut gs, wait);
        dump(&gs, &format!("watch {n}"));
    }
}
