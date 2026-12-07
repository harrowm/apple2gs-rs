//! The battery-backed real-time clock and 256 bytes of parameter RAM ("BRAM").
//!
//! The CPU talks to the chip one byte at a time through the Data register (`$C033`) and the
//! Control register (`$C034`): load the data (or ask for a read), set the start bit, wait for it to
//! clear. The first byte of a transaction is a command; what follows depends on the command.
//!
//! Command byte (bit 7 set = the chip sends data, clear = the chip receives): *(verify: the
//! Hardware Reference leaves this to the firmware; this is from memory and checked by the ROM
//! accepting the BRAM)*
//!
//! | Command (bit 7 = read) | Meaning | Following bytes |
//! |---|---|---|
//! | `%x00000aa` | one byte of the 32-bit seconds counter (`aa` = byte number) | data |
//! | `%x1aaaa00` (`$40-$7F`) | BRAM byte `aaaa` (0-15) | data |
//! | `%x0111 1aaa` | extended: BRAM byte, `aaa` = address bits 7:5 | address byte (bits 6:2 = address bits 4:0), then data |
//! | `%x0011 0000` | test register | data |
//! | `%x0011 0100` | write-protect register (bit 7 set protects BRAM) | data |

/// The chip's state between bytes of a transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum State {
    Idle,
    /// Got a command that needs an address byte next.
    NeedAddress {
        read: bool,
        high: u8,
    },
    /// Got everything but the data byte.
    NeedData {
        read: bool,
        what: Register,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Register {
    Seconds(u8),
    Bram(u8),
    Test,
    WriteProtect,
}

/// The clock chip.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Rtc {
    #[serde(with = "super::snapshot::array256")]
    pub bram: [u8; 256],
    /// Seconds since 1 Jan 1904 at power-up of the emulator; ticks forward with the host clock.
    pub seconds: u32,
    write_protect: bool,
    test: u8,
    state: State,
    /// Machine time (14M ticks) up to which `seconds` is current.
    counted_to: u64,
    /// A BRAM byte has changed since the front end last saved the BRAM.
    #[serde(skip)]
    bram_dirty: bool,
}

impl Default for Rtc {
    fn default() -> Self {
        Rtc {
            bram: [0; 256],
            seconds: 0,
            write_protect: false,
            test: 0,
            state: State::Idle,
            counted_to: 0,
            bram_dirty: false,
        }
    }
}

impl Rtc {
    /// Set the clock from the host's wall time (the Mac epoch is 1904).
    pub fn set_from_host(&mut self) {
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.seconds = (unix + 2_082_844_800) as u32;
    }

    #[cfg(test)]
    fn state_name(&self) -> String {
        format!("{:?}", self.state)
    }

    /// Let the seconds counter catch up with machine time `now` (14M ticks): one count per second.
    pub fn advance(&mut self, now: u64) {
        let per_second = super::clock::MASTER_HZ as u64;
        let whole = now.saturating_sub(self.counted_to) / per_second;
        if whole > 0 {
            self.seconds = self.seconds.wrapping_add(whole as u32);
            self.counted_to += whole * per_second;
        }
    }

    /// The chip is deselected: whatever transaction was under way is over.
    pub fn end_transaction(&mut self) {
        self.state = State::Idle;
    }

    /// One byte transfer. `data` is the Data register. `read` is the Control register's
    /// read/write bit; `last` ends the transaction after this byte.
    pub fn transfer(&mut self, data: &mut u8, read: bool, last: bool) {
        self.state = match self.state {
            State::Idle => self.command(*data),
            State::NeedAddress { read: r, high } => {
                let addr = high << 5 | (*data >> 2) & 0x1F;
                State::NeedData {
                    read: r,
                    what: Register::Bram(addr),
                }
            }
            State::NeedData { read: r, what } => {
                if r || read {
                    *data = self.read_register(what);
                } else {
                    self.write_register(what, *data);
                }
                State::NeedData { read: r, what }
            }
        };
        if last {
            self.state = State::Idle;
        }
    }

