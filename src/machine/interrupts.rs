//! Interrupt sources: the VGC's one-second and scan-line interrupts, and the Mega II's
//! vertical-blank and quarter-second interrupts. (ADB is in `adb.rs`, the DOC in `doc5503.rs`.)
//!
//! Events are generated lazily: `Hw::irq_line` is asked once per instruction and catches up
//! on every event whose time has passed. *(verify: INTEN/INTFLAG bit assignments are from memory)*

use super::clock::{self, LINES_PER_FRAME, MASTER_HZ, TICKS_PER_FRAME, TICKS_PER_LINE};

/// Frame line (0-261) on which vertical blanking starts: display line 192, whatever the mode, eight
/// lines before the bottom of a Super Hi-Res picture (Apple IIgs Technical Note #40). Frame line 0 is
/// vertical count `$FA`; the display starts at line 6.
pub const VBL_LINE: u64 = 6 + 192;
/// First frame line of the visible display.
pub const DISPLAY_START: u64 = 6;

/// `$C041` INTEN bits.
pub const INTEN_VBL: u8 = 0x08;
pub const INTEN_QSEC: u8 = 0x10;
/// `$C046` INTFLAG bits.
pub const FLAG_VBL: u8 = 0x08;
pub const FLAG_QSEC: u8 = 0x10;

/// `$C023` VGC interrupt register bits.
pub const VGC_ANY: u8 = 0x80;
pub const VGC_SEC_STATUS: u8 = 0x40;
pub const VGC_SCAN_STATUS: u8 = 0x20;
pub const VGC_SEC_EN: u8 = 0x04;
pub const VGC_SCAN_EN: u8 = 0x02;

/// Pending interrupt state and the times of the next events.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Interrupts {
    pub inten: u8,
    pub flags: u8,
    pub vgc_enable: u8,
    pub vgc_status: u8,
    next_vbl: u64,
    next_qsec: u64,
    next_second: u64,
    /// The next scan line to examine for a scan-line interrupt (absolute line count).
    next_line: u64,
}

impl Default for Interrupts {
    fn default() -> Self {
        Interrupts {
            inten: 0,
            flags: 0,
            vgc_enable: 0,
            vgc_status: 0,
            next_vbl: VBL_LINE * TICKS_PER_LINE,
            next_qsec: (MASTER_HZ / 4.0) as u64,
            next_second: MASTER_HZ as u64,
            next_line: 0,
        }
    }
}

impl Interrupts {
    /// Catch up to `now`. `scan_line_irq(line)` says whether visible line `line` (0-199) asks
    /// for an interrupt (its control byte has the interrupt bit and SHR is on).
    pub fn advance(&mut self, now: u64, mut scan_line_irq: impl FnMut(u64) -> bool) {
        while now >= self.next_vbl {
            self.flags |= FLAG_VBL;
            self.next_vbl += TICKS_PER_FRAME;
        }
        let quarter = (MASTER_HZ / 4.0) as u64;
        while now >= self.next_qsec {
            self.flags |= FLAG_QSEC;
            self.next_qsec += quarter;
        }
        while now >= self.next_second {
            self.vgc_status |= VGC_SEC_STATUS;
            self.next_second += MASTER_HZ as u64;
        }
        if self.vgc_enable & VGC_SCAN_EN == 0 {
            // Nothing to look for: skip to the current line.
            self.next_line = self.next_line.max(now / TICKS_PER_LINE);
        }
        while self.next_line * TICKS_PER_LINE <= now {
            let frame_line = self.next_line % LINES_PER_FRAME;
            if (DISPLAY_START..DISPLAY_START + 200).contains(&frame_line)
                && scan_line_irq(frame_line - DISPLAY_START)
            {
                self.vgc_status |= VGC_SCAN_STATUS;
            }
            self.next_line += 1;
        }
    }

    /// `$C023`: status bits plus the enable bits; bit 7 is set when an enabled interrupt is pending.
    pub fn vgc_register(&self) -> u8 {
        let pending = (self.vgc_status & VGC_SEC_STATUS != 0 && self.vgc_enable & VGC_SEC_EN != 0)
            || (self.vgc_status & VGC_SCAN_STATUS != 0 && self.vgc_enable & VGC_SCAN_EN != 0);
        (pending as u8) << 7 | self.vgc_status & 0x60 | self.vgc_enable
    }

    /// `$C032`: writing a 0 to a status bit clears it.
    pub fn clear_vgc(&mut self, value: u8) {
        if value & VGC_SEC_STATUS == 0 {
            self.vgc_status &= !VGC_SEC_STATUS;
        }
        if value & VGC_SCAN_STATUS == 0 {
            self.vgc_status &= !VGC_SCAN_STATUS;
        }
    }

    /// Is any enabled interrupt pending?
    pub fn irq(&self) -> bool {
        self.vgc_register() & VGC_ANY != 0
            || (self.flags & FLAG_VBL != 0 && self.inten & INTEN_VBL != 0)
            || (self.flags & FLAG_QSEC != 0 && self.inten & INTEN_QSEC != 0)
    }

