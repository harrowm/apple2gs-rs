//! The on-disk format of an Apple 3.5" 400K/800K disk: what the drive's head sees as a stream of
//! bits, built from a ProDOS-order block image.
//!
//! The format is the "6 and 2" group-coded recording the Macintosh and the IIGS share: each sector is
//! an *address field* (`D5 AA 96`, track, sector, side, format, checksum, `DE AA`) and a *data field*
//! (`D5 AA AD`, sector, 12 tag bytes and 512 data bytes in 3-byte groups that become 4 disk bytes each
//! with a three-register running checksum, `DE AA`), separated by self-sync gaps (an `$FF` followed by
//! two zero bits, ten bit cells). The disk spins at a speed that depends on the zone, so the outer
//! tracks hold 12 sectors and the inner ones 8, always at 2 microseconds per bit.
//!
//! The details were assembled from published descriptions of the format and from Apple's own ROM
//! driver as the test: it reads these tracks only if the checksums come out right. *(verify)*

/// The 64 disk bytes that stand for the values 0-63: every one has its high bit set and no more than
/// two zero bits in a row.
pub const GCR: [u8; 64] = [
    0x96, 0x97, 0x9A, 0x9B, 0x9D, 0x9E, 0x9F, 0xA6, 0xA7, 0xAB, 0xAC, 0xAD, 0xAE, 0xAF, 0xB2, 0xB3,
    0xB4, 0xB5, 0xB6, 0xB7, 0xB9, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xCB, 0xCD, 0xCE, 0xCF, 0xD3,
    0xD6, 0xD7, 0xD9, 0xDA, 0xDB, 0xDC, 0xDD, 0xDE, 0xDF, 0xE5, 0xE6, 0xE7, 0xE9, 0xEA, 0xEB, 0xEC,
    0xED, 0xEE, 0xEF, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF9, 0xFA, 0xFB, 0xFC, 0xFD, 0xFE, 0xFF,
];

/// Tracks per side.
pub const TRACKS: u8 = 80;
/// Bytes of "tag" data stored with each sector (unused by ProDOS, so zero).
const TAG_BYTES: usize = 12;
/// Bits the head passes per second: one every 2 microseconds.
const BITS_PER_SECOND: u64 = 500_000;

/// Sectors on a track: 12 on the outer 16 tracks, one fewer for each further 16.
pub fn sectors_on_track(track: u8) -> u8 {
    12 - track.min(79) / 16
}

/// Spindle speed in revolutions per minute for a track: it slows as the head moves in, so the bit
/// density stays constant.
pub fn rpm(track: u8) -> u32 {
    [394, 429, 472, 525, 590][usize::from(track.min(79) / 16)]
}

/// Bit cells in one revolution of a track.
pub fn bits_per_revolution(track: u8) -> usize {
    (BITS_PER_SECOND * 60 / u64::from(rpm(track))) as usize
}

/// How many blocks a disk image of `len` bytes holds on each side (400K images have one side).
pub fn sides_for(len: usize) -> Option<u8> {
    match len {
        409_600 => Some(1),
        819_200 => Some(2),
        _ => None,
    }
}

/// Blocks (sectors) before the first sector of `track` on side `side`.
fn first_block(track: u8, sides: u8) -> usize {
    let per_side: usize = (0..track).map(|t| usize::from(sectors_on_track(t))).sum();
    per_side * usize::from(sides)
}

/// Where each sector sits around the track: position `i` holds `order[i]`, with sectors 2 slots
/// apart (an interleave of 2:1), moving on by one when a slot is taken.
fn sector_order(count: u8) -> Vec<u8> {
    let n = usize::from(count);
    let mut slots: Vec<Option<u8>> = vec![None; n];
    let mut at = 0;
    for sector in 0..count {
        while slots[at].is_some() {
            at = (at + 1) % n;
        }
        slots[at] = Some(sector);
        at = (at + 2) % n;
    }
    slots.into_iter().map(Option::unwrap).collect()
}