    fn command(&mut self, cmd: u8) -> State {
        let read = cmd & 0x80 != 0;
        let c = cmd & 0x7F;
        match c {
            0x00..=0x0F => State::NeedData {
                read,
                what: Register::Seconds((c >> 2) & 3),
            },
            // The old short form `%x010ab01`: BRAM bytes `$10-$13`. The IIGS ROM does not use it.
            0x20..=0x2F => State::NeedData {
                read,
                what: Register::Bram(0x10 | (c >> 2) & 3),
            },
            0x40..=0x7F => State::NeedData {
                read,
                what: Register::Bram((c >> 2) & 0xF),
            },
            0x38..=0x3F => State::NeedAddress { read, high: c & 7 },
            // The low two bits of a command are not part of the register number: the diagnostic
            // disk writes the test register with $31 and the write-protect register with $37. *(verify)*
            0x30..=0x33 => State::NeedData {
                read,
                what: Register::Test,
            },
            0x34..=0x37 => State::NeedData {
                read,
                what: Register::WriteProtect,
            },
            _ => State::Idle,
        }
    }

    /// Replace the BRAM with a saved copy (256 bytes); anything else is ignored.
    pub fn load_bram(&mut self, saved: &[u8]) -> bool {
        match <[u8; 256]>::try_from(saved) {
            Ok(b) => {
                self.bram = b;
                self.bram_dirty = false;
                true
            }
            Err(_) => false,
        }
    }

    /// The BRAM, if it has changed since the last time this returned it.
    pub fn take_bram_if_changed(&mut self) -> Option<[u8; 256]> {
        std::mem::take(&mut self.bram_dirty).then_some(self.bram)
    }

    fn read_register(&self, what: Register) -> u8 {
        match what {
            Register::Seconds(n) => (self.seconds >> (8 * n)) as u8,
            Register::Bram(a) => self.bram[a as usize],
            Register::Test => self.test,
            Register::WriteProtect => (self.write_protect as u8) << 7,
        }
    }

