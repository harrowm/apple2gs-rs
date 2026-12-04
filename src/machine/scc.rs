//! The Zilog 8530 SCC: two serial channels at `$C038-$C03B` (B command, A command, B data, A data).
//!
//! Only the register file is modelled: enough for the ROM and software to configure the chip and
//! see an idle, empty line. No bytes are sent or received. *(Real serial ports are an M7+ extra.)*
//!
//! Access protocol: a write to a command port first selects a register (bits 2:0, bits 5:3 are
//! commands such as "point high"); the *next* access to that port reads or writes the selected
//! register, and the pointer then returns to 0.

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Channel {
    /// Write registers WR0-WR15.
    wr: [u8; 16],
    /// Register selected by the last command-port write.
    pointer: u8,
}

/// Both channels.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Scc {
    ch: [Channel; 2],
}

impl Scc {
    /// A touch of `$C038 + reg` (0 = B command, 1 = A command, 2 = B data, 3 = A data).
    pub fn read(&mut self, reg: u8) -> u8 {
        let channel = (reg & 1 == 1) as usize ^ 1; // reg 1 and 3 are channel A (index 0)
        let c = &mut self.ch[channel];
        if reg >= 2 {
            return 0; // data port: nothing received
        }
        let r = std::mem::take(&mut c.pointer);
        match r {
            // RR0: transmit buffer empty (bit 2) and no carrier/CTS; RR1: all sent (bit 0)
            0 => 0x04,
            1 => 0x01,
            2 => c.wr[2],
            3 => 0,
            10 => 0,
            12 | 13 | 15 => c.wr[r as usize],
            _ => 0,
        }
    }

    pub fn write(&mut self, reg: u8, value: u8) {
        let channel = (reg & 1 == 1) as usize ^ 1;
        let c = &mut self.ch[channel];
        if reg >= 2 {
            return; // data port: transmitted bytes go nowhere
        }
        if c.pointer == 0 {
            // WR0: register select (and "point high" command in bits 5:3).
            let high = if value >> 3 & 7 == 1 { 8 } else { 0 };
            c.pointer = (value & 7) | high;
            c.wr[0] = value;
        } else {
            let r = std::mem::take(&mut c.pointer) as usize;
            c.wr[r] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_are_selected_then_accessed() {
        let mut scc = Scc::default();
        scc.write(1, 9); // channel A: select WR9
        scc.write(1, 0xC0); // WR9 = hardware reset bits
        scc.write(1, 12);
        scc.write(1, 0x5A); // WR12 (baud low)
        scc.write(1, 12);
        assert_eq!(scc.read(1), 0x5A);
        assert_eq!(scc.ch[0].wr[9], 0xC0);
        assert_eq!(scc.ch[1].wr[12], 0, "channel B untouched");
    }

    #[test]
    fn status_reports_an_idle_line() {
        let mut scc = Scc::default();
        assert_eq!(scc.read(0) & 0x04, 0x04, "tx buffer empty");
        scc.write(0, 1);
        assert_eq!(scc.read(0) & 1, 1, "all sent");
        assert_eq!(scc.read(2), 0, "no data");
    }

    #[test]
    fn the_pointer_resets_after_each_access() {
        let mut scc = Scc::default();
        scc.write(1, 15);
        scc.write(1, 0x11);
        scc.write(1, 3); // a fresh select, not a write to WR15
        assert_eq!(scc.ch[0].wr[15], 0x11);
        assert_eq!(scc.ch[0].pointer, 3);
    }

    #[test]
    fn data_ports_and_the_other_read_registers_answer_quietly() {
        let mut scc = Scc::default();
        scc.write(2, 0x55);
        scc.write(3, 0x55);
        assert_eq!((scc.read(2), scc.read(3)), (0, 0));
        // Registers 2, 3 and 10 read back what the model keeps (or nothing), 12, 13 and 15 echo writes.
        for (r, want) in [
            (2u8, 0x33u8),
            (3, 0),
            (10, 0),
            (12, 0x44),
            (13, 0x55),
            (15, 0x66),
            (7, 0),
        ] {
            scc.write(1, r & 7 | if r >= 8 { 0x08 } else { 0 });
            if matches!(r, 2 | 12 | 13 | 15) {
                scc.write(1, want);
                scc.write(1, r & 7 | if r >= 8 { 0x08 } else { 0 });
            }
            assert_eq!(scc.read(1), want, "register {r}");
        }
    }
}
