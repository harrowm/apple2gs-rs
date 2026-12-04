//! Boot with a disk, printing PC / video mode every second and writing PPM screenshots.
//! `cargo run --release --example disk_run -- roms/ROM3.bin disk.po <seconds> <outprefix>`
use apple2gs_rs::machine::{Gs, clock, video};

fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let disk = a.next().unwrap();
    let secs: u64 = a.next().unwrap().parse().unwrap();
    let prefix = a.next().unwrap();
    let kb: usize = std::env::var("RAM_KB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let mut gs = Gs::new(rom, kb).unwrap();
    if std::env::var("DRIVE35").is_ok() {
        gs.insert_floppy(std::path::Path::new(&disk)).unwrap();
    } else {
        gs.insert_disk(std::path::Path::new(&disk), false).unwrap();
    }
    if let Ok(extra) = std::env::var("EXTRA") {
        gs.insert_disk(std::path::Path::new(&extra), true).unwrap();
    }
    // EXTRA_RO="a.2mg,b.2mg" adds further read-only units (e.g. the remaining Installer disks).
    if let Ok(list) = std::env::var("EXTRA_RO") {
        for path in list.split(',').filter(|p| !p.is_empty()) {
            gs.insert_disk(std::path::Path::new(path), false).unwrap();
        }
    }
    // MOUSE="t:dx:dy:buttondown;..." applies a relative move and button state at second t.
    let script: Vec<(u64, i32, i32, bool)> = std::env::var("MOUSE")
        .unwrap_or_default()
        .split(';')
        .filter(|e| !e.is_empty())
        .map(|e| {
            let f: Vec<&str> = e.split(':').collect();
            (
                f[0].parse().unwrap(),
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3] == "1",
            )
        })
        .collect();
    // KEYS="t:ascii;..." presses a key at second t (released a second later).
    let keys: Vec<(u64, u8)> = std::env::var("KEYS")
        .unwrap_or_default()
        .split(';')
        .filter(|e| !e.is_empty())
        .map(|e| {
            let (t, k) = e.split_once(':').unwrap();
            (t.parse().unwrap(), k.parse().unwrap())
        })
        .collect();
    for s in 1..=secs {
        for &(t, k) in &keys {
            if t == s {
                gs.hw.adb.key_down(k);
            } else if t + 1 == s {
                gs.hw.adb.key_up();
            }
        }
        for &(t, dx, dy, down) in &script {
            if t == s {
                gs.hw.adb.mouse_move(dx, dy);
                gs.hw.adb.mouse_button(down);
            }
        }
        gs.run_ticks(clock::MASTER_HZ as u64);
        let r = &gs.cpu.regs;
        println!(
            "t={s}s PC={:06X} P={:02X} E={} newvideo={:02X} shadow={:02X} speed={:02X} mode={:?} unknown={:?}",
            r.pc24(),
            r.p,
            r.e as u8,
            gs.hw.newvideo,
            gs.hw.shadow.0,
            gs.hw.speed,
            gs.hw.video_mode(),
            gs.hw.unknown_io.iter().take(8).collect::<Vec<_>>()
        );
        if std::env::var("TEXT").is_ok() && s % 5 == 0 {
            for l in gs.hw.text_page1() {
                println!("| {}", l.trim_end());
            }
        }
        let step: u64 = std::env::var("STEP")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        if s % step != 0 {
            continue;
        }
        let frame = gs.hw.render_frame(false);
        let mut data = format!("P6\n{} {}\n255\n", video::WIDTH, video::HEIGHT).into_bytes();
        for p in &frame.pixels {
            data.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        std::fs::write(format!("{prefix}{s:02}.ppm"), data).unwrap();
    }
}
