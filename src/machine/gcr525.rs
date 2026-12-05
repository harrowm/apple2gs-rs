//! Disk II (5.25") track data: the 6-and-2 group-code recording that DOS 3.3 and ProDOS use, built
//! as a stream of bits for the drive to pass under the head, plus readers for the image formats.
//!
//! A 16-sector track is: a gap of self-sync bytes (`FF` followed by two zero bits, ten bits each), then
//! for each sector an *address field* (`D5 AA 96`, volume, track, sector and checksum, each as two
//! "4-and-4" bytes, then `DE AA EB`), a short gap, a *data field* (`D5 AA AD`, 342 six-bit values
//! chained by XOR and written through a table of 64 legal bytes, a checksum value, `DE AA EB`) and
//! another gap. The 256 data bytes become 86 values carrying the low two bits of each byte (bit-swapped,
//! three bytes per value) followed by 256 values holding the top six bits. *(verify against a real
//! disk: the order of the 86 low-bit values; checked here only against the ROM's own boot code.)*
//!
//! Image formats: `.dsk`/`.do` (DOS sector order), `.po` (ProDOS order), `.nib` (raw nibbles) and
//! `.woz` (bit-accurate, WOZ 1 and 2; the format is documented by its author).

/// The 64 bytes a disk may hold in a data field (every one has its top bit set and no more than two
/// zero bits in a row).
pub const WRITE_TABLE: [u8; 64] = [
    0x96, 0x97, 0x9A, 0x9B, 0x9D, 0x9E, 0x9F, 0xA6, 0xA7, 0xAB, 0xAC, 0xAD, 0xAE, 0xAF, 0xB2, 0xB3,
    0xB4, 0xB5, 0xB6, 0xB7, 0xB9, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xCB, 0xCD, 0xCE, 0xCF, 0xD3,
    0xD6, 0xD7, 0xD9, 0xDA, 0xDB, 0xDC, 0xDD, 0xDE, 0xDF, 0xE5, 0xE6, 0xE7, 0xE9, 0xEA, 0xEB, 0xEC,
    0xED, 0xEE, 0xEF, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF9, 0xFA, 0xFB, 0xFC, 0xFD, 0xFE, 0xFF,
];

/// Tracks on a standard disk.
pub const TRACKS: usize = 35;
/// Bytes in a 16-sector track image.
pub const TRACK_BYTES: usize = 16 * 256;
/// Size of a 140K `.dsk`, `.do` or `.po` image.
pub const DISK_BYTES: usize = TRACKS * TRACK_BYTES;
/// Size of a `.nib` image: 35 tracks of 6656 nibbles.
pub const NIB_BYTES: usize = TRACKS * 6656;

/// Physical sector holding DOS logical sector `n`.
const DOS_TO_PHYSICAL: [usize; 16] = [0, 13, 11, 9, 7, 5, 3, 1, 14, 12, 10, 8, 6, 4, 2, 15];
/// Physical sector holding ProDOS logical sector `n`.
const PRODOS_TO_PHYSICAL: [usize; 16] = [0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5, 7, 9, 11, 13, 15];

/// How the sectors of a `.dsk`-sized image are ordered in the file.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Order {
    Dos,
    ProDos,
}

/// Append a byte as eight bits, most significant first.
fn push_byte(bits: &mut Vec<bool>, b: u8) {
    for i in (0..8).rev() {
        bits.push(b >> i & 1 != 0);
    }
}

/// Append `n` self-sync bytes: `FF` plus two zero bits.
fn push_sync(bits: &mut Vec<bool>, n: usize) {
    for _ in 0..n {
        push_byte(bits, 0xFF);
        bits.push(false);
        bits.push(false);
    }
}

/// Append a value as two "4-and-4" bytes (odd bits then even bits, each with the clock bits set).
fn push_4and4(bits: &mut Vec<bool>, v: u8) {
    push_byte(bits, v >> 1 | 0xAA);
    push_byte(bits, v | 0xAA);
}

/// The 342 six-bit values for a 256-byte sector, before the XOR chain.
fn prenibble(data: &[u8]) -> [u8; 342] {
    let mut v = [0u8; 342];
    let swap = |x: u8| (x & 1) << 1 | (x >> 1 & 1);
    for i in 0..86 {
        let mut low = swap(data[i] & 3);
        low |= swap(data[i + 86] & 3) << 2;
        if i + 172 < 256 {
            low |= swap(data[i + 172] & 3) << 4;
        }
        v[i] = low;
    }
    for i in 0..256 {
        v[86 + i] = data[i] >> 2;
    }
    v
}

