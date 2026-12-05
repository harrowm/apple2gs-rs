//! Boot a floppy and print per-frame (1/30 s) metrics of the picture: bright-pixel fraction and
//! fraction of pixels that changed since the previous frame. For comparing effects timing with a
//! recording. `DRIVE35=1 frame_metrics ROM disk start_s len_s` -> CSV on stdout.
use apple2gs_rs::machine::{Gs, clock};

fn lum(p: u32) -> u32 {
    ((p >> 16 & 255) * 3 + (p >> 8 & 255) * 6 + (p & 255)) / 10
}

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let start: f64 = a.next().unwrap().parse().unwrap();
    let len: f64 = a.next().unwrap().parse().unwrap();
    let mut gs = Gs::new(
        rom,
        std::env::var("RAM_KB")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1024),
    )
    .unwrap();
    gs.insert_floppy(std::path::Path::new(&disk)).unwrap();
    if std::env::var("NOREFRESH").is_ok() {
        gs.hw.refresh_due = u64::MAX;
    }
    gs.run_ticks((start * clock::MASTER_HZ) as u64);
    let frame_ticks = clock::MASTER_HZ / 30.0;
    // RAW=file also writes every frame as 160x90 grey (box-filtered), for matching with a recording.
    let mut raw = std::env::var("RAW")
        .ok()
        .map(|p| std::fs::File::create(p).unwrap());
    let mut prev: Option<Vec<u32>> = None;
    let mut next = gs.hw.time as f64;
    for i in 0..(len * 30.0) as usize {
        next += frame_ticks;
        while (gs.hw.time as f64) < next {
            gs.step();
        }
        let f = gs.hw.render_frame(false);
        let l: Vec<u32> = f.pixels.iter().map(|&p| lum(p)).collect();
        let n = l.len() as f64;
        let bright = l.iter().filter(|&&v| v > 180).count() as f64 / n;
        let changed = prev
            .as_ref()
            .map(|p| {
                l.iter()
                    .zip(p)
                    .filter(|(a, b)| a.abs_diff(**b) > 40)
                    .count() as f64
                    / n
            })
            .unwrap_or(0.0);
        println!("{:.4},{bright:.6},{changed:.6}", i as f64 / 30.0);
        if let Some(file) = raw.as_mut() {
            use std::io::Write;
            // Map our 640x400 picture into the recording's 640x360 frame: its picture is 0.654 wide and
            // 0.826 tall of ours (measured from the globe's corner bulbs), centred at x 320, offset 14.3.
            use apple2gs_rs::machine::video;
            let w = video::WIDTH;
            let mut small = Vec::with_capacity(160 * 90);
            for y in 0..90 {
                for x in 0..160 {
                    let (vx, vy) = ((x as f64 + 0.5) * 4.0, (y as f64 + 0.5) * 4.0);
                    let (ox, oy) = (321.0 + (vx - 320.0) / 0.654, (vy - 14.3) / 0.826);
                    let (hw, hh) = (3.0, 2.4);
                    let mut sum = 0;
                    let mut count = 0;
                    let mut yy = (oy - hh).floor().max(0.0) as usize;
                    while (yy as f64) < oy + hh && yy < 400 {
                        let mut xx = (ox - hw).floor().max(0.0) as usize;
                        while (xx as f64) < ox + hw && xx < 640 {
                            sum += l[(yy + video::BORDER_Y) * w + xx + video::BORDER_X];
                            count += 1;
                            xx += 1;
                        }
                        yy += 1;
                    }
                    small.push(sum.checked_div(count).unwrap_or(0) as u8);
                }
            }
            file.write_all(&small).unwrap();
        }
        prev = Some(l);
    }
}
