//! The game port: two paddles or a joystick, and their buttons.
//!
//! Each paddle axis is a variable resistor charging a timer. Touching `$C070` starts all four timers;
//! reading `$C064-$C067` returns bit 7 set while that axis's timer is still running. A program counts
//! how long it stays set: the longer, the further the paddle is turned. The time is about 24 us plus
//! 11 us per unit of the 0-255 position, so a full-scale axis takes about 2.8 ms. *(verify)* The
//! buttons are read at `$C061-$C063` (button 0 and 1 share the Open Apple and Option key inputs).
//!
//! With nothing connected the axes read as centred (127), not 0: position 0 is full up and left, so a
//! game that polls the stick (Pirates! does, even when played from the keyboard) would see it held
//! that way and drift. *(verify: a real open port reads differently)*

use super::clock::MASTER_HZ;

/// The middle of an axis's 0-255 travel.
const CENTRE: u8 = 127;

/// Ticks of the 14M clock per microsecond.
const TICKS_PER_US: f64 = MASTER_HZ / 1_000_000.0;

/// The game port's state.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct GamePort {
    /// Is a joystick or paddles connected? If not, every axis reads as centred.
    pub connected: bool,
    /// Axis positions 0-255 (joystick X and Y are axes 0 and 1; centre is 127).
    pub axes: [u8; 4],
    /// The four buttons (button 3 is read at `$C060`).
    pub buttons: [bool; 4],
    /// The tick `$C070` was last touched.
    started: u64,
}

impl GamePort {
    /// Touching `$C070`: all four timers start charging.
    pub fn trigger(&mut self, now: u64) {
        self.started = now;
    }

    /// The value of bit 7 at `$C064 + axis`: the timer is still running.
    pub fn axis_busy(&self, axis: usize, now: u64) -> bool {
        let position = if self.connected {
            self.axes[axis & 3]
        } else {
            CENTRE
        };
        let micros = 24.0 + f64::from(position) * 11.0;
        now.saturating_sub(self.started) < (micros * TICKS_PER_US) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_runs_longer_the_further_the_axis_is_turned() {
        let mut g = GamePort {
            connected: true,
            axes: [0, 127, 255, 127],
            ..GamePort::default()
        };
        g.trigger(1000);
        assert!(g.axis_busy(0, 1000), "all start busy");
        let busy_for = |g: &GamePort, axis| {
            (0..)
                .map(|n| 1000 + n * 10)
                .find(|&t| !g.axis_busy(axis, t))
                .unwrap()
                - 1000
        };
        let (a, b, c) = (busy_for(&g, 0), busy_for(&g, 1), busy_for(&g, 2));
        assert!(a < b && b < c, "{a} {b} {c}");
        let ms = c as f64 / MASTER_HZ * 1000.0;
        assert!((2.6..3.0).contains(&ms), "full scale takes {ms} ms");
    }

    #[test]
    fn nothing_connected_reads_as_centred() {
        let mut g = GamePort::default();
        g.trigger(0);
        assert!(g.axis_busy(0, 1), "the timer runs");
        let busy_until = |g: &GamePort, axis| (0..).find(|&t| !g.axis_busy(axis, t * 10)).unwrap();
        let centred = GamePort {
            connected: true,
            axes: [127; 4],
            ..GamePort::default()
        };
        assert_eq!(busy_until(&g, 0), busy_until(&centred, 0));
        assert_eq!(busy_until(&g, 3), busy_until(&centred, 3));
    }

    #[test]
    fn a_timer_ends_at_exactly_its_length() {
        // Axis 0 at 0: 24 microseconds, 343 ticks of the 14.3 MHz clock.
        let mut g = GamePort {
            connected: true,
            axes: [0, 0, 0, 0],
            ..GamePort::default()
        };
        g.trigger(1000);
        assert!(g.axis_busy(0, 1000 + 342));
        assert!(!g.axis_busy(0, 1000 + 343));
    }
}