/// Encode one sector (the 256 bytes in `data`) as its address and data fields.
fn push_sector(bits: &mut Vec<bool>, volume: u8, track: u8, sector: u8, data: &[u8]) {
    for b in [0xD5, 0xAA, 0x96] {
        push_byte(bits, b);
    }
    push_4and4(bits, volume);
    push_4and4(bits, track);
    push_4and4(bits, sector);
    push_4and4(bits, volume ^ track ^ sector);
    for b in [0xDE, 0xAA, 0xEB] {
        push_byte(bits, b);
    }
    push_sync(bits, 6);
    for b in [0xD5, 0xAA, 0xAD] {
        push_byte(bits, b);
    }
    let values = prenibble(data);
    let mut prev = 0u8;
    for &v in &values {
        push_byte(bits, WRITE_TABLE[usize::from(v ^ prev)]);
        prev = v;
    }
    push_byte(bits, WRITE_TABLE[usize::from(prev)]);
    for b in [0xDE, 0xAA, 0xEB] {
        push_byte(bits, b);
    }
}

/// Build the bit stream of track `track` of a 140K image in the given sector order.
pub fn build_track(image: &[u8], order: Order, track: usize, volume: u8) -> Vec<bool> {
    let table = match order {
        Order::Dos => &DOS_TO_PHYSICAL,
        Order::ProDos => &PRODOS_TO_PHYSICAL,
    };
    // Physical sector -> the 256 bytes of the file that go in it.
    let mut by_physical = [0usize; 16];
    for (logical, &phys) in table.iter().enumerate() {
        by_physical[phys] = track * TRACK_BYTES + logical * 256;
    }
    let mut bits = Vec::with_capacity(51_000);
    push_sync(&mut bits, 16);
    for (sector, &at) in by_physical.iter().enumerate() {
        push_sector(
            &mut bits,
            volume,
            track as u8,
            sector as u8,
            &image[at..at + 256],
        );
        push_sync(&mut bits, 19);
    }
    bits
}

/// Turn a raw nibble track (as in a `.nib` file) into bits.
fn nibbles_to_bits(nibbles: &[u8]) -> Vec<bool> {
    let mut bits = Vec::with_capacity(nibbles.len() * 8);
    for &b in nibbles {
        push_byte(&mut bits, b);
    }
    bits
}

/// What file a disk came from, which decides how a written track is turned back into file bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Format {
    /// 140K sector image (`.dsk`, `.do`, `.po`).
    Sectors(Order),
    /// Raw nibbles (`.nib`), 6656 per track.
    Nib,
    /// WOZ and anything else: written tracks are not kept.
    #[default]
    Other,
}

/// A disk as a set of tracks of bits, and which track each quarter-track position reads. This is
/// the shape of a WOZ file; the simpler formats are converted to it on insertion.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Disk525 {
    pub tracks: Vec<Vec<bool>>,
    /// For quarter-track position 0..160, the index in `tracks` (or none).
    pub quarter: Vec<Option<usize>>,
    pub write_protected: bool,
    pub format: Format,
}

impl Disk525 {
    /// The bits under the head at half-track `half` (0 is track 0, 2 is track 1, ...).
    pub fn bits_at(&self, half: usize) -> &[bool] {
        match self.quarter.get(half * 2).copied().flatten() {
            Some(i) => &self.tracks[i],
            None => &[],
        }
    }

    /// The track index for half-track `half`, if it has data.
    pub fn track_index(&self, half: usize) -> Option<usize> {
        self.quarter.get(half * 2).copied().flatten()
    }

    /// A 140K image in DOS or ProDOS order.
    pub fn from_sectors(image: &[u8], order: Order) -> Option<Disk525> {
        if image.len() != DISK_BYTES {
            return None;
        }
        let mut d = Disk525 {
            quarter: vec![None; 160],
            format: Format::Sectors(order),
            ..Disk525::default()
        };
        for t in 0..TRACKS {
            d.tracks.push(build_track(image, order, t, 254));
            d.quarter[4 * t] = Some(t);
        }
        Some(d)
    }

    /// A `.nib` image.
    pub fn from_nib(image: &[u8]) -> Option<Disk525> {
        if image.len() != NIB_BYTES {
            return None;
        }
        let mut d = Disk525 {
            quarter: vec![None; 160],
            format: Format::Nib,
            ..Disk525::default()
        };
        for t in 0..TRACKS {
            d.tracks
                .push(nibbles_to_bits(&image[t * 6656..(t + 1) * 6656]));
            d.quarter[4 * t] = Some(t);
        }
        Some(d)
    }

