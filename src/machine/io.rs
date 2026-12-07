//! `$C000-$C0FF`: the soft-switch and I/O page of the Apple II view.
//!
//! Registers whose behaviour is not modelled yet are counted in `Hw::unknown_io`, so a ROM
//! bring-up can see exactly what it still needs.

use super::clock;
use super::memory::Hw;

impl Hw {
    pub(crate) fn io_read(&mut self, addr: u16) -> u8 {
        let reg = addr & 0xFF;
        let sw = &mut self.sw;
        let flag = |b: bool| (b as u8) << 7;
        // Status reads return the switch in bit 7 and floating-bus data below it.
        let low = self.adb.read_key() & 0x7F;
        match reg {
            0x00..=0x0F => self.adb.read_key(),
            0x10 => self.adb.clear_strobe(),
            0x11 => flag(sw.lc_bank2) | low,
            0x12 => flag(sw.lc_read_ram) | low,
            0x13 => flag(sw.ramrd) | low,
            0x14 => flag(sw.ramwrt) | low,
            0x15 => flag(sw.intcxrom) | low,
            0x16 => flag(sw.altzp) | low,
            0x17 => flag(sw.slotc3rom) | low,
            0x18 => flag(sw.store80) | low,
            // On the IIgs bit 7 is HIGH during vertical blanking, the reverse of the IIe (Apple IIgs
            // Technical Note #40). The Hardware Reference table says "1 = not VBL"; that is the IIe.
            0x19 => flag(self.in_vblank()) | low,
            0x1A => flag(sw.text) | low,
            0x1B => flag(sw.mixed) | low,
            0x1C => flag(sw.page2) | low,
            0x1D => flag(sw.hires) | low,
            0x1E => flag(sw.altchar) | low,
            0x1F => flag(sw.col80) | low,
            0x21 => self.monocolor,
            0x22 => self.tbcolor,
            0x24 => self.adb.read_mouse(),
            0x25 => self.adb.modifiers,
            0x26 => {
                self.adb.set_time(self.time);
                self.adb.read_data()
            }
            0x27 => {
                self.adb.set_time(self.time);
                self.adb.read_status()
            }
            0x29 => self.newvideo,
            0x2B => self.langsel,
            0x2D => self.slot_reg,
            0x2E => self.vertical_counter(),
            0x2F => self.horizontal_counter(),
            // $C032 is write-only (see the write arm), but the manual says to change it with read-modify-write,
            // so software does read it: the bits come from the floating bus, as on the real machine.
            0x32 => self.bus_latch,
            0x33 => self.clock_data,
            0x34 => self.border & 0x3F, // transfers complete at once: busy (bit 7) reads 0
            0x35 => self.shadow.0,
            0x36 => self.speed,
            0x50..=0x5F => {
                self.video_switch(reg);
                self.bus_latch
            }
            0x30 => {
                self.sound.toggle_speaker(self.time);
                self.bus_latch
            }
            0x31 => self.iwm.disk_reg,
            0x38..=0x3B => {
                self.scc.advance(self.time);
                self.scc.read(reg as u8 - 0x38)
            }
            0x3C..=0x3F => self.sound.read(reg as u8 - 0x3C, self.time),
            0x23 => self.irq.vgc_register(),
            0x41 => self.irq.inten,
            0x46 => self.int_flags(),
            0x47 => {
                self.irq.clear_timer_flags();
                0
            }
            // Buttons: bit 7 set when pressed ($C061 open apple, $C062 option, $C063 shift/mouse).
            // The game port's buttons 0 and 1 share the Open Apple and Option key inputs.
            0x61..=0x63 => {
                let n = reg as usize - 0x61;
                ((self.adb.buttons[n] || self.gameport.buttons[n]) as u8) << 7
            }
            0x60 => (self.gameport.buttons[3] as u8) << 7,
            // Paddle and joystick timers: bit 7 is set while the timer runs.
            0x64..=0x67 => (self.gameport.axis_busy(reg as usize - 0x64, self.time) as u8) << 7,
            0x70 => {
                self.gameport.trigger(self.time);
                self.bus_latch
            }
            0x68 => self.sw.state_register(),
            // $C069 is nothing: a 16-bit access to the State register at $C068 (the California Demo does
            // this) reads and writes the next address as its high byte. A read gets the floating bus and
            // a write is lost. *(verify what the bus holds)*
            0x69 => self.bus_latch,
            // $C071-$C07F read the last ROM bank: the firmware's BRK/IRQ/NMI vector stubs live here.
            0x71..=0x7F => self.rom[self.rom.len() - 0x10000 + 0xC000 + reg as usize],
            0x80..=0x8F => {
                self.sw.language_card(addr, true);
                self.bus_latch
            }
            0xE0..=0xEF => self.iwm.access(reg as u8 & 0xF, self.time),
            _ => self.unknown(addr, false),
        }
    }

