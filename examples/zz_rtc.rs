//! Scratch: list the first RTC transfers made after a diagnostic key string.
use apple2gs_rs::machine::{Gs, clock};
fn main() {
    let keys = std::env::args()
        .nth(1)
        .unwrap()
        .replace("\\r", "\r")
        .replace("\\e", "\x1b");
    let mut gs = Gs::new(std::fs::read("roms/ROM3.bin").unwrap(), 1024).unwrap();
    gs.insert_floppy(std::path::Path::new(
        "disks/Apple IIgs Dealer Diagnostics_v3.0.po",
    ))
    .unwrap();
    gs.run_ticks((15.0 * clock::MASTER_HZ) as u64);
    let n = keys.len();
    for (i, k) in keys.bytes().enumerate() {
        if i + 1 == n {
            gs.hw.io_trace = Some(Vec::new());
        }
        gs.hw.adb.key_down(k);
        gs.run_ticks((0.1 * clock::MASTER_HZ) as u64);
        gs.hw.adb.key_up();
        gs.run_ticks((if i + 1 == n { 6.0 } else { 4.0 } * clock::MASTER_HZ) as u64);
    }
    let mut line = String::new();
    let mut count = 0;
    let mut data = 0u8;
    for &(_, a, v, w) in gs.hw.io_trace.as_ref().unwrap() {
        if a == 0xC033 && w {
            data = v;
        }
        if a == 0xC034 && w {
            line += &format!("{data:02X}/{v:02X} ");
            count += 1;
            if count > 150 {
                break;
            }
        }
    }
    println!("{line}");
}
