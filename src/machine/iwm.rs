//! The IWM ("Integrated Woz Machine"): the disk controller for both 5.25" Disk II and 3.5" Sony drives.
//!
//! The IWM has no data bus registers of its own. Instead, touching one of the sixteen addresses
//! `$C0E0-$C0EF` sets or clears one of eight state lines (address bit 0 is the new value, bits 3:1
//! pick the line), and the combination of two of them, Q6 and Q7, decides what a *read* returns:
//!
//! | Q7 | Q6 | Read returns |
//! |---|---|---|
//! | 0 | 0 | the data register (bytes shifted in from the disk) |
//! | 0 | 1 | the status register: bit 7 sense, bit 5 motor on, bits 4:0 the mode register |
//! | 1 | 0 | the handshake register: bit 7 write-ready, bit 6 no underrun |
//!
//! With Q7 and Q6 both set, a write goes to the mode register while the motor is off, or to the
//! data register while it is on. With `$C031` bit 6 set the lines drive the 3.5" drives in
//! `drive35.rs`; with it clear they drive the Disk II drives in `drive525.rs`. Either way the read
//! shifter assembles bytes from the bit stream passing under the head.

use super::drive35::{Disk35, Drive35};
use super::drive525::Drive525;
use super::gcr525::Disk525;

/// Ticks of the 14M clock for one bit cell of the write shifter. The IWM divides its 7 MHz clock by 28
/// for the Disk II speed (56 ticks, just under 4 us, so a program that loads a byte every 32 CPU
/// cycles keeps it fed), and by 14 in the mode register's fast mode. *(verify)*
fn bit_cell_ticks(mode: u8) -> u64 {
    if mode & 0x08 != 0 { 29 } else { 56 }
}

/// The eight state lines.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Iwm {
    pub phases: [bool; 4],
    pub motor: bool,
    /// Drive 2 selected (else drive 1).
    pub drive2: bool,
    pub q6: bool,
    pub q7: bool,
    /// The five-bit mode register.
    pub mode: u8,
    /// Data register (last byte written/read).
    pub data: u8,
    /// `$C031`: bit 6 selects the 3.5" drives (else 5.25"), bit 7 is the SEL control line.
    pub disk_reg: u8,
    /// The two 3.5" drives.
    pub drives: [Drive35; 2],
    /// The two 5.25" drives (slot 6 drives 1 and 2).
    pub drives525: [Drive525; 2],
    /// Read shifter: the bits shifted in so far, and the bit cell it has been run up to.
    shift: u8,
    read_bit: u64,
    /// A completed byte waits in the data register (bit 7 set) until it is read.
    latch: u8,
    /// Write shifter: time the byte being shifted out completes.
    shifter_done: u64,
    /// A byte is waiting in the data register behind the one being shifted.
    data_full: bool,
    /// The shifter ran dry after a write started.
    underrun: bool,
    /// A write has started (the first byte was loaded).
    writing: bool,
    /// The byte being shifted out, and the tick it started.
    shifting: u8,
    shift_start: u64,
}

impl Iwm {
    /// Reset (RESET line): every state line, the mode register and the shifters clear, and the drives
    /// stop spinning. Disks stay in their drives.
    pub fn reset(&mut self) {
        let mut drives = std::mem::take(&mut self.drives);
        for d in &mut drives {
            d.reset();
        }
        let drives525 = std::mem::take(&mut self.drives525);
        *self = Iwm {
            drives,
            drives525,
            ..Iwm::default()
        };
    }

