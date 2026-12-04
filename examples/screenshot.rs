//! Boot headless and write the display to a PPM file.
//! `cargo run --release --example screenshot -- roms/ROM3.bin <seconds> out.ppm`
use apple2gs_rs::machine::{Gs, clock, video};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let secs: f64 = a.next().unwrap().parse().unwrap();
    let out = a.next().unwrap();
    let mut gs = Gs::new(rom, 1024).unwrap();
    gs.run_ticks((secs * clock::MASTER_HZ) as u64);
    let frame = gs.hw.render_frame(false);
    let mut data = format!("P6\n{} {}\n255\n", video::WIDTH, video::HEIGHT).into_bytes();
    for p in &frame.pixels {
        data.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    std::fs::write(out, data).unwrap();
}
