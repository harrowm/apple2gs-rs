//! A Disk II (5.25") drive as the IWM sees it: a spinning disk, and a head that a four-phase stepper
//! motor moves between 35 tracks.
//!
//! The IWM's four phase lines drive the stepper's magnets. One phase step moves the head one
//! half-track (DOS moves a whole track with two), toward whichever neighbouring magnet is on, so
//! stepping the phases 0, 1, 2, 3 in order walks the head inward and 3, 2, 1, 0 walks it back.
//! The disk turns once in about 200 ms (300 rpm) and the bit cell is 4 microseconds; as the drive
//! spins whether or not it is being read, the bit under the head is simply a function of the time.

use super::gcr525::Disk525;

/// One bit cell is 4 microseconds: 57.272 ticks of the 14.318 MHz clock (in thousandths).
pub const BIT_TICKS_X1000: u64 = 57_272;
/// The innermost half-track (track 34 is half-track 68; the head can go a little further).
const LAST_HALF_TRACK: u8 = 69;

/// The state of one drive.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Drive525 {
    pub disk: Option<Disk525>,
    /// Head position in half-tracks: 0 is track 0, 2 is track 1.
    half_track: u8,
    /// The track (index into the disk's tracks, and its number) written to since the last flush.
    #[serde(skip)]
    dirty: Option<(usize, usize)>,
    /// Where the next byte of a continuous write goes (bit number) and when the last one started.
    #[serde(skip)]
    write_cursor: Option<(u64, u64)>,
    /// Pieces of the image file rewritten by decoded tracks, waiting to be collected.
    #[serde(skip)]
    changed: Vec<(usize, Vec<u8>)>,
}

impl Drive525 {
    /// Put a disk in the drive.
    pub fn insert(&mut self, disk: Disk525) {
        self.disk = Some(disk);
    }

    /// The track the head is over, rounded down (for display and tests).
    pub fn track(&self) -> u8 {
        self.half_track / 2
    }

    pub fn half_track(&self) -> u8 {
        self.half_track
    }

    /// The phase lines changed: move the head toward an energised neighbouring magnet.
    pub fn set_phases(&mut self, phases: &[bool; 4]) {
        let here = usize::from(self.half_track % 4);
        let up = phases[(here + 1) % 4];
        let down = phases[(here + 3) % 4];
        if up && !down && self.half_track < LAST_HALF_TRACK {
            self.half_track += 1;
        } else if down && !up && self.half_track > 0 {
            self.half_track -= 1;
        }
    }

    /// The bits of the track under the head (empty with no disk, or at a half-track with no data).
    pub fn track_bits(&self) -> &[bool] {
        self.disk
            .as_ref()
            .map_or(&[], |d| d.bits_at(usize::from(self.half_track)))
    }

    /// The number of the bit cell passing under the head at `now` (it wraps around the track length).
    pub fn bit_number(now: u64) -> u64 {
        now * 1000 / BIT_TICKS_X1000
    }

    /// Lay a byte shifted out by the IWM on the track under the head, its first bit at tick `start`.
    /// Bytes that follow each other go on back to back; a late byte leaves zero bits between (the
    /// self-sync gap a program makes by writing `$FF` every 40 microseconds instead of 32).
    pub fn write_byte(&mut self, start: u64, byte: u8) {
        let half = usize::from(self.half_track);
        let Some(disk) = self.disk.as_mut().filter(|d| !d.write_protected) else {
            return;
        };
        let Some(index) = disk.track_index(half) else {
            return;
        };
        let cell = BIT_TICKS_X1000;
        let mut at = Self::bit_number(start);
        let mut zeros = 0;
        if let Some((next, last)) = self.write_cursor {
            let gap_cells = ((start.saturating_sub(last)) * 1000 + cell / 2) / cell;
            if (8..=12).contains(&gap_cells) {
                at = next + (gap_cells - 8);
                zeros = gap_cells - 8;
            }
        }
        self.write_cursor = Some((at + 8, start));
        let bits = &mut disk.tracks[index];
        let len = bits.len() as u64;
        if len == 0 {
            return;
        }
        for i in 0..zeros {
            bits[((at - zeros + i) % len) as usize] = false;
        }
        for i in 0..8u64 {
            bits[((at + i) % len) as usize] = byte >> (7 - i) & 1 != 0;
        }
        self.dirty = Some((index, half / 2));
    }