    pub(crate) fn io_write(&mut self, addr: u16, value: u8) {
        let reg = addr & 0xFF;
        let on = reg & 1 != 0;
        let sw = &mut self.sw;
        match reg {
            0x00 | 0x01 => sw.store80 = on,
            0x02 | 0x03 => sw.ramrd = on,
            0x04 | 0x05 => sw.ramwrt = on,
            0x06 | 0x07 => sw.intcxrom = on,
            0x08 | 0x09 => sw.altzp = on,
            0x0A | 0x0B => sw.slotc3rom = on,
            0x0C | 0x0D => sw.col80 = on,
            0x0E | 0x0F => sw.altchar = on,
            0x10 => {
                self.adb.clear_strobe();
            }
            0x26 => {
                self.adb.set_time(self.time);
                self.adb.write_data(value)
            }
            0x27 => self.adb.write_status(value),
            0x21 => self.monocolor = value,
            0x22 => self.tbcolor = value,
            0x2B => self.langsel = value,
            0x29 => self.newvideo = value,
            0x2D => self.slot_reg = value,
            0x33 => self.clock_data = value,
            0x34 => {
                self.border = value & 0x7F;
                self.log_border(value & 0xF);
                // Bit 5 stays set while the chip is selected: the ROM sends every byte of a
                // transaction with $A0 (or $E0 to read) and ends it by writing $00. *(verify)*
                let selected = value & 0x20 != 0;
                if value & 0x80 != 0 {
                    self.rtc.advance(self.time);
                    let read = value & 0x40 != 0;
                    self.rtc.transfer(&mut self.clock_data, read, !selected);
                } else if !selected {
                    self.rtc.end_transaction();
                }
            }
            0x35 => self.shadow.0 = value,
            0x36 => self.speed = value,
            0x50..=0x5F => self.video_switch(reg),
            0x30 => self.sound.toggle_speaker(self.time),
            0x31 => self.iwm.disk_reg = value,
            0x38..=0x3B => {
                self.scc.advance(self.time);
                self.scc.write(reg as u8 - 0x38, value)
            }
            0x3C..=0x3F => self.sound.write(reg as u8 - 0x3C, value, self.time),
            0x23 => {
                self.irq.vgc_enable =
                    value & (super::interrupts::VGC_SEC_EN | super::interrupts::VGC_SCAN_EN)
            }
            0x32 => self.irq.clear_vgc(value),
            0x41 => self.irq.inten = value & 0x1F,
            0x47 => self.irq.clear_timer_flags(),
            0x68 => self.sw.set_state_register(value),
            0x69 => {}
            0x70 => self.gameport.trigger(self.time),
            0x80..=0x8F => self.sw.language_card(addr, false),
            0xE0..=0xEF => self.iwm.write(reg as u8 & 0xF, value, self.time),
            _ => {
                self.unknown(addr, true);
            }
        }
    }

    /// `$C050-$C05F`: video switches, set by touching either address (read or write).
    fn video_switch(&mut self, reg: u16) {
        let on = reg & 1 != 0;
        let sw = &mut self.sw;
        match reg & 0xE {
            0x0 => sw.text = on,
            0x2 => sw.mixed = on,
            0x4 => sw.page2 = on,
            0x6 => sw.hires = on,
            n => sw.an[((n - 8) / 2) as usize] = on,
        }
    }

    /// `$C046` INTFLAG: bit 7 is the mouse button (set = down), bit 3 VBL interrupt pending,
    /// bit 4 quarter-second timer pending. *(verify bit assignments; the ROM only tests bit 7 so far)*
    fn int_flags(&self) -> u8 {
        self.irq.flags
    }

