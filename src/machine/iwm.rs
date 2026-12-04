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
//! data register while it is on. This file holds just the register file; drives come in M5.

/// Ticks of the 14M clock for one bit cell: 4 us (Disk II speed), or 2 us in the mode register's fast mode.
fn bit_cell_ticks(mode: u8) -> u64 {
    if mode & 0x08 != 0 { 29 } else { 57 }
}

/// The eight state lines.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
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
    /// `$C031`: bit 7 selects 3.5" drives, bit 6 is the 3.5" head select.
    pub disk_reg: u8,
    /// Write shifter: time the byte being shifted out completes.
    shifter_done: u64,
    /// A byte is waiting in the data register behind the one being shifted.
    data_full: bool,
    /// The shifter ran dry after a write started.
    underrun: bool,
    /// A write has started (the first byte was loaded).
    writing: bool,
}

impl Iwm {
    /// Touch `$C0E0 + n`: set or clear a line, and return what a read of that address gives.
    pub fn access(&mut self, n: u8, now: u64) -> u8 {
        self.advance(now);
        let on = n & 1 != 0;
        match n >> 1 {
            p @ 0..=3 => self.phases[p as usize] = on,
            4 => self.motor = on,
            5 => self.drive2 = on,
            6 => self.q6 = on,
            _ => {
                self.q7 = on;
                if !on {
                    self.writing = false;
                    self.underrun = false;
                    self.data_full = false;
                }
            }
        }
        self.read()
    }

    /// Let the write shifter run up to `now`: when a byte finishes, the waiting one starts, or
    /// (if there is none) the shifter underruns.
    fn advance(&mut self, now: u64) {
        while self.writing && !self.underrun && now >= self.shifter_done {
            if self.data_full {
                self.data_full = false;
                self.shifter_done += 8 * bit_cell_ticks(self.mode);
            } else {
                self.underrun = true;
            }
        }
    }

    fn read(&self) -> u8 {
        match (self.q7, self.q6) {
            (false, false) => 0x00,
            (false, true) => self.status(),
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
    fn status(&self) -> u8 {
        0x80 | (self.motor as u8) << 5 | self.mode & 0x1F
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
        assert_eq!(iwm.read() & 0x1F, 0x0F);
        assert_eq!(iwm.read() & 0x20, 0, "motor is off");
    }

    #[test]
    fn motor_bit_follows_the_motor_line() {
        let mut iwm = Iwm::default();
        iwm.access(0xD, 0);
        iwm.access(0x9, 0);
        assert_ne!(iwm.read() & 0x20, 0);
        iwm.access(0x8, 0);
        assert_eq!(iwm.read() & 0x20, 0);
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
    fn a_written_byte_underruns_after_eight_bit_cells() {
        let mut iwm = writing_iwm();
        iwm.write(0xD, 0xFF, 100); // load the data register (Q6 stays on)
        iwm.access(0xC, 100); // Q6 off: read the handshake
        assert_eq!(iwm.read() & 0xC0, 0xC0, "ready for more, no underrun");
        let t = 100 + 8 * 57;
        iwm.access(0xC, t - 1);
        assert_ne!(iwm.read() & 0x40, 0);
        iwm.access(0xC, t);
        assert_eq!(iwm.read() & 0x40, 0, "the shifter ran dry");
    }

    #[test]
    fn a_second_byte_keeps_the_shifter_going() {
        let mut iwm = writing_iwm();
        iwm.write(0xD, 1, 0);
        iwm.write(0xD, 2, 10);
        iwm.access(0xC, 10);
        assert_eq!(iwm.read() & 0x80, 0, "data register full");
        iwm.access(0xC, 8 * 57);
        assert_ne!(
            iwm.read() & 0x80,
            0,
            "the second byte moved into the shifter"
        );
        assert_ne!(iwm.read() & 0x40, 0);
        iwm.access(0xC, 16 * 57);
        assert_eq!(iwm.read() & 0x40, 0);
    }
}