    /// Touch `$C0E0 + n`: set or clear a line, and return what a read of that address gives.
    pub fn access(&mut self, n: u8, now: u64) -> u8 {
        self.advance(now);
        let on = n & 1 != 0;
        match n >> 1 {
            p @ 0..=3 => {
                let rising = on && !self.phases[p as usize];
                self.phases[p as usize] = on;
                if p == 3 && rising && self.three_five() && self.motor {
                    let function = self.function();
                    let drive = self.drive2 as usize;
                    self.drives[drive].control(function, now);
                }
                if !self.three_five() && self.motor {
                    let phases = self.phases;
                    self.drives525[self.drive2 as usize].set_phases(&phases);
                }
            }
            4 => self.motor = on,
            5 => self.drive2 = on,
            6 => self.q6 = on,
            _ => {
                self.q7 = on;
                if !on {
                    self.finish_byte(now);
                    if self.writing {
                        if self.three_five() {
                            self.drives[self.drive2 as usize].flush();
                        } else {
                            self.drives525[self.drive2 as usize].flush();
                        }
                    }
                    self.writing = false;
                    self.underrun = false;
                    self.data_full = false;
                }
            }
        }
        self.read(now)
    }

    /// Let the write shifter run up to `now`: when a byte finishes, the waiting one starts, or
    /// (if there is none) the shifter underruns.
    fn advance(&mut self, now: u64) {
        while self.writing && !self.underrun && now >= self.shifter_done {
            self.record(self.shifting, self.shift_start);
            if self.data_full {
                self.data_full = false;
                self.shifting = self.data;
                self.shift_start = self.shifter_done;
                self.shifter_done += 8 * bit_cell_ticks(self.mode);
            } else {
                self.underrun = true;
            }
        }
    }

    /// A byte has gone out under the head: the 3.5" drive keeps it on its track.
    fn record(&mut self, byte: u8, start: u64) {
        if self.three_five() {
            self.drives[self.drive2 as usize].write_byte(start, byte);
        } else {
            self.drives525[self.drive2 as usize].write_byte(start, byte);
        }
    }

    /// The write is ending: the byte still being shifted goes out in full.
    fn finish_byte(&mut self, now: u64) {
        if self.writing && !self.underrun && now < self.shifter_done {
            self.record(self.shifting, self.shift_start);
            self.underrun = true;
        }
    }

    /// Are the 3.5" drives the ones selected (`$C031` bit 6)?
    fn three_five(&self) -> bool {
        self.disk_reg & 0x40 != 0
    }

    /// The drive function chosen by the control lines: `CA1 CA0 SEL CA2`.
    fn function(&self) -> u8 {
        let [ca0, ca1, ca2, _] = self.phases;
        (ca1 as u8) << 3 | (ca0 as u8) << 2 | ((self.disk_reg >> 7) << 1) | ca2 as u8
    }

    /// Put a 3.5" disk image (400K or 800K) in drive `n` (0 or 1). Returns false if the size is wrong.
    pub fn insert35(&mut self, n: usize, data: Vec<u8>) -> bool {
        match Disk35::new(data) {
            Some(d) => {
                self.drives[n & 1].insert(d);
                true
            }
            None => false,
        }
    }

    /// Put a 5.25" disk in drive `n` (0 or 1).
    pub fn insert525(&mut self, n: usize, disk: Disk525) {
        self.drives525[n & 1].insert(disk);
    }

    /// Does either 5.25" drive hold a disk?
    pub fn has_disk525(&self) -> bool {
        self.drives525.iter().any(|d| d.disk.is_some())
    }

    /// Does either 3.5" drive hold a disk? (Then the ROM's own driver is used rather than a hook.)
    pub fn has_disk35(&self) -> bool {
        self.drives.iter().any(|d| d.disk.is_some())
    }

    /// Have the 3.5" drives decoded any written blocks that nobody has collected yet?
    pub fn has_changes(&self) -> bool {
        self.drives.iter().any(Drive35::has_changes)
            || self.drives525.iter().any(Drive525::has_changes)
    }

    /// Collect the pieces of 5.25" drive `n`'s image file that written tracks have rewritten.
    pub fn take_changed525(&mut self, n: usize) -> Vec<(usize, Vec<u8>)> {
        self.drives525[n & 1].take_changed()
    }

    /// Is the motor on, and if so are the 3.5" drives (true) or the 5.25" drives (false) selected?
    pub fn motor_on_for(&self) -> Option<bool> {
        self.motor.then(|| self.three_five())
    }

    /// Collect the blocks written to 3.5" drive 1 (the one the emulator keeps a file for).
    pub fn take_changed35(&mut self) -> Vec<(usize, Vec<u8>)> {
        self.drives[0].take_changed()
    }