    /// A WOZ 1 or WOZ 2 image of a 5.25" disk.
    pub fn from_woz(image: &[u8]) -> Result<Disk525, String> {
        let magic = image.get(..4).ok_or("too short for a WOZ file")?;
        let version = match magic {
            b"WOZ1" => 1,
            b"WOZ2" => 2,
            _ => return Err("not a WOZ file".into()),
        };
        if image.get(4..8) != Some(&[0xFF, 0x0A, 0x0D, 0x0A]) {
            return Err("damaged WOZ header".into());
        }
        let (mut tmap, mut trks, mut info) = (None, None, None);
        let mut at = 12;
        while at + 8 <= image.len() {
            let id = &image[at..at + 4];
            let size = u32::from_le_bytes(image[at + 4..at + 8].try_into().unwrap()) as usize;
            let body = image
                .get(at + 8..at + 8 + size)
                .ok_or("a WOZ chunk runs past the end of the file")?;
            match id {
                b"INFO" => info = Some(body),
                b"TMAP" => tmap = Some(body),
                b"TRKS" => trks = Some(body),
                _ => {}
            }
            at += 8 + size;
        }
        let (info, tmap, trks) = (
            info.ok_or("no INFO chunk")?,
            tmap.ok_or("no TMAP chunk")?,
            trks.ok_or("no TRKS chunk")?,
        );
        if info.get(1) == Some(&2) {
            return Err("this WOZ image is for a 3.5\" drive".into());
        }
        let mut d = Disk525 {
            quarter: vec![None; 160],
            write_protected: true,
            ..Disk525::default()
        };
        // Track index in the file -> index in `d.tracks`, so each is decoded once.
        let mut made: Vec<Option<usize>> = vec![None; 160];
        for (q, &entry) in tmap.iter().take(160).enumerate() {
            if entry == 0xFF {
                continue;
            }
            let entry = usize::from(entry);
            if made[entry].is_none() {
                let bits = if version == 2 {
                    let e = trks.get(entry * 8..entry * 8 + 8).ok_or("bad TRKS entry")?;
                    let block = usize::from(u16::from_le_bytes([e[0], e[1]]));
                    let count = u32::from_le_bytes(e[4..8].try_into().unwrap()) as usize;
                    // Block numbers are from the start of the file.
                    let start = block * 512;
                    let bytes = image
                        .get(start..start + count.div_ceil(8))
                        .ok_or("a WOZ track runs past the end of the file")?;
                    unpack(bytes, count)
                } else {
                    // WOZ 1: 6656-byte records, the bit count at offset 6648.
                    let start = entry * 6656;
                    let rec = trks.get(start..start + 6656).ok_or("bad TRKS record")?;
                    let count = usize::from(u16::from_le_bytes([rec[6648], rec[6649]]));
                    unpack(&rec[..6646.min(count.div_ceil(8))], count)
                };
                made[entry] = Some(d.tracks.len());
                d.tracks.push(bits);
            }
            d.quarter[q] = made[entry];
        }
        Ok(d)
    }
}

/// The disk bytes the controller's read shifter would deliver from a track that wraps round: a byte
/// is complete when its top bit is shifted in (zero bits before the first 1 are skipped).
fn disk_bytes(bits: &[bool]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bits.len() / 8);
    let mut shift = 0u8;
    for &b in bits.iter().chain(bits.iter().take(8 * 450)) {
        shift = shift << 1 | u8::from(b);
        if shift & 0x80 != 0 {
            out.push(shift);
            shift = 0;
        }
    }
    out
}

/// The value 0-63 a disk byte stands for in a data field.
fn nibble_value(byte: u8) -> Option<u8> {
    WRITE_TABLE.iter().position(|&w| w == byte).map(|v| v as u8)
}

/// Undo a "4-and-4" byte pair.
fn from_4and4(a: u8, b: u8) -> u8 {
    (a << 1 | 1) & b
}

/// A sector read from a track: its physical number and 256 bytes.
pub struct FoundSector {
    pub sector: u8,
    pub data: [u8; 256],
}

/// Read the sectors out of a track's bits, as DOS or the ROM would: an address field with a good
/// checksum for `track`, then a data field with a good checksum. Anything else is ignored.
pub fn decode_track(bits: &[bool], track: u8) -> Vec<FoundSector> {
    let bytes = disk_bytes(bits);
    let mut found: Vec<FoundSector> = Vec::new();
    let mut i = 0;
    while i + 14 < bytes.len() {
        if bytes[i..i + 3] != [0xD5, 0xAA, 0x96] {
            i += 1;
            continue;
        }
        let f = &bytes[i + 3..i + 11];
        let (volume, t, sector, sum) = (
            from_4and4(f[0], f[1]),
            from_4and4(f[2], f[3]),
            from_4and4(f[4], f[5]),
            from_4and4(f[6], f[7]),
        );
        if sum != volume ^ t ^ sector || t != track || sector >= 16 {
            i += 1;
            continue;
        }
        let limit = (i + 11 + 60).min(bytes.len().saturating_sub(3));
        let Some(j) = (i + 11..limit).find(|&j| bytes[j..j + 3] == [0xD5, 0xAA, 0xAD]) else {
            i += 1;
            continue;
        };
        let Some(field) = bytes.get(j + 3..j + 3 + 343) else {
            break;
        };
        let values: Option<Vec<u8>> = field.iter().map(|&b| nibble_value(b)).collect();
        if let Some(values) = values {
            let mut v = [0u8; 342];
            let mut prev = 0u8;
            for k in 0..342 {
                prev ^= values[k];
                v[k] = prev;
            }
            if prev == values[342] {
                let mut data = [0u8; 256];
                let swap = |x: u8| (x & 1) << 1 | (x >> 1 & 1);
                for k in 0..256 {
                    let low = v[k % 86] >> (2 * (k / 86)) & 3;
                    data[k] = v[86 + k] << 2 | swap(low);
                }
                if !found.iter().any(|f| f.sector == sector) {
                    found.push(FoundSector { sector, data });
                }
                i = j + 3 + 343;
                continue;
            }
        }
        i += 1;
    }
    found
}

