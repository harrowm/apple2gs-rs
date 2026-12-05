//! The Zilog 8530 SCC: two serial channels at `$C038-$C03B` (B command, A command, B data, A data).
//!
//! The register file, the baud rate generator's zero-count interrupt, and local loopback (what the
//! ROM's serial self test uses). Bytes are only ever sent to the chip's own receiver, when WR14
//! bit 4 selects local loopback; there is no connection to a real serial port. *(That is an M7+ extra.)*
//!
//! The baud rate generator counts down from the time constant in WR12/WR13 once WR14 bit 0 enables
//! it. At zero it reloads, and (if WR15 bit 1 and WR1 bit 0 allow it) latches an external/status
//! interrupt that RR0 bit 1 and RR3 report until the "reset external/status interrupts" command
//! (WR0 `$10`). The chip's IRQ line is those pending bits gated by WR9 bit 3 (master interrupt enable).
//!
//! Access protocol: a write to a command port first selects a register (bits 2:0, bits 5:3 are
//! commands such as "point high"); the *next* access to that port reads or writes the selected
//! register, and the pointer then returns to 0.

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Channel {
    /// Write registers WR0-WR15.
    wr: [u8; 16],
    /// Register selected by the last command-port write.
    pointer: u8,
    /// Master clock tick at which the baud rate generator next reaches zero (0: not running).
    next_zero: u64,
    /// The zero-count status bit (RR0 bit 1), latched until reset by the status command.
    zero_count: bool,
    /// An external/status interrupt is pending (RR3).
    ext_ip: bool,
    /// A byte being sent: when it finishes (master clock tick) and its value.
    tx_pending: Option<(u64, u8)>,
    /// Received bytes waiting to be read from the data port (the chip holds three).
    rx: std::collections::VecDeque<u8>,
}

/// Master clock ticks per baud rate generator clock: it runs from PCLK, a quarter of the 14.3 MHz
/// master clock (3.58 MHz). *(verify)*
const TICKS_PER_BRG_CLOCK: u64 = 4;

/// Both channels.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Scc {
    ch: [Channel; 2],
    /// Machine time at the last `advance`.
    now: u64,
}

impl Channel {
    fn brg_period(&self) -> u64 {
        let constant = u64::from(self.wr[12]) | u64::from(self.wr[13]) << 8;
        (constant + 2) * TICKS_PER_BRG_CLOCK
    }

    /// Ticks to loop one character back: 10 bit times (start, 8 data, stop) of one baud rate
    /// generator cycle (two PCLKs) each. The clock-mode divide (x16 in the ROM's test) is
    /// deliberately ignored: the ROM's internal test waits only about 3 ms for the byte, which a
    /// x16 bit clock at its baud rate cannot meet, so the real chip's timing here is not what the
    /// datasheet arithmetic gives. *(verify)*
    fn char_ticks(&self) -> u64 {
        10 * 2 * self.brg_period()
    }

    fn advance(&mut self, now: u64) {
        if let Some((done, byte)) = self.tx_pending {
            if now >= done {
                self.tx_pending = None;
                // Local loopback feeds the transmitter's output to the receiver.
                if self.wr[14] & 0x10 != 0 && self.wr[3] & 1 != 0 && self.rx.len() < 3 {
                    let bits = [0x1F, 0x7F, 0x3F, 0xFF][usize::from(self.wr[3] >> 6)];
                    self.rx.push_back(byte & bits);
                }
            }
        }
        if self.wr[14] & 1 == 0 {
            self.next_zero = 0;
            return;
        }
        let period = self.brg_period();
        if self.next_zero == 0 {
            self.next_zero = now + period;
        }
        if now >= self.next_zero {
            // Skip any whole periods that passed unobserved.
            self.next_zero += period * ((now - self.next_zero) / period + 1);
            self.zero_count = true;
            if self.wr[15] & 0x02 != 0 && self.wr[1] & 0x01 != 0 {
                self.ext_ip = true;
            }
        }
    }

    fn hardware_reset(&mut self) {
        *self = Channel::default();
    }
}

