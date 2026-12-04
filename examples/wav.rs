//! Boot headless and write the audio to a 16-bit mono WAV file.
//! `cargo run --release --example wav -- roms/ROM3.bin <seconds> out.wav`
use apple2gs_rs::machine::{Gs, clock};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let out = a.next().unwrap();
    let mut gs = Gs::new(rom, 1024).unwrap();
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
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
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&48_000u32.to_le_bytes());
    w.extend_from_slice(&96_000u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&bytes.to_le_bytes());
    for s in pcm {
        w.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(out, w).unwrap();
}
