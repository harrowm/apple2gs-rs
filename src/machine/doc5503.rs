//! The Ensoniq 5503 DOC: 32 wavetable oscillators.
//!
//! Source: the Ensoniq 5503 datasheet (register map p.16, modes p.8-9, address calculation p.12-14,
//! interrupt and enable registers p.15) and the Apple IIGS Hardware Reference ch.5.
//!
//! Each oscillator has a 24-bit phase accumulator that grows by a 16-bit frequency every time the chip
//! scans it. Some accumulator bits (chosen by the *resolution*) form the offset into a wavetable (whose
//! *size* is 256 bytes to 32 KB); the table's base comes from an 8-bit *pointer*. The byte there is the
//! sample: unsigned, `$80` the centre, and `$00` is a stop marker.
//!
//! The chip scans `N` enabled oscillators plus two refresh slots; one slot is 16 ticks of the 14M clock
//! (894.886 kHz), so with all 32 oscillators on, each is updated 26.3 kHz.
//!
//! Details the datasheet leaves open (what a sync-mode pair does exactly; whether free-run reports each
//! wrap as an interrupt) follow common practice and are listed in `docs/verify.md`.

use std::collections::VecDeque;

/// Output samples kept before the oldest are dropped (about 40 s at 48 kHz).
const MAX_QUEUED: usize = 1 << 21;

/// Ticks of the 14M clock per DOC time slot.
pub const SLOT_TICKS: u64 = 16;

/// Control register bits.
const CTL_HALT: u8 = 0x01;
const CTL_MODE_SHIFT: u8 = 1;
const CTL_IE: u8 = 0x08;
const CTL_CHANNEL_SHIFT: u8 = 4;

/// Oscillator modes (control bits 2:1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    FreeRun,
    OneShot,
    /// Sync (even oscillator) / amplitude modulation (odd oscillator).
    SyncAm,
    Swap,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Osc {
    freq_lo: u8,
    freq_hi: u8,
    volume: u8,
    /// The sample read last (the data register).
    data: u8,
    pointer: u8,
    control: u8,
    /// Bank select (bit 6), table size (bits 5:3), resolution (bits 2:0).
    size_res: u8,
    acc: u32,
    /// The oscillator's contribution to the mix at the last scan.
    out: i32,
}

impl Osc {
    fn halted(&self) -> bool {
        self.control & CTL_HALT != 0
    }

    fn mode(&self) -> Mode {
        match self.control >> CTL_MODE_SHIFT & 3 {
            0 => Mode::FreeRun,
            1 => Mode::OneShot,
            2 => Mode::SyncAm,
            _ => Mode::Swap,
        }
    }

    fn frequency(&self) -> u32 {
        u32::from(self.freq_hi) << 8 | u32::from(self.freq_lo)
    }

    /// log2 of the wavetable size.
    fn table_bits(&self) -> u32 {
        8 + u32::from(self.size_res >> 3 & 7)
    }

    fn resolution(&self) -> u32 {
        u32::from(self.size_res & 7)
    }

    /// The address of the sample the accumulator currently points at.
    ///
    /// The offset into the table is the `table_bits` bits of the accumulator that end at bit
    /// `16 + resolution`; the pointer register supplies the address bits above that, and the bank
    /// bit is address line 16.
    fn address(&self) -> u32 {
        let width = self.table_bits();
        let shift = 17 + self.resolution() - width;
        let offset = (self.acc >> shift) & ((1 << width) - 1);
        let base = (u32::from(self.pointer) << 8) & 0xFFFF & !((1 << width) - 1);
        let bank = u32::from(self.size_res >> 6 & 1) << 16;
        bank | base | offset
    }

    /// The accumulator's bit position at which the table wraps (one past the offset bits).
    fn wrap_bit(&self) -> u32 {
        17 + self.resolution()
    }
}

/// How many full-scale oscillators the mix can hold before it clips. A loudness choice, not from a
/// document: 8 made us 10-13 dB quieter than recordings of real hardware playing the same music
/// (X-Mas, Modulae, Nucleus), and 2 matches them with headroom.
const MIX_DIVISOR: f32 = 2.0;

/// The oscillator chip.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Doc {
    osc: [Osc; 32],
    /// The oscillator enable register (`$E1`): twice the number of oscillators running.
    enable: u8,
    adc: u8,
    /// Oscillators that completed a table, oldest first. Their interrupts reach the IRQ line only
    /// while their IE bit is set.
    pending: VecDeque<u8>,
    /// The oscillator number the interrupt register last reported. It stays in bits 5:1 after the
    /// interrupt is read and cleared (bit 7 then reads 1: the IRQ line is high), so a second reader
    /// still sees which oscillator it was. Starts at 31, so an idle register reads `$FF`.
    last_interrupt: u8,
    /// Emulated time of the next scan.
    next_scan: u64,
    /// Emulated time of the next output sample, and the gap between output samples.
    next_out: u64,
    out_period: u64,
    /// Experiment (`--doc-wrap restart`): a free-running oscillator that reaches the end of its table
    /// starts again from byte 0 instead of carrying the overshoot into the next loop. Not saved in a
    /// snapshot; off by default. *(verify which one the chip does)*
    #[serde(skip)]
    pub restart_on_wrap: bool,
    /// Output samples (the mono mix, -1.0..1.0) waiting to be taken.
    samples: Vec<f32>,
    /// The same period as two outputs, as a stereo card on the J25 connector would give them:
    /// oscillators with an even channel address on the left, odd on the right, and the speaker on
    /// both. Always the same length as `samples`.
    left: Vec<f32>,
    right: Vec<f32>,
    /// Box-filter state: the mix is constant between events, so the output sample is its average
    /// over the last output period (`area` / period), which removes most of the aliasing a plain
    /// sample-and-hold would give. `seg_start` is when `area` was last brought up to date.
    seg_start: u64,
    area: f64,
    area_left: f64,
    area_right: f64,
    /// Master volume 0-15, from the sound GLU.
    pub master: u8,
    /// The speaker's contribution to the mix (set by the sound GLU).
    pub speaker: f32,
}