/// A growing bit stream.
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn byte(&mut self, b: u8) {
        for i in (0..8).rev() {
            self.0.push(b >> i & 1 != 0);
        }
    }
    /// A self-sync byte: eight ones then two zeros.
    fn sync(&mut self, count: usize) {
        for _ in 0..count {
            self.byte(0xFF);
            self.0.extend([false, false]);
        }
    }
    fn gcr(&mut self, value: u8) {
        self.byte(GCR[usize::from(value & 0x3F)]);
    }
}

/// The three-register checksum that runs through a sector's data.
#[derive(Default)]
struct Checksum {
    c1: u8,
    c2: u8,
    c3: u8,
}

/// `register + byte + carry`, returning the new register and the carry out.
fn add_with_carry(register: u8, byte: u8, carry: u8) -> (u8, u8) {
    let t = u16::from(register) + u16::from(byte) + u16::from(carry);
    (t as u8, (t >> 8) as u8)
}

/// Encode one 3-byte group: returns the 4 six-bit values to store (the top bit pairs first).
fn encode_group(sum: &mut Checksum, a: u8, b: u8, c: u8, has_c: bool) -> [u8; 4] {
    let carry = sum.c1 >> 7;
    sum.c1 = sum.c1 << 1 | carry;
    let wa = a ^ sum.c1;
    let (c3, carry) = add_with_carry(sum.c3, a, carry);
    sum.c3 = c3;
    let wb = b ^ sum.c3;
    let (c2, carry) = add_with_carry(sum.c2, b, carry);
    sum.c2 = c2;
    let wc = c ^ sum.c2;
    // A short final group has no third byte, so the first register is not updated by it.
    if has_c {
        sum.c1 = add_with_carry(sum.c1, c, carry).0;
    }
    [
        (wa & 0xC0) >> 2 | (wb & 0xC0) >> 4 | (wc & 0xC0) >> 6,
        wa & 0x3F,
        wb & 0x3F,
        wc & 0x3F,
    ]
}

/// The six-bit values of a sector's data field: the tags and data in groups, then the checksum.
fn encode_data(tags_and_data: &[u8]) -> Vec<u8> {
    let mut sum = Checksum::default();
    let mut out = Vec::with_capacity(703);
    for group in tags_and_data.chunks(3) {
        let (a, b, c) = (group[0], group[1], group.get(2).copied().unwrap_or(0));
        let enc = encode_group(&mut sum, a, b, c, group.len() == 3);
        // The last group holds two bytes, so its third value is not stored.
        out.extend_from_slice(if group.len() == 3 { &enc } else { &enc[..3] });
    }
    out.extend_from_slice(&[
        (sum.c3 & 0xC0) >> 2 | (sum.c2 & 0xC0) >> 4 | (sum.c1 & 0xC0) >> 6,
        sum.c3 & 0x3F,
        sum.c2 & 0x3F,
        sum.c1 & 0x3F,
    ]);
    out
}