impl Scc {
    /// Bring the baud rate generators up to machine time `now` (master clock ticks).
    pub fn advance(&mut self, now: u64) {
        self.now = now;
        for c in &mut self.ch {
            c.advance(now);
        }
    }

    /// Is the chip asking for an interrupt? Needs WR9 bit 3 and a pending source.
    pub fn irq(&self) -> bool {
        self.ch[0].wr[9] & 0x08 != 0 && (self.ch[0].ext_ip || self.ch[1].ext_ip)
    }

    /// A touch of `$C038 + reg` (0 = B command, 1 = A command, 2 = B data, 3 = A data).
    pub fn read(&mut self, reg: u8) -> u8 {
        let channel = (reg & 1 == 1) as usize ^ 1; // reg 1 and 3 are channel A (index 0)
        if reg >= 2 {
            return self.ch[channel].rx.pop_front().unwrap_or(0);
        }
        // RR3 (channel A only): pending bits, A's external/status in bit 3, B's in bit 0.
        let rr3 = if channel == 0 {
            u8::from(self.ch[0].ext_ip) << 3 | u8::from(self.ch[1].ext_ip)
        } else {
            0
        };
        let c = &mut self.ch[channel];
        let r = std::mem::take(&mut c.pointer);
        match r {
            // RR0: character received (bit 0), zero count (bit 1), transmit buffer empty (bit 2), no carrier/CTS; RR1: all sent (bit 0)
            0 => 0x04 | u8::from(c.zero_count) << 1 | u8::from(!c.rx.is_empty()),
            1 => 0x01,
            2 => c.wr[2],
            3 => rr3,
            10 => 0,
            12 | 13 | 15 => c.wr[r as usize],
            _ => 0,
        }
    }