impl Default for Doc {
    fn default() -> Self {
        Doc::new(48_000)
    }
}

impl Doc {
    pub fn new(output_hz: u32) -> Doc {
        Doc {
            osc: [Osc {
                control: CTL_HALT,
                ..Osc::default()
            }; 32],
            enable: 0,
            adc: 0x80,
            pending: VecDeque::new(),
            last_interrupt: 31,
            next_scan: 0,
            next_out: 0,
            out_period: (14_318_182.0 / f64::from(output_hz)).round() as u64,
            samples: Vec::new(),
            left: Vec::new(),
            right: Vec::new(),
            seg_start: 0,
            area: 0.0,
            area_left: 0.0,
            area_right: 0.0,
            master: 15,
            speaker: 0.0,
            restart_on_wrap: false,
        }
    }

    /// Each oscillator's last output (signed sample x volume), for debugging and UI meters.
    pub fn outputs(&self) -> [i32; 32] {
        std::array::from_fn(|n| self.osc[n].out)
    }

    /// The number of oscillators being scanned (1-32). The datasheet loads 62 to enable all 32 and
    /// says one is always enabled, so the count is the register's bits 5:1 plus one. (Checked
    /// against a recording of Modulae on real hardware: its tempo only matches with this count.)
    pub fn active(&self) -> usize {
        ((self.enable >> 1) as usize + 1).clamp(1, 32)
    }

    /// Ticks between scans: one slot per active oscillator plus two refresh slots.
    pub fn scan_ticks(&self) -> u64 {
        (self.active() as u64 + 2) * SLOT_TICKS
    }

    /// Read a DOC register. Bits the chip does not implement read as 1.
    pub fn read(&mut self, reg: u8) -> u8 {
        let n = (reg & 0x1F) as usize;
        match reg {
            0x00..=0x1F => self.osc[n].freq_lo,
            0x20..=0x3F => self.osc[n].freq_hi,
            0x40..=0x5F => self.osc[n].volume,
            0x60..=0x7F => self.osc[n].data,
            0x80..=0x9F => self.osc[n].pointer,
            0xA0..=0xBF => self.osc[n].control,
            0xC0..=0xDF => self.osc[n].size_res | 0x80,
            0xE0 => self.read_interrupt(),
            0xE1 => self.enable | 0xC1,
            0xE2 => self.adc,
            _ => 0xFF,
        }
    }

    /// Write a DOC register.
    pub fn write(&mut self, reg: u8, value: u8) {
        let n = (reg & 0x1F) as usize;
        match reg {
            0x00..=0x1F => self.osc[n].freq_lo = value,
            0x20..=0x3F => self.osc[n].freq_hi = value,
            0x40..=0x5F => self.osc[n].volume = value,
            0x60..=0x7F => {} // read-only
            0x80..=0x9F => self.osc[n].pointer = value,
            0xA0..=0xBF => self.write_control(n, value),
            0xC0..=0xDF => self.osc[n].size_res = value & 0x7F,
            0xE1 => self.enable = value & 0x3E,
            _ => {}
        }
    }

    fn write_control(&mut self, n: usize, value: u8) {
        let o = &mut self.osc[n];
        o.control = value;
        // Halting with M1 set resets the accumulator.
        if value & CTL_HALT != 0 && value >> CTL_MODE_SHIFT & 1 != 0 {
            o.acc = 0;
        }
    }

    /// `$E0`: which oscillator interrupted. Reading clears that interrupt but the number stays
    /// (the demo "Modulae" depends on it: its handler runs after the ROM's has already read the register
    /// and takes the oscillator number from a second read, ignoring bit 7). *(verify)*
    fn read_interrupt(&mut self) -> u8 {
        let pos = self
            .pending
            .iter()
            .position(|&n| self.osc[n as usize].control & CTL_IE != 0);
        match pos {
            Some(i) => {
                let n = self.pending.remove(i).unwrap();
                self.last_interrupt = n;
                0x41 | n << 1
            }
            None => {
                // Nothing enabled is pending. A held event of an oscillator whose interrupt is
                // disabled is discarded by the read: the ROM's sound test flushes the chip with
                // 35 reads of $E0 and must not see those events again once it enables the
                // interrupt. *(verify)*
                self.pending.pop_front();
                0xC1 | self.last_interrupt << 1
            }
        }
    }

    /// Is the IRQ pin low (an enabled oscillator has completed a table)?
    pub fn irq(&self) -> bool {
        self.pending
            .iter()
            .any(|&n| self.osc[n as usize].control & CTL_IE != 0)
    }