    fn write_register(&mut self, what: Register, v: u8) {
        match what {
            Register::Seconds(n) => {
                self.seconds = self.seconds & !(0xFF << (8 * n)) | (v as u32) << (8 * n)
            }
            Register::Bram(a) if !self.write_protect => {
                self.bram_dirty |= self.bram[a as usize] != v;
                self.bram[a as usize] = v;
            }
            Register::Bram(_) => {}
            Register::Test => self.test = v,
            Register::WriteProtect => self.write_protect = v & 0x80 != 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Send a whole transaction: each element is (byte to send, or None to read, last).
    fn write_bytes(rtc: &mut Rtc, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            let mut d = b;
            rtc.transfer(&mut d, false, i == bytes.len() - 1);
        }
    }

    fn read_after(rtc: &mut Rtc, cmd: &[u8]) -> u8 {
        for &b in cmd {
            let mut d = b;
            rtc.transfer(&mut d, false, false);
        }
        let mut d = 0;
        rtc.transfer(&mut d, true, true);
        d
    }

    #[test]
    fn the_old_short_bram_form_reaches_bytes_10_to_13() {
        let mut rtc = Rtc::default();
        write_bytes(&mut rtc, &[0x29, 0x5C]); // %0010 1001: byte $12
        assert_eq!(rtc.bram[0x12], 0x5C);
        assert_eq!(read_after(&mut rtc, &[0xA9]), 0x5C);
    }

    #[test]
    fn changed_bram_is_reported_once_and_a_saved_copy_loads() {
        let mut rtc = Rtc::default();
        assert!(rtc.take_bram_if_changed().is_none());
        write_bytes(&mut rtc, &[0x40, 0x11]);
        assert_eq!(rtc.take_bram_if_changed().unwrap()[0], 0x11);
        assert!(rtc.take_bram_if_changed().is_none(), "reported once");
        write_bytes(&mut rtc, &[0x40, 0x11]);
        assert!(
            rtc.take_bram_if_changed().is_none(),
            "same value: no change"
        );
        let mut saved = [0u8; 256];
        saved[7] = 9;
        assert!(rtc.load_bram(&saved));
        assert_eq!(rtc.bram[7], 9);
        assert!(!rtc.load_bram(&saved[..10]), "wrong size is refused");
    }

    #[test]
    fn short_bram_write_then_read() {
        let mut rtc = Rtc::default();
        write_bytes(&mut rtc, &[0x4C, 0x5A]); // write BRAM byte 3
        assert_eq!(rtc.bram[3], 0x5A);
        assert_eq!(read_after(&mut rtc, &[0xCC]), 0x5A);
    }

    #[test]
    fn extended_bram_addresses() {
        let mut rtc = Rtc::default();
        // Address 0xC5 = %110_00101: high bits 6 (cmd 0x3E), low bits 5 -> byte 5<<2.
        write_bytes(&mut rtc, &[0x3E, 5 << 2, 0x77]);
        assert_eq!(rtc.bram[0xC5], 0x77);
        assert_eq!(read_after(&mut rtc, &[0xBE, 5 << 2]), 0x77);
    }

    #[test]
    fn write_protect_blocks_bram_writes() {
        let mut rtc = Rtc::default();
        write_bytes(&mut rtc, &[0x34, 0x80]);
        write_bytes(&mut rtc, &[0x40, 0x11]);
        assert_eq!(rtc.bram[0], 0);
        write_bytes(&mut rtc, &[0x34, 0x00]);
        write_bytes(&mut rtc, &[0x40, 0x11]);
        assert_eq!(rtc.bram[0], 0x11);
    }

    #[test]
    fn seconds_counter_bytes() {
        let mut rtc = Rtc {
            seconds: 0x1234_5678,
            ..Rtc::default()
        };
        assert_eq!(read_after(&mut rtc, &[0x80]), 0x78);
        assert_eq!(read_after(&mut rtc, &[0x84]), 0x56);
        assert_eq!(read_after(&mut rtc, &[0x8C]), 0x12);
    }

    #[test]
    fn the_test_and_write_protect_registers_and_odd_commands() {
        let mut rtc = Rtc::default();
        let mut d = 0x30; // write the test register
        rtc.transfer(&mut d, false, false);
        d = 0x5A;
        rtc.transfer(&mut d, false, true);
        d = 0x80 | 0x30; // read it back
        rtc.transfer(&mut d, true, false);
        rtc.transfer(&mut d, true, true);
        assert_eq!(d, 0x5A);
        d = 0x34; // write protect on
        rtc.transfer(&mut d, false, false);
        d = 0x80;
        rtc.transfer(&mut d, false, true);
        assert!(rtc.write_protect);
        d = 0x80 | 0x34;
        rtc.transfer(&mut d, true, false);
        rtc.transfer(&mut d, true, true);
        assert_eq!(d, 0x80);
        // Protected BRAM ignores a write; an unknown command leaves the chip idle.
        d = 0x41;
        rtc.transfer(&mut d, false, false);
        d = 0x77;
        rtc.transfer(&mut d, false, true);
        assert_eq!(rtc.bram[0], 0);
        d = 0x2F;
        rtc.transfer(&mut d, false, true);
        assert!(matches!(rtc.state, State::Idle));
    }

    #[test]
    fn the_seconds_registers_set_and_read_each_byte() {
        let mut rtc = Rtc::default();
        for n in 0..4u8 {
            let mut d = n << 2;
            rtc.transfer(&mut d, false, false);
            d = 0x11 * (n + 1);
            rtc.transfer(&mut d, false, true);
        }
        assert_eq!(rtc.seconds, 0x4433_2211);
        let mut d = 0x80 | 0x04;
        rtc.transfer(&mut d, true, false);
        rtc.transfer(&mut d, true, true);
        assert_eq!(d, 0x22);
    }

    #[test]
    fn the_host_clock_gives_the_host_time_in_mac_seconds() {
        let unix = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let mac_epoch_to_unix = 2_082_844_800;
        let before = unix() + mac_epoch_to_unix;
        let mut rtc = Rtc::default();
        rtc.set_from_host();
        let after = unix() + mac_epoch_to_unix;
        let got = u64::from(rtc.seconds);
        assert!(
            (before..=after).contains(&got),
            "{got} not in {before}..={after}"
        );
    }

    #[test]
    fn the_low_two_command_bits_do_not_change_the_register() {
        for (cmd, reg) in [(0x30u8, 0x31u8), (0x31, 0x32), (0x35, 0x36), (0x37, 0x34)] {
            let (mut a, mut b) = (Rtc::default(), Rtc::default());
            let (mut d, mut e) = (cmd | 0x80, reg | 0x80);
            a.transfer(&mut d, true, false);
            b.transfer(&mut e, true, false);
            assert_eq!(a.state_name(), b.state_name(), "{cmd:02X} and {reg:02X}");
        }
    }

    #[test]
    fn the_seconds_counter_runs_with_machine_time() {
        let mut rtc = Rtc::default();
        let second = super::super::clock::MASTER_HZ as u64;
        rtc.advance(second / 2);
        assert_eq!(rtc.seconds, 0);
        rtc.advance(second + 5);
        assert_eq!(rtc.seconds, 1);
        rtc.advance(second * 11 + 5);
        assert_eq!(rtc.seconds, 11, "ten more whole seconds");
    }

    #[test]
    fn several_seconds_at_once_advance_the_counter_and_the_mark_together() {
        let mut rtc = Rtc::default();
        let second = super::super::clock::MASTER_HZ as u64;
        rtc.advance(3 * second + 10);
        assert_eq!(rtc.seconds, 3);
        rtc.advance(3 * second + 20);
        assert_eq!(
            rtc.seconds, 3,
            "the same three seconds are not counted twice"
        );
        rtc.advance(4 * second + 5);
        assert_eq!(rtc.seconds, 4);
    }

    #[test]
    fn either_the_command_or_the_control_register_can_ask_for_a_read() {
        // The command says read; the control register says write.
        let mut rtc = Rtc {
            seconds: 0x0000_0042,
            ..Rtc::default()
        };
        let mut d = 0x80;
        rtc.transfer(&mut d, false, false);
        let mut d = 0;
        rtc.transfer(&mut d, false, true);
        assert_eq!(d, 0x42);
        // The command says write; the control register says read.
        let mut d = 0x00;
        rtc.transfer(&mut d, false, false);
        let mut d = 0;
        rtc.transfer(&mut d, true, true);
        assert_eq!(d, 0x42);
        assert_eq!(rtc.seconds, 0x42, "and nothing was written");
    }

    #[test]
    fn writing_one_seconds_byte_replaces_only_that_byte() {
        for n in 0..4u32 {
            let mut rtc = Rtc {
                seconds: 0xFFFF_FFFF,
                ..Rtc::default()
            };
            let mut d = (n as u8) << 2;
            rtc.transfer(&mut d, false, false);
            d = 0x00;
            rtc.transfer(&mut d, false, true);
            assert_eq!(rtc.seconds, !(0xFFu32 << (8 * n)), "byte {n}");
        }
        let mut rtc = Rtc {
            seconds: 0xA1B2_C3D4,
            ..Rtc::default()
        };
        let mut d = 1 << 2;
        rtc.transfer(&mut d, false, false);
        d = 0x77;
        rtc.transfer(&mut d, false, true);
        assert_eq!(rtc.seconds, 0xA1B2_77D4);
    }
}