/// Bytes of a `.nib` track made from a track's bits (padded or cut to 6656).
fn nib_track(bits: &[bool]) -> Vec<u8> {
    let mut bytes = disk_bytes(bits);
    bytes.truncate(6656);
    bytes.resize(6656, 0xFF);
    bytes
}

impl Disk525 {
    /// Turn the track at `index` (which was written at track number `track`) back into the pieces
    /// of image file it covers: `(file offset, bytes)`. Disks from WOZ files keep nothing.
    pub fn file_pieces(&self, index: usize, track: usize) -> Vec<(usize, Vec<u8>)> {
        let Some(bits) = self.tracks.get(index) else {
            return Vec::new();
        };
        match self.format {
            Format::Sectors(order) => {
                let table = match order {
                    Order::Dos => &DOS_TO_PHYSICAL,
                    Order::ProDos => &PRODOS_TO_PHYSICAL,
                };
                decode_track(bits, track as u8)
                    .into_iter()
                    .filter_map(|f| {
                        let logical = table.iter().position(|&p| p == usize::from(f.sector))?;
                        Some((track * TRACK_BYTES + logical * 256, f.data.to_vec()))
                    })
                    .collect()
            }
            Format::Nib => vec![(track * 6656, nib_track(bits))],
            Format::Other => Vec::new(),
        }
    }
}

/// `count` bits from `bytes`, most significant bit first.
fn unpack(bytes: &[u8], count: usize) -> Vec<bool> {
    (0..count)
        .map(|i| bytes[i / 8] >> (7 - i % 8) & 1 != 0)
        .collect()
}

