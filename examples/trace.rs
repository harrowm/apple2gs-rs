//! Run until the CPU has made `N` instructions, printing the last `K` with disassembly.
//! `cargo run --release --example trace -- roms/ROM3.bin <total instrs> <last K>`
use apple2gs_rs::machine::Gs;
use std::collections::VecDeque;

fn main() {
    let mut args = std::env::args().skip(1);
    let rom = std::fs::read(args.next().unwrap()).unwrap();
    let total: u64 = args.next().unwrap().parse().unwrap();
    let keep: usize = args.next().unwrap().parse().unwrap();
    let stop: Option<(u32, u32)> = args.next().map(|v| {
        let mut it = v.split('-');
        let a = u32::from_str_radix(it.next().unwrap(), 16).unwrap();
        let b = it
            .next()
            .map(|x| u32::from_str_radix(x, 16).unwrap())
            .unwrap_or(a);
        (a, b)
    });
    let mut gs = Gs::new(rom, 1024).unwrap();
    let mut ring: VecDeque<String> = VecDeque::new();
    for _ in 0..total {
        let r = gs.cpu.regs.clone();
        let pc = r.pc24();
        let (text, _) = m65c816::disasm::disassemble(|a| gs.hw.peek(a), pc, r.m8(), r.x8());
        if std::env::var("CALLS").is_ok()
            && !(text.starts_with("JS")
                || text.starts_with("JM")
                || text.starts_with("JL")
                || text.starts_with("RT")
                || text.starts_with("BRL"))
        {
            gs.step();
            if stop.is_some_and(|(a, b)| (a..=b).contains(&pc)) {
                break;
            }
            continue;
        }
        if ring.len() == keep {
            ring.pop_front();
        }
        ring.push_back(format!(
            "{pc:06X}  {text:<28} A={:04X} X={:04X} Y={:04X} S={:04X} P={:02X} e={}",
            r.a, r.x, r.y, r.s, r.p, r.e as u8
        ));
        if stop.is_some_and(|(a, b)| (a..=b).contains(&pc)) {
            break;
        }
        gs.step();
    }
    for l in ring {
        println!("{l}");
    }
}