    /// `$C047`: clear the VBL and quarter-second flags.
    pub fn clear_timer_flags(&mut self) {
        self.flags &= !(FLAG_VBL | FLAG_QSEC);
    }
}

/// The vertical count (`$FA`-`$1FF`) for a frame line.
pub fn vertical_count(frame_line: u64) -> u16 {
    0xFA + frame_line as u16
}

/// Is `time` inside vertical blanking?
pub fn in_vblank(time: u64) -> bool {
    let (line, _) = clock::beam(time);
    !(DISPLAY_START..VBL_LINE).contains(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vbl_flag_sets_once_per_frame_and_irq_needs_enable() {
        let mut i = Interrupts::default();
        i.advance(VBL_LINE * TICKS_PER_LINE - 1, |_| false);
        assert_eq!(i.flags & FLAG_VBL, 0);
        i.advance(VBL_LINE * TICKS_PER_LINE, |_| false);
        assert_ne!(i.flags & FLAG_VBL, 0);
        assert!(!i.irq());
        i.inten = INTEN_VBL;
        assert!(i.irq());
        i.clear_timer_flags();
        assert!(!i.irq());
        i.advance(VBL_LINE * TICKS_PER_LINE + TICKS_PER_FRAME, |_| false);
        assert!(i.irq(), "next frame");
    }

    #[test]
    fn one_second_interrupt_and_clear() {
        let mut i = Interrupts {
            vgc_enable: VGC_SEC_EN,
            ..Interrupts::default()
        };
        i.advance(MASTER_HZ as u64 - 1, |_| false);
        assert_eq!(i.vgc_register() & 0xC0, 0);
        i.advance(MASTER_HZ as u64, |_| false);
        assert_eq!(i.vgc_register() & 0xC0, 0xC0);
        i.clear_vgc(!VGC_SEC_STATUS);
        assert_eq!(i.vgc_register() & 0xC0, 0);
    }

    #[test]
    fn scan_line_interrupt_fires_on_flagged_lines_only() {
        let mut i = Interrupts {
            vgc_enable: VGC_SCAN_EN,
            ..Interrupts::default()
        };
        // Start looking from the top of the frame; only visible line 10 asks.
        i.advance(DISPLAY_START * TICKS_PER_LINE + 9 * TICKS_PER_LINE, |l| {
            l == 10
        });
        assert_eq!(i.vgc_status & VGC_SCAN_STATUS, 0);
        i.advance(DISPLAY_START * TICKS_PER_LINE + 10 * TICKS_PER_LINE, |l| {
            l == 10
        });
        assert_ne!(i.vgc_status & VGC_SCAN_STATUS, 0);
        assert!(i.irq());
    }

    #[test]
    fn vblank_matches_the_counter_range() {
        assert!(in_vblank(0));
        assert!(!in_vblank(DISPLAY_START * TICKS_PER_LINE));
        assert!(!in_vblank((VBL_LINE - 1) * TICKS_PER_LINE));
        assert!(in_vblank(VBL_LINE * TICKS_PER_LINE));
        assert_eq!(vertical_count(DISPLAY_START), 0x100);
    }

    #[test]
    fn blanking_starts_at_display_line_192_and_the_vbl_interrupt_with_it() {
        assert_eq!(VBL_LINE, DISPLAY_START + 192);
        assert!(!in_vblank((DISPLAY_START + 191) * TICKS_PER_LINE));
        assert!(in_vblank((DISPLAY_START + 192) * TICKS_PER_LINE));
        assert!(in_vblank((DISPLAY_START - 1) * TICKS_PER_LINE));
    }

    #[test]
    fn the_vgc_register_shows_status_and_enable_bits_and_bit_7_for_an_enabled_pending_interrupt() {
        for status in [0x00, 0x20, 0x40, 0x60] {
            for enable in [0x00, 0x02, 0x04, 0x06] {
                let i = Interrupts {
                    vgc_status: status,
                    vgc_enable: enable,
                    ..Interrupts::default()
                };
                let pending = (status & VGC_SEC_STATUS != 0 && enable & VGC_SEC_EN != 0)
                    || (status & VGC_SCAN_STATUS != 0 && enable & VGC_SCAN_EN != 0);
                let want = u8::from(pending) << 7 | status | enable;
                assert_eq!(
                    i.vgc_register(),
                    want,
                    "status {status:02x} enable {enable:02x}"
                );
                assert_eq!(i.irq(), pending, "status {status:02x} enable {enable:02x}");
            }
        }
    }

    #[test]
    fn writing_a_zero_to_a_status_bit_clears_that_bit_only() {
        let after = |value: u8| {
            let mut i = Interrupts {
                vgc_status: 0x60,
                ..Interrupts::default()
            };
            i.clear_vgc(value);
            i.vgc_status
        };
        assert_eq!(after(0x00), 0x00, "both cleared");
        assert_eq!(
            after(0x20),
            0x20,
            "bit 6 written 0: the one-second status goes, scan-line stays"
        );
        assert_eq!(
            after(0x40),
            0x40,
            "bit 5 written 0: the scan-line status goes, one-second stays"
        );
        assert_eq!(after(0x60), 0x60, "ones change nothing");
        assert_eq!(after(0x9F), 0x00, "the other bits play no part");
        assert_eq!(after(0xFF), 0x60);
    }

    #[test]
    fn each_timer_interrupt_needs_its_own_enable_bit() {
        let irq = |flags: u8, inten: u8| {
            Interrupts {
                flags,
                inten,
                ..Interrupts::default()
            }
            .irq()
        };
        assert!(irq(FLAG_VBL, INTEN_VBL));
        assert!(irq(FLAG_QSEC, INTEN_QSEC));
        assert!(irq(FLAG_VBL | FLAG_QSEC, INTEN_VBL));
        assert!(irq(FLAG_VBL | FLAG_QSEC, INTEN_QSEC));
        assert!(
            !irq(FLAG_VBL, INTEN_QSEC),
            "VBL pending, only the quarter-second enabled"
        );
        assert!(
            !irq(FLAG_QSEC, INTEN_VBL),
            "quarter-second pending, only VBL enabled"
        );
        assert!(!irq(FLAG_VBL | FLAG_QSEC, 0));
        assert!(!irq(0, INTEN_VBL | INTEN_QSEC));
    }

    #[test]
    fn clearing_the_timer_flags_clears_both_and_nothing_else() {
        let mut i = Interrupts {
            flags: 0xFF,
            ..Interrupts::default()
        };
        i.clear_timer_flags();
        assert_eq!(i.flags, 0xE7, "only the VBL and quarter-second bits go");
    }

    #[test]
    fn the_quarter_second_and_one_second_events_repeat_at_their_own_rate() {
        let quarter = (MASTER_HZ / 4.0) as u64;
        let second = MASTER_HZ as u64;
        let mut i = Interrupts {
            vgc_enable: VGC_SEC_EN,
            ..Interrupts::default()
        };
        i.advance(quarter - 1, |_| false);
        assert_eq!(i.flags & FLAG_QSEC, 0);
        i.advance(quarter, |_| false);
        assert_ne!(i.flags & FLAG_QSEC, 0);
        // Clear it, and the next one is a quarter of a second after the first.
        i.clear_timer_flags();
        i.advance(2 * quarter - 1, |_| false);
        assert_eq!(i.flags & FLAG_QSEC, 0);
        i.advance(2 * quarter, |_| false);
        assert_ne!(i.flags & FLAG_QSEC, 0);
        // One second: the status appears at the second, is cleared, and returns at the next.
        i.advance(second, |_| false);
        assert_ne!(i.vgc_status & VGC_SEC_STATUS, 0);
        i.clear_vgc(0);
        i.advance(2 * second - 1, |_| false);
        assert_eq!(i.vgc_status & VGC_SEC_STATUS, 0);
        i.advance(2 * second, |_| false);
        assert_ne!(i.vgc_status & VGC_SEC_STATUS, 0);
    }

    #[test]
    fn the_vbl_flag_returns_exactly_one_frame_after_the_last_one() {
        let first = VBL_LINE * TICKS_PER_LINE;
        let mut i = Interrupts::default();
        i.advance(first + 3 * TICKS_PER_FRAME, |_| false); // three frames missed in one go
        i.clear_timer_flags();
        i.advance(first + 4 * TICKS_PER_FRAME - 1, |_| false);
        assert_eq!(i.flags & FLAG_VBL, 0);
        i.advance(first + 4 * TICKS_PER_FRAME, |_| false);
        assert_ne!(i.flags & FLAG_VBL, 0);
    }

    #[test]
    fn a_frame_is_scanned_for_exactly_its_200_visible_lines() {
        let mut i = Interrupts {
            vgc_enable: VGC_SCAN_EN,
            ..Interrupts::default()
        };
        let mut asked = Vec::new();
        i.advance(TICKS_PER_FRAME - 1, |line| {
            asked.push(line);
            false
        });
        assert_eq!(asked, (0..200).collect::<Vec<u64>>());
    }

    #[test]
    fn with_scan_line_interrupts_off_the_scan_skips_to_the_present_instead_of_replaying() {
        let mut i = Interrupts::default(); // scan-line interrupts disabled
        let mut asked = 0;
        i.advance(10 * TICKS_PER_FRAME + 100 * TICKS_PER_LINE, |_| {
            asked += 1;
            false
        });
        assert!(asked <= 1, "{asked} lines examined");
        // Turning it on later looks only at lines from then on.
        i.vgc_enable = VGC_SCAN_EN;
        let mut seen = Vec::new();
        i.advance(10 * TICKS_PER_FRAME + 103 * TICKS_PER_LINE, |l| {
            seen.push(l);
            false
        });
        assert_eq!(seen.len(), 3, "{seen:?}");
    }
}
