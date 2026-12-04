//! Boot a ROM headless and show the text screen. `cargo run --release --example boot -- roms/ROM3.bin [seconds]`
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut args = std::env::args().skip(1);
    let rom = std::fs::read(args.next().expect("rom path")).expect("read rom");
    let secs: f64 = args.next().map(|s| s.parse().unwrap()).unwrap_or(1.0);
    let mut gs = Gs::new(rom, 1024).expect("machine");
    let trace_filter: Option<Vec<u16>> = std::env::var("TRACE_IO").ok().map(|v| {
        v.split(',')
            .map(|x| u16::from_str_radix(x.trim_start_matches("0x"), 16).unwrap())
            .collect()
    });
    if trace_filter.is_some() {
        gs.hw.io_trace = Some(Vec::new());
    }
    let ticks = (secs * clock::MASTER_HZ) as u64;
    let end = gs.hw.time + ticks;
    let mut last_pc = 0;
    let mut stuck = 0u64;
    while gs.hw.time < end {
        gs.step();
        let pc = gs.cpu.regs.pc24();
        if pc == last_pc {
            stuck += 1;
            if stuck > 200_000 {
                break;
            }
        } else {
            stuck = 0;
            last_pc = pc;
        }
    }
    let r = &gs.cpu.regs;
    println!(
        "PC={:06X} A={:04X} X={:04X} Y={:04X} S={:04X} D={:04X} P={:02X} E={} time={} ticks ({:.3}s)",
        r.pc24(),
        r.a,
        r.x,
        r.y,
        r.s,
        r.d,
        r.p,
        r.e as u8,
        gs.hw.time,
        gs.hw.time as f64 / clock::MASTER_HZ
    );
    for l in gs.hw.text_page1() {
        println!("|{l}|");
    }
    if let (Some(f), Some(t)) = (&trace_filter, &gs.hw.io_trace) {
        for &(time, a, v, w) in t.iter().filter(|e| f.contains(&e.1)).take(2000) {
            println!(
                "{time:>10} {} ${a:04X} = {v:02X}",
                if w { "W" } else { "R" }
            );
        }
    }
    for (a, (r, w)) in gs.unknown_io() {
        println!("unknown io ${a:04X}: {r} reads, {w} writes");
    }
}
