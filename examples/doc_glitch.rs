//! Step the DOC scan by scan during a tune and report oscillators whose output jumps.
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let mut gs = Gs::new(rom, 1024).unwrap();
    gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
    let mut hist: Vec<[i32; 32]> = Vec::new();
    let mut t = gs.hw.time;
    for _ in 0..40_000u64 {
        t += gs.hw.sound.doc.scan_ticks();
        let s = &mut gs.hw.sound;
        s.doc.advance(t, &s.ram);
        hist.push(s.doc.outputs());
    }
    // A spike: one oscillator changes by a lot for exactly one scan, then returns near its old value.
    let mut shown = 0;
    for i in 1..hist.len() - 2 {
        for n in 0..32 {
            let (p, c, nx) = (hist[i - 1][n], hist[i][n], hist[i + 1][n]);
            if (c - p).abs() > 3000 && (nx - p).abs() < (c - p).abs() / 3 && shown < 25 {
                shown += 1;
                println!("scan {i}: osc {n}: {p} -> {c} -> {nx}");
            }
        }
    }
    println!("{} spikes shown", shown);
}
