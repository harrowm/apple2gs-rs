//! The Apple II soft switches that decide what the memory map looks like, plus the IIGS
//! registers that sit beside them (Shadow, Speed, State).
//!
//! The Mega II is an Apple IIe on a chip. Its switches choose between "main" and "auxiliary"
//! 64 KB banks (on the IIGS: banks `$00`/`$01` in fast RAM and `$E0`/`$E1` in slow RAM), the
//! language-card RAM or ROM at `$D000-$FFFF`, and which video mode is displayed.

/// Every soft switch. `true` means the switch is *on* (set).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Switches {
    /// RAMRD: reads of `$0200-$BFFF` come from auxiliary RAM.
    pub ramrd: bool,
    /// RAMWRT: writes to `$0200-$BFFF` go to auxiliary RAM.
    pub ramwrt: bool,
    /// ALTZP: zero page, stack and language card use auxiliary RAM.
    pub altzp: bool,
    /// 80STORE: PAGE2 (not RAMRD/RAMWRT) selects main/aux for the display pages.
    pub store80: bool,
    /// INTCXROM: `$C100-$CFFF` is the internal ROM, whatever the slot register says.
    pub intcxrom: bool,
    /// SLOTC3ROM: `$C300-$C3FF` is slot 3's card ROM instead of the internal 80-column firmware.
    pub slotc3rom: bool,
    /// INTC8ROM latch: `$C800-$CFFF` shows the internal ROM (set by touching `$C3xx`).
    pub intc8rom: bool,
    /// 80COL: 80-column text.
    pub col80: bool,
    /// ALTCHARSET: the alternate (MouseText) character set.
    pub altchar: bool,
    /// TEXT mode.
    pub text: bool,
    /// MIXED: four lines of text at the bottom of graphics.
    pub mixed: bool,
    /// PAGE2: second display page (or auxiliary memory under 80STORE).
    pub page2: bool,
    /// HIRES graphics.
    pub hires: bool,
    /// The four annunciators. AN3 off (with 80COL) selects double high-res.
    pub an: [bool; 4],
    /// Language card: RAM (not ROM) is read at `$D000-$FFFF`.
    pub lc_read_ram: bool,
    /// Language card: writes to `$D000-$FFFF` reach RAM.
    pub lc_write_ram: bool,
    /// Language card: `$D000-$DFFF` uses bank 2 (`true`) or bank 1.
    pub lc_bank2: bool,
    /// Language card: the previous access was an odd read (write-enable needs two).
    pub lc_prewrite: bool,
    /// ROMBANK: reserved on the IIGS; kept so the State register round-trips.
    pub rombank: bool,
}

impl Switches {
    /// What a reset leaves: the Apple II "power on" state (text mode, main memory, ROM visible).
    pub fn reset() -> Self {
        Switches {
            text: true,
            lc_bank2: true,
            // AN3 starts set, so double high-res is off until a program clears it. *(verify)*
            an: [false, false, false, true],
            ..Switches::default()
        }
    }

    /// Double high-res graphics are selected by AN3 being off while 80COL is on.
    pub fn dhires(&self) -> bool {
        !self.an[3] && self.col80
    }

    /// The State register (`$C068`): the memory-mapping switches in one byte.
    ///
    /// Bit 7 ALTZP, 6 PAGE2, 5 RAMRD, 4 RAMWRT, 3 RDROM (read ROM, not RAM, in the language
    /// card), 2 LCBNK2, 1 ROMBANK, 0 INTCXROM.
    pub fn state_register(&self) -> u8 {
        (self.altzp as u8) << 7
            | (self.page2 as u8) << 6
            | (self.ramrd as u8) << 5
            | (self.ramwrt as u8) << 4
            | (!self.lc_read_ram as u8) << 3
            | (self.lc_bank2 as u8) << 2
            | (self.rombank as u8) << 1
            | self.intcxrom as u8
    }

