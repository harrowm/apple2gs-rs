//! Boot a disk and write the audio of seconds `[start, start+len]` to a WAV, also printing speed.
//! `cargo run --release --example disk_wav -- rom disk start len out.wav`
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let start: f64 = a.next().unwrap().parse().unwrap();
    let len: f64 = a.next().unwrap().parse().unwrap();
    let out = a.next().unwrap();
    let mut gs = Gs::new(
        rom,
        std::env::var("RAM_KB")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1024),
    )
    .unwrap();
    if std::env::var("DRIVE35").is_ok() {
        gs.insert_disk35(std::path::Path::new(&disk)).unwrap();
    } else {
        gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    }
    // KEY_AT=seconds presses ESC then.
    let key_at: Option<f64> = std::env::var("KEY_AT").ok().and_then(|v| v.parse().ok());
    let t0 = std::time::Instant::now();
    if let Some(k) = key_at {
        gs.run_ticks((k * clock::MASTER_HZ) as u64);
        gs.hw.adb.key_down(27);
        gs.run_ticks(clock::MASTER_HZ as u64 / 2);
        gs.hw.adb.key_up();
    }
    let done = gs.hw.time as f64 / clock::MASTER_HZ;
    gs.run_ticks(((start - done).max(0.0) * clock::MASTER_HZ) as u64);
    gs.take_audio();
    println!(
        "ran {start} s of emulated time in {:.2} s",
        t0.elapsed().as_secs_f64()
    );
    gs.run_ticks((len * clock::MASTER_HZ) as u64);
    let pcm: Vec<i16> = gs
        .take_audio()
        .iter()
        .map(|&s| (s * 32767.0) as i16)
        .collect();
    let bytes = pcm.len() as u32 * 2;
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + bytes).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for v in [
        16u32.to_le_bytes().as_slice(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &48_000u32.to_le_bytes(),
        &96_000u32.to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
    ] {
        w.extend_from_slice(v);
    }
    w.extend_from_slice(b"data");
    w.extend_from_slice(&bytes.to_le_bytes());
    for s in pcm {
        w.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(out, w).unwrap();
    let g = &gs.hw.sound.doc;
    println!("pc={:06X}", gs.cpu.regs.pc24());
    let _ = g;
}