/// The bit stream for one revolution of `track` on `side`, from a block image with `sides` sides.
/// Returns an empty stream for a track the image does not have.
pub fn build_track(image: &[u8], sides: u8, track: u8, side: u8) -> Vec<bool> {
    if track >= TRACKS || side >= sides {
        return Vec::new();
    }
    let count = sectors_on_track(track);
    let order = sector_order(count);
    let first = first_block(track, sides) + usize::from(side) * usize::from(count);
    let total = bits_per_revolution(track);
    // Fixed parts of a sector, in bit cells: header 10 bytes, data 3 + 1 + 699 + 4 + 2 bytes.
    let per_sector = total / usize::from(count);
    let fixed = (10 + 3 + 1 + 699 + 4 + 2) * 8;
    let syncs = per_sector.saturating_sub(fixed) / 10;
    let mid = 16.min(syncs / 3);
    let after = 4.min(syncs / 4);
    let before = syncs - mid - after;
    let format = if sides == 2 { 0x22 } else { 0x02 };
    let mut bits = Bits::default();
    for &sector in &order {
        bits.sync(before);
        for b in [0xD5, 0xAA, 0x96] {
            bits.byte(b);
        }
        let track_lo = track & 0x3F;
        let side_hi = side << 5 | track >> 6;
        let checksum = track_lo ^ sector ^ side_hi ^ format;
        for v in [track_lo, sector, side_hi, format, checksum] {
            bits.gcr(v);
        }
        bits.byte(0xDE);
        bits.byte(0xAA);
        bits.sync(mid);
        for b in [0xD5, 0xAA, 0xAD] {
            bits.byte(b);
        }
        bits.gcr(sector);
        let block = first + usize::from(sector);
        let mut payload = vec![0u8; TAG_BYTES];
        payload.extend_from_slice(
            image
                .get(block * 512..block * 512 + 512)
                .unwrap_or(&[0; 512]),
        );
        for v in encode_data(&payload) {
            bits.gcr(v);
        }
        bits.byte(0xDE);
        bits.byte(0xAA);
        bits.sync(after);
    }
    // Whatever is left of the revolution is blank.
    bits.0.resize(total.max(bits.0.len()), false);
    bits.0
}

/// The value (0-63) a disk byte stands for, or none if it is not one of the 64 valid disk bytes.
fn gcr_value(byte: u8) -> Option<u8> {
    GCR.iter().position(|&g| g == byte).map(|v| v as u8)
}

/// The disk bytes the IWM's read shifter would deliver from a bit stream that wraps around: a byte
/// starts at a 1 bit and is complete when its eighth bit is in.
fn disk_bytes(bits: &[bool]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bits.len() / 8);
    let (mut shift, mut count, mut started) = (0u8, 0, false);
    // A little of the start again, so a field that wraps past the end of the track is whole.
    for &b in bits.iter().chain(bits.iter().take(8 * 760)) {
        if !started {
            if !b {
                continue;
            }
            started = true;
            shift = 0;
            count = 0;
        }
        shift = shift << 1 | u8::from(b);
        count += 1;
        if count == 8 {
            out.push(shift);
            started = false;
        }
    }
    out
}

/// Undo `encode_data`: the 703 six-bit values of a data field back to its 524 bytes (12 tag bytes
/// then 512 data bytes), or none if the checksum does not match.
fn decode_data(values: &[u8]) -> Option<Vec<u8>> {
    if values.len() < 703 {
        return None;
    }
    let mut sum = Checksum::default();
    let mut out = Vec::with_capacity(524);
    let step = |sum: &mut Checksum, a: u8, b: u8, c: u8, has_c: bool| {
        sum.c1 = sum.c1.rotate_left(1);
        let carry = sum.c1 & 1;
        let a = a ^ sum.c1;
        let (c3, carry) = add_with_carry(sum.c3, a, carry);
        sum.c3 = c3;
        let b = b ^ sum.c3;
        let (c2, carry) = add_with_carry(sum.c2, b, carry);
        sum.c2 = c2;
        let c = c ^ sum.c2;
        if has_c {
            sum.c1 = add_with_carry(sum.c1, c, carry).0;
        }
        (a, b, c)
    };
    for g in values[..696].chunks(4) {
        let hi = g[0];
        let (a, b, c) = step(
            &mut sum,
            g[1] | (hi << 2 & 0xC0),
            g[2] | (hi << 4 & 0xC0),
            g[3] | (hi << 6 & 0xC0),
            true,
        );
        out.extend_from_slice(&[a, b, c]);
    }
    // The last group holds two bytes.
    let hi = values[696];
    let (a, b, _) = step(
        &mut sum,
        values[697] | (hi << 2 & 0xC0),
        values[698] | (hi << 4 & 0xC0),
        0,
        false,
    );
    out.extend_from_slice(&[a, b]);
    let end = &values[699..703];
    let good = end[1] == sum.c3 & 0x3F
        && end[2] == sum.c2 & 0x3F
        && end[3] == sum.c1 & 0x3F
        && end[0] == (sum.c3 & 0xC0) >> 2 | (sum.c2 & 0xC0) >> 4 | (sum.c1 & 0xC0) >> 6;
    good.then_some(out)
}

