//! An Apple 3.5" drive (UniDisk / built-in IIGS drive) as the IWM sees it: a spinning disk whose bit
//! stream passes under a head that steps between 80 tracks, plus the drive's status and control
//! functions.
//!
//! The IWM's four control lines CA0, CA1, CA2 and the extra SEL line (bit 7 of `$C031`) form a 4-bit
//! function number, `CA1 CA0 SEL CA2`. Reading the IWM status register's sense bit returns the
//! *status* function chosen (disk in place, track 0, tachometer and so on); pulsing the LSTRB line
//! performs the *control* function chosen (step, motor on, eject). The numbers below are those of
//! Neil Parker's "Controlling the 3.5 Drive Hardware on the Apple IIGS" (1994), taken from the IIGS
//! ROM's own routines. Most status bits are "backwards": 0 means yes. *(verify)*

use super::clock::MASTER_HZ;
use super::gcr35;

/// One bit cell is 2 microseconds: 28.636 ticks of the 14.318 MHz clock (in thousandths).
const BIT_TICKS_X1000: u64 = 28_636;
/// A track-to-track step takes about 12 ms.
const STEP_TICKS: u64 = (MASTER_HZ * 0.012) as u64;

/// A disk in a drive: a ProDOS-order block image, 400K (one side) or 800K (two sides).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Disk35 {
    pub data: Vec<u8>,
    pub sides: u8,
}

impl Disk35 {
    /// Wrap a block image if it is exactly a 400K or 800K disk.
    pub fn new(data: Vec<u8>) -> Option<Disk35> {
        let sides = gcr35::sides_for(data.len())?;
        Some(Disk35 { data, sides })
    }
}

/// The state of one drive.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Drive35 {
    pub disk: Option<Disk35>,
    track: u8,
    side: u8,
    /// Step direction: true is outward, toward track 0.
    outward: bool,
    spinning: bool,
    /// The tick at which the spindle motor was switched on: the disk's rotation is measured from it.
    spin_start: u64,
    step_done: u64,
    /// Set when the disk was ejected or replaced; cleared by a control command.
    switched: bool,
    /// The bit stream of the track under the head, rebuilt after a step or a side change.
    #[serde(skip)]
    cache: Option<(u8, u8, Vec<bool>)>,
}

impl Drive35 {
    /// Put a disk in the drive.
    pub fn insert(&mut self, disk: Disk35) {
        self.disk = Some(disk);
        self.cache = None;
        self.switched = true;
    }

    /// Reset: the spindle stops; the head stays where it is and the disk stays in.
    pub fn reset(&mut self) {
        self.spinning = false;
        self.step_done = 0;
    }

    /// The track under the head.
    pub fn track(&self) -> u8 {
        self.track
    }

    pub fn is_spinning(&self) -> bool {
        self.spinning
    }

    /// The number of the bit cell passing under the head at `now`, counted from when the motor
    /// started (it wraps around the track length when used).
    pub fn bit_number(&self, now: u64) -> u64 {
        now.saturating_sub(self.spin_start) * 1000 / BIT_TICKS_X1000
    }

    /// The bits of the current track (empty with no disk or past the last track).
    pub fn track_bits(&mut self) -> &[bool] {
        let key = (self.track, self.side);
        let stale = self.cache.as_ref().is_none_or(|c| (c.0, c.1) != key);
        if stale {
            let bits = self
                .disk
                .as_ref()
                .map(|d| gcr35::build_track(&d.data, d.sides, self.track, self.side))
                .unwrap_or_default();
            self.cache = Some((key.0, key.1, bits));
        }
        &self.cache.as_ref().unwrap().2
    }

    fn stepping(&self, now: u64) -> bool {
        now < self.step_done
    }

    /// Is the drive ready to hand over data: disk in, spinning, head settled?
    fn ready(&self, now: u64) -> bool {
        self.disk.is_some() && self.spinning && !self.stepping(now)
    }

    /// Ticks for one revolution at the current track's speed.
    fn revolution_ticks(&self) -> u64 {
        (MASTER_HZ * 60.0 / f64::from(gcr35::rpm(self.track))) as u64
    }

