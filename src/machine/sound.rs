//! The sound GLU (`$C03C-$C03F`): the CPU's window onto the DOC and its private 64 KB of sound RAM,
//! plus the one-bit speaker at `$C030`.
//!
//! Source: Apple IIGS Hardware Reference ch.5. Four registers: Sound Control (`$C03C`), Data (`$C03D`),
//! and the Address Pointer low/high (`$C03E`/`$C03F`). Control bits: 7 busy (read-only), 6 RAM (1) or DOC (0)
//! access, 5 auto-increment, 3:0 volume. A data *read* lags by one: the first read after setting the
//! pointer returns stale data and fetches the real byte.

use super::doc5503::Doc;

/// The GLU, the DOC and the sound RAM.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Sound {
    pub doc: Doc,
    pub ram: Vec<u8>,
    control: u8,
    address: u16,
    latch: u8,
    /// Times (14M ticks) at which the speaker was toggled, not yet turned into samples.
    toggles: Vec<u64>,
    speaker_high: bool,
    /// One-pole high-pass state (previous input and output): removes the speaker's DC level.
    hp_x: f32,
    hp_y: f32,
    /// The same filter for the left and right outputs of a stereo card.
    hp_stereo: [(f32, f32); 2],
}

impl Default for Sound {
    fn default() -> Self {
        Sound {
            doc: Doc::default(),
            ram: vec![0; 65536],
            control: 0,
            address: 0,
            latch: 0,
            toggles: Vec::new(),
            speaker_high: false,
            hp_x: 0.0,
            hp_y: 0.0,
            hp_stereo: [(0.0, 0.0); 2],
        }
    }
}

const RAM_SELECT: u8 = 0x40;
const AUTO_INCREMENT: u8 = 0x20;

impl Sound {
    /// Bring the DOC up to date with the machine clock, folding in speaker clicks as they happened.
    pub fn advance(&mut self, now: u64) {
        for t in std::mem::take(&mut self.toggles) {
            self.doc.advance(t, &self.ram);
            self.doc.settle(t);
            self.speaker_high = !self.speaker_high;
            self.doc.speaker = if self.speaker_high { 0.25 } else { -0.25 };
        }
        self.doc.advance(now, &self.ram);
    }

    /// Take the audio produced so far (48 kHz mono, DC removed with a ~4 Hz high-pass).
    pub fn take_samples(&mut self) -> Vec<f32> {
        let mut samples = self.doc.take_samples();
        for s in &mut samples {
            let y = *s - self.hp_x + 0.9995 * self.hp_y;
            self.hp_x = *s;
            self.hp_y = y;
            *s = y;
        }
        samples
    }

    /// Take the audio produced so far as a stereo card on the J25 connector gives it: `(left,
    /// right)` pairs at 48 kHz, each with its DC removed like the mono output.
    pub fn take_stereo(&mut self) -> Vec<(f32, f32)> {
        let mut pairs = self.doc.take_stereo();
        for (l, r) in &mut pairs {
            for (v, state) in [(&mut *l, 0), (&mut *r, 1)] {
                let (x, y) = self.hp_stereo[state];
                let out = *v - x + 0.9995 * y;
                self.hp_stereo[state] = (*v, out);
                *v = out;
            }
        }
        pairs
    }

    /// A touch of `$C030`.
    pub fn toggle_speaker(&mut self, now: u64) {
        self.toggles.push(now);
    }

    /// Read `$C03C + reg` (`reg` 0-3).
    pub fn read(&mut self, reg: u8, now: u64) -> u8 {
        match reg {
            0 => self.control & 0x7F, // never busy
            1 => {
                let result = self.latch;
                self.latch = self.fetch(now);
                self.step_address();
                result
            }
            2 => self.address as u8,
            _ => (self.address >> 8) as u8,
        }
    }

    /// Write `$C03C + reg`.
    pub fn write(&mut self, reg: u8, value: u8, now: u64) {
        match reg {
            0 => {
                self.control = value & 0x7F;
                self.advance(now);
                self.doc.settle(now);
                self.doc.master = value & 0xF;
            }
            1 => {
                if self.control & RAM_SELECT != 0 {
                    self.ram[self.address as usize] = value;
                } else {
                    self.advance(now);
                    self.doc.write(self.address as u8, value);
                }
                self.step_address();
            }
            2 => self.address = self.address & 0xFF00 | u16::from(value),
            _ => self.address = self.address & 0x00FF | u16::from(value) << 8,
        }
    }

    /// The byte at the address pointer, in whichever space is selected.
    fn fetch(&mut self, now: u64) -> u8 {
        if self.control & RAM_SELECT != 0 {
            self.ram[self.address as usize]
        } else {
            self.advance(now);
            self.doc.read(self.address as u8)
        }
    }

