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
}