    /// Run the chip up to emulated time `now` against `ram` (the 64 KB sound RAM), appending output
    /// samples at the output rate.
    pub fn advance(&mut self, now: u64, ram: &[u8]) {
        loop {
            if self.next_out <= self.next_scan && self.next_out <= now {
                self.settle(self.next_out);
                self.samples
                    .push((self.area / self.out_period as f64) as f32);
                self.left
                    .push((self.area_left / self.out_period as f64) as f32);
                self.right
                    .push((self.area_right / self.out_period as f64) as f32);
                self.area = 0.0;
                self.area_left = 0.0;
                self.area_right = 0.0;
                if self.samples.len() > MAX_QUEUED {
                    self.left.drain(..MAX_QUEUED / 2);
                    self.right.drain(..MAX_QUEUED / 2);
                    // Nobody is listening: keep only the most recent second.
                    self.samples.drain(..MAX_QUEUED / 2);
                }
                self.next_out += self.out_period;
            } else if self.next_scan <= now {
                self.settle(self.next_scan);
                self.scan(ram);
                self.next_scan += self.scan_ticks();
            } else {
                break;
            }
        }
    }

    /// Bring the output integral up to date at emulated time `t`. Call before anything that changes
    /// the mix (a scan, the speaker, the master volume).
    pub fn settle(&mut self, t: u64) {
        if t > self.seg_start {
            let span = (t - self.seg_start) as f64;
            self.area += f64::from(self.mix()) * span;
            let (left, right) = self.mix_stereo();
            self.area_left += f64::from(left) * span;
            self.area_right += f64::from(right) * span;
            self.seg_start = t;
        }
    }

    /// The current mono mix: the sum of every oscillator's last output, scaled to -1..1.
    fn mix(&self) -> f32 {
        let sum: i32 = self.osc.iter().take(self.active()).map(|o| o.out).sum();
        let v = sum as f32 / (128.0 * 255.0 * MIX_DIVISOR) * f32::from(self.master) / 15.0;
        (v + self.speaker).clamp(-1.0, 1.0)
    }

    /// The two outputs of a stereo card: oscillators whose channel address is even go left and odd
    /// go right (the card splits on the lowest channel bit and folds the higher ones in), and the
    /// speaker is on both. *(verify which side is which)*
    fn mix_stereo(&self) -> (f32, f32) {
        let (mut left, mut right) = (0, 0);
        for o in self.osc.iter().take(self.active()) {
            if o.control >> CTL_CHANNEL_SHIFT & 1 == 0 {
                left += o.out;
            } else {
                right += o.out;
            }
        }
        let scale =
            |sum: i32| sum as f32 / (128.0 * 255.0 * MIX_DIVISOR) * f32::from(self.master) / 15.0;
        (
            (scale(left) + self.speaker).clamp(-1.0, 1.0),
            (scale(right) + self.speaker).clamp(-1.0, 1.0),
        )
    }

    /// Take the output samples produced so far: the mono mix, which is what the built-in jack
    /// carries (every oscillator and the speaker summed).
    pub fn take_samples(&mut self) -> Vec<f32> {
        self.left.clear();
        self.right.clear();
        std::mem::take(&mut self.samples)
    }

    /// Take the output samples produced so far as `(left, right)` pairs, for a stereo card.
    pub fn take_stereo(&mut self) -> Vec<(f32, f32)> {
        self.samples.clear();
        let left = std::mem::take(&mut self.left);
        let right = std::mem::take(&mut self.right);
        left.into_iter().zip(right).collect()
    }

    /// One scan: update every active oscillator once.
    fn scan(&mut self, ram: &[u8]) {
        for n in 0..self.active() {
            self.step(n, ram);
        }
    }

    fn step(&mut self, n: usize, ram: &[u8]) {
        let o = self.osc[n];
        if o.halted() {
            self.osc[n].out = 0;
            return;
        }
        let mode = o.mode();
        let sum = o.acc + o.frequency();
        // A carry into the bit just above the offset bits means the table has been traversed once.
        let wrapped = (sum >> o.wrap_bit()) != (o.acc >> o.wrap_bit());
        let acc = sum & 0xFF_FFFF;
        self.osc[n].acc = acc;
        let sample = ram[(self.osc[n].address() & 0xFFFF) as usize];
        self.osc[n].data = sample;

        if sample == 0 {
            // A zero byte ends the sound whatever the mode.
            self.halt(n, ram);
            return;
        }
        let amplitude = match (mode, n % 2) {
            (Mode::SyncAm, 1) => i32::from(self.osc[n - 1].data), // amplitude modulation by the even partner
            _ => i32::from(self.osc[n].volume),
        };
        self.osc[n].out = (i32::from(sample) - 128) * amplitude;

        if wrapped {
            match mode {
                Mode::FreeRun => {
                    if self.restart_on_wrap {
                        self.osc[n].acc = 0;
                    }
                    self.interrupt(n);
                }
                Mode::OneShot | Mode::Swap => self.halt(n, ram),
                Mode::SyncAm => {
                    if n.is_multiple_of(2) {
                        // Sync: the even oscillator restarts its odd partner.
                        self.osc[n].acc = 0;
                        self.osc[n + 1].acc = 0;
                    }
                    self.interrupt(n);
                }
            }
        }
    }

    /// Halt oscillator `n` (end of sound or table), raise its interrupt, and in swap mode start its partner.
    fn halt(&mut self, n: usize, _ram: &[u8]) {
        let mode = self.osc[n].mode();
        self.osc[n].control |= CTL_HALT;
        self.osc[n].out = 0;
        if self.osc[n].control >> CTL_MODE_SHIFT & 1 != 0 {
            self.osc[n].acc = 0;
        }
        if mode == Mode::Swap {
            self.osc[n ^ 1].control &= !CTL_HALT;
        }
        self.interrupt(n);
    }

