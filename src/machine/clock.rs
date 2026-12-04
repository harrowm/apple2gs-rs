//! The master clock and the Mega II scanline clock.
//!
//! All Apple IIGS timing is a whole number of ticks of the 14.31818 MHz "14M" clock:
//!
//! * a **fast** CPU cycle (2.864 MHz) is 5 ticks;
//! * a **slow** cycle (1.0205 MHz, the Apple II speed, used for the Mega II's RAM and I/O)
//!   is 14 ticks, except the first of each scanline, which is "long" (16 ticks);
//! * a scanline is therefore 16 + 64 x 14 = 912 ticks (65 slow cycles) and a frame is 262 lines.
//!
//! The slow clock is free-running: a CPU access to slow memory has to wait for the start of
//! the next slow cycle, then takes that whole cycle. That wait is what makes the
//! "2.8 MHz" machine slower than 2.8 MHz when it touches video RAM or I/O.

/// Ticks of the 14M clock in one fast CPU cycle.
pub const FAST_CYCLE: u64 = 5;
/// Ticks in an ordinary slow cycle.
pub const SLOW_CYCLE: u64 = 14;
/// Ticks in the long slow cycle that starts each scanline.
pub const LONG_CYCLE: u64 = 16;
/// Ticks in a scanline.
pub const TICKS_PER_LINE: u64 = LONG_CYCLE + 64 * SLOW_CYCLE;
/// Scanlines in an NTSC frame.
pub const LINES_PER_FRAME: u64 = 262;
/// Ticks in a frame.
pub const TICKS_PER_FRAME: u64 = TICKS_PER_LINE * LINES_PER_FRAME;
/// The 14M clock in hertz.
pub const MASTER_HZ: f64 = 14_318_181.8;

/// Where the beam is: the frame line (0..262) and the tick within that line.
pub fn beam(time: u64) -> (u64, u64) {
    let in_frame = time % TICKS_PER_FRAME;
    (in_frame / TICKS_PER_LINE, in_frame % TICKS_PER_LINE)
}

/// The slow cycle (0..65) that contains `tick_in_line`.
pub fn slow_cycle_index(tick_in_line: u64) -> u64 {
    if tick_in_line < LONG_CYCLE {
        0
    } else {
        1 + (tick_in_line - LONG_CYCLE) / SLOW_CYCLE
    }
}

/// The time at which an access that starts at `time` and needs a slow cycle completes.
///
/// If `time` is not the start of a slow cycle, the CPU waits for the next one.
pub fn slow_access_end(time: u64) -> u64 {
    let line_start = time - time % TICKS_PER_LINE;
    let x = time - line_start;
    let start = if x == 0 {
        0
    } else if x <= LONG_CYCLE {
        LONG_CYCLE
    } else {
        LONG_CYCLE + (x - LONG_CYCLE).div_ceil(SLOW_CYCLE) * SLOW_CYCLE
    };
    let len = if start == 0 { LONG_CYCLE } else { SLOW_CYCLE };
    line_start + start + len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_65_slow_cycles() {
        assert_eq!(TICKS_PER_LINE, 912);
        let mut t = 0;
        for _ in 0..65 {
            t = slow_access_end(t);
        }
        assert_eq!(t, TICKS_PER_LINE);
    }

    #[test]
    fn frame_rate_is_about_59_92_hz() {
        let hz = MASTER_HZ / TICKS_PER_FRAME as f64;
        assert!((hz - 59.92).abs() < 0.01, "{hz}");
    }

    #[test]
    fn a_slow_access_waits_for_the_next_slow_cycle() {
        // Mid long cycle: wait to tick 16, then take a 14-tick cycle.
        assert_eq!(slow_access_end(3), 30);
        // Exactly at a boundary: no wait.
        assert_eq!(slow_access_end(16), 30);
        // Just past one: wait nearly a whole cycle.
        assert_eq!(slow_access_end(17), 44);
        // The very start of a line is the long cycle.
        assert_eq!(slow_access_end(TICKS_PER_LINE), TICKS_PER_LINE + 16);
        // The last slow cycle of a line ends on the line boundary.
        assert_eq!(slow_access_end(TICKS_PER_LINE - 14), TICKS_PER_LINE);
    }

    #[test]
    fn beam_position() {
        assert_eq!(beam(0), (0, 0));
        assert_eq!(beam(TICKS_PER_LINE + 5), (1, 5));
        assert_eq!(beam(TICKS_PER_FRAME + 7), (0, 7));
        assert_eq!(slow_cycle_index(0), 0);
        assert_eq!(slow_cycle_index(16), 1);
        assert_eq!(slow_cycle_index(TICKS_PER_LINE - 1), 64);
    }
}