    fn step_address(&mut self) {
        if self.control & AUTO_INCREMENT != 0 {
            self.address = self.address.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ram_mode(s: &mut Sound) {
        s.write(0, RAM_SELECT | AUTO_INCREMENT | 0xF, 0);
    }

    #[test]
    fn writes_go_to_sound_ram_and_auto_increment() {
        let mut s = Sound::default();
        ram_mode(&mut s);
        s.write(2, 0xFE, 0);
        s.write(3, 0x00, 0);
        for b in [1, 2, 3] {
            s.write(1, b, 0);
        }
        assert_eq!(&s.ram[0xFE..0x101], &[1, 2, 3]);
        assert_eq!(
            (s.read(3, 0), s.read(2, 0)),
            (0x01, 0x01),
            "pointer moved on to $0101"
        );
    }

    #[test]
    fn reads_lag_by_one() {
        let mut s = Sound::default();
        s.ram[0x10..0x14].copy_from_slice(&[0xA, 0xB, 0xC, 0xD]);
        ram_mode(&mut s);
        s.write(2, 0x10, 0);
        s.write(3, 0x00, 0);
        let _stale = s.read(1, 0);
        assert_eq!([s.read(1, 0), s.read(1, 0), s.read(1, 0)], [0xA, 0xB, 0xC]);
    }

    #[test]
    fn no_auto_increment_holds_the_pointer() {
        let mut s = Sound::default();
        s.write(0, RAM_SELECT, 0);
        s.write(2, 5, 0);
        s.write(1, 9, 0);
        s.write(1, 8, 0);
        assert_eq!(s.ram[5], 8);
        assert_eq!(s.ram[6], 0);
    }

    #[test]
    fn doc_mode_addresses_doc_registers_by_the_low_pointer_byte() {
        let mut s = Sound::default();
        s.write(0, AUTO_INCREMENT | 0xF, 0);
        s.write(2, 0x40, 0); // volume of oscillator 0
        s.write(1, 0x77, 0);
        s.write(1, 0x88, 0); // oscillator 1
        s.write(2, 0x40, 0);
        let _stale = s.read(1, 0);
        assert_eq!(s.read(1, 0), 0x77);
        assert_eq!(s.read(1, 0), 0x88);
    }

    #[test]
    fn volume_bits_set_the_master_volume_and_busy_never_shows() {
        let mut s = Sound::default();
        s.write(0, 0xFA, 0);
        assert_eq!(s.doc.master, 0xA);
        assert_eq!(s.read(0, 0) & 0x80, 0);
    }

    #[test]
    fn speaker_clicks_flip_the_output_level() {
        let mut s = Sound::default();
        s.advance(100_000);
        s.take_samples();
        s.toggle_speaker(200_000);
        s.advance(400_000);
        let samples = s.take_samples();
        assert!(samples.first().is_some_and(|&v| v == 0.0));
        let peak = samples.iter().cloned().fold(0.0f32, f32::max);
        assert!(peak > 0.2, "the click is a step up: {peak}");
        assert!(
            samples.last().is_some_and(|&v| v < peak),
            "and the DC level then decays"
        );
    }

    /// A speaker click and nothing else is a steady level, so the DC-removing high-pass shows through
    /// as a slow exponential decay: each sample is 0.9995 of the one before.
    #[test]
    fn the_high_pass_decays_a_steady_level_by_0_9995_a_sample() {
        let mut s = Sound::default();
        s.toggle_speaker(0);
        s.advance(60_000);
        let out = s.take_samples();
        assert!(out.len() > 150, "{} samples", out.len());
        for w in out[20..120].windows(2) {
            assert!(w[0] > 0.0 && w[1] > 0.0, "positive and slowly falling");
            let ratio = w[1] / w[0];
            assert!((ratio - 0.9995).abs() < 1e-4, "ratio {ratio}");
        }
        let mut s = Sound::default();
        s.toggle_speaker(0);
        s.advance(60_000);
        let pairs = s.take_stereo();
        assert!(pairs.len() > 150);
        for w in pairs[20..120].windows(2) {
            for (a, b) in [(w[0].0, w[1].0), (w[0].1, w[1].1)] {
                assert!(a > 0.0 && b > 0.0);
                assert!((b / a - 0.9995).abs() < 1e-4, "ratio {}", b / a);
            }
        }
    }

    #[test]
    fn the_speaker_alternates_between_high_and_low() {
        let mut s = Sound::default();
        s.toggle_speaker(100);
        s.advance(200);
        assert_eq!(s.doc.speaker, 0.25);
        s.toggle_speaker(300);
        s.advance(400);
        assert_eq!(s.doc.speaker, -0.25);
        s.toggle_speaker(500);
        s.advance(600);
        assert_eq!(s.doc.speaker, 0.25);
    }
}