    /// Set the switches from a value written to the State register.
    pub fn set_state_register(&mut self, v: u8) {
        self.altzp = v & 0x80 != 0;
        self.page2 = v & 0x40 != 0;
        self.ramrd = v & 0x20 != 0;
        self.ramwrt = v & 0x10 != 0;
        self.lc_read_ram = v & 0x08 == 0;
        self.lc_bank2 = v & 0x04 != 0;
        self.rombank = v & 0x02 != 0;
        self.intcxrom = v & 0x01 != 0;
    }

    /// An access to `$C080-$C08F`: the language-card switches.
    ///
    /// Bit 3 of the address picks bank 1 over bank 2. Bits 1:0 give read-RAM (`00`, `11`) or
    /// read-ROM (`01`, `10`); odd addresses also enable writing, but only after being *read*
    /// twice in a row. Any even address clears write-enable.
    pub fn language_card(&mut self, addr: u16, is_read: bool) {
        let low = addr & 3;
        self.lc_bank2 = addr & 8 == 0;
        self.lc_read_ram = low == 0 || low == 3;
        if low & 1 == 1 {
            if is_read {
                if self.lc_prewrite {
                    self.lc_write_ram = true;
                }
                self.lc_prewrite = true;
            } else {
                self.lc_prewrite = false;
            }
        } else {
            self.lc_write_ram = false;
            self.lc_prewrite = false;
        }
    }
}

/// The Shadow register (`$C035`): which parts of fast RAM banks `$00`/`$01` are copied to the
/// slow RAM banks `$E0`/`$E1` on a write, and whether I/O and the language card exist.
///
/// Every bit is an *inhibit*: 1 turns shadowing off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Shadow(pub u8);

impl Shadow {
    pub fn text1_inhibited(self) -> bool {
        self.0 & 0x01 != 0
    }
    pub fn hires1_inhibited(self) -> bool {
        self.0 & 0x02 != 0
    }
    pub fn hires2_inhibited(self) -> bool {
        self.0 & 0x04 != 0
    }
    pub fn shr_inhibited(self) -> bool {
        self.0 & 0x08 != 0
    }
    /// Shadowing of the hi-res pages in the auxiliary bank (`$01`) is off.
    pub fn aux_hires_inhibited(self) -> bool {
        self.0 & 0x10 != 0
    }
    pub fn text2_inhibited(self) -> bool {
        self.0 & 0x20 != 0
    }
    /// I/O and language card are off in banks `$00`/`$01`: `$C000-$FFFF` is plain RAM.
    pub fn iolc_inhibited(self) -> bool {
        self.0 & 0x40 != 0
    }