/// Read an image file's bytes as a disk, from its contents and its file extension (lower case).
pub fn parse_image(bytes: &[u8], extension: &str) -> Result<Disk525, String> {
    if bytes.starts_with(b"WOZ") {
        return Disk525::from_woz(bytes);
    }
    let bad = || format!("{} bytes is not a 5.25\" disk image", bytes.len());
    match extension {
        "po" => Disk525::from_sectors(bytes, Order::ProDos).ok_or_else(bad),
        "nib" => Disk525::from_nib(bytes).ok_or_else(bad),
        _ => Disk525::from_sectors(bytes, Order::Dos)
            .or_else(|| Disk525::from_nib(bytes))
            .ok_or_else(bad),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_write_table_holds_64_legal_nibbles() {
        let mut sorted = WRITE_TABLE;
        sorted.sort_unstable();
        assert!(
            sorted.windows(2).all(|w| w[0] < w[1]),
            "distinct and ascending"
        );
        for b in WRITE_TABLE {
            assert!(b & 0x80 != 0);
            let triples = (0..6).filter(|i| (b >> i) & 7 == 0).count();
            assert_eq!(triples, 0, "{b:02X} has three zero bits in a row");
            let pairs = (0..7).filter(|i| (b >> i) & 3 == 0).count();
            assert!(pairs <= 1, "{b:02X} has two pairs of adjacent zeros");
        }
        assert!(!WRITE_TABLE.contains(&0xD5) && !WRITE_TABLE.contains(&0xAA));
    }

    /// Decode a track's bits back to bytes the way the controller does: shift until the top bit is set.
    fn bytes_of(bits: &[bool]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut shift = 0u8;
        for &b in bits {
            shift = shift << 1 | u8::from(b);
            if shift & 0x80 != 0 {
                out.push(shift);
                shift = 0;
            }
        }
        out
    }

    /// Undo `prenibble` for the data field that starts after `D5 AA AD` at `at`.
    fn decode_data(bytes: &[u8], at: usize) -> Vec<u8> {
        let mut prev = 0u8;
        let mut v = [0u8; 342];
        for (i, slot) in v.iter_mut().enumerate() {
            let n = WRITE_TABLE
                .iter()
                .position(|&t| t == bytes[at + i])
                .expect("legal nibble") as u8;
            prev ^= n;
            *slot = prev;
        }
        let check = WRITE_TABLE
            .iter()
            .position(|&t| t == bytes[at + 342])
            .expect("legal checksum nibble") as u8;
        assert_eq!(check, prev, "checksum");
        let swap = |x: u8| (x & 1) << 1 | (x >> 1 & 1);
        (0..256)
            .map(|i| v[86 + i] << 2 | swap(v[i % 86] >> (2 * (i / 86)) & 3))
            .collect()
    }

    #[test]
    fn a_dos_ordered_track_decodes_to_the_image() {
        let image: Vec<u8> = (0..DISK_BYTES).map(|i| (i * 7 + i / 256) as u8).collect();
        let bits = build_track(&image, Order::Dos, 3, 254);
        assert!(
            (49_000..52_000).contains(&bits.len()),
            "{} bits",
            bits.len()
        );
        let bytes = bytes_of(&bits);
        let mut found = [false; 16];
        let mut i = 0;
        while i + 3 < bytes.len() {
            if bytes[i..i + 3] == [0xD5, 0xAA, 0x96] {
                let unfour = |a: u8, b: u8| (a << 1 | 1) & b;
                let track = unfour(bytes[i + 5], bytes[i + 6]);
                let sector = unfour(bytes[i + 7], bytes[i + 8]) as usize;
                assert_eq!(track, 3);
                let d = (i..i + 60)
                    .find(|&k| bytes[k..k + 3] == [0xD5, 0xAA, 0xAD])
                    .expect("a data field follows");
                let data = decode_data(&bytes, d + 3);
                let logical = DOS_TO_PHYSICAL.iter().position(|&p| p == sector).unwrap();
                assert_eq!(
                    data,
                    &image[3 * TRACK_BYTES + logical * 256..][..256],
                    "physical sector {sector}"
                );
                found[sector] = true;
                i = d + 3 + 343;
            } else {
                i += 1;
            }
        }
        assert!(found.iter().all(|&f| f), "all 16 sectors present");
    }

    #[test]
    fn prodos_order_puts_block_halves_in_their_own_sectors() {
        // ProDOS logical sector 1 lives in physical sector 2.
        assert_eq!(PRODOS_TO_PHYSICAL[1], 2);
        assert_eq!(DOS_TO_PHYSICAL[1], 13);
        for t in [&DOS_TO_PHYSICAL, &PRODOS_TO_PHYSICAL] {
            let mut s = *t;
            s.sort_unstable();
            assert_eq!(s, std::array::from_fn(|i| i), "a permutation");
        }
    }

    #[test]
    fn nibble_images_and_woz_files_load() {
        let nib = vec![0xFF; NIB_BYTES];
        let d = parse_image(&nib, "nib").unwrap();
        assert_eq!(d.bits_at(2).len(), 6656 * 8);
        assert!(d.bits_at(1).is_empty(), "no data at a half track");
        assert!(parse_image(&[0; 100], "dsk").is_err());

        // A minimal WOZ 2 file: one track of 16 bits, `D5 AA`.
        let mut woz = b"WOZ2".to_vec();
        woz.extend_from_slice(&[0xFF, 0x0A, 0x0D, 0x0A, 0, 0, 0, 0]);
        let mut info = vec![0u8; 60];
        info[0] = 2;
        info[1] = 1;
        woz.extend_from_slice(b"INFO");
        woz.extend_from_slice(&60u32.to_le_bytes());
        woz.extend_from_slice(&info);
        let mut tmap = vec![0xFFu8; 160];
        tmap[0] = 0;
        woz.extend_from_slice(b"TMAP");
        woz.extend_from_slice(&160u32.to_le_bytes());
        woz.extend_from_slice(&tmap);
        let mut trks = vec![0u8; 1280 + 512];
        // Entry 0: starts at block 3 (byte 1536 of the file), 16 bits.
        woz.extend_from_slice(b"TRKS");
        woz.extend_from_slice(&(trks.len() as u32).to_le_bytes());
        let trks_start = woz.len();
        let data_block = (trks_start + 1280).div_ceil(512);
        trks[..2].copy_from_slice(&(data_block as u16).to_le_bytes());
        trks[2..4].copy_from_slice(&1u16.to_le_bytes());
        trks[4..8].copy_from_slice(&16u32.to_le_bytes());
        woz.extend_from_slice(&trks);
        // Pad so the block boundary falls where the entry says, then store the bits there.
        woz.resize(data_block * 512 + 512, 0);
        woz[data_block * 512] = 0xD5;
        woz[data_block * 512 + 1] = 0xAA;
        let d = Disk525::from_woz(&woz).unwrap();
        assert_eq!(bytes_of(d.bits_at(0)), [0xD5, 0xAA]);
    }

    /// A WOZ file with the given chunks (id, body) after a valid header.
    fn woz_with(magic: &[u8; 4], chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut w = magic.to_vec();
        w.extend_from_slice(&[0xFF, 0x0A, 0x0D, 0x0A, 0, 0, 0, 0]);
        for (id, body) in chunks {
            w.extend_from_slice(*id);
            w.extend_from_slice(&(body.len() as u32).to_le_bytes());
            w.extend_from_slice(body);
        }
        w
    }

    #[test]
    fn damaged_woz_files_are_refused_with_a_reason() {
        let err = |b: &[u8]| Disk525::from_woz(b).unwrap_err();
        assert!(err(b"WO").contains("short"));
        assert!(err(b"JUNKJUNKJUNKJUNK").contains("not a WOZ"));
        assert!(err(b"WOZ2\0\0\0\0\0\0\0\0").contains("header"));
        let info = vec![0u8; 60];
        let tmap = vec![0xFFu8; 160];
        // Missing chunks, one after another.
        assert!(err(&woz_with(b"WOZ2", &[])).contains("INFO"));
        assert!(err(&woz_with(b"WOZ2", &[(b"INFO", info.clone())])).contains("TMAP"));
        assert!(
            err(&woz_with(
                b"WOZ2",
                &[(b"INFO", info.clone()), (b"TMAP", tmap.clone())]
            ))
            .contains("TRKS")
        );
        // A chunk longer than the file.
        let mut cut = woz_with(b"WOZ2", &[(b"INFO", info.clone())]);
        cut.truncate(cut.len() - 10);
        assert!(err(&cut).contains("past the end"));
        // A 3.5 inch image, an unknown chunk (skipped), and tracks that are not there.
        let mut three_five = info.clone();
        three_five[1] = 2;
        let full = |info: Vec<u8>, tmap: Vec<u8>, trks: Vec<u8>, magic: &[u8; 4]| {
            woz_with(
                magic,
                &[
                    (b"META", vec![1, 2, 3]),
                    (b"INFO", info),
                    (b"TMAP", tmap),
                    (b"TRKS", trks),
                ],
            )
        };
        assert!(err(&full(three_five, tmap.clone(), vec![], b"WOZ2")).contains("3.5"));
        let mut first = tmap.clone();
        first[0] = 0;
        assert!(
            err(&full(info.clone(), first.clone(), vec![0; 4], b"WOZ2")).contains("TRKS entry")
        );
        let mut far = vec![0u8; 1280];
        far[0..2].copy_from_slice(&60000u16.to_le_bytes());
        far[4..8].copy_from_slice(&64u32.to_le_bytes());
        assert!(err(&full(info.clone(), first.clone(), far, b"WOZ2")).contains("track runs past"));
        assert!(err(&full(info.clone(), first, vec![0; 100], b"WOZ1")).contains("TRKS record"));
    }

    #[test]
    fn a_woz_1_image_and_the_other_extensions_load() {
        let mut tmap = vec![0xFFu8; 160];
        tmap[0] = 0;
        tmap[1] = 0; // the neighbouring quarter track shares the track
        let mut trks = vec![0u8; 6656];
        trks[0] = 0xD5;
        trks[1] = 0xAA;
        trks[6648..6650].copy_from_slice(&16u16.to_le_bytes());
        let w = woz_with(
            b"WOZ1",
            &[(b"INFO", vec![0u8; 60]), (b"TMAP", tmap), (b"TRKS", trks)],
        );
        let d = parse_image(&w, "woz").unwrap();
        assert_eq!(bytes_of(d.bits_at(0)), [0xD5, 0xAA]);
        assert_eq!(d.bits_at(0).len(), d.bits_at(0).len());
        // A .po file is read in ProDOS order, a .dsk in DOS order, and a wrong size is an error.
        let sectors = vec![0u8; DISK_BYTES];
        assert!(parse_image(&sectors, "po").is_ok());
        assert!(parse_image(&sectors, "dsk").is_ok());
        assert!(
            parse_image(&sectors[..100], "po")
                .unwrap_err()
                .contains("100 bytes")
        );
        assert!(parse_image(&sectors[..100], "nib").is_err());
    }

    #[test]
    fn a_built_track_decodes_back_to_its_sectors() {
        let image: Vec<u8> = (0..DISK_BYTES).map(|i| (i * 31 + i / 256) as u8).collect();
        for order in [Order::Dos, Order::ProDos] {
            let disk = Disk525::from_sectors(&image, order).unwrap();
            for track in [0usize, 17, 34] {
                let pieces = disk.file_pieces(track, track);
                assert_eq!(pieces.len(), 16, "{order:?} track {track}");
                for (offset, data) in pieces {
                    assert_eq!(data, image[offset..offset + 256], "{order:?} at {offset}");
                }
            }
        }
    }

    #[test]
    fn a_damaged_sector_or_the_wrong_track_is_not_decoded() {
        let image = vec![0x55u8; DISK_BYTES];
        let disk = Disk525::from_sectors(&image, Order::Dos).unwrap();
        let mut bits = disk.tracks[3].clone();
        assert_eq!(decode_track(&bits, 3).len(), 16);
        assert!(decode_track(&bits, 4).is_empty(), "wrong track number");
        // Flip a run of bits in the middle of the track: some field fails its checksum.
        let mid = bits.len() / 2;
        for b in &mut bits[mid..mid + 3000] {
            *b = !*b;
        }
        assert!(decode_track(&bits, 3).len() < 16);
    }

    #[test]
    fn nib_disks_hand_back_a_whole_track_and_woz_disks_nothing() {
        let nib = vec![0xFFu8; NIB_BYTES];
        let disk = Disk525::from_nib(&nib).unwrap();
        let pieces = disk.file_pieces(2, 2);
        assert_eq!(
            (pieces.len(), pieces[0].0, pieces[0].1.len()),
            (1, 2 * 6656, 6656)
        );
        let other = Disk525 {
            tracks: vec![vec![true; 80]],
            ..Disk525::default()
        };
        assert!(other.file_pieces(0, 0).is_empty());
    }

    fn bits_of(bytes: &[u8]) -> Vec<bool> {
        bytes
            .iter()
            .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 != 0))
            .collect()
    }

    /// Sync bytes, an address field for track 0 sector 0, then `after`.
    fn track_with_address_field(after: &[u8]) -> Vec<bool> {
        let four = |v: u8| [v >> 1 | 0xAA, v | 0xAA];
        let mut bytes = vec![0xFF; 8];
        bytes.extend([0xD5, 0xAA, 0x96]);
        for v in [254, 0, 0, 254] {
            bytes.extend(four(v));
        }
        bytes.extend([0xDE, 0xAA, 0xEB]);
        bytes.extend(after);
        bits_of(&bytes)
    }

    #[test]
    fn an_address_field_without_a_good_data_field_finds_nothing() {
        // No data field at all.
        assert!(decode_track(&track_with_address_field(&[0xFF; 100]), 0).is_empty());
        // A data field of bytes that are not disk nibbles.
        let mut bad = vec![0xFF; 6];
        bad.extend([0xD5, 0xAA, 0xAD]);
        bad.extend([0x80; 343]);
        assert!(decode_track(&track_with_address_field(&bad), 0).is_empty());
        // A data field of valid nibbles whose checksum is wrong.
        let mut sum = vec![0xFF; 6];
        sum.extend([0xD5, 0xAA, 0xAD]);
        sum.extend([WRITE_TABLE[0]; 342]);
        sum.push(WRITE_TABLE[1]);
        assert!(decode_track(&track_with_address_field(&sum), 0).is_empty());
        // The same with the right checksum is a sector of zeros.
        let mut good = sum.clone();
        *good.last_mut().unwrap() = WRITE_TABLE[0];
        assert_eq!(decode_track(&track_with_address_field(&good), 0).len(), 1);
    }

    #[test]
    fn a_track_that_is_not_on_the_disk_has_no_file_pieces() {
        let disk = Disk525::from_sectors(&vec![0u8; DISK_BYTES], Order::Dos).unwrap();
        assert!(disk.file_pieces(99, 0).is_empty());
    }

    #[test]
    fn a_half_track_position_maps_to_its_track_index() {
        let disk = Disk525::from_sectors(&vec![0u8; DISK_BYTES], Order::Dos).unwrap();
        // Track n sits at half-track 2n: quarter-track 4n.
        assert_eq!(disk.track_index(0), Some(0));
        assert_eq!(disk.track_index(2), Some(1));
        assert_eq!(disk.track_index(4), Some(2));
        assert_eq!(disk.track_index(68), Some(34));
        assert_eq!(disk.track_index(1), None, "between tracks");
        assert_eq!(disk.track_index(70), None, "past the last track");
        assert_eq!(disk.track_index(1000), None, "off the disk");
    }

    #[test]
    fn woz_images_are_write_protected_and_sector_images_are_not() {
        let mut tmap = vec![0xFFu8; 160];
        tmap[0] = 0;
        let mut trks = vec![0u8; 6656];
        trks[6648..6650].copy_from_slice(&8u16.to_le_bytes());
        let w = woz_with(
            b"WOZ1",
            &[(b"INFO", vec![0u8; 60]), (b"TMAP", tmap), (b"TRKS", trks)],
        );
        assert!(Disk525::from_woz(&w).unwrap().write_protected);
        let disk = Disk525::from_sectors(&vec![0u8; DISK_BYTES], Order::Dos).unwrap();
        assert!(!disk.write_protected);
    }

    #[test]
    fn a_woz_2_file_with_several_tracks_finds_each_in_its_own_entry_and_block() {
        let mut tmap = vec![0xFFu8; 160];
        tmap[0] = 0;
        tmap[4] = 1;
        // The chunks start at byte 12; TRKS's body begins at 12 + 68 + 168 + 8 = 256, with 160
        // eight-byte entries and then data, which the entries address by file block.
        let mut woz = woz_with(
            b"WOZ2",
            &[
                (b"INFO", {
                    let mut info = vec![0u8; 60];
                    info[0] = 2;
                    info[1] = 1;
                    info
                }),
                (b"TMAP", tmap),
                (b"TRKS", vec![0u8; 1280 + 1536]),
            ],
        );
        for (entry, block, first, second) in [(0usize, 4u16, 0xD5u8, 0xAAu8), (1, 5, 0xAA, 0xD5)] {
            let at = 256 + entry * 8;
            woz[at..at + 2].copy_from_slice(&block.to_le_bytes());
            woz[at + 2..at + 4].copy_from_slice(&1u16.to_le_bytes());
            woz[at + 4..at + 8].copy_from_slice(&16u32.to_le_bytes());
            woz[usize::from(block) * 512] = first;
            woz[usize::from(block) * 512 + 1] = second;
        }
        let d = Disk525::from_woz(&woz).unwrap();
        assert_eq!(bytes_of(d.bits_at(0)), [0xD5, 0xAA]);
        assert_eq!(bytes_of(d.bits_at(2)), [0xAA, 0xD5]);
        assert!(d.write_protected);
    }

    #[test]
    fn a_woz_1_file_with_several_tracks_finds_each_in_its_own_record() {
        let mut tmap = vec![0xFFu8; 160];
        tmap[0] = 0;
        tmap[4] = 1;
        let mut trks = vec![0u8; 2 * 6656];
        for (record, first, second) in [(0usize, 0xD5u8, 0xAAu8), (1, 0xAA, 0xD5)] {
            let at = record * 6656;
            trks[at] = first;
            trks[at + 1] = second;
            trks[at + 6648..at + 6650].copy_from_slice(&16u16.to_le_bytes());
        }
        let w = woz_with(
            b"WOZ1",
            &[(b"INFO", vec![0u8; 60]), (b"TMAP", tmap), (b"TRKS", trks)],
        );
        let d = Disk525::from_woz(&w).unwrap();
        assert_eq!(bytes_of(d.bits_at(0)), [0xD5, 0xAA]);
        assert_eq!(bytes_of(d.bits_at(2)), [0xAA, 0xD5]);
    }

    #[test]
    fn a_sector_split_by_the_end_of_the_track_is_still_read() {
        let image: Vec<u8> = (0..DISK_BYTES).map(|i| (i * 7 + i / 256) as u8).collect();
        let disk = Disk525::from_sectors(&image, Order::Dos).unwrap();
        let mut bits = disk.tracks[5].clone();
        // Start the stream 150 bytes into the data field of the sixth sector.
        let marks = (0..bits.len() - 24)
            .filter(|&i| bits[i..i + 24] == bits_of(&[0xD5, 0xAA, 0xAD])[..])
            .collect::<Vec<_>>();
        assert_eq!(marks.len(), 16);
        bits.rotate_left(marks[5] + 24 + 150 * 8);
        assert_eq!(
            decode_track(&bits, 5).len(),
            16,
            "all of them, including the split one"
        );
    }

    /// A good data field (a sector of zeros) with its mark.
    fn zero_data_field() -> Vec<u8> {
        let mut field = vec![0xD5, 0xAA, 0xAD];
        field.extend([WRITE_TABLE[0]; 343]);
        field
    }

    #[test]
    fn the_data_field_must_start_within_sixty_bytes_of_the_address_field() {
        // The address field is followed by its own three trailer bytes, then `filler`, then the data.
        let with_gap = |filler: usize| {
            let mut after = vec![0xFF; filler];
            after.extend(zero_data_field());
            decode_track(&track_with_address_field(&after), 0).len()
        };
        assert_eq!(with_gap(0), 1);
        assert_eq!(with_gap(56), 1, "the last place it is looked for");
        assert_eq!(with_gap(57), 0, "one byte too far");
    }

    #[test]
    fn a_dot_po_file_is_read_in_prodos_order_and_a_dot_dsk_in_dos_order() {
        let image = vec![0u8; DISK_BYTES];
        assert!(matches!(
            parse_image(&image, "po").unwrap().format,
            Format::Sectors(Order::ProDos)
        ));
        assert!(matches!(
            parse_image(&image, "dsk").unwrap().format,
            Format::Sectors(Order::Dos)
        ));
        assert!(matches!(
            parse_image(&vec![0xFF; NIB_BYTES], "nib").unwrap().format,
            Format::Nib
        ));
    }

    #[test]
    fn a_nib_disk_puts_track_n_at_half_track_2n() {
        let disk = Disk525::from_nib(&vec![0xFF; NIB_BYTES]).unwrap();
        assert_eq!(disk.track_index(0), Some(0));
        assert_eq!(disk.track_index(2), Some(1));
        assert_eq!(disk.track_index(68), Some(34));
        assert_eq!(disk.track_index(4 + 1), None);
        assert_eq!(disk.bits_at(2).len(), 6656 * 8);
    }

    #[test]
    fn a_woz_2_entry_near_the_end_of_a_chunk_with_nothing_after_it_is_read() {
        // Entry 150 is the last-but-nine of 160, at body offset 1200 of a chunk exactly 1280 bytes
        // long, with its bits out beyond the chunk at file block 4.
        let mut tmap = vec![0xFFu8; 160];
        tmap[0] = 150;
        let mut woz = woz_with(
            b"WOZ2",
            &[
                (b"INFO", {
                    let mut info = vec![0u8; 60];
                    info[0] = 2;
                    info[1] = 1;
                    info
                }),
                (b"TMAP", tmap),
                (b"TRKS", vec![0u8; 1280]),
            ],
        );
        let at = 256 + 150 * 8;
        woz[at..at + 2].copy_from_slice(&4u16.to_le_bytes());
        woz[at + 2..at + 4].copy_from_slice(&1u16.to_le_bytes());
        woz[at + 4..at + 8].copy_from_slice(&16u32.to_le_bytes());
        woz.resize(4 * 512 + 512, 0);
        woz[4 * 512] = 0xD5;
        woz[4 * 512 + 1] = 0xAA;
        let d = Disk525::from_woz(&woz).unwrap();
        assert_eq!(bytes_of(d.bits_at(0)), [0xD5, 0xAA]);
    }
}
