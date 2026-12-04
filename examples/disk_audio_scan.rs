//! Boot a disk and print, per 5 s of emulated time, the audio's AC level and the DOC's state.
//! `cargo run --release --example disk_audio_scan -- rom disk total_seconds [dump.wav-seconds-start]`
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let total: u32 = a.next().unwrap().parse().unwrap();
    let mut gs = Gs::new(rom, 1024).unwrap();
    gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    let mut all: Vec<f32> = Vec::new();
    for t in (0..total).step_by(5) {
        gs.run_ticks((5.0 * clock::MASTER_HZ) as u64);
        let s = gs.take_audio();
        let mean = s.iter().sum::<f32>() / s.len() as f32;
        let ac = (s.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / s.len() as f32).sqrt();
        println!(
            "{:4}s ac={ac:.4} mean={mean:.3} pc={:06X} doc_active={}",
            t + 5,
            gs.cpu.regs.pc24(),
            gs.hw.sound.doc.active()
        );
        all.extend(s);
    }
    let _ = all;
}
