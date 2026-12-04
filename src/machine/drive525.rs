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
}