    fn unknown(&mut self, addr: u16, write: bool) -> u8 {
        let entry = self.unknown_io.entry(addr).or_default();
        if write {
            entry.1 += 1;
        } else {
            entry.0 += 1;
        }
        0
    }

    /// The frame line the beam is on, as the vertical counter's 9-bit value (`$FA`-`$1FF`).
    ///
    /// Frame line 0 is count `$FA`; the visible display starts at `$100` (frame line 6).
    fn vertical_count(&self) -> u16 {
        let (line, _) = clock::beam(self.time);
        super::interrupts::vertical_count(line)
    }

    /// Vertical blanking: from the first line after the 200 display lines to the top of the frame.
    pub fn in_vblank(&self) -> bool {
        super::interrupts::in_vblank(self.time)
    }

    /// `$C02E` VERTCNT: vertical count bits 8:1. *(verify)*
    fn vertical_counter(&self) -> u8 {
        (self.vertical_count() >> 1) as u8
    }

    /// `$C02F` HORIZCNT: bit 7 is vertical count bit 0, bits 6:0 the horizontal count: 0 for the
    /// long first cycle of a line, then `$40` + cycle-1. *(verify)*
    fn horizontal_counter(&self) -> u8 {
        let (_, x) = clock::beam(self.time);
        let cycle = clock::slow_cycle_index(x);
        let h = if cycle == 0 { 0 } else { 0x3F + cycle as u8 };
        ((self.vertical_count() as u8 & 1) << 7) | h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw() -> Hw {
        let rom: Vec<u8> = (0..0x40000u32).map(|i| (i as u8) ^ 0x5A).collect();
        Hw::new(rom, 1024).unwrap()
    }

    #[test]
    fn memory_and_video_switches_are_set_by_write_and_read_back_in_bit_7() {
        let mut h = hw();
        // (clear address, status address): writing the even address clears, the odd one sets.
        for (reg, status) in [
            (0x00u16, 0x18u16),
            (0x02, 0x13),
            (0x04, 0x14),
            (0x06, 0x15),
            (0x08, 0x16),
            (0x0A, 0x17),
            (0x0C, 0x1F),
            (0x0E, 0x1E),
        ] {
            h.io_write(0xC000 + reg + 1, 0);
            assert_eq!(h.io_read(0xC000 + status) & 0x80, 0x80, "set {reg:02X}");
            h.io_write(0xC000 + reg, 0);
            assert_eq!(h.io_read(0xC000 + status) & 0x80, 0, "clear {reg:02X}");
        }
        // The display switches change on a read or a write of either address.
        for (clear, status) in [(0x50u16, 0x1Au16), (0x52, 0x1B), (0x54, 0x1C), (0x56, 0x1D)] {
            h.io_read(0xC000 + clear + 1);
            assert_eq!(h.io_read(0xC000 + status) & 0x80, 0x80);
            h.io_write(0xC000 + clear, 0);
            assert_eq!(h.io_read(0xC000 + status) & 0x80, 0);
        }
        h.io_read(0xC058);
        h.io_read(0xC05F);
        assert!(h.sw.an[3], "AN3 set by $C05F");
        h.io_read(0xC05E);
        assert!(!h.sw.an[3]);
        // Language card and the bank 2 / read-RAM status bits.
        h.io_read(0xC083);
        h.io_read(0xC083);
        assert_eq!(h.io_read(0xC012) & 0x80, 0x80, "language card RAM read");
        assert_eq!(h.io_read(0xC011) & 0x80, 0x80, "bank 2");
        h.io_write(0xC081, 0);
    }

    #[test]
    fn plain_registers_read_back_what_was_written() {
        let mut h = hw();
        for (reg, value) in [
            (0x21u16, 0x55u8),
            (0x22, 0xF4),
            (0x29, 0xC1),
            (0x2B, 0x12),
            (0x2D, 0x40),
            (0x33, 0x9C),
            (0x35, 0x1E),
            (0x36, 0x84),
            (0x31, 0x40),
        ] {
            h.io_write(0xC000 + reg, value);
            assert_eq!(h.io_read(0xC000 + reg), value, "register {reg:02X}");
        }
        // The border register keeps seven bits and reads back six.
        h.io_write(0xC034, 0x0B);
        assert_eq!(h.io_read(0xC034), 0x0B);
        // The state register packs the memory switches.
        h.io_write(0xC068, 0x80);
        assert!(h.sw.altzp);
        assert_eq!(h.io_read(0xC068) & 0x80, 0x80);
        // Interrupt enables keep five bits; the VGC enables keep two.
        h.io_write(0xC041, 0xFF);
        assert_eq!(h.io_read(0xC041), 0x1F);
        h.io_write(0xC023, 0xFF);
        assert_eq!(h.irq.vgc_enable, 0x06);
    }

    #[test]
    fn the_clock_chip_is_reached_through_the_border_register() {
        let mut h = hw();
        // Start a write of RAM location 5 (command bytes are clocked through $C033), then read it.
        h.io_write(0xC033, 0x00);
        h.io_write(0xC034, 0x80 | 0x20); // start a transfer, chip selected, write
        let _ = h.io_read(0xC034);
        assert_eq!(h.io_read(0xC034) & 0x80, 0, "transfers complete at once");
    }

    #[test]
    fn counters_and_vertical_blanking_follow_the_beam() {
        let mut h = hw();
        h.time = clock::TICKS_PER_LINE * 10;
        let v10 = h.io_read(0xC02E);
        h.time = clock::TICKS_PER_LINE * 100;
        assert_ne!(h.io_read(0xC02E), v10);
        // The horizontal counter is 0 on the long first cycle and counts from $40 after.
        h.time = clock::TICKS_PER_LINE * 100;
        assert_eq!(h.io_read(0xC02F) & 0x7F, 0);
        h.time += clock::TICKS_PER_LINE / 2;
        assert!(h.io_read(0xC02F) & 0x7F >= 0x40);
        // $C019 is high during vertical blanking (the IIgs is the reverse of the IIe: TN #40).
        h.time = clock::TICKS_PER_LINE * 230;
        assert!(h.in_vblank());
        assert_eq!(h.io_read(0xC019) & 0x80, 0x80);
        h.time = clock::TICKS_PER_LINE * 50;
        assert_eq!(h.io_read(0xC019) & 0x80, 0);
    }

    #[test]
    fn keyboard_strobe_speaker_and_unknown_registers() {
        let mut h = hw();
        h.adb.key_down(b'A');
        assert_eq!(h.io_read(0xC000), 0xC1, "key with the strobe set");
        assert_eq!(h.io_read(0xC010) & 0x80, 0x80, "any key down");
        h.io_write(0xC010, 0);
        assert_eq!(h.io_read(0xC000) & 0x80, 0, "strobe cleared");
        h.io_read(0xC030);
        h.io_write(0xC030, 0);
        // An unmodelled address is counted, in each direction.
        assert_eq!(h.io_read(0xC0F5), 0);
        h.io_write(0xC0F5, 1);
        h.io_write(0xC0F5, 1);
        assert_eq!(h.unknown_io[&0xC0F5], (1, 2));
    }

    #[test]
    fn peripherals_are_reachable_through_their_registers() {
        let mut h = hw();
        // ADB data and status, mouse and modifier registers.
        h.io_write(0xC027, 0);
        let _ = h.io_read(0xC027);
        h.io_write(0xC026, 0);
        let _ = h.io_read(0xC026);
        let _ = h.io_read(0xC024);
        h.adb.modifiers = 0x41;
        assert_eq!(h.io_read(0xC025), 0x41);
        // The serial chip and the sound chip.
        let _ = h.io_read(0xC038);
        h.io_write(0xC038, 0);
        h.io_write(0xC03E, 0x00);
        h.io_write(0xC03F, 0x12);
        h.io_write(0xC03C, 0x00);
        let _ = h.io_read(0xC03D);
        // Interrupt flags and the VGC register.
        assert_eq!(h.io_read(0xC046), h.irq.flags);
        let _ = h.io_read(0xC023);
        h.irq.flags = 0xFF;
        assert_eq!(h.io_read(0xC047), 0);
        h.io_write(0xC047, 0);
        // A 16-bit access to the State register also touches $C069, which is nothing.
        h.bus_latch = 0x5A;
        assert_eq!(h.io_read(0xC069), 0x5A, "the floating bus");
        let state = h.io_read(0xC068);
        h.io_write(0xC069, 0xFF);
        assert_eq!(h.io_read(0xC068), state, "a write there changes nothing");
        assert!(!h.unknown_io.contains_key(&0xC069));
        h.bus_latch = 0xC0;
        assert_eq!(
            h.io_read(0xC032),
            0xC0,
            "the floating bus, for a read-modify-write"
        );
        assert!(!h.unknown_io.contains_key(&0xC032));
        h.io_write(0xC032, 0x00);
        // The ROM's vector stubs at $C071-$C07F.
        let want = h.rom[h.rom.len() - 0x10000 + 0xC075];
        assert_eq!(h.io_read(0xC075), want);
        // The IWM: touching its motor line shows in the status register.
        h.io_read(0xC0E9);
        h.io_read(0xC0ED);
        assert_ne!(h.io_read(0xC0EE) & 0x20, 0);
        h.io_write(0xC0EF, 0x1F);
    }

    #[test]
    fn game_port_registers() {
        let mut h = hw();
        h.gameport.connected = true;
        h.gameport.axes[0] = 255;
        h.gameport.buttons = [true, false, true, true];
        assert_eq!(h.io_read(0xC061) & 0x80, 0x80);
        assert_eq!(h.io_read(0xC062) & 0x80, 0);
        assert_eq!(h.io_read(0xC063) & 0x80, 0x80);
        assert_eq!(h.io_read(0xC060) & 0x80, 0x80);
        h.adb.buttons[1] = true;
        assert_eq!(h.io_read(0xC062) & 0x80, 0x80, "the Option key is button 1");
        h.io_write(0xC070, 0);
        assert_eq!(h.io_read(0xC064) & 0x80, 0x80);
        h.io_read(0xC070);
        h.time += 50_000;
        assert_eq!(h.io_read(0xC064) & 0x80, 0, "timed out");
    }

    /// One transfer as the ROM does it: data to `$C033`, then `$A0` (or `$E0` to read) to `$C034`.
    fn clock_byte(h: &mut Hw, data: u8, read: bool) -> u8 {
        h.io_write(0xC033, data);
        h.io_write(0xC034, if read { 0xE0 } else { 0xA0 });
        h.io_read(0xC033)
    }

    #[test]
    fn a_bram_byte_written_with_the_roms_sequence_reads_back() {
        let mut h = hw();
        // Write BRAM address $15: command $38 | high bits, address byte, data; then deselect.
        clock_byte(&mut h, 0x38, false);
        clock_byte(&mut h, 0x15 << 2, false);
        clock_byte(&mut h, 0x6B, false);
        h.io_write(0xC034, 0x00);
        // Read it back.
        clock_byte(&mut h, 0x38 | 0x80, false);
        clock_byte(&mut h, 0x15 << 2, false);
        assert_eq!(clock_byte(&mut h, 0, true), 0x6B);
        h.io_write(0xC034, 0x00);
        assert_eq!(h.rtc.bram[0x15], 0x6B);
    }

    #[test]
    fn every_modelled_register_is_routed_to_its_device() {
        let mut h = hw();
        let reads = (0x00..=0x1Fu16)
            .chain([
                0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x29, 0x2B, 0x2D, 0x2E, 0x2F,
            ])
            .chain([
                0x30, 0x31, 0x33, 0x34, 0x35, 0x36, 0x41, 0x46, 0x47, 0x60, 0x68, 0x70,
            ])
            .chain(0x38..=0x3F)
            .chain(0x50..=0x5F)
            .chain(0x61..=0x67)
            .chain(0x71..=0x7F)
            .chain(0x80..=0x8F)
            .chain(0xE0..=0xEF);
        for reg in reads {
            h.io_read(0xC000 + reg);
        }
        let writes = (0x00..=0x10u16)
            .chain([
                0x21, 0x22, 0x23, 0x26, 0x27, 0x29, 0x2B, 0x2D, 0x30, 0x31, 0x32, 0x33,
            ])
            .chain([0x34, 0x35, 0x36, 0x41, 0x47, 0x68, 0x70])
            .chain(0x38..=0x3F)
            .chain(0x50..=0x5F)
            .chain(0x80..=0x8F)
            .chain(0xE0..=0xEF);
        for reg in writes {
            h.io_write(0xC000 + reg, 0);
        }
        assert!(h.unknown_io.is_empty(), "{:?}", h.unknown_io);
    }

    #[test]
    fn status_registers_show_their_switch_in_bit_7_over_the_keyboard_data() {
        type Set = fn(&mut Hw, bool);
        let switches: [(u16, Set); 14] = [
            (0x11, |h, v| h.sw.lc_bank2 = v),
            (0x12, |h, v| h.sw.lc_read_ram = v),
            (0x13, |h, v| h.sw.ramrd = v),
            (0x14, |h, v| h.sw.ramwrt = v),
            (0x15, |h, v| h.sw.intcxrom = v),
            (0x16, |h, v| h.sw.altzp = v),
            (0x17, |h, v| h.sw.slotc3rom = v),
            (0x18, |h, v| h.sw.store80 = v),
            (0x1A, |h, v| h.sw.text = v),
            (0x1B, |h, v| h.sw.mixed = v),
            (0x1C, |h, v| h.sw.page2 = v),
            (0x1D, |h, v| h.sw.hires = v),
            (0x1E, |h, v| h.sw.altchar = v),
            (0x1F, |h, v| h.sw.col80 = v),
        ];
        let mut h = hw();
        h.adb.key_down(b'A'); // the key's strobe (bit 7) must not leak into the status bit
        for (reg, set) in switches {
            for on in [false, true] {
                set(&mut h, on);
                let want = 0x41 | if on { 0x80 } else { 0 };
                assert_eq!(h.io_read(0xC000 + reg), want, "reg {reg:02X} on={on}");
                set(&mut h, false);
            }
        }
        h.time = clock::TICKS_PER_LINE * 50;
        assert_eq!(h.io_read(0xC019), 0x41);
        h.time = clock::TICKS_PER_LINE * 230;
        assert_eq!(h.io_read(0xC019), 0xC1);
    }

    #[test]
    fn the_serial_and_sound_chips_see_the_register_they_were_touched_at() {
        let mut h = hw();
        // SCC: WR12 of channel A ($C039) and of channel B ($C038) are separate.
        for (reg, value) in [(0xC039u16, 0x5Au8), (0xC038, 0x33)] {
            h.io_write(reg, 12);
            h.io_write(reg, value);
        }
        for (reg, value) in [(0xC039u16, 0x5Au8), (0xC038, 0x33)] {
            h.io_write(reg, 12);
            assert_eq!(h.io_read(reg), value, "{reg:04X}");
        }
        // Sound: the address pointer's two bytes, the control register, and RAM through the data port.
        h.io_write(0xC03E, 0x12);
        h.io_write(0xC03F, 0x34);
        assert_eq!(h.io_read(0xC03E), 0x12);
        assert_eq!(h.io_read(0xC03F), 0x34);
        h.io_write(0xC03C, 0x40 | 0x20);
        assert_eq!(h.io_read(0xC03C), 0x60);
        h.io_write(0xC03D, 0xAB);
        h.io_write(0xC03D, 0xCD);
        h.io_write(0xC03E, 0x12);
        h.io_write(0xC03F, 0x34);
        let _ = h.io_read(0xC03D); // loads the latch
        assert_eq!(h.io_read(0xC03D), 0xAB);
        assert_eq!(h.io_read(0xC03D), 0xCD);
    }

    #[test]
    fn game_port_timers_are_read_per_axis() {
        let mut h = hw();
        h.gameport.connected = true;
        h.gameport.axes = [0, 255, 0, 255];
        h.io_read(0xC070);
        h.time += 1_000_000 / 1000 * 14; // about 1 ms
        for (reg, busy) in [
            (0xC064u16, false),
            (0xC065, true),
            (0xC066, false),
            (0xC067, true),
        ] {
            assert_eq!(h.io_read(reg) >> 7 == 1, busy, "{reg:04X}");
        }
        // The buttons are three separate registers.
        h.gameport.buttons = [true, false, false, false];
        assert_eq!(
            [0xC061, 0xC062, 0xC063].map(|r| h.io_read(r) >> 7),
            [1, 0, 0]
        );
        h.gameport.buttons = [false, false, true, false];
        assert_eq!(
            [0xC061, 0xC062, 0xC063].map(|r| h.io_read(r) >> 7),
            [0, 0, 1]
        );
    }

    #[test]
    fn the_iwm_and_the_vector_stubs_are_reached_by_their_own_address() {
        let mut h = hw();
        for reg in 0x71..=0x7Fu16 {
            let want = h.rom[h.rom.len() - 0x10000 + 0xC000 + usize::from(reg)];
            assert_eq!(h.io_read(0xC000 + reg), want, "{reg:02X}");
        }
        // Motor on then off through two addresses 16 apart in the page, with a high-nibble difference.
        h.io_read(0xC0E9);
        h.io_read(0xC0ED);
        assert_ne!(h.io_read(0xC0EE) & 0x20, 0, "motor on");
        h.io_read(0xC0E8);
        h.io_read(0xC0ED);
        assert_eq!(h.io_read(0xC0EE) & 0x20, 0, "motor off");
        h.io_write(0xC0E9, 0);
        h.io_read(0xC0ED);
        assert_ne!(
            h.io_read(0xC0EE) & 0x20,
            0,
            "a write reaches the same switch"
        );
    }

    #[test]
    fn the_interrupt_flag_and_beam_counters_report_the_beam_exactly() {
        let mut h = hw();
        h.irq.flags = 0x5A;
        assert_eq!(h.io_read(0xC046), 0x5A);
        // Vertical count bits 8:1 and bit 0 (in bit 7 of the horizontal counter).
        for line in [10u64, 11, 100, 101, 200] {
            h.time = clock::TICKS_PER_LINE * line;
            let count = super::super::interrupts::vertical_count(line);
            assert_eq!(u16::from(h.io_read(0xC02E)), count >> 1, "line {line}");
            assert_eq!(h.io_read(0xC02F) >> 7, (count & 1) as u8, "line {line}");
        }
        // Cycle 1 of a line reads $40, and the count rises by one a cycle.
        h.time = clock::TICKS_PER_LINE * 100 + clock::TICKS_PER_LINE / 2;
        let (_, x) = clock::beam(h.time);
        let cycle = clock::slow_cycle_index(x);
        assert_eq!(h.io_read(0xC02F) & 0x7F, 0x3F + cycle as u8);
    }

    #[test]
    fn writing_zero_to_the_border_register_ends_a_clock_transaction_without_clocking_a_byte() {
        let mut h = hw();
        // A BRAM write command and its address byte, then a deselect with $99 left in the data register.
        clock_byte(&mut h, 0x38, false);
        clock_byte(&mut h, 0x15 << 2, false);
        h.io_write(0xC033, 0x99);
        h.io_write(0xC034, 0x00);
        // A new command is taken as a command, not as the data of the old one.
        clock_byte(&mut h, 0x38, false);
        clock_byte(&mut h, 0x1A << 2, false);
        clock_byte(&mut h, 0x11, false);
        h.io_write(0xC034, 0x00);
        assert_eq!(h.rtc.bram[0x15], 0, "the aborted write stored nothing");
        assert_eq!(h.rtc.bram[0x1A], 0x11);
    }

    #[test]
    fn the_last_rom_bank_shows_through_at_c071_to_c07f() {
        // A ROM whose bytes do not repeat within 64K, so a wrong bank or offset reads a different byte.
        let rom: Vec<u8> = (0..0x40000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        let mut h = Hw::new(rom.clone(), 1024).unwrap();
        for reg in 0x71..=0x7Fu16 {
            let want = rom[0x3C000 + reg as usize];
            assert_eq!(h.io_read(0xC000 + reg), want, "$C0{reg:02X}");
        }
        let distinct: std::collections::BTreeSet<u8> =
            (0x71..=0x7Fusize).map(|r| rom[0x3C000 + r]).collect();
        assert!(distinct.len() > 8, "the test bytes are mostly different");
    }

    #[test]
    fn the_border_log_gets_the_low_four_bits_of_each_write() {
        let mut h = hw();
        h.io_write(0xC034, 0x4F);
        assert_eq!(h.border_log.last().unwrap().1, 0x0F);
        h.io_write(0xC034, 0x45);
        assert_eq!(h.border_log.last().unwrap().1, 0x05);
    }
}