/// A sector found on a track: its number and its 512 data bytes.
pub struct FoundSector {
    pub sector: u8,
    pub data: Vec<u8>,
}

/// Read the sectors out of a track's bit stream, as the ROM driver would: an address field whose
/// checksum, track, side and sector are right, followed soon by a data field whose checksum is right.
/// Anything else (garbage left by a half-finished write, a sector from another track) is ignored.
pub fn decode_track(bits: &[bool], sides: u8, track: u8, side: u8) -> Vec<FoundSector> {
    let count = sectors_on_track(track);
    let format = if sides == 2 { 0x22 } else { 0x02 };
    let bytes = disk_bytes(bits);
    let mut found: Vec<FoundSector> = Vec::new();
    let mut i = 0;
    while i + 8 < bytes.len() {
        if bytes[i..i + 3] != [0xD5, 0xAA, 0x96] {
            i += 1;
            continue;
        }
        let header: Option<Vec<u8>> = bytes[i + 3..i + 8].iter().map(|&b| gcr_value(b)).collect();
        let Some(v) = header else {
            i += 1;
            continue;
        };
        let ok = v[4] == v[0] ^ v[1] ^ v[2] ^ v[3]
            && v[0] == track & 0x3F
            && v[2] == side << 5 | track >> 6
            && v[3] == format
            && v[1] < count;
        if !ok {
            i += 1;
            continue;
        }
        // The data field follows within the gap after the header.
        let limit = (i + 8 + 40).min(bytes.len().saturating_sub(3));
        let Some(j) = (i + 8..limit).find(|&j| bytes[j..j + 3] == [0xD5, 0xAA, 0xAD]) else {
            i += 1;
            continue;
        };
        let values: Option<Vec<u8>> = bytes
            .get(j + 3..j + 3 + 1 + 703)
            .and_then(|f| f.iter().map(|&b| gcr_value(b)).collect());
        if let Some(values) = values {
            if values[0] == v[1] {
                if let Some(data) = decode_data(&values[1..]) {
                    if !found.iter().any(|f| f.sector == v[1]) {
                        found.push(FoundSector {
                            sector: v[1],
                            data: data[TAG_BYTES..].to_vec(),
                        });
                    }
                    i = j + 4;
                    continue;
                }
            }
        }
        i += 1;
    }
    found
}