    /// Run the read shifter up to `now`, shifting in the bits that passed under the head.
    fn run_reader(&mut self, now: u64) {
        let d = self.drive2 as usize;
        let three_five = self.three_five();
        if !self.motor || (three_five && !self.drives[d].is_spinning()) {
            return;
        }
        // The bit cell passing under the head now, and the track's bits.
        let (at, bits): (u64, &[bool]) = if three_five {
            let drive = &mut self.drives[d];
            let at = drive.bit_number(now);
            (at, drive.track_bits())
        } else {
            (Drive525::bit_number(now), self.drives525[d].track_bits())
        };
        let len = bits.len() as u64;
        if len == 0 {
            return;
        }
        // After a long gap just resynchronise: nothing could be read anyway.
        if at.saturating_sub(self.read_bit) > 2 * len {
            self.read_bit = at;
            self.shift = 0;
        }
        while self.read_bit < at {
            let bit = bits[(self.read_bit % len) as usize];
            self.read_bit += 1;
            self.shift = self.shift << 1 | bit as u8;
            if self.shift & 0x80 != 0 {
                self.latch = self.shift;
                self.shift = 0;
            }
        }
    }

    fn read(&mut self, now: u64) -> u8 {
        self.run_reader(now);
        match (self.q7, self.q6) {
            (false, false) => {
                // In latch mode the byte stays until read; reading it clears the valid bit.
                let v = self.latch;
                self.latch = 0;
                v
            }
            (false, true) => self.status(now),
            (true, false) => self.handshake(),
            (true, true) => 0x00,
        }
    }

    /// The handshake register: bit 7 set when the data register can take another byte, bit 6
    /// clear once the shifter has underrun.
    fn handshake(&self) -> u8 {
        (!self.data_full as u8) << 7 | (!self.underrun as u8) << 6 | 0x3F
    }

    /// The status register: sense line (no drive: high), motor, mode.
    fn status(&mut self, now: u64) -> u8 {
        let sense = if self.three_five() && self.motor {
            let function = self.function();
            self.drives[self.drive2 as usize].status(function, now)
        } else if !self.three_five() {
            let drive = &self.drives525[self.drive2 as usize];
            if self.phases == [false, true, false, true] {
                // The ROM's start-up probe turns phases 1 and 3 on and waits for the sense line to go
                // high; it does so with a disk in the drive. *(verify)*
                drive.disk.is_some() || drive.write_protected()
            } else {
                // Otherwise the sense line is the write-protect switch.
                drive.write_protected()
            }
        } else {
            true
        };
        (sense as u8) << 7 | (self.motor as u8) << 5 | self.mode & 0x1F
    }

