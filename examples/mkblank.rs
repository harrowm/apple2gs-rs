//! Write a blank formatted ProDOS volume: `cargo run --example mkblank -- out.po NAME [blocks]`
fn main() {
    let mut a = std::env::args().skip(1);
    let path = a.next().expect("output path");
    let name = a.next().expect("volume name");
    let blocks = a.next().map_or(65_535, |b| b.parse().unwrap());
    std::fs::write(
        path,
        apple2gs_rs::machine::smartport::blank_prodos_volume(&name, blocks),
    )
    .unwrap();
}
