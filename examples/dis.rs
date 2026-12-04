//! Disassemble ROM bytes: `cargo run --release --example dis -- roms/ROM3.bin FF6475 80 [m|M] [x|X]`
//! (lower-case m/x = 16-bit register, upper-case = 8-bit; default 8-bit.)
use m65c816::disasm::disassemble;
fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let mut addr = u32::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let len: u32 = a.next().unwrap().parse().unwrap();
    let mut m8 = a.next().map(|s| s != "m").unwrap_or(true);
    let mut x8 = a.next().map(|s| s != "x").unwrap_or(true);
    let end = addr + len;
    let base = 0x100 - rom.len() / 0x10000;
    let read = |ad: u32| -> u8 {
        let b = (ad >> 16) as usize;
        if b >= base {
            rom[((b - base) << 16) | (ad as usize & 0xFFFF)]
        } else {
            0
        }
    };
    while addr < end {
        let (t, n) = disassemble(read, addr, m8, x8);
        let b: Vec<String> = (0..n as u32)
            .map(|i| format!("{:02X}", read(addr + i)))
            .collect();
        println!("{addr:06X}  {:<9} {t}", b.join(" "));
        if t.starts_with("REP") || t.starts_with("SEP") {
            let imm = read(addr + 1);
            let on = t.starts_with("SEP");
            if imm & 0x20 != 0 {
                m8 = on;
            }
            if imm & 0x10 != 0 {
                x8 = on;
            }
        }
        addr += n as u32;
    }
}
