//! Builds `roms/charrom.bin` (the text-mode character generator) from your own copy of the Apple IIgs
//! Dealer Diagnostics disk, so the emulator can show the real glyphs. Nothing from the disk is stored in
//! the repository: the output goes to the git-ignored `roms/` folder.
//!
//! The disk's Character Generator Test keeps one 8 KB hi-res picture per language of the test screen,
//! drawn in that language's character set. This reads the English ("DOMESTIC") one, cuts the characters
//! out of the cells where the test screen prints them, and writes the `CharRom` layout (see
//! `src/machine/font.rs`).
//!
//! `cargo run --release --example charrom_from_dealer_disk -- "disk.po" roms/charrom.bin`

const BLOCK: usize = 512;

fn block(disk: &[u8], n: usize) -> &[u8] {
    &disk[n * BLOCK..(n + 1) * BLOCK]
}

fn word(b: &[u8]) -> usize {
    b[0] as usize | (b[1] as usize) << 8
}

/// Blocks of a ProDOS file from its storage type and key block.
fn file_blocks(disk: &[u8], storage: u8, key: usize) -> Vec<usize> {
    let index = |n: usize| -> Vec<usize> {
        let b = block(disk, n);
        (0..256)
            .map(|i| b[i] as usize | (b[256 + i] as usize) << 8)
            .collect()
    };
    match storage {
        1 => vec![key],
        2 => index(key),
        _ => index(key)
            .into_iter()
            .filter(|&b| b != 0)
            .flat_map(index)
            .collect(),
    }
}

/// Look for a file called `want` (any case) in the directory starting at `key`, and below it.
fn find(disk: &[u8], key: usize, want: &str) -> Option<Vec<u8>> {
    let mut blk = key;
    while blk != 0 {
        let b = block(disk, blk);
        for slot in 0..13 {
            let e = &b[4 + slot * 39..4 + (slot + 1) * 39];
            let (kind, len) = (e[0] >> 4, (e[0] & 15) as usize);
            if len == 0 || kind == 0xE || kind == 0xF {
                continue;
            }
            let name = String::from_utf8_lossy(&e[1..1 + len]).to_string();
            let key_block = word(&e[17..19]);
            if kind == 0xD {
                if let Some(found) = find(disk, key_block, want) {
                    return Some(found);
                }
            } else if name.eq_ignore_ascii_case(want) {
                let eof = e[21] as usize | (e[22] as usize) << 8 | (e[23] as usize) << 16;
                let data: Vec<u8> = file_blocks(disk, kind, key_block)
                    .iter()
                    .flat_map(|&n| block(disk, n).to_vec())
                    .collect();
                return Some(data[..eof.min(data.len())].to_vec());
            }
        }
        blk = word(&b[2..4]);
    }
    None
}

/// The picture as 192 lines of 280 pixels (hi-res line order, bit 0 leftmost in each byte).
fn pixel(page: &[u8], x: usize, y: usize) -> bool {
    let base = ((y & 7) << 10) | (((y >> 3) & 7) << 7) | ((y >> 6) * 40);
    page[base + x / 7] >> (x % 7) & 1 != 0
}

/// The glyph in text cell (`col`, `row`) as 8 rows of 7 bits, bit 6 leftmost.
fn cell(page: &[u8], col: usize, row: usize) -> [u8; 8] {
    let mut g = [0u8; 8];
    for (fy, out) in g.iter_mut().enumerate() {
        for px in 0..7 {
            if pixel(page, col * 7 + px, row * 8 + fy) {
                *out |= 0x40 >> px;
            }
        }
    }
    g
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(disk_path), Some(out_path)) = (args.next(), args.next()) else {
        eprintln!("usage: charrom_from_dealer_disk <Dealer Diagnostics .po> <output charrom.bin>");
        std::process::exit(2);
    };
    let disk = std::fs::read(&disk_path).expect("cannot read the disk image");
    let page = find(&disk, 2, "DOMESTIC").expect("no DOMESTIC character file on the disk");
    assert_eq!(page.len(), 8192, "DOMESTIC is not an 8 KB picture");

    // The test screen's last five text lines are the four printable-ASCII lines and the MouseText line.
    let used: Vec<usize> = (0..24)
        .filter(|&r| (0..8).any(|fy| (0..280).any(|x| pixel(&page, x, r * 8 + fy))))
        .collect();
    let lines = &used[used.len() - 5..];
    let texts: [&str; 4] = [
        "abcdefghijklmnopqrstuvwxyz",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "0123456789)!@#$%^&*(-_=+`~",
        "[\\]{};:'\",<.>/?|",
    ];
    let mut rom = vec![0u8; (128 + 32) * 8];
    for (line, text) in lines.iter().zip(texts) {
        let first = (0..40)
            .find(|&c| (0..8).any(|fy| (0..7).any(|px| pixel(&page, c * 7 + px, line * 8 + fy))))
            .expect("empty line");
        for (i, ch) in text.bytes().enumerate() {
            rom[ch as usize * 8..ch as usize * 8 + 8].copy_from_slice(&cell(
                &page,
                first + i,
                *line,
            ));
        }
    }
    let line = lines[4];
    let first = (0..40)
        .find(|&c| (0..8).any(|fy| (0..7).any(|px| pixel(&page, c * 7 + px, line * 8 + fy))))
        .expect("empty line");
    for i in 0..32 {
        rom[(128 + i) * 8..(128 + i) * 8 + 8].copy_from_slice(&cell(&page, first + i, line));
    }
    std::fs::write(&out_path, &rom).expect("cannot write the output");
    println!(
        "wrote {out_path} ({} bytes): ASCII $20-$7E and 32 MouseText glyphs",
        rom.len()
    );
}
