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
            0x19 => flag(!self.in_vblank()) | low,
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
            0x26 => self.adb.read_data(),
            0x27 => self.adb.read_status(),
            0x29 => self.newvideo,
            0x2B => self.langsel,
            0x2D => self.slot_reg,
            0x2E => self.vertical_counter(),
            0x2F => self.horizontal_counter(),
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
            0x38..=0x3B => self.scc.read(reg as u8 - 0x38),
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
            0x26 => self.adb.write_data(value),
            0x27 => self.adb.write_status(value),
            0x21 => self.monocolor = value,
            0x22 => self.tbcolor = value,
            0x2B => self.langsel = value,
            0x29 => self.newvideo = value,
            0x2D => self.slot_reg = value,
            0x33 => self.clock_data = value,
            0x34 => {
                self.border = value & 0x7F;
                if value & 0x80 != 0 {
                    let (read, last) = (value & 0x40 != 0, value & 0x20 != 0);
                    self.rtc.transfer(&mut self.clock_data, read, last);
                }
            }
            0x35 => self.shadow.0 = value,
            0x36 => self.speed = value,
            0x50..=0x5F => self.video_switch(reg),
            0x30 => self.sound.toggle_speaker(self.time),
            0x31 => self.iwm.disk_reg = value,
            0x38..=0x3B => self.scc.write(reg as u8 - 0x38, value),
            0x3C..=0x3F => self.sound.write(reg as u8 - 0x3C, value, self.time),
            0x23 => {
                self.irq.vgc_enable =
                    value & (super::interrupts::VGC_SEC_EN | super::interrupts::VGC_SCAN_EN)
            }
            0x32 => self.irq.clear_vgc(value),
            0x41 => self.irq.inten = value & 0x1F,
            0x47 => self.irq.clear_timer_flags(),
            0x68 => self.sw.set_state_register(value),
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