    /// Decode the written track back into pieces of the image file (see `take_changed`).
    pub fn flush(&mut self) {
        self.write_cursor = None;
        let Some((index, track)) = self.dirty.take() else {
            return;
        };
        if let Some(disk) = &self.disk {
            let pieces = disk.file_pieces(index, track);
            self.changed.extend(pieces);
        }
    }

    pub fn has_changes(&self) -> bool {
        !self.changed.is_empty()
    }

    /// The `(file offset, bytes)` pieces rewritten since the last call.
    pub fn take_changed(&mut self) -> Vec<(usize, Vec<u8>)> {
        std::mem::take(&mut self.changed)
    }

    /// Write-protect sense: reads as 1 when the disk is protected (or there is none).
    pub fn write_protected(&self) -> bool {
        self.disk.as_ref().is_none_or(|d| d.write_protected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phases(on: usize) -> [bool; 4] {
        std::array::from_fn(|i| i == on)
    }

    #[test]
    fn stepping_the_phases_in_order_walks_the_head() {
        let mut d = Drive525::default();
        for p in [1, 2, 3, 0, 1, 2] {
            d.set_phases(&phases(p));
        }
        assert_eq!(d.half_track(), 6, "three tracks in");
        for p in [1, 0, 3, 2] {
            d.set_phases(&phases(p));
        }
        assert_eq!(d.half_track(), 2, "back out");
        for p in [1, 0, 3, 2, 1, 0, 3, 2] {
            d.set_phases(&phases(p));
        }
        assert_eq!(d.half_track(), 0, "stops at track 0");
    }

    #[test]
    fn two_neighbouring_magnets_or_none_hold_the_head() {
        let mut d = Drive525::default();
        d.set_phases(&[true, false, true, false]);
        assert_eq!(d.half_track(), 0, "up and down pulls cancel");
        d.set_phases(&[false; 4]);
        assert_eq!(d.half_track(), 0);
    }

    #[test]
    fn the_head_stops_at_the_inner_end() {
        let mut d = Drive525::default();
        for i in 0..71 {
            d.set_phases(&phases((i + 1) % 4));
        }
        assert_eq!(d.half_track(), LAST_HALF_TRACK);
    }

    fn flat_disk(bits: Vec<bool>, with_data: bool) -> Disk525 {
        Disk525 {
            tracks: vec![bits],
            quarter: vec![with_data.then_some(0); 160],
            write_protected: false,
            format: crate::machine::gcr525::Format::Other,
        }
    }

    #[test]
    fn the_track_number_is_half_the_half_track() {
        let mut d = Drive525::default();
        for p in [1, 2, 3, 0] {
            d.set_phases(&phases(p));
        }
        assert_eq!((d.half_track(), d.track()), (4, 2));
    }

    #[test]
    fn writes_with_nowhere_to_go_are_ignored() {
        let mut d = Drive525::default();
        d.write_byte(0, 0xFF); // no disk
        d.flush();
        assert!(!d.has_changes());
        d.insert(flat_disk(vec![false; 400], false));
        d.write_byte(0, 0xFF); // a half-track with no data
        d.insert(flat_disk(Vec::new(), true));
        d.write_byte(0, 0xFF); // an empty track
        d.flush();
        assert!(!d.has_changes());
        assert!(d.take_changed().is_empty());
    }

    #[test]
    fn a_byte_ten_cells_late_leaves_two_zero_bits() {
        let mut d = Drive525::default();
        d.insert(flat_disk(vec![true; 200], true));
        d.write_byte(0, 0xFF);
        let late = 10 * BIT_TICKS_X1000 / 1000 + 1;
        d.write_byte(late, 0xFF);
        let bits = d.track_bits();
        assert!(bits[..8].iter().all(|&b| b), "first byte");
        assert!(!bits[8] && !bits[9], "the self-sync gap");
        assert!(bits[10..18].iter().all(|&b| b), "second byte");
        // A byte far later starts where the clock says, with the old bits left alone.
        d.write_byte(100 * BIT_TICKS_X1000 / 1000 + 1, 0x00);
        assert!(d.track_bits()[100..108].iter().all(|&b| !b));
    }

    #[test]
    fn a_write_marks_the_track_under_the_head_as_changed() {
        let mut d = Drive525::default();
        for p in [1, 2, 3, 0, 1, 2] {
            d.set_phases(&phases(p));
        }
        assert_eq!(d.half_track(), 6);
        let mut disk = flat_disk(vec![false; 400], true);
        disk.quarter[6] = Some(0);
        d.insert(disk);
        d.write_byte(0, 0xFF);
        assert_eq!(d.dirty, Some((0, 3)), "half-track 6 is track 3");
    }
}