    /// Is a write to `addr` in fast bank `bank` (0 or 1) copied to the matching slow bank?
    pub fn shadows(self, bank: usize, addr: u16) -> bool {
        match addr {
            0x0400..=0x07FF => !self.text1_inhibited(),
            0x0800..=0x0BFF => !self.text2_inhibited(),
            // In bank 1 the Super Hi-Res buffer covers the hi-res pages as well.
            0x2000..=0x9FFF if bank == 1 && !self.shr_inhibited() => true,
            0x2000..=0x3FFF => {
                !self.hires1_inhibited() && (bank == 0 || !self.aux_hires_inhibited())
            }
            0x4000..=0x5FFF => {
                !self.hires2_inhibited() && (bank == 0 || !self.aux_hires_inhibited())
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_register_round_trips() {
        for v in 0..=255u8 {
            let mut s = Switches::reset();
            s.set_state_register(v);
            assert_eq!(s.state_register(), v);
        }
    }

    #[test]
    fn language_card_needs_two_odd_reads_to_write_enable() {
        let mut s = Switches::reset();
        s.language_card(0xC081, true);
        assert!(!s.lc_write_ram && !s.lc_read_ram);
        s.language_card(0xC081, true);
        assert!(s.lc_write_ram && !s.lc_read_ram);
        s.language_card(0xC080, true); // even: read RAM, write protect
        assert!(!s.lc_write_ram && s.lc_read_ram);
        s.language_card(0xC083, true);
        s.language_card(0xC083, true);
        assert!(s.lc_write_ram && s.lc_read_ram && s.lc_bank2);
        s.language_card(0xC08B, true);
        s.language_card(0xC08B, true);
        assert!(!s.lc_bank2);
    }

    #[test]
    fn a_write_to_an_odd_address_cancels_the_pre_write() {
        let mut s = Switches::reset();
        s.language_card(0xC081, true);
        s.language_card(0xC081, false);
        s.language_card(0xC081, true);
        assert!(!s.lc_write_ram);
    }

    #[test]
    fn shadow_register_bits() {
        let all = Shadow(0);
        assert!(all.shadows(0, 0x0400) && all.shadows(0, 0x2000) && all.shadows(0, 0x5FFF));
        assert!(!all.shadows(0, 0x6000) && !all.shadows(0, 0x0200));
        assert!(all.shadows(1, 0x9FFF), "SHR buffer is shadowed from bank 1");
        assert!(!all.shadows(0, 0x9FFF));
        assert!(!Shadow(0x01).shadows(0, 0x0400));
        assert!(!Shadow(0x02).shadows(0, 0x2000) && Shadow(0x02).shadows(0, 0x4000));
        assert!(!Shadow(0x20).shadows(0, 0x0800));
        // With SHR shadowing off, bank 1 falls back to the hi-res bits.
        assert!(Shadow(0x08).shadows(1, 0x2000) && !Shadow(0x08).shadows(1, 0x6000));
        assert!(!Shadow(0x18).shadows(1, 0x2000) && Shadow(0x18).shadows(0, 0x2000));
    }

    #[test]
    fn a_reset_is_text_mode_with_language_card_bank_2() {
        let s = Switches::reset();
        assert!(s.text && s.lc_bank2);
        assert!(!s.hires && !s.page2 && !s.lc_read_ram);
    }

    #[test]
    fn each_shadow_bit_inhibits_exactly_its_own_area() {
        let names: [fn(Shadow) -> bool; 7] = [
            Shadow::text1_inhibited,
            Shadow::hires1_inhibited,
            Shadow::hires2_inhibited,
            Shadow::shr_inhibited,
            Shadow::aux_hires_inhibited,
            Shadow::text2_inhibited,
            Shadow::iolc_inhibited,
        ];
        for bit in 0..7 {
            for (n, f) in names.iter().enumerate() {
                assert_eq!(
                    f(Shadow(1 << bit)),
                    n == bit,
                    "bit {bit} against accessor {n}"
                );
                assert_eq!(f(Shadow(!(1 << bit))), n != bit);
            }
        }
    }

    /// Every combination of the inhibit bits, against what the Hardware Reference says each bit does.
    #[test]
    fn shadowing_follows_the_inhibit_bits_in_both_banks() {
        for bits in 0..=0x7Fu8 {
            let sh = Shadow(bits);
            let set = |b: u8| bits & b != 0;
            for bank in 0..2usize {
                let shr = bank == 1 && !set(0x08);
                let aux_ok = bank == 0 || !set(0x10);
                assert!(!sh.shadows(bank, 0x03FF));
                assert_eq!(sh.shadows(bank, 0x0400), !set(0x01), "{bits:02x}");
                assert_eq!(sh.shadows(bank, 0x07FF), !set(0x01));
                assert_eq!(sh.shadows(bank, 0x0800), !set(0x20), "{bits:02x}");
                assert_eq!(sh.shadows(bank, 0x0BFF), !set(0x20));
                assert!(!sh.shadows(bank, 0x0C00));
                assert_eq!(sh.shadows(bank, 0x2000), shr || (!set(0x02) && aux_ok));
                assert_eq!(sh.shadows(bank, 0x3FFF), shr || (!set(0x02) && aux_ok));
                assert_eq!(sh.shadows(bank, 0x4000), shr || (!set(0x04) && aux_ok));
                assert_eq!(sh.shadows(bank, 0x5FFF), shr || (!set(0x04) && aux_ok));
                assert_eq!(sh.shadows(bank, 0x6000), shr);
                assert_eq!(sh.shadows(bank, 0x9FFF), shr);
                assert!(!sh.shadows(bank, 0xA000));
            }
        }
    }
}