    pub fn write(&mut self, reg: u8, value: u8) {
        let channel = (reg & 1 == 1) as usize ^ 1;
        if reg >= 2 {
            let c = &mut self.ch[channel];
            if c.wr[5] & 0x08 != 0 {
                c.tx_pending = Some((self.now + c.char_ticks(), value));
            }
            return;
        }
        if self.ch[channel].pointer == 0 {
            // WR0: register select (and "point high" command in bits 5:3).
            let command = value >> 3 & 7;
            let c = &mut self.ch[channel];
            c.pointer = (value & 7) | if command == 1 { 8 } else { 0 };
            c.wr[0] = value;
            if command == 2 {
                // Reset external/status interrupts: the latched status and its interrupt clear.
                c.zero_count = false;
                c.ext_ip = false;
            }
        } else {
            let r = std::mem::take(&mut self.ch[channel].pointer) as usize;
            if r == 9 {
                // WR9 is shared by both channels; its top bits reset them.
                match value >> 6 {
                    3 => {
                        self.ch[0].hardware_reset();
                        self.ch[1].hardware_reset();
                    }
                    2 => self.ch[0].hardware_reset(),
                    1 => self.ch[1].hardware_reset(),
                    _ => {}
                }
                self.ch[0].wr[9] = value;
                self.ch[1].wr[9] = value;
            } else {
                self.ch[channel].wr[r] = value;
            }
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

    /// Configure channel A the way the ROM's internal test does: loopback, BRG running, 8 bits.
    fn loopback_ready(scc: &mut Scc) {
        for (r, v) in [
            (4, 0x4C),
            (11, 0xD0),
            (12, 0xBE),
            (13, 0),
            (14, 0x13),
            (3, 0xC1),
            (5, 0x6A),
        ] {
            scc.write(1, r);
            scc.write(1, v);
        }
    }

    #[test]
    fn a_byte_sent_in_local_loopback_is_received_after_a_character_time() {
        let mut scc = Scc::default();
        scc.advance(1_000);
        loopback_ready(&mut scc);
        scc.write(3, 0xA5);
        scc.advance(1_000 + 10_000);
        assert_eq!(scc.read(1) & 1, 0, "not there yet");
        scc.advance(1_000 + 20_000);
        assert_eq!(scc.read(1) & 1, 1, "character available");
        assert_eq!(scc.read(3), 0xA5);
        assert_eq!(scc.read(1) & 1, 0, "and gone once read");
    }

    #[test]
    fn without_loopback_or_receiver_enable_nothing_comes_back() {
        let mut scc = Scc::default();
        loopback_ready(&mut scc);
        scc.write(1, 14);
        scc.write(1, 0x03); // loopback off
        scc.write(3, 0x11);
        scc.advance(1_000_000);
        assert_eq!(scc.read(1) & 1, 0);
    }

    #[test]
    fn the_baud_generator_raises_a_zero_count_interrupt_until_it_is_reset() {
        let mut scc = Scc::default();
        for (r, v) in [
            (9, 0x0A),
            (12, 0xFF),
            (13, 0xFF),
            (15, 0x02),
            (1, 0x01),
            (14, 0x03),
        ] {
            scc.write(1, r);
            scc.write(1, v);
        }
        scc.advance(0);
        assert!(!scc.irq(), "the counter has not reached zero yet");
        scc.advance(65_537 * 4 + 1);
        assert!(scc.irq());
        scc.write(1, 3);
        assert_eq!(
            scc.read(1) & 0x08,
            0x08,
            "RR3: channel A external/status pending"
        );
        scc.write(1, 0);
        assert_eq!(scc.read(1) & 0x02, 0x02, "RR0: zero count");
        scc.write(1, 0x10); // reset external/status interrupts
        assert!(!scc.irq());
    }

    #[test]
    fn the_interrupt_needs_the_master_enable_and_a_hardware_reset_clears_everything() {
        let mut scc = Scc::default();
        for (r, v) in [(12, 1), (13, 0), (15, 0x02), (1, 0x01), (14, 0x03)] {
            scc.write(1, r);
            scc.write(1, v);
        }
        scc.advance(0);
        scc.advance(100);
        assert!(!scc.irq(), "WR9 bit 3 is clear");
        scc.write(1, 9);
        scc.write(1, 0xC0);
        scc.advance(1000);
        assert!(!scc.irq());
        assert_eq!(scc.ch[0].wr[14], 0, "a hardware reset clears the registers");
    }

    #[test]
    fn the_baud_period_uses_both_bytes_of_the_time_constant() {
        let mut c = Channel::default();
        c.wr[12] = 0x34;
        c.wr[13] = 0x12;
        c.wr[14] = 1;
        // (time constant + 2) baud rate generator clocks of four master ticks each.
        let period = (0x1234 + 2) * TICKS_PER_BRG_CLOCK;
        assert_eq!(c.brg_period(), period);
        c.advance(0);
        assert_eq!(c.next_zero, period);
        c.advance(period - 1);
        assert!(!c.zero_count);
        c.advance(period);
        assert!(c.zero_count);
    }

    #[test]
    fn the_generator_runs_only_while_wr14_bit_0_is_set() {
        for (wr14, runs) in [
            (0x00, false),
            (0x01, true),
            (0x02, false),
            (0x03, true),
            (0x10, false),
        ] {
            let mut c = Channel::default();
            c.wr[12] = 1;
            c.wr[14] = wr14;
            c.advance(0);
            c.advance(1_000);
            assert_eq!(c.zero_count, runs, "WR14 = {wr14:02x}");
            assert_eq!(c.next_zero != 0, runs, "WR14 = {wr14:02x}");
        }
    }

    #[test]
    fn missed_periods_are_skipped_and_the_next_zero_lands_on_the_period_grid() {
        let mut c = Channel::default();
        c.wr[12] = 8; // period (8 + 2) * 4 = 40
        c.wr[14] = 1;
        c.advance(100); // starts counting: the first zero is a period away
        assert_eq!(c.next_zero, 140);
        c.advance(139);
        assert_eq!(c.next_zero, 140);
        assert!(!c.zero_count);
        c.advance(140); // exactly at zero: the next is one period later
        assert_eq!(c.next_zero, 180);
        assert!(c.zero_count);
        c.advance(300); // 3.5 periods later: zeros at 180, 220 and 260 were missed
        assert_eq!(c.next_zero, 340);
    }

    #[test]
    fn a_zero_count_interrupts_only_when_wr15_bit_1_and_wr1_bit_0_both_allow_it() {
        for (wr15, wr1, interrupts) in [
            (0x00, 0x00, false),
            (0x02, 0x00, false),
            (0x00, 0x01, false),
            (0x02, 0x01, true),
        ] {
            let mut c = Channel::default();
            c.wr[12] = 1;
            c.wr[14] = 1;
            c.wr[15] = wr15;
            c.wr[1] = wr1;
            c.advance(0);
            c.advance(1_000);
            assert!(c.zero_count, "the status bit is set whatever the enables");
            assert_eq!(c.ext_ip, interrupts, "WR15 {wr15:02x} WR1 {wr1:02x}");
        }
    }

    /// Channel A in local loopback, with the receiver and transmitter enabled as the ROM does, but
    /// WR3 and WR5 set by the caller.
    fn loopback_with(wr3: u8, wr5: u8, wr14: u8) -> Scc {
        let mut scc = Scc::default();
        for (r, v) in [(12, 0x01), (13, 0), (14, wr14), (3, wr3), (5, wr5)] {
            scc.write(1, r);
            scc.write(1, v);
        }
        scc
    }

    #[test]
    fn loopback_needs_the_receiver_and_the_transmitter_enabled_and_loopback_selected() {
        let received = |wr3: u8, wr5: u8, wr14: u8| {
            let mut scc = loopback_with(wr3, wr5, wr14);
            scc.write(3, 0x42);
            scc.advance(100_000);
            scc.read(1) & 1 == 1
        };
        assert!(received(0xC1, 0x08, 0x13), "everything on");
        assert!(!received(0xC0, 0x08, 0x13), "receiver disabled (WR3 bit 0)");
        assert!(
            !received(0xC1, 0x00, 0x13),
            "transmitter disabled (WR5 bit 3)"
        );
        assert!(
            !received(0xC1, 0x08, 0x03),
            "loopback not selected (WR14 bit 4)"
        );
        assert!(
            !received(0xC1, 0x04, 0x13),
            "other WR5 bits are not the transmit enable"
        );
    }

    #[test]
    fn the_receiver_holds_three_characters_and_drops_the_rest() {
        let mut scc = loopback_with(0xC1, 0x08, 0x13);
        for byte in [1u8, 2, 3, 4] {
            scc.write(3, byte);
            let at = scc.now + 100_000;
            scc.advance(at);
        }
        assert_eq!(scc.ch[0].rx.len(), 3);
        assert_eq!(
            [scc.read(3), scc.read(3), scc.read(3), scc.read(3)],
            [1, 2, 3, 0]
        );
    }

    #[test]
    fn received_characters_are_cut_to_the_word_length_in_wr3() {
        for (wr3, mask) in [(0x01, 0x1F), (0x41, 0x7F), (0x81, 0x3F), (0xC1, 0xFF)] {
            let mut scc = loopback_with(wr3, 0x08, 0x13);
            scc.write(3, 0xFF);
            scc.advance(100_000);
            assert_eq!(scc.read(3), mask, "WR3 = {wr3:02x}");
        }
    }

    #[test]
    fn a_reset_in_wr9_clears_the_channel_it_names() {
        let setup = || {
            let mut scc = Scc::default();
            for channel_reg in [1u8, 0] {
                scc.write(channel_reg, 12);
                scc.write(channel_reg, 0x77);
            }
            scc
        };
        let after = |value: u8| {
            let mut scc = setup();
            scc.write(1, 9);
            scc.write(1, value);
            (
                scc.ch[0].wr[12],
                scc.ch[1].wr[12],
                scc.ch[0].wr[9],
                scc.ch[1].wr[9],
            )
        };
        assert_eq!(after(0x00), (0x77, 0x77, 0x00, 0x00), "no reset");
        assert_eq!(after(0x40), (0x77, 0, 0x40, 0x40), "01: channel B only");
        assert_eq!(after(0x80), (0, 0x77, 0x80, 0x80), "10: channel A only");
        assert_eq!(after(0xC0), (0, 0, 0xC0, 0xC0), "11: both");
        assert_eq!(
            after(0x08),
            (0x77, 0x77, 0x08, 0x08),
            "WR9 is shared by both channels"
        );
    }
}