    fn interrupt(&mut self, n: usize) {
        if !self.pending.contains(&(n as u8)) {
            self.pending.push_back(n as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DOC running oscillator 0 over a table at the start of RAM, one table entry per scan.
    fn doc_with_table(table: &[u8], control: u8) -> (Doc, Vec<u8>) {
        let mut ram = vec![0u8; 65536];
        ram[..table.len()].copy_from_slice(table);
        let mut doc = Doc::new(48_000);
        doc.write(0xC0, 0x00); // 256-byte table, resolution 0, bank 0
        doc.write(0x80, 0x00); // pointer 0
        // Resolution 0: offset = acc bits 9..16, so a step of 512 moves one table entry.
        doc.write(0x00, 0x00);
        doc.write(0x20, 0x02);
        doc.write(0x40, 0xFF); // full volume
        doc.write(0xA0, control);
        (doc, ram)
    }

    fn scans(doc: &mut Doc, ram: &[u8], n: u64) {
        let t = doc.next_scan;
        doc.advance(t + doc.scan_ticks() * n - 1, ram);
    }

    #[test]
    fn registers_read_back_and_unused_bits_read_as_one() {
        let mut d = Doc::default();
        d.write(0x05, 0x34);
        d.write(0x25, 0x12);
        d.write(0x45, 0x99);
        assert_eq!(
            (d.read(0x05), d.read(0x25), d.read(0x45)),
            (0x34, 0x12, 0x99)
        );
        d.write(0xC3, 0xFF);
        assert_eq!(d.read(0xC3), 0xFF, "bit 7 not used: reads 1");
        d.write(0xC3, 0x00);
        assert_eq!(d.read(0xC3), 0x80);
        d.write(0xE1, 62);
        assert_eq!(d.read(0xE1) & 0x3E, 62);
        assert_eq!(d.active(), 32, "62 enables all 32");
    }

    #[test]
    fn address_uses_pointer_table_size_and_resolution() {
        let mut o = Osc {
            pointer: 0xAB,
            size_res: 0b0000_1000,
            ..Osc::default()
        };
        // 512-byte table: pointer bits P7..P1 supply A15..A9, offset is acc bits 8..16 at resolution 0.
        o.acc = 0x1_2A00; // bits 16..9 = 0x95: 9-bit window ending at bit 16 -> acc>>8 & 0x1FF
        assert_eq!(o.address(), (0xAB00 & !0x1FF) | ((o.acc >> 8) & 0x1FF));
        // Resolution 7 moves the window up by 7 bits.
        o.size_res = 0b0000_1111;
        assert_eq!(o.address(), (0xAB00 & !0x1FF) | ((o.acc >> 15) & 0x1FF));
        // The bank bit is address line 16.
        o.size_res |= 0x40;
        assert_ne!(o.address() & 0x1_0000, 0);
        // A 32 KB table uses only P7.
        o.size_res = 0b0011_1000;
        o.acc = 0;
        assert_eq!(o.address(), 0x8000, "pointer $AB has P7 set");
        o.pointer = 0x7F;
        assert_eq!(o.address(), 0x0000);
    }

    #[test]
    fn one_shot_plays_the_table_once_then_halts_and_interrupts() {
        let table: Vec<u8> = (0..16).map(|i| 0x80 + i).collect();
        // One-shot (M1 set): halt cleared. A 256-byte table wraps after 256 entries: use zeros after the data instead.
        let (mut doc, ram) = doc_with_table(&table, 0b0000_1010); // IE, M1 (one-shot)
        scans(&mut doc, &ram, 5);
        assert_eq!(doc.read(0x60), 0x80 + 5, "five scans read entries 1-5");
        assert!(!doc.irq());
        // The zero byte after the table stops it.
        scans(&mut doc, &ram, 20);
        assert_ne!(doc.read(0xA0) & CTL_HALT, 0, "halted at the zero byte");
        assert!(doc.irq());
        assert_eq!(doc.read(0xE0), 0x41, "oscillator 0, valid interrupt");
        assert!(!doc.irq());
        assert_eq!(
            doc.read(0xE0),
            0xC1,
            "nothing pending: line high, number kept"
        );
    }

    #[test]
    fn interrupts_wait_for_ie_and_oscillators_report_in_order() {
        let (mut doc, ram) = doc_with_table(&[0x90, 0x00], 0b0000_0010); // IE clear, one-shot
        scans(&mut doc, &ram, 4);
        assert!(!doc.irq(), "IE is clear: nothing reaches the pin");
        let control = doc.read(0xA0);
        doc.write(0xA0, control | CTL_IE);
        assert!(doc.irq(), "setting IE releases the held interrupt");
        assert_eq!(doc.read(0xE0), 0x41);
    }

    #[test]
    fn free_run_loops_and_a_zero_byte_halts() {
        let mut table = vec![0x81u8; 256];
        let (mut doc, ram) = doc_with_table(&table, 0b0000_0000);
        scans(&mut doc, &ram, 600);
        assert_eq!(doc.read(0xA0) & CTL_HALT, 0, "still running after wrapping");
        table[100] = 0;
        let (mut doc, ram) = doc_with_table(&table, 0b0000_0000);
        scans(&mut doc, &ram, 300);
        assert_ne!(doc.read(0xA0) & CTL_HALT, 0);
    }

    /// The table byte each scan of a free-running oscillator reads, 1.5 entries a scan (so a loop is
    /// not a whole number of scans), for 400 scans.
    fn free_run_bytes(restart: bool) -> Vec<u8> {
        let table: Vec<u8> = (0..256).map(|i| i.min(254) as u8 + 1).collect(); // rises, never 0
        let (mut doc, ram) = doc_with_table(&table, 0b0000_0000);
        doc.restart_on_wrap = restart;
        doc.write(0x20, 0x03); // 768 a scan
        (0..400)
            .map(|_| {
                scans(&mut doc, &ram, 1);
                doc.osc[0].data
            })
            .collect()
    }

    /// The scans at which the table wrapped (the byte read fell back).
    fn wraps(bytes: &[u8]) -> Vec<usize> {
        (1..bytes.len())
            .filter(|&i| bytes[i] < bytes[i - 1])
            .collect()
    }

    #[test]
    fn a_free_running_oscillator_keeps_its_overshoot_by_default() {
        let bytes = free_run_bytes(false);
        let w = wraps(&bytes);
        assert!(w.len() >= 2, "{w:?}");
        assert_ne!(
            bytes[w[0]..w[0] + 8],
            bytes[w[1]..w[1] + 8],
            "each loop starts a little further on"
        );
    }

    #[test]
    fn restarting_on_a_wrap_plays_every_loop_from_the_first_byte() {
        let bytes = free_run_bytes(true);
        let w = wraps(&bytes);
        assert!(w.len() >= 2, "{w:?}");
        assert_eq!(bytes[w[0]..w[0] + 8], bytes[w[1]..w[1] + 8]);
        assert_eq!(
            bytes[w[0] + 1],
            2,
            "the scan after a restart reads entry 1 (768 >> 9)"
        );
    }

    #[test]
    fn swap_mode_hands_over_to_the_partner() {
        let mut ram = vec![0u8; 65536];
        ram[0] = 0x90;
        ram[1] = 0x90;
        ram[2] = 0; // the first oscillator stops on its second scan
        ram[0x100] = 0x70;
        ram[0x101] = 0x70;
        ram[0x102] = 0;
        let mut doc = Doc::default();
        // Only oscillator 0 is scanned (the register's reset value), so the partner just changes state.
        for n in 0..2u8 {
            doc.write(0x20 + n, 0x02);
            doc.write(0x40 + n, 0xFF);
            doc.write(0xC0 + n, 0x00);
        }
        doc.write(0x80, 0x00);
        doc.write(0x81, 0x01); // partner reads from $0100
        doc.write(0xA0, 0b0000_0110); // swap, running
        doc.write(0xA1, 0b0000_0111); // swap, halted
        let t = doc.next_scan;
        doc.advance(t, &ram); // one scan
        assert_eq!(doc.read(0xA0) & CTL_HALT, 0, "first still going");
        doc.advance(t + doc.scan_ticks() * 6, &ram);
        assert_ne!(doc.read(0xA0) & CTL_HALT, 0, "first finished");
        assert_eq!(doc.read(0xA1) & CTL_HALT, 0, "partner started");
    }

    #[test]
    fn output_sample_follows_the_waveform_and_volume() {
        let (mut doc, mut ram) = doc_with_table(&[0xC0; 256], 0b0000_0000);
        ram[..256].fill(0xC0);
        doc.write(0xE1, 2);
        doc.advance(2_000_000, &ram);
        let s = doc.take_samples();
        assert!(!s.is_empty());
        let last = *s.last().unwrap();
        let expect = (0xC0 as f32 - 128.0) * 255.0 / (128.0 * 255.0 * MIX_DIVISOR);
        assert!((last - expect).abs() < 1e-3, "{last} vs {expect}");
        doc.write(0x40, 0x00);
        doc.advance(4_000_000, &ram);
        assert_eq!(*doc.take_samples().last().unwrap(), 0.0);
    }

    #[test]
    fn the_scan_rate_depends_on_the_enable_register() {
        let mut d = Doc::default();
        d.write(0xE1, 62);
        assert_eq!(
            d.scan_ticks(),
            34 * SLOT_TICKS,
            "32 active + 2 refresh slots (datasheet)"
        );
        d.write(0xE1, 2);
        assert_eq!(d.scan_ticks(), 4 * SLOT_TICKS);
        d.write(0xE1, 0);
        assert_eq!(
            d.scan_ticks(),
            3 * SLOT_TICKS,
            "one oscillator is always enabled"
        );
        let mut d = Doc::default();
        d.write(0xE1, 0x3E);
        let hz = 14_318_182.0 / d.scan_ticks() as f64;
        assert!((hz - 26_320.0).abs() < 100.0, "{hz}");
    }

    /// A free-running oscillator with a 256-byte table and its interrupt enabled is a timer: the
    /// "Modulae" demo uses frequency `$00FA` with 31 oscillators enabled (register `$3C`) as its 51.7 Hz
    /// tick (the recording of the real machine has a 2.8% slower tempo than the 53.3 Hz we first had). One wrap is 2^17 / 250 scans.
    #[test]
    fn a_free_running_oscillator_is_a_timer_at_the_expected_rate() {
        let table = vec![0x81u8; 256];
        let (mut doc, ram) = doc_with_table(&table, 0b0000_1000); // free-run, IE, running
        doc.write(0x00, 0xFA);
        doc.write(0x20, 0x00);
        doc.write(0xE1, 0x3C); // 31 oscillators
        assert_eq!(doc.read(0xE1) & 0x3E, 0x3C);
        let one_second = crate::machine::clock::MASTER_HZ as u64;
        let mut interrupts = 0;
        let mut t = 0;
        while t < one_second {
            t += 20_000;
            doc.advance(t, &ram);
            while doc.irq() {
                assert_eq!(doc.read(0xE0), 0x41, "oscillator 0, bit 6 set, bit 7 clear");
                interrupts += 1;
            }
        }
        // 894,886 slots a second / 33 slots a scan / (2^17 / 250 scans a wrap) is 51.7 a second.
        assert!(
            (51..=52).contains(&interrupts),
            "{interrupts} interrupts in a second"
        );
    }

    #[test]
    fn the_interrupt_register_keeps_the_oscillator_number_after_it_is_read() {
        let table = vec![0x81u8; 256];
        let (mut doc, ram) = doc_with_table(&table, 0b0000_1000);
        assert_eq!(doc.read(0xE0), 0xFF, "nothing yet");
        scans(&mut doc, &ram, 300);
        assert!(doc.irq());
        assert_eq!(doc.read(0xE0), 0x41, "oscillator 0, IRQ line low");
        assert!(!doc.irq(), "reading clears the request");
        assert_eq!(
            doc.read(0xE0),
            0xC1,
            "still oscillator 0, IRQ line now high"
        );
    }

    #[test]
    fn reading_the_interrupt_register_flushes_events_held_for_a_disabled_interrupt() {
        let (mut doc, ram) = doc_with_table(&[0x90, 0x00], 0b0000_0010); // IE clear, one-shot
        scans(&mut doc, &ram, 4);
        let _ = doc.read(0xE0);
        let control = doc.read(0xA0);
        doc.write(0xA0, control | CTL_IE);
        assert!(!doc.irq(), "the held event was flushed by the read");
    }

    #[test]
    fn each_register_range_reaches_its_own_field_of_its_own_oscillator() {
        let mut d = Doc::default();
        let osc = [0u8, 1, 30, 31];
        for &n in &osc {
            d.write(n, 0x10 + n);
            d.write(0x20 + n, 0x20 + n);
            d.write(0x40 + n, 0x30 + n);
            d.write(0x80 + n, 0x40 + n);
            d.write(0xA0 + n, 0x0C);
            d.write(0xC0 + n, 0xFF);
            d.osc[usize::from(n)].data = 0x55;
            d.write(0x60 + n, 0x99);
        }
        for &n in &osc {
            assert_eq!(d.read(n), 0x10 + n, "freq lo {n}");
            assert_eq!(d.read(0x20 + n), 0x20 + n, "freq hi {n}");
            assert_eq!(d.read(0x40 + n), 0x30 + n, "volume {n}");
            assert_eq!(d.read(0x60 + n), 0x55, "data is read-only {n}");
            assert_eq!(d.read(0x80 + n), 0x40 + n, "pointer {n}");
            assert_eq!(d.read(0xA0 + n), 0x0C, "control {n}");
            assert_eq!(d.read(0xC0 + n), 0xFF, "size/resolution {n}");
        }
        assert_eq!(d.osc[31].size_res, 0x7F);
        d.write(0xE1, 0xFF);
        assert_eq!(d.read(0xE1), 0xFF);
        d.write(0xE1, 0x0A);
        assert_eq!(d.read(0xE1), 0xCB);
        assert_eq!(d.active(), 6);
        assert_eq!(d.read(0xE2), 0x80, "the converter reads mid-scale");
        d.write(0xE2, 0x12);
        assert_eq!(d.read(0xE2), 0x80);
        assert_eq!(d.read(0xE3), 0xFF);
        assert_eq!(d.read(0xFF), 0xFF);
    }

    #[test]
    fn control_bits_give_the_mode_and_halt_state() {
        let mode = |control: u8| {
            Osc {
                control,
                ..Osc::default()
            }
            .mode()
        };
        assert_eq!(mode(0x00), Mode::FreeRun);
        assert_eq!(mode(0x02), Mode::OneShot);
        assert_eq!(mode(0x04), Mode::SyncAm);
        assert_eq!(mode(0x06), Mode::Swap);
        assert_eq!(mode(0xF9), Mode::FreeRun, "other bits do not count");
        assert!(
            Osc {
                control: 1,
                ..Osc::default()
            }
            .halted()
        );
        assert!(
            !Osc {
                control: 0xFE,
                ..Osc::default()
            }
            .halted()
        );
    }

    #[test]
    fn table_size_resolution_and_wrap_bit_come_from_the_size_register() {
        let o = |size_res: u8| Osc {
            size_res,
            ..Osc::default()
        };
        assert_eq!(o(0b0_000_000).table_bits(), 8);
        assert_eq!(o(0b0_101_000).table_bits(), 13);
        assert_eq!(o(0b0_111_111).table_bits(), 15);
        assert_eq!(
            (o(0b0_000_000).wrap_bit(), o(0b0_000_101).wrap_bit()),
            (17, 22)
        );
        // Bank 1, an 11-bit table at resolution 2, pointer $AB: offset, base and bank are joined.
        let mut osc = o(0b1_011_010);
        osc.pointer = 0xAB;
        osc.acc = 0x12_3456;
        assert_eq!(osc.address(), 0x1_AA34);
        osc.size_res = 0b0_011_010;
        assert_eq!(osc.address(), 0xAA34, "bank 0");
    }

    #[test]
    fn the_interrupt_register_reports_the_first_enabled_pending_oscillator() {
        let mut d = Doc::default();
        assert_eq!(d.read(0xE0), 0xFF, "idle: bit 7 high, number 31");
        d.osc[5].control = 0x00; // interrupt disabled
        d.osc[7].control = CTL_IE;
        d.pending.extend([5, 7]);
        assert!(d.irq());
        assert_eq!(
            d.read(0xE0),
            0x41 | 7 << 1,
            "5 is skipped, 7 is reported and cleared"
        );
        assert!(!d.irq(), "5 is held but disabled");
        assert_eq!(d.pending.len(), 1);
        // Nothing enabled: the held event is discarded, the last number stays.
        assert_eq!(d.read(0xE0), 0xC1 | 7 << 1);
        assert!(d.pending.is_empty());
    }

    #[test]
    fn a_scan_reports_each_oscillators_output_and_the_mix_follows() {
        let (mut d, mut ram) = doc_with_table(&[0x90, 0x70, 0x90, 0x70], 0x00);
        ram[0] = 0x90;
        scans(&mut d, &ram, 1);
        let want = (0x70 - 128) * 0xFF; // the accumulator moves before the sample is read: entry 1
        assert_eq!(d.outputs()[0], want);
        assert!(d.outputs()[1..].iter().all(|&o| o == 0));
        let full = want as f32 / (128.0 * 255.0 * MIX_DIVISOR);
        assert!((d.mix() - full).abs() < 1e-7, "mix at full master volume");
        d.master = 0;
        assert_eq!(d.mix(), 0.0, "master volume scales the mix");
        d.master = 5;
        assert!((d.mix() - full * 5.0 / 15.0).abs() < 1e-7);
    }

    #[test]
    fn the_sample_queue_is_trimmed_to_half_when_it_passes_its_limit() {
        let ram = vec![0u8; 65536];
        for (before, after) in [
            (MAX_QUEUED - 1, MAX_QUEUED),
            (MAX_QUEUED, MAX_QUEUED + 1 - MAX_QUEUED / 2),
        ] {
            let mut d = Doc {
                samples: vec![0.0; before],
                left: vec![0.0; before],
                right: vec![0.0; before],
                next_scan: u64::MAX, // only the output sample is due
                ..Doc::default()
            };
            d.advance(d.next_out, &ram);
            assert_eq!(d.samples.len(), after, "from {before}");
            assert_eq!((d.left.len(), d.right.len()), (after, after));
        }
    }

    #[test]
    fn an_odd_oscillator_in_am_mode_is_scaled_by_its_even_partners_sample() {
        let mut d = Doc::default();
        let mut ram = vec![0u8; 65536];
        ram[0] = 0x90;
        d.write(0x80 + 3, 0); // pointer 0
        d.write(0xC0 + 3, 0);
        d.osc[3].control = 0x04; // sync/AM, running
        d.osc[3].volume = 200;
        d.osc[2].data = 10;
        d.osc[4].data = 3;
        d.step(3, &ram);
        assert_eq!(
            d.osc[3].out,
            (0x90 - 128) * 10,
            "amplitude from oscillator 2's data"
        );
        // An even oscillator in the same mode uses its own volume.
        d.osc[2].control = 0x04;
        d.osc[2].volume = 7;
        d.osc[2].acc = 0;
        d.step(2, &ram);
        assert_eq!(d.osc[2].out, (0x90 - 128) * 7);
    }

    #[test]
    fn a_table_wrap_is_noticed_only_when_the_carry_crosses_the_wrap_bit() {
        let mut d = Doc::default();
        let mut ram = vec![0u8; 65536];
        ram[..256].fill(0x90);
        d.osc[0].control = 0x00; // free run
        d.osc[0].freq_hi = 0x02; // +512 per scan
        d.osc[0].acc = 0x1_FC00; // 0x1FC00 + 0x200 = 0x1FE00: no carry into bit 17
        d.step(0, &ram);
        assert!(d.pending.is_empty());
        d.osc[0].acc = 0x1_FE00; // + 0x200 = 0x20000: carries into bit 17
        d.step(0, &ram);
        assert_eq!(d.pending.iter().copied().collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn sync_mode_restarts_the_odd_partner_only_from_the_even_oscillator() {
        let mut ram = vec![0u8; 65536];
        ram[..256].fill(0x90);
        let mut d = Doc::default();
        for n in [2, 3, 4] {
            d.osc[n].control = 0x04;
            d.osc[n].freq_hi = 0x02;
            d.osc[n].acc = 0x1_FE00;
        }
        d.step(2, &ram); // even: wraps, restarts itself and oscillator 3
        assert_eq!((d.osc[2].acc, d.osc[3].acc, d.osc[4].acc), (0, 0, 0x1_FE00));
        assert!(d.pending.contains(&2));
        d.osc[3].acc = 0x1_FE00;
        d.osc[2].acc = 0x1_F000;
        d.step(3, &ram); // odd: raises its interrupt but restarts nothing
        assert_eq!((d.osc[2].acc, d.osc[4].acc), (0x1_F000, 0x1_FE00));
        assert!(d.pending.contains(&3));
        assert_ne!(d.osc[3].acc, 0, "an odd oscillator keeps its phase");
    }

    #[test]
    fn halting_resets_the_phase_only_in_one_shot_and_swap_and_swap_starts_the_partner() {
        let ram = vec![0u8; 65536]; // every sample is the stop marker
        for (control, resets) in [(0x00u8, false), (0x02, true), (0x04, false), (0x06, true)] {
            let mut d = Doc::default();
            d.osc[0].control = control;
            d.osc[0].acc = 0x1234;
            d.step(0, &ram);
            assert!(d.osc[0].halted(), "control {control:02X}");
            assert_eq!(d.osc[0].acc == 0, resets, "control {control:02X}");
            assert!(d.pending.contains(&0));
        }
        // Swap: the partner of 4 is 5, and the partner of 5 is 4.
        for (n, partner) in [(4usize, 5usize), (5, 4)] {
            let mut d = Doc::default();
            d.osc[n].control = 0x06;
            d.step(n, &ram);
            assert!(!d.osc[partner].halted(), "{n} starts {partner}");
            assert!(d.osc[n].halted());
        }
    }

    #[test]
    fn writing_a_control_byte_resets_the_accumulator_only_when_it_halts_with_the_mode_bit_set() {
        let acc_after = |value: u8| {
            let mut d = Doc::default();
            d.osc[4].acc = 0x1234;
            d.write(0xA4, value);
            assert_eq!(d.osc[4].control, value, "the byte is stored");
            d.osc[4].acc
        };
        assert_eq!(
            acc_after(CTL_HALT | 0b010),
            0,
            "halt with the low mode bit: reset"
        );
        assert_eq!(
            acc_after(CTL_HALT | 0b110),
            0,
            "halt with both mode bits: reset"
        );
        assert_eq!(acc_after(CTL_HALT), 0x1234, "halt, free-run mode: kept");
        assert_eq!(
            acc_after(CTL_HALT | 0b100),
            0x1234,
            "halt with only the high mode bit: kept"
        );
        assert_eq!(acc_after(0b010), 0x1234, "mode bit but not halted: kept");
        assert_eq!(acc_after(0), 0x1234, "neither: kept");
        assert_eq!(acc_after(0b100), 0x1234, "the high mode bit alone: kept");
    }

    /// A DOC with oscillators 0 and 1 both playing a constant tone, on the given channel addresses
    /// (control register bits 7-4), and the RAM they read.
    fn two_tones(channel_0: u8, channel_1: u8) -> (Doc, Vec<u8>) {
        let mut ram = vec![0u8; 65536];
        ram[..256].fill(0xC0);
        ram[256..512].fill(0xA0);
        let mut doc = Doc::default();
        doc.write(0xE1, 2); // two oscillators scanned
        for (n, (channel, page)) in [(channel_0, 0u8), (channel_1, 1u8)].into_iter().enumerate() {
            let n = n as u8;
            doc.write(0x20 + n, 0x01);
            doc.write(0x40 + n, 0xFF);
            doc.write(0x80 + n, page);
            doc.write(0xC0 + n, 0x00);
            doc.write(0xA0 + n, channel << 4); // free-run, running
        }
        (doc, ram)
    }

    #[test]
    fn a_stereo_card_sends_even_channels_left_and_odd_channels_right() {
        // Oscillator 0 on channel 0 (left), oscillator 1 on channel 1 (right), different loudness.
        let (mut doc, ram) = two_tones(0, 1);
        doc.advance(1_000_000, &ram);
        let stereo = doc.take_stereo();
        let &(l, r) = stereo.last().unwrap();
        assert!(l > 0.1 && r > 0.1, "both sides sound: {l} {r}");
        assert!(l > r * 1.5, "the left tone is the louder one: {l} {r}");
        // Moving the louder oscillator to channel 1 swaps the sides.
        let (mut doc, ram) = two_tones(1, 0);
        doc.advance(1_000_000, &ram);
        let &(l2, r2) = doc.take_stereo().last().unwrap();
        assert!((l2 - r).abs() < 1e-6 && (r2 - l).abs() < 1e-6, "{l2} {r2}");
    }

    #[test]
    fn only_the_lowest_channel_bit_picks_the_side_on_a_two_channel_card() {
        // Channels 2 and 3 fold onto 0 and 1.
        let (mut doc, ram) = two_tones(2, 3);
        doc.advance(1_000_000, &ram);
        let &(l, r) = doc.take_stereo().last().unwrap();
        let (mut ref_doc, ram) = two_tones(0, 1);
        ref_doc.advance(1_000_000, &ram);
        let &(l0, r0) = ref_doc.take_stereo().last().unwrap();
        assert_eq!((l, r), (l0, r0));
    }

    #[test]
    fn the_mono_mix_is_the_sum_of_both_sides_and_the_speaker_is_on_both() {
        let (mut doc, ram) = two_tones(0, 1);
        doc.advance(1_000_000, &ram);
        let mono = *doc.samples.last().unwrap();
        let (l, r) = (*doc.left.last().unwrap(), *doc.right.last().unwrap());
        assert!((mono - (l + r)).abs() < 1e-5, "{mono} vs {l} + {r}");
        // The speaker adds the same amount to each side.
        let (mut quiet, ram) = two_tones(0, 1);
        quiet.speaker = 0.25;
        quiet.advance(1_000_000, &ram);
        let (ql, qr) = (*quiet.left.last().unwrap(), *quiet.right.last().unwrap());
        assert!(
            (ql - l - 0.25).abs() < 1e-5 && (qr - r - 0.25).abs() < 1e-5,
            "{ql} {qr}"
        );
    }

    #[test]
    fn taking_audio_one_way_discards_the_other_form() {
        let (mut doc, ram) = two_tones(0, 1);
        doc.advance(100_000, &ram);
        assert!(!doc.take_samples().is_empty());
        assert!(doc.take_stereo().is_empty());
        doc.advance(200_000, &ram);
        assert!(!doc.take_stereo().is_empty());
        assert!(doc.take_samples().is_empty());
    }
}