    /// A write to `$C0E0 + n`.
    pub fn write(&mut self, n: u8, value: u8, now: u64) {
        self.access(n, now);
        if self.q7 && self.q6 {
            if !self.motor {
                self.mode = value & 0x1F;
                return;
            }
            self.data = value;
            if !self.writing || self.underrun {
                // The shifter was idle: this byte starts shifting at once.
                self.writing = true;
                self.underrun = false;
                self.data_full = false;
                self.shifting = value;
                self.shift_start = now;
                self.shifter_done = now + 8 * bit_cell_ticks(self.mode);
            } else {
                self.data_full = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_register_reads_back_through_status() {
        let mut iwm = Iwm::default();
        iwm.access(0xD, 0); // Q6 on (address $C0ED)
        iwm.write(0xF, 0x0F, 0); // Q7 on, write value: motor off, so it is the mode register
        iwm.access(0xE, 0); // Q7 off: status register
        assert_eq!(iwm.read(0) & 0x1F, 0x0F);
        assert_eq!(iwm.read(0) & 0x20, 0, "motor is off");
    }

    #[test]
    fn motor_bit_follows_the_motor_line() {
        let mut iwm = Iwm::default();
        iwm.access(0xD, 0);
        iwm.access(0x9, 0);
        assert_ne!(iwm.read(0) & 0x20, 0);
        iwm.access(0x8, 0);
        assert_eq!(iwm.read(0) & 0x20, 0);
    }

    /// Put the IWM in write mode with the motor on.
    fn writing_iwm() -> Iwm {
        let mut iwm = Iwm::default();
        iwm.access(0x9, 0); // motor on
        iwm.access(0xD, 0); // Q6 on
        iwm.access(0xF, 0); // Q7 on
        iwm
    }

    #[test]
    fn bytes_written_to_a_3_5_inch_drive_reach_the_disk_image() {
        use super::super::gcr35;
        let mut iwm = Iwm::default();
        assert!(iwm.insert35(0, vec![0; 819_200]));
        iwm.disk_reg = 0x40; // 3.5" drives
        iwm.mode = 0x0B; // fast, latch mode as the ROM sets it
        // Motor on (spindle) through the drive's control function $08: CA1 CA0 SEL CA2 = 0 0 0 0,
        // so only the strobe (phase 3) is pulsed.
        iwm.access(0x9, 0); // IWM motor line on
        iwm.access(0x7, 0); // LSTRB high with function 0 ...
        iwm.drives[0].control(0x08, 0);
        iwm.access(0x6, 0);
        // Rebuild the track with one block changed, and shift it out byte by byte at full speed.
        let mut edited = vec![0u8; 819_200];
        edited[2 * 512 + 1] = 0x77;
        let bits = gcr35::build_track(&edited, 2, 0, 0);
        iwm.access(0xD, 0);
        iwm.access(0xF, 0); // write mode
        let cell = bit_cell_ticks(iwm.mode);
        let start = 10_000;
        for (i, chunk) in bits.chunks(8).enumerate() {
            let byte = chunk.iter().fold(0u8, |a, &b| a << 1 | u8::from(b));
            let t = start + i as u64 * 8 * cell;
            iwm.write(0xD, byte, t);
        }
        iwm.access(0xE, start + bits.len() as u64 * cell + 100); // leave write mode: the track is flushed
        let changed = iwm.drives[0].take_changed();
        assert!(
            changed.iter().any(|(b, data)| *b == 2 && data[1] == 0x77),
            "block 2 changed: {:?}",
            changed.iter().map(|c| c.0).collect::<Vec<_>>()
        );
        assert_eq!(iwm.drives[0].disk.as_ref().unwrap().data[2 * 512 + 1], 0x77);
    }

    #[test]
    fn a_written_byte_underruns_after_eight_bit_cells() {
        let mut iwm = writing_iwm();
        iwm.write(0xD, 0xFF, 100); // load the data register (Q6 stays on)
        iwm.access(0xC, 100); // Q6 off: read the handshake
        assert_eq!(iwm.read(0) & 0xC0, 0xC0, "ready for more, no underrun");
        let t = 100 + 8 * 56;
        iwm.access(0xC, t - 1);
        assert_ne!(iwm.read(0) & 0x40, 0);
        iwm.access(0xC, t);
        assert_eq!(iwm.read(0) & 0x40, 0, "the shifter ran dry");
    }

    #[test]
    fn a_second_byte_keeps_the_shifter_going() {
        let mut iwm = writing_iwm();
        iwm.write(0xD, 1, 0);
        iwm.write(0xD, 2, 10);
        iwm.access(0xC, 10);
        assert_eq!(iwm.read(0) & 0x80, 0, "data register full");
        iwm.access(0xC, 8 * 56);
        assert_ne!(
            iwm.read(0) & 0x80,
            0,
            "the second byte moved into the shifter"
        );
        assert_ne!(iwm.read(0) & 0x40, 0);
        iwm.access(0xC, 16 * 56);
        assert_eq!(iwm.read(0) & 0x40, 0);
    }

    /// Touch a state line by its `$C0E0 + n` offset at time `t`.
    fn touch(iwm: &mut Iwm, n: u8, t: u64) -> u8 {
        iwm.access(n, t)
    }

    #[test]
    fn a_3_5_inch_drive_hands_the_program_the_disk_bytes() {
        let mut iwm = Iwm::default();
        let image: Vec<u8> = (0..819_200usize).map(|i| (i / 512) as u8).collect();
        assert!(iwm.insert35(0, image));
        assert!(!iwm.insert35(1, vec![0; 100]), "not a disk size");
        iwm.disk_reg = 0x40; // 3.5" drives
        touch(&mut iwm, 0x9, 0); // enable (motor line) on
        // Spin the motor: function $08 = CA1 on, rest off; strobe LSTRB.
        touch(&mut iwm, 0x3, 0); // CA1 on
        touch(&mut iwm, 0x0, 0); // CA0 off
        touch(&mut iwm, 0x4, 0); // CA2 off
        touch(&mut iwm, 0x7, 10); // LSTRB on: control
        touch(&mut iwm, 0x6, 10);
        // Status $08 (motor): the sense bit is 0 when the spindle runs.
        touch(&mut iwm, 0xD, 20); // Q6 on, Q7 off: status
        assert_eq!(iwm.read(20) & 0x80, 0, "motor spinning reads 0");
        // Read mode, then collect disk bytes for a while.
        touch(&mut iwm, 0xC, 30);
        let mut bytes = Vec::new();
        let mut t = 30;
        while t < 30 + 14_318_182 / 20 {
            t += 40;
            let v = iwm.access(0xC, t);
            if v & 0x80 != 0 {
                bytes.push(v);
            }
        }
        assert!(
            bytes.windows(3).any(|w| w == [0xD5, 0xAA, 0x96]),
            "an address mark went by"
        );
        assert!(
            bytes.windows(3).any(|w| w == [0xD5, 0xAA, 0xAD]),
            "a data mark went by"
        );
    }

    #[test]
    fn a_5_25_inch_drive_hands_the_program_the_disk_bytes_and_steps() {
        let mut iwm = Iwm::default();
        let image: Vec<u8> = (0..crate::machine::gcr525::DISK_BYTES)
            .map(|i| (i / 256) as u8)
            .collect();
        let disk = Disk525::from_sectors(&image, crate::machine::gcr525::Order::Dos).unwrap();
        iwm.insert525(0, disk);
        iwm.access(0x9, 0); // motor on, drive 1 (disk_reg bit 6 clear: 5.25")
        iwm.access(0xC, 0); // Q6 off, Q7 off: read data
        let mut bytes = Vec::new();
        let mut t = 100;
        while t < 14_318_182 / 4 {
            t += 40;
            let v = iwm.access(0xC, t);
            if v & 0x80 != 0 {
                bytes.push(v);
            }
        }
        assert!(
            bytes.windows(3).any(|w| w == [0xD5, 0xAA, 0x96]),
            "address mark"
        );
        assert!(
            bytes.windows(3).any(|w| w == [0xD5, 0xAA, 0xAD]),
            "data mark"
        );
        // Step in two half-tracks: phase 1 then 2 (the head starts on phase 0).
        iwm.access(0x3, t); // phase 1 on
        iwm.access(0x2, t); // phase 1 off
        iwm.access(0x5, t); // phase 2 on
        iwm.access(0x4, t);
        assert_eq!(iwm.drives525[0].half_track(), 2, "one track in");
        // Write protect reads as the sense bit.
        iwm.access(0xD, t);
        assert_eq!(iwm.read(t) & 0x80, 0, "an image disk is writable");
        iwm.drives525[0].disk.as_mut().unwrap().write_protected = true;
        assert_ne!(iwm.read(t) & 0x80, 0, "until its tab is set");
    }

    #[test]
    fn bytes_written_to_a_5_25_inch_drive_reach_the_image_with_self_sync_gaps() {
        use super::super::gcr525;
        let mut iwm = Iwm::default();
        let image = vec![0u8; gcr525::DISK_BYTES];
        iwm.insert525(
            0,
            gcr525::Disk525::from_sectors(&image, gcr525::Order::Dos).unwrap(),
        );
        iwm.access(0x9, 0); // motor on, 5.25" selected (disk_reg bit 6 clear)
        // The track as it should end up: sector 2 of track 0 holds a pattern.
        let mut edited = image.clone();
        let logical = 13; // DOS logical sector 13 is physical sector 2
        for (i, b) in edited[logical * 256..logical * 256 + 256]
            .iter_mut()
            .enumerate()
        {
            *b = i as u8;
        }
        let bits = gcr525::build_track(&edited, gcr525::Order::Dos, 0, 254);
        // Write it out as DOS does: a byte every 32 cycles (458 ticks).
        iwm.access(0xD, 0); // Q6 on
        iwm.access(0xF, 0); // Q7 on: write mode
        let byte_ticks = 8 * bit_cell_ticks(iwm.mode);
        let mut t = 10_000;
        for chunk in bits.chunks(8) {
            let byte = chunk.iter().fold(0u8, |a, &b| a << 1 | u8::from(b));
            iwm.write(0xD, byte, t);
            t += byte_ticks;
        }
        iwm.access(0xE, t + 100); // Q7 off: the track is decoded
        assert!(iwm.has_changes());
        let pieces = iwm.take_changed525(0);
        let piece = pieces
            .iter()
            .find(|p| p.0 == logical * 256)
            .expect("sector written");
        assert_eq!(piece.1, edited[logical * 256..logical * 256 + 256]);
        assert_eq!(pieces.len(), 16, "all sixteen sectors decode");
    }

    /// A 5.25" disk whose track 0 is `bits` (every half-track reads it).
    fn disk_of(bits: Vec<bool>) -> Disk525 {
        Disk525 {
            tracks: vec![bits],
            quarter: vec![Some(0); 160],
            write_protected: false,
            format: crate::machine::gcr525::Format::Other,
        }
    }

    /// An IWM with a 3.5" disk in drive 1, 3.5" drives selected and the enable line on.
    fn iwm_35() -> Iwm {
        let mut iwm = Iwm::default();
        assert!(iwm.insert35(0, vec![0; 819_200]));
        iwm.disk_reg = 0x40;
        iwm.access(0x9, 0);
        iwm
    }

    #[test]
    fn reset_clears_the_lines_and_shifters_and_stops_the_drives_but_keeps_the_disks() {
        let mut iwm = iwm_35();
        iwm.insert525(1, disk_of(vec![true; 64]));
        iwm.access(0x3, 0); // phase 1
        iwm.access(0xB, 0); // drive 2
        iwm.access(0xD, 0); // Q6
        iwm.access(0xF, 0); // Q7
        iwm.mode = 0x1F;
        iwm.data = 0x55;
        iwm.latch = 0x80;
        iwm.drives[0].control(0x08, 0); // spindle on
        assert!(iwm.drives[0].is_spinning());
        iwm.reset();
        assert_eq!(iwm.phases, [false; 4]);
        assert!(!iwm.motor && !iwm.drive2 && !iwm.q6 && !iwm.q7);
        assert_eq!((iwm.mode, iwm.data, iwm.latch, iwm.disk_reg), (0, 0, 0, 0));
        assert!(!iwm.drives[0].is_spinning(), "the spindle stops");
        assert!(iwm.drives[0].disk.is_some(), "the 3.5\" disk stays");
        assert!(iwm.has_disk525(), "so does the 5.25\" one");
    }

    #[test]
    fn the_strobe_acts_only_on_the_rising_edge_of_phase_3_with_3_5_inch_drives_and_the_motor_on() {
        let outward = |iwm: &mut Iwm| iwm.drives[0].status(0x00, 0);
        let mut iwm = iwm_35();
        iwm.access(0x5, 0); // CA2 on: function $01 (direction outward) once strobed
        assert!(!outward(&mut iwm), "phase 2 rising is not a strobe");
        iwm.access(0x7, 0); // phase 3 rising
        assert!(outward(&mut iwm), "the strobe ran function $01");
        iwm.drives[0].control(0x00, 0);
        iwm.access(0x7, 0); // phase 3 on again: not rising
        assert!(!outward(&mut iwm), "no second strobe while it stays on");
        iwm.access(0x6, 0); // phase 3 off (falling)
        assert!(!outward(&mut iwm), "falling is not a strobe");
        iwm.access(0x6, 0); // off again
        assert!(!outward(&mut iwm), "off while off is not a strobe");
        // Motor line off: nothing happens.
        iwm.access(0x8, 0);
        iwm.access(0x7, 0);
        assert!(!outward(&mut iwm), "the enable line is off");
        // 5.25" selected: the 3.5" drive is left alone.
        iwm.access(0x9, 0);
        iwm.access(0x6, 0);
        iwm.disk_reg = 0;
        iwm.access(0x7, 0);
        assert!(!outward(&mut iwm), "5.25\" drives selected");
    }

    #[test]
    fn the_phases_step_the_5_25_inch_head_only_with_those_drives_selected_and_the_motor_on() {
        let mut iwm = Iwm::default();
        iwm.access(0x3, 0); // phase 1 on, motor off
        assert_eq!(
            iwm.drives525[0].half_track(),
            0,
            "motor off: the head waits"
        );
        iwm.access(0x2, 0);
        iwm.access(0x9, 0); // motor on
        iwm.access(0x3, 0);
        assert_eq!(iwm.drives525[0].half_track(), 1, "motor on: it steps");
        iwm.disk_reg = 0x40; // 3.5" drives selected
        iwm.access(0x2, 0);
        iwm.access(0x5, 0); // phase 2 on
        assert_eq!(
            iwm.drives525[0].half_track(),
            1,
            "3.5\" drives selected: it does not"
        );
    }

    #[test]
    fn the_drive_select_line_chooses_which_drive_is_stepped() {
        let mut iwm = Iwm::default();
        iwm.access(0x9, 0);
        iwm.access(0xB, 0); // drive 2
        assert!(iwm.drive2);
        iwm.access(0x3, 0);
        assert_eq!(iwm.drives525[1].half_track(), 1);
        assert_eq!(iwm.drives525[0].half_track(), 0);
        iwm.access(0xA, 0); // drive 1
        assert!(!iwm.drive2);
    }

    #[test]
    fn the_function_is_ca1_ca0_sel_ca2() {
        let iwm_with = |ca0: bool, ca1: bool, ca2: bool, sel: bool| {
            Iwm {
                phases: [ca0, ca1, ca2, true], // phase 3 (LSTRB) plays no part
                disk_reg: u8::from(sel) << 7 | 0x40,
                ..Iwm::default()
            }
            .function()
        };
        for bits in 0..16u8 {
            let (ca0, ca1, ca2, sel) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
            let want = 8 * u8::from(ca1) + 4 * u8::from(ca0) + 2 * u8::from(sel) + u8::from(ca2);
            assert_eq!(
                iwm_with(ca0, ca1, ca2, sel),
                want,
                "ca0={ca0} ca1={ca1} ca2={ca2} sel={sel}"
            );
        }
    }

    #[test]
    fn a_second_byte_shifts_for_a_full_eight_bit_cells() {
        let mut iwm = writing_iwm();
        iwm.write(0xD, 1, 0);
        iwm.write(0xD, 2, 10); // waits behind the first
        iwm.access(0xC, 16 * 56 - 1);
        assert_ne!(iwm.read(0) & 0x40, 0, "still shifting the second byte");
        iwm.access(0xC, 16 * 56);
        assert_eq!(iwm.read(0) & 0x40, 0, "ran dry exactly then");
    }

    #[test]
    fn a_byte_still_shifting_when_write_mode_ends_goes_out_in_full() {
        let mut iwm = Iwm::default();
        iwm.insert525(0, disk_of(vec![false; 4000]));
        iwm.access(0x9, 0);
        iwm.access(0xD, 0);
        iwm.access(0xF, 0);
        let t = 10_000;
        iwm.write(0xD, 0xA5, t);
        iwm.access(0xE, t + 100); // Q7 off, well inside the byte's eight cells
        let at = Drive525::bit_number(t) as usize;
        let bits = iwm.drives525[0].track_bits();
        let got = (0..8).fold(0u8, |a, i| a << 1 | u8::from(bits[at + i]));
        assert_eq!(got, 0xA5, "the byte was laid on the track");
        assert!(iwm.underrun || !iwm.writing, "and the shifter is idle");
    }

    #[test]
    fn nothing_is_read_with_the_motor_off_or_a_3_5_inch_drive_not_spinning() {
        let mut iwm = Iwm::default();
        iwm.insert525(0, disk_of(vec![true; 4000]));
        for k in 1..50 {
            assert_eq!(iwm.access(0xC, k * 1_000_000) & 0x80, 0, "motor off");
        }
        let mut iwm = iwm_35();
        for k in 1..50 {
            assert_eq!(
                iwm.access(0xC, k * 1_000_000) & 0x80,
                0,
                "spindle not turning"
            );
        }
        iwm.drives[0].control(0x08, 0);
        let mut got = false;
        for k in 1..50 {
            got |= iwm.access(0xC, k * 1_000_000) & 0x80 != 0;
        }
        assert!(got, "a turning spindle does give bytes");
    }

    #[test]
    fn the_reader_shifts_exactly_the_bits_that_have_passed_and_resynchronises_after_two_turns() {
        let len = 4000u64;
        let run = |gap: u64| {
            let mut iwm = Iwm::default();
            iwm.insert525(0, disk_of(vec![true; len as usize]));
            iwm.access(0x9, 0); // motor on
            let now = 1_000_000_000;
            let at = Drive525::bit_number(now);
            iwm.read_bit = at - gap;
            iwm.shift = 0;
            iwm.latch = 0;
            (iwm.access(0xC, now), iwm, at)
        };
        // Eight bits of ones: a byte of $FF, nothing left over, and the reader is up to date.
        let (v, iwm, at) = run(8);
        assert_eq!(v, 0xFF);
        assert_eq!((iwm.shift, iwm.read_bit), (0, at), "no ninth bit");
        // One turn behind: all of it is shifted through, so a byte is ready.
        assert_eq!(
            run(len + 10).0,
            0xFF,
            "not so far behind that it just resynchronises"
        );
        // Exactly two turns behind still counts as shifting; more than that resynchronises.
        assert_eq!(run(2 * len).0, 0xFF);
        let (v, iwm, at) = run(2 * len + 1);
        assert_eq!(
            (v, iwm.shift, iwm.read_bit),
            (0, 0, at),
            "resynchronised, nothing read"
        );
    }

    #[test]
    fn the_sense_line_in_the_start_up_probe_is_high_with_a_disk_in() {
        let mut iwm = Iwm::default();
        iwm.insert525(0, disk_of(vec![false; 400]));
        iwm.access(0x3, 0); // phase 1 on
        iwm.access(0x7, 0); // phase 3 on: the probe pattern
        assert_eq!(iwm.phases, [false, true, false, true]);
        let status = iwm.access(0xD, 0);
        assert_ne!(status & 0x80, 0, "a writable disk in the drive");
        iwm.drives525[0].disk = None;
        assert_ne!(iwm.read(0) & 0x80, 0, "an empty drive reads as protected");
    }

    #[test]
    fn writes_go_to_the_mode_or_data_register_only_with_both_q6_and_q7_set() {
        let mut iwm = Iwm::default();
        iwm.write(0xF, 0x0F, 0); // Q7 only
        assert_eq!(iwm.mode, 0, "Q6 clear");
        iwm.access(0xE, 0);
        iwm.write(0xD, 0x0F, 0); // Q6 only
        assert_eq!(iwm.mode, 0, "Q7 clear");
        iwm.write(0xF, 0x0F, 0); // both
        assert_eq!(iwm.mode, 0x0F);
    }

    #[test]
    fn the_accessors_report_disks_and_unflushed_changes() {
        let mut iwm = Iwm::default();
        assert!(!iwm.has_disk525() && !iwm.has_disk35() && !iwm.has_changes());
        iwm.insert525(0, disk_of(vec![false; 400]));
        assert!(iwm.has_disk525() && !iwm.has_disk35() && !iwm.has_changes());
        assert!(iwm.insert35(1, vec![0; 409_600]));
        assert!(iwm.has_disk35());
    }
}
