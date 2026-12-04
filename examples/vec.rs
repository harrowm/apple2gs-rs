use apple2gs_rs::machine::Gs;
fn main() {
    let mut a = std::env::args().skip(1);
    let rom = std::fs::read(a.next().unwrap()).unwrap();
    let gs = Gs::new(rom, 1024).unwrap();
    for v in [
        0xFFE4u32, 0xFFE6, 0xFFE8, 0xFFEA, 0xFFEE, 0xFFF4, 0xFFF6, 0xFFF8, 0xFFFA, 0xFFFC, 0xFFFE,
    ] {
        println!("{v:04X}: {:02X}{:02X}", gs.hw.peek(v + 1), gs.hw.peek(v));
    }
    println!(
        "FF:FFEE rom: {:02X}{:02X}",
        gs.hw.peek(0xFFFFEF),
        gs.hw.peek(0xFFFFEE)
    );
    for off in 0..16u32 {
        print!("{:02X} ", gs.hw.peek(0xC070 + off));
    }
    println!();
}