/// Copy the sectors found in `bits` into the block image, returning the blocks that changed.
pub fn apply_track(image: &mut [u8], sides: u8, track: u8, side: u8, bits: &[bool]) -> Vec<usize> {
    let first =
        first_block(track, sides) + usize::from(side) * usize::from(sectors_on_track(track));
    let mut changed = Vec::new();
    for f in decode_track(bits, sides, track, side) {
        let block = first + usize::from(f.sector);
        if let Some(dest) = image.get_mut(block * 512..block * 512 + 512) {
            if dest != f.data.as_slice() {
                dest.copy_from_slice(&f.data);
                changed.push(block);
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_revolution_holds_the_bit_cells_of_one_rotation_at_that_zones_speed() {
        // 500 kbit/s over 60/rpm seconds: 76142 cells at 394 rpm down to 50847 at 590 rpm.
        assert_eq!(bits_per_revolution(0), 76_142);
        assert_eq!(bits_per_revolution(16), 69_930);
        assert_eq!(bits_per_revolution(79), 50_847);
    }

    #[test]
    fn the_translate_table_is_valid() {
        for w in GCR.windows(2) {
            assert!(w[0] < w[1], "ascending, so all distinct");
        }
        for b in GCR {
            assert!(b & 0x80 != 0, "high bit set");
            assert!(
                b & 0x7F != 0 && (b << 1) & 0xFE != 0,
                "no run of more than two zeros"
            );
            assert!(
                !(b >> 6 & 1 == 0 && b >> 5 & 1 == 0 && b >> 4 & 1 == 0),
                "at most two zeros in a row"
            );
        }
    }

    #[test]
    fn zones_hold_12_down_to_8_sectors_and_a_block_count_of_1600() {
        let total: usize = (0..80u8).map(|t| usize::from(sectors_on_track(t))).sum();
        assert_eq!(total * 2, 1600);
        assert_eq!(
            (
                sectors_on_track(0),
                sectors_on_track(16),
                sectors_on_track(79)
            ),
            (12, 11, 8)
        );
        for t in [0u8, 16, 32, 48, 64] {
            let per_sector = bits_per_revolution(t) / usize::from(sectors_on_track(t));
            assert!(
                (6300..6400).contains(&per_sector),
                "track {t}: {per_sector} bits a sector"
            );
        }
    }

    #[test]
    fn interleave_places_every_sector_once_two_apart() {
        let o = sector_order(12);
        let mut seen = o.clone();
        seen.sort();
        assert_eq!(seen, (0..12).collect::<Vec<u8>>());
        assert_eq!(&o[..4], &[0, 6, 1, 7]);
        assert_eq!(sector_order(8).len(), 8);
    }

    fn test_image() -> Vec<u8> {
        (0..819_200usize).map(|i| (i * 7 + i / 512) as u8).collect()
    }

    #[test]
    fn a_track_decodes_back_to_the_image_with_good_checksums() {
        let image = test_image();
        for (track, side) in [(0u8, 0u8), (3, 1), (20, 0), (79, 1)] {
            let bits = build_track(&image, 2, track, side);
            assert_eq!(bits.len(), bits_per_revolution(track));
            let found = decode_track(&bits, 2, track, side);
            let count = usize::from(sectors_on_track(track));
            assert_eq!(found.len(), count, "every sector of track {track} found");
            let first = first_block(track, 2) + usize::from(side) * count;
            for f in found {
                let block = first + usize::from(f.sector);
                assert_eq!(
                    f.data,
                    &image[block * 512..block * 512 + 512],
                    "track {track} sector {}",
                    f.sector
                );
            }
        }
    }

    #[test]
    fn applying_an_unchanged_track_changes_nothing_and_a_damaged_sector_is_a_change_only_if_it_decodes()
     {
        let image = test_image();
        let mut copy = image.clone();
        let bits = build_track(&image, 2, 5, 0);
        assert!(apply_track(&mut copy, 2, 5, 0, &bits).is_empty());
        assert_eq!(copy, image);
        // A track built from a modified image applies the modification, to that block only.
        let mut edited = image.clone();
        let block = first_block(5, 2) + 3;
        edited[block * 512 + 100] ^= 0x5A;
        let bits = build_track(&edited, 2, 5, 0);
        assert_eq!(apply_track(&mut copy, 2, 5, 0, &bits), vec![block]);
        assert_eq!(copy, edited);
        // Flip a bit inside that sector's data field in the stream: the checksum fails and the old
        // data is kept.
        let mut bad = bits.clone();
        let mut hits = 0;
        let mut i = 0;
        // Find the data field mark's bit position for sector 3 by searching the stream.
        let marker = [0xD5u8, 0xAA, 0xAD];
        let mut positions = Vec::new();
        while i + 40 < bad.len() {
            if (0..24).all(|k| bad[i + k] == (marker[k / 8] >> (7 - k % 8) & 1 != 0)) {
                positions.push(i);
                i += 24;
            } else {
                i += 1;
            }
        }
        assert_eq!(positions.len(), 12);
        for &p in &positions {
            // The first data-field byte after the mark names the sector.
            let mut v = 0u8;
            for k in 0..8 {
                v = v << 1 | u8::from(bad[p + 24 + k]);
            }
            if gcr_value(v) == Some(3) {
                bad[p + 24 + 8 * 100 + 3] ^= true;
                hits += 1;
            }
        }
        assert_eq!(hits, 1);
        let mut target = image.clone();
        assert!(
            apply_track(&mut target, 2, 5, 0, &bad)
                .iter()
                .all(|&b| b != block)
        );
        assert_eq!(
            &target[block * 512..block * 512 + 512],
            &image[block * 512..block * 512 + 512]
        );
    }

    #[test]
    fn sectors_for_another_track_or_side_are_ignored() {
        let image = test_image();
        let bits = build_track(&image, 2, 5, 0);
        assert!(decode_track(&bits, 2, 6, 0).is_empty(), "wrong track");
        assert!(decode_track(&bits, 2, 5, 1).is_empty(), "wrong side");
        assert!(decode_track(&bits, 1, 5, 0).is_empty(), "wrong format byte");
        assert!(decode_track(&[], 2, 5, 0).is_empty());
        assert!(decode_data(&[0; 10]).is_none());
        assert_eq!(gcr_value(0x96), Some(0));
        assert_eq!(gcr_value(0x00), None);
    }

    fn bits_of(bytes: &[u8]) -> Vec<bool> {
        bytes
            .iter()
            .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 != 0))
            .collect()
    }

    /// An address field for track 2, side 0, sector 0 of a single-sided disk, then `after`.
    fn track_with_header(after: &[u8]) -> Vec<bool> {
        let v = [2u8, 0, 0, 0x02];
        let mut bytes = vec![0xFF; 8];
        bytes.extend([0xD5, 0xAA, 0x96]);
        bytes.extend(v.iter().map(|&x| GCR[usize::from(x)]));
        bytes.push(GCR[usize::from(v[0] ^ v[1] ^ v[2] ^ v[3])]);
        bytes.extend([0xDE, 0xAA]);
        bytes.extend(after);
        bits_of(&bytes)
    }

    #[test]
    fn unusable_headers_and_data_fields_are_skipped() {
        // A header byte that is not a disk byte.
        let mut bits = bits_of(&[
            0xFF, 0xD5, 0xAA, 0x96, 0x80, 0x80, 0x80, 0x80, 0x80, 0xFF, 0xFF,
        ]);
        bits.extend(vec![true; 64]);
        assert!(decode_track(&bits, 1, 2, 0).is_empty());
        // A good header and no data field.
        assert!(decode_track(&track_with_header(&[0xFF; 80]), 1, 2, 0).is_empty());
        // A data field that names another sector.
        let mut other = vec![0xFF; 6];
        other.extend([0xD5, 0xAA, 0xAD, GCR[5]]);
        other.extend([GCR[0]; 702]);
        assert!(decode_track(&track_with_header(&other), 1, 2, 0).is_empty());
        // The right sector number but a bad checksum.
        let mut bad = vec![0xFF; 6];
        bad.extend([0xD5, 0xAA, 0xAD, GCR[0]]);
        bad.extend([GCR[0]; 698]);
        bad.extend([GCR[1]; 4]);
        assert!(decode_track(&track_with_header(&bad), 1, 2, 0).is_empty());
    }

    #[test]
    fn tracks_outside_the_disk_build_nothing_and_short_images_take_no_blocks() {
        let image = vec![0u8; 400 * 1024];
        assert!(build_track(&image, 1, TRACKS, 0).is_empty());
        assert!(build_track(&image, 1, 0, 1).is_empty());
        let mut edited = image.clone();
        edited[3] = 9;
        let bits = build_track(&edited, 1, 0, 0);
        let mut short = vec![0u8; 100];
        assert!(apply_track(&mut short, 1, 0, 0, &bits).is_empty());
    }

    #[test]
    fn blocks_are_numbered_track_by_track_with_the_sides_interleaved() {
        assert_eq!(first_block(0, 1), 0);
        assert_eq!(first_block(0, 2), 0);
        assert_eq!(first_block(1, 1), 12);
        assert_eq!(first_block(16, 1), 16 * 12);
        assert_eq!(first_block(16, 2), 2 * 16 * 12);
        assert_eq!(first_block(17, 2), 2 * (16 * 12 + 11));
        assert_eq!(first_block(80, 2), 1600);
        assert_eq!(first_block(80, 1), 800);
    }

    /// Bit positions where `bytes` appears in `bits`.
    fn find_all(bits: &[bool], bytes: &[u8]) -> Vec<usize> {
        let pattern = bits_of(bytes);
        (0..bits.len() - pattern.len())
            .filter(|&i| bits[i..i + pattern.len()] == pattern[..])
            .collect()
    }

    #[test]
    fn a_track_lays_its_sectors_out_with_the_gaps_the_format_calls_for() {
        // Track 0 has 12 sectors in 76142 cells: 6345 each, of which the fields take 719 bytes, so
        // 59 ten-cell syncs remain: 39 before the header, 16 between the fields, 4 after the data.
        let image = test_image();
        let bits = build_track(&image, 2, 0, 0);
        let headers = find_all(&bits, &[0xD5, 0xAA, 0x96]);
        let datas = find_all(&bits, &[0xD5, 0xAA, 0xAD]);
        assert_eq!(headers.len(), 12);
        assert_eq!(datas.len(), 12);
        assert_eq!(headers[0], 39 * 10, "syncs before the first header");
        assert_eq!(
            datas[0] - headers[0],
            80 + 16 * 10,
            "header field, then 16 syncs"
        );
        assert_eq!(
            headers[1] - headers[0],
            (719 * 8) + 59 * 10,
            "one sector's length"
        );
        // The rest of the revolution after the last sector is blank, and the stream is the full length.
        assert_eq!(bits.len(), bits_per_revolution(0));
        // An inner track has fewer, longer sectors with the same fixed gaps.
        let inner = build_track(&image, 2, 79, 1);
        let headers = find_all(&inner, &[0xD5, 0xAA, 0x96]);
        assert_eq!(headers.len(), 8);
        assert_eq!(headers[0], 40 * 10, "60 syncs: 40 before");
        assert_eq!(headers[1] - headers[0], 719 * 8 + 60 * 10);
    }

    #[test]
    fn a_sector_that_wraps_past_the_end_of_the_track_is_still_read() {
        let image = test_image();
        let bits = build_track(&image, 2, 4, 0);
        // Cut the stream 50 bytes into the data field of the fifth sector on the track.
        let datas = find_all(&bits, &[0xD5, 0xAA, 0xAD]);
        let cut = datas[4] + 24 + 8 * 50;
        let rotated: Vec<bool> = bits[cut..].iter().chain(&bits[..cut]).copied().collect();
        let found = decode_track(&rotated, 2, 4, 0);
        assert_eq!(
            found.len(),
            usize::from(sectors_on_track(4)),
            "all of them, including the split one"
        );
    }

    #[test]
    fn every_part_of_the_data_checksum_must_match() {
        let payload: Vec<u8> = (0..524usize).map(|i| (i * 5 + 3) as u8).collect();
        let values = encode_data(&payload);
        assert_eq!(values.len(), 703);
        assert_eq!(decode_data(&values).as_deref(), Some(&payload[..]));
        for k in 699..703 {
            let mut bad = values.clone();
            bad[k] ^= 1;
            assert!(
                decode_data(&bad).is_none(),
                "checksum value {} damaged",
                k - 699
            );
        }
        let mut bad = values.clone();
        bad[100] ^= 1;
        assert!(decode_data(&bad).is_none() || decode_data(&bad).as_deref() != Some(&payload[..]));
    }

    /// A data field for `sector` (all-zero data and tags) as disk bytes.
    fn data_field(sector: u8) -> Vec<u8> {
        let mut field = vec![0xD5, 0xAA, 0xAD, GCR[usize::from(sector)]];
        field.extend(
            encode_data(&[0u8; 524])
                .iter()
                .map(|&v| GCR[usize::from(v)]),
        );
        field.extend([0xDE, 0xAA]);
        field
    }

    #[test]
    fn the_data_field_must_follow_the_header_closely_and_cannot_come_before_it() {
        // Header at byte 8, its DE AA at bytes 16-17, then `filler` bytes, then the data field.
        let with_gap = |filler: usize| {
            let mut after = vec![0xFF; filler];
            after.extend(data_field(0));
            decode_track(&track_with_header(&after), 1, 2, 0).len()
        };
        assert_eq!(with_gap(0), 1);
        assert_eq!(with_gap(37), 1, "the last place it is looked for");
        assert_eq!(with_gap(38), 0, "one byte too far");
        // A stray data mark just before the header must not be taken for the header's own.
        let v = [2u8, 0, 0, 0x02];
        let mut bytes = vec![0xFF; 8];
        bytes.extend([0xD5, 0xAA, 0xAD, 0xFF]);
        bytes.extend([0xD5, 0xAA, 0x96]);
        bytes.extend(v.iter().map(|&x| GCR[usize::from(x)]));
        bytes.push(GCR[usize::from(v[0] ^ v[1] ^ v[2] ^ v[3])]);
        bytes.extend([0xDE, 0xAA, 0xFF, 0xFF]);
        bytes.extend(data_field(0));
        assert_eq!(decode_track(&bits_of(&bytes), 1, 2, 0).len(), 1);
    }

    #[test]
    fn a_header_naming_a_sector_the_track_does_not_have_is_ignored() {
        // Track 2 has 12 sectors, numbered 0-11: a header for sector 12 is not one of them.
        let v = [2u8, 12, 0, 0x02];
        let mut bytes = vec![0xFF; 8];
        bytes.extend([0xD5, 0xAA, 0x96]);
        bytes.extend(v.iter().map(|&x| GCR[usize::from(x)]));
        bytes.push(GCR[usize::from(v[0] ^ v[1] ^ v[2] ^ v[3])]);
        bytes.extend([0xDE, 0xAA, 0xFF, 0xFF]);
        bytes.extend(data_field(12));
        assert!(decode_track(&bits_of(&bytes), 1, 2, 0).is_empty());
        // Sector 11 is the last that exists.
        let v = [2u8, 11, 0, 0x02];
        let mut ok = vec![0xFF; 8];
        ok.extend([0xD5, 0xAA, 0x96]);
        ok.extend(v.iter().map(|&x| GCR[usize::from(x)]));
        ok.push(GCR[usize::from(v[0] ^ v[1] ^ v[2] ^ v[3])]);
        ok.extend([0xDE, 0xAA, 0xFF, 0xFF]);
        ok.extend(data_field(11));
        assert_eq!(decode_track(&bits_of(&ok), 1, 2, 0).len(), 1);
    }

    #[test]
    fn side_1_sectors_are_applied_to_the_blocks_after_side_0s() {
        let image = test_image();
        let mut copy = image.clone();
        let mut edited = image.clone();
        let block = first_block(5, 2) + usize::from(sectors_on_track(5)) + 3;
        edited[block * 512 + 7] ^= 0x33;
        let bits = build_track(&edited, 2, 5, 1);
        assert_eq!(apply_track(&mut copy, 2, 5, 1, &bits), vec![block]);
        assert_eq!(copy, edited);
    }

    #[test]
    fn the_checksum_adder_passes_its_carry_on() {
        assert_eq!(add_with_carry(0x10, 0x20, 0), (0x30, 0));
        assert_eq!(add_with_carry(0xFF, 0x01, 0), (0x00, 1));
        assert_eq!(add_with_carry(0xFF, 0xFF, 1), (0xFF, 1));
        assert_eq!(add_with_carry(0x80, 0x7F, 1), (0x00, 1));
    }
}