    /// The level of the sense line for status function `function` (the value of bit 7 of the IWM
    /// status register).
    pub fn status(&mut self, function: u8, now: u64) -> bool {
        match function {
            0x00 => self.outward,
            0x01 | 0x03 => {
                // Reading either "instantaneous data" function also picks that head.
                self.side = function >> 1;
                let bits = self.track_bits();
                !bits.is_empty() && bits[0]
            }
            0x02 => self.disk.is_none(),
            0x04 => !self.stepping(now),
            // The disk is reported as write-protected: writing is not supported yet.
            0x06 => false,
            0x08 => !self.spinning,
            0x09 => self.disk.as_ref().is_none_or(|d| d.sides == 2),
            0x0A => self.track != 0,
            0x0B => !self.ready(now),
            // The ROM treats a 1 here as "disk changed" (the programming note has this backwards).
            0x0C => self.switched,
            0x0E => {
                // 60 tachometer pulses per revolution: the level flips every 1/120 revolution.
                let half_pulse = (self.revolution_ticks() / 120).max(1);
                self.spinning && (now.saturating_sub(self.spin_start) / half_pulse) % 2 == 0
            }
            // Drive installed: low means a drive is connected.
            0x0F => false,
            _ => true,
        }
    }

    /// Perform control function `function` (the LSTRB line was pulsed).
    pub fn control(&mut self, function: u8, now: u64) {
        match function {
            0x00 => self.outward = false,
            0x01 => self.outward = true,
            0x03 => self.switched = false,
            0x04 => {
                self.track = if self.outward {
                    self.track.saturating_sub(1)
                } else {
                    (self.track + 1).min(gcr35::TRACKS - 1)
                };
                self.step_done = now + STEP_TICKS;
            }
            0x08 => {
                if !self.spinning {
                    self.spinning = true;
                    self.spin_start = now;
                }
            }
            0x09 => self.spinning = false,
            0x0D => {
                self.disk = None;
                self.cache = None;
                self.switched = true;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive_with_disk() -> Drive35 {
        let mut d = Drive35::default();
        d.insert(Disk35::new(vec![0; 819_200]).unwrap());
        d
    }

    #[test]
    fn only_400k_and_800k_images_are_disks() {
        assert!(Disk35::new(vec![0; 819_200]).is_some());
        assert_eq!(Disk35::new(vec![0; 409_600]).unwrap().sides, 1);
        assert!(Disk35::new(vec![0; 1000]).is_none());
    }

    #[test]
    fn disk_in_place_is_low_when_there_is_a_disk() {
        let mut d = Drive35::default();
        assert!(d.status(0x02, 0), "empty: 1");
        d.insert(Disk35::new(vec![0; 819_200]).unwrap());
        assert!(!d.status(0x02, 0), "disk in: 0");
        d.control(0x0D, 0); // eject
        assert!(d.status(0x02, 0));
        assert!(d.status(0x0C, 0), "ejected: the disk-changed bit reads 1");
        d.control(0x03, 0);
        assert!(!d.status(0x0C, 0), "cleared");
    }

    #[test]
    fn stepping_moves_the_head_and_takes_12_ms() {
        let mut d = drive_with_disk();
        assert!(!d.status(0x0A, 0), "starts at track 0");
        d.control(0x00, 0); // inward
        assert!(!d.status(0x00, 0), "direction bit 0 = inward");
        d.control(0x04, 100);
        assert!(d.status(0x0A, 100), "no longer track 0");
        assert!(!d.status(0x04, 100), "stepping");
        assert!(d.status(0x04, 100 + STEP_TICKS), "settled");
        d.control(0x01, 0); // outward
        assert!(d.status(0x00, 0));
        d.control(0x04, 100 + STEP_TICKS);
        assert!(!d.status(0x0A, 100 + 2 * STEP_TICKS), "back at track 0");
        d.control(0x04, 0); // stepping out at 0 stays at 0
        assert!(!d.status(0x0A, 3 * STEP_TICKS));
    }

    #[test]
    fn the_motor_and_ready_and_tach_follow_the_spindle() {
        let mut d = drive_with_disk();
        assert!(d.status(0x08, 0), "motor off reads 1");
        assert!(d.status(0x0B, 0), "not ready");
        d.control(0x08, 1000);
        assert!(!d.status(0x08, 1000), "motor on reads 0");
        assert!(!d.status(0x0B, 1000), "ready");
        // The tachometer toggles about 120 times a revolution.
        let rev = d.revolution_ticks();
        let mut flips = 0;
        let mut last = d.status(0x0E, 1000);
        for k in 1..=2400 {
            let level = d.status(0x0E, 1000 + k * rev / 2400);
            if level != last {
                flips += 1;
            }
            last = level;
        }
        assert!(
            (118..=122).contains(&flips),
            "{flips} tach flips in a revolution"
        );
        d.control(0x09, 0);
        assert!(d.status(0x08, 0));
    }

    #[test]
    fn selecting_a_head_returns_its_data_and_builds_that_track() {
        let mut d = drive_with_disk();
        d.status(0x01, 0);
        assert_eq!(d.track_bits().len(), gcr35::bits_per_revolution(0));
        d.status(0x03, 0);
        assert_eq!(d.side, 1);
    }
}
