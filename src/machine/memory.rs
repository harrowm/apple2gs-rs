//! The memory map: fast RAM, slow (Mega II) RAM, ROM and the Apple II bank switching.
//!
//! Where an address goes depends on its bank:
//!
//! | Banks | What |
//! |---|---|
//! | `$00`-`$0F` (ROM 03, 1 MB) | fast RAM. Banks `$00`/`$01` also carry the Apple II view: I/O, language card, aux switches |
//! | `$E0`/`$E1` | slow RAM owned by the Mega II: the same Apple II view, and the video buffers |
//! | `$FC`-`$FF` (ROM 03) or `$FE`-`$FF` (ROM 01) | ROM |
//! | anything else | nothing: reads return whatever was last on the data bus |
//!
//! "Main" and "auxiliary" in Apple II terms are banks `$00` and `$01` (or `$E0` and `$E1`). The
//! RAMRD/RAMWRT/ALTZP/80STORE switches redirect *accesses to banks `$00` and `$E0`* to the aux
//! bank; accesses to `$01` and `$E1` always mean exactly that bank.

use super::clock;
use super::switches::{Shadow, Switches};
use std::collections::BTreeMap;

/// Why a machine could not be built.
#[derive(Debug, PartialEq, Eq)]
pub enum RomError {
    /// ROMs are 128 KB (ROM 01) or 256 KB (ROM 03).
    BadRomSize(usize),
    /// RAM must be 256 KB or a multiple of 64 KB up to 8 MB.
    BadRamSize(usize),
}

impl std::fmt::Display for RomError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RomError::BadRomSize(n) => write!(f, "ROM must be 128 KB or 256 KB, not {n} bytes"),
            RomError::BadRamSize(n) => {
                write!(f, "RAM must be 256 KB to 8 MB in 64 KB steps, not {n} KB")
            }
        }
    }
}

impl std::error::Error for RomError {}

/// What a 24-bit address resolves to for one access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A byte of fast RAM; `shadow` is the slow-RAM byte a *write* is copied to.
    Fast { index: usize, shadow: Option<usize> },
    /// A byte of slow (Mega II) RAM.
    Slow(usize),
    /// A byte of ROM; `slow` if it is in the Mega II's slot-ROM window.
    Rom { index: usize, slow: bool },
    /// A byte of a slot card's ROM (read-only; the value is looked up when the address is resolved).
    CardRom(u8),
    /// `$C000-$C0FF` of the Apple II view.
    Io,
    /// Nothing there (a write is lost, a read is the floating bus). `slow` for the slot window.
    Open { slow: bool },
}

/// The IIGS minus its CPU.
pub struct Hw {
    pub(crate) fast_ram: Vec<u8>,
    pub(crate) slow_ram: Vec<u8>,
    pub(crate) rom: Vec<u8>,
    /// First bank number the ROM occupies (`$FC` for 256 KB, `$FE` for 128 KB).
    pub(crate) rom_first_bank: usize,
    pub sw: Switches,
    pub shadow: Shadow,
    /// Super Hi-Res lines drawn as the beam passes (see `video.rs`); created on first use.
    pub(crate) raster: Option<Box<super::video::ShrRaster>>,
    /// Time at which the next fast-RAM refresh cycle is due (see `charge_ram`).
    pub refresh_due: u64,
    /// Speed register (`$C036`): bit 7 fast, bit 6 power-on, bit 4 shadow all banks, bits 3:0 slot speed.
    pub speed: u8,
    /// Slot ROM select (`$C02D`): bit n set means slot n's card ROM (clear: internal ROM).
    pub slot_reg: u8,
    /// NEWVIDEO (`$C029`).
    pub newvideo: u8,
    /// Text and background colour (`$C022`).
    pub tbcolor: u8,
    /// Monochrome control (`$C021`): bit 7 turns colour off.
    pub monocolor: u8,
    /// Language select (`$C02B`): bits 7:5 language, bit 4 and 3 video standard. Stored only.
    pub langsel: u8,
    /// Border colour and clock control (`$C034`).
    pub border: u8,
    /// Master clock in 14M ticks.
    pub time: u64,
    /// The last byte seen on the data bus (what an unmapped read returns).
    pub(crate) bus_latch: u8,
    /// Unknown I/O: address -> (reads, writes).
    pub unknown_io: BTreeMap<u16, (u64, u64)>,
    /// Clock data register (`$C033`).
    pub clock_data: u8,
    pub rtc: super::rtc::Rtc,
    pub adb: super::adb::Adb,
    pub gameport: super::gameport::GamePort,
    /// Show hi-res and double hi-res as a composite monitor does (artifact colour), not as plain RGB.
    pub ntsc: bool,
    /// A user-supplied character generator; none means the built-in font.
    pub(crate) chargen: Option<Box<super::font::CharRom>>,
    pub iwm: super::iwm::Iwm,
    pub smartport: super::smartport::SmartPort,
    pub sound: super::sound::Sound,
    /// Bit n set once a program has written bank 0 address `$FFE0 + n` while it was RAM-mapped.
    /// Until then the language-card RAM vectors read as the ROM's (see decisions.md D16).
    pub scc: super::scc::Scc,
    pub irq: super::interrupts::Interrupts,
    /// When `Some`, every access to `$C0xx` is recorded here: (time, address, value, is_write).
    pub io_trace: Option<Vec<(u64, u16, u8, bool)>>,
    /// Debug: CPU accesses to addresses where nothing is mapped, as (address, is_write, value).
    pub open_trace: Option<Vec<(u32, bool, u8)>>,
}

impl Hw {
    pub fn new(rom: Vec<u8>, ram_kb: usize) -> Result<Hw, RomError> {
        let rom_banks = match rom.len() {
            0x20000 => 2,
            0x40000 => 4,
            n => return Err(RomError::BadRomSize(n)),
        };
        if !(256..=8192).contains(&ram_kb) || ram_kb % 64 != 0 {
            return Err(RomError::BadRamSize(ram_kb));
        }
        let mut hw = Hw {
            fast_ram: vec![0; ram_kb * 1024],
            slow_ram: vec![0; 128 * 1024],
            rom,
            rom_first_bank: 0x100 - rom_banks,
            sw: Switches::reset(),
            shadow: Shadow(0),
            speed: 0x80,
            slot_reg: 0,
            newvideo: 0,
            tbcolor: 0,
            border: 0,
            monocolor: 0,
            langsel: 0,
            raster: None,
            refresh_due: Self::REFRESH_TICKS,
            time: 0,
            bus_latch: 0,
            unknown_io: BTreeMap::new(),
            clock_data: 0,
            rtc: super::rtc::Rtc::default(),
            adb: super::adb::Adb::default(),
            gameport: super::gameport::GamePort::default(),
            ntsc: false,
            chargen: None,
            iwm: super::iwm::Iwm::default(),
            smartport: super::smartport::SmartPort::default(),
            sound: super::sound::Sound::default(),
            scc: super::scc::Scc::default(),
            irq: super::interrupts::Interrupts::default(),
            io_trace: None,
            open_trace: None,
        };
        hw.reset();
        Ok(hw)
    }

    /// Reset the soft switches (RAM and the clock are untouched).
    pub fn reset(&mut self) {
        self.sw = Switches::reset();
        self.shadow = Shadow(0);
        self.speed = (self.speed & 0x40) | 0x80;
        self.slot_reg = 0;
        self.newvideo = 0;
        self.iwm.reset();
        self.raster = None;
    }

    /// Fast RAM size in KB.
    pub fn ram_kb(&self) -> usize {
        self.fast_ram.len() / 1024
    }

    /// Change the fast RAM size and clear all RAM, as a power cycle with a different memory card
    /// would. The size must be a multiple of 64 KB between 256 KB and 8 MB.
    pub fn resize_ram(&mut self, ram_kb: usize) -> Result<(), RomError> {
        if !(256..=8192).contains(&ram_kb) || ram_kb % 64 != 0 {
            return Err(RomError::BadRamSize(ram_kb));
        }
        self.fast_ram.clear();
        self.fast_ram.resize(ram_kb * 1024, 0);
        self.slow_ram.fill(0);
        Ok(())
    }

    /// Is the CPU running fast (2.8 MHz)?
    pub fn cpu_fast(&self) -> bool {
        self.speed & 0x80 != 0 && !self.disk_slows_cpu()
    }

    /// While a drive motor is on, the machine drops to 1 MHz if the speed register's bit for that
    /// slot is set: bit 1 for slot 5 (the 3.5" drives), bit 2 for slot 6 (the 5.25" drives). DOS
    /// counts cycles in its write loop, so it needs this. The ROM sets bit 2 only. *(verify)*
    fn disk_slows_cpu(&self) -> bool {
        match self.iwm.motor_on_for() {
            Some(true) => self.speed & 0x02 != 0,
            Some(false) => self.speed & 0x04 != 0,
            None => false,
        }
    }

    fn fast_banks(&self) -> usize {
        self.fast_ram.len() >> 16
    }

    /// The index of `addr` in the top ROM bank (`$FF`), where the Apple II firmware lives.
    fn apple_rom_index(&self, addr: u16) -> usize {
        self.rom.len() - 0x10000 + addr as usize
    }

    /// Resolve a 24-bit address for a read or a write.
    pub(crate) fn map(&self, addr: u32, write: bool) -> Target {
        let bank = (addr >> 16) as usize;
        let lo = addr as u16;
        match bank {
            0x00 | 0x01 => self.map_apple_view(bank, lo, write, false),
            0xE0 | 0xE1 => self.map_apple_view(bank & 1, lo, write, true),
            b if b >= self.rom_first_bank => Target::Rom {
                index: ((b - self.rom_first_bank) << 16) | lo as usize,
                slow: false,
            },
            b if b < self.fast_banks() => Target::Fast {
                index: addr as usize,
                shadow: None,
            },
            _ => Target::Open { slow: false },
        }
    }

    /// Banks `$00`/`$01` (fast) and `$E0`/`$E1` (slow): the Apple II memory model.
    ///
    /// `view` is 0 for main (`$00`/`$E0`) or 1 for aux (`$01`/`$E1`).
    fn map_apple_view(&self, view: usize, addr: u16, write: bool, slow_side: bool) -> Target {
        let sw = &self.sw;
        let ram = |phys: usize, a: u16| -> Target {
            let index = (phys << 16) | a as usize;
            if slow_side {
                Target::Slow(index)
            } else {
                let shadow = (write && self.shadow.shadows(phys, a)).then_some(index);
                Target::Fast { index, shadow }
            }
        };
        // Only the main view obeys the aux switches.
        let pick = |aux: bool| if view == 0 { aux as usize } else { 1 };
        let apple_io = slow_side || !self.shadow.iolc_inhibited();

        match addr {
            0x0000..=0x01FF => ram(pick(sw.altzp), addr),
            0x0200..=0xBFFF => {
                let text_page = (0x0400..=0x07FF).contains(&addr);
                let hires_page = sw.hires && (0x2000..=0x3FFF).contains(&addr);
                let aux = if sw.store80 && (text_page || hires_page) {
                    sw.page2
                } else if write {
                    sw.ramwrt
                } else {
                    sw.ramrd
                };
                ram(pick(aux), addr)
            }
            0xC000..=0xFFFF if !apple_io => ram(view, addr),
            0xC000..=0xC0FF => Target::Io,
            0xC100..=0xCFFF => self.map_slot_window(addr),
            0xD000..=0xFFFF => {
                let phys = pick(sw.altzp);
                let use_ram = if write {
                    sw.lc_write_ram
                } else {
                    sw.lc_read_ram
                };
                if use_ram {
                    // Bank 1 of $D000 sits at $D000; bank 2 hides under the I/O window at $C000.
                    let a = if addr < 0xE000 && sw.lc_bank2 {
                        addr - 0x1000
                    } else {
                        addr
                    };
                    ram(phys, a)
                } else if write {
                    Target::Open { slow: false }
                } else {
                    Target::Rom {
                        index: self.apple_rom_index(addr),
                        slow: false,
                    }
                }
            }
        }
    }

    /// `$C100-$CFFF`: internal ROM, or a card's ROM (there are no cards yet).
    fn map_slot_window(&self, addr: u16) -> Target {
        let internal = if addr >= 0xC800 {
            self.sw.intcxrom || self.sw.intc8rom
        } else {
            let slot = (addr >> 8) & 7;
            self.sw.intcxrom
                || if slot == 3 {
                    !self.sw.slotc3rom
                } else {
                    self.slot_reg & (1 << slot) == 0
                }
        };
        if internal {
            Target::Rom {
                index: self.apple_rom_index(addr),
                slow: true,
            }
        } else if (0xC700..0xC800).contains(&addr) && self.smartport.present() {
            Target::CardRom(super::smartport::SmartPort::firmware()[(addr & 0xFF) as usize])
        } else {
            Target::Open { slow: true }
        }
    }

    /// Advance the clock for a bus cycle whose target is slow or fast.
    fn charge(&mut self, slow: bool) {
        self.time = if slow || !self.cpu_fast() {
            clock::slow_access_end(self.time)
        } else {
            self.time + clock::FAST_CYCLE
        };
    }

    /// Ticks between the FPI's RAM refresh cycles in fast mode (about 3.5 microseconds).
    const REFRESH_TICKS: u64 = 50;

    /// Charge a CPU bus cycle. In fast mode a cycle that uses fast RAM may first have to wait for a
    /// refresh cycle, which takes one fast cycle; ROM cycles overlap refresh, and in slow mode it
    /// happens in an unused part of the cycle. Together that costs fast-RAM programs about 9%
    /// (the Hardware Reference says about 8%).
    fn charge_access(&mut self, slow: bool, fast_ram: bool) {
        if self.time >= self.refresh_due {
            if fast_ram && !slow && self.cpu_fast() {
                self.time += clock::FAST_CYCLE;
                self.refresh_due = self.time + Self::REFRESH_TICKS - clock::FAST_CYCLE;
            } else {
                // The refresh happens alongside this ROM or slow-clock cycle, for free.
                self.refresh_due = self.time + Self::REFRESH_TICKS;
            }
        }
        self.charge(slow);
    }

    /// A cycle with no bus access (fast, or one slow cycle in slow mode).
    pub(crate) fn charge_internal(&mut self) {
        self.charge_access(false, true);
    }

    /// An interrupt-vector fetch (VPB low): always answered by the ROM, even when language-card RAM
    /// is mapped over `$FFE0-$FFFF`, so an interrupt that arrives while a program is still copying its
    /// own image there goes to the firmware handler. Ordinary reads of those bytes see the RAM.
    pub(crate) fn cpu_read_vector(&mut self, addr: u32) -> u8 {
        let value = self.rom[self.rom.len() - 0x10000 + (addr as usize & 0xFFFF)];
        self.charge(false);
        self.bus_latch = value;
        value
    }

    pub(crate) fn cpu_read(&mut self, addr: u32) -> u8 {
        let addr = addr & 0xFF_FFFF;
        let target = self.map(addr, false);
        let slow = matches!(
            target,
            Target::Slow(_)
                | Target::Io
                | Target::CardRom(_)
                | Target::Rom { slow: true, .. }
                | Target::Open { slow: true }
        );
        self.charge_access(slow, matches!(target, Target::Fast { shadow: None, .. }));
        let value = match target {
            Target::Fast { index, .. } => self.fast_ram[index],
            Target::Slow(index) => self.slow_ram[index],
            Target::Rom { index, .. } => self.rom[index],
            Target::CardRom(v) => v,
            Target::Io => {
                let v = self.io_read(addr as u16);
                if let Some(t) = &mut self.io_trace {
                    t.push((self.time, addr as u16, v, false));
                }
                v
            }
            Target::Open { .. } => {
                if let Some(t) = &mut self.open_trace {
                    t.push((addr, false, self.bus_latch));
                }
                self.bus_latch
            }
        };
        self.after_slot_window_access(addr);
        self.bus_latch = value;
        value
    }

    pub(crate) fn cpu_write(&mut self, addr: u32, value: u8) {
        let addr = addr & 0xFF_FFFF;
        let target = self.map(addr, true);
        let slow = matches!(
            target,
            Target::Slow(_)
                | Target::Io
                | Target::CardRom(_)
                | Target::Rom { slow: true, .. }
                | Target::Open { slow: true }
        ) || matches!(
            target,
            Target::Fast {
                shadow: Some(_),
                ..
            }
        );
        self.charge_access(slow, matches!(target, Target::Fast { shadow: None, .. }));
        self.bus_latch = value;
        // A write into the Super Hi-Res area: draw what the beam has passed so far first.
        let shr_index = match target {
            Target::Fast { shadow, .. } => shadow,
            Target::Slow(index) => Some(index),
            _ => None,
        };
        if let Some(i) = shr_index
            && (0x1_2000..0x1_A000).contains(&i)
            && self.newvideo & 0x80 != 0
        {
            self.raster_to(self.time);
        }
        match target {
            Target::Fast { index, shadow } => {
                self.fast_ram[index] = value;
                if let Some(s) = shadow {
                    self.slow_ram[s] = value;
                }
            }
            Target::Slow(index) => self.slow_ram[index] = value,
            Target::Io => {
                if let Some(t) = &mut self.io_trace {
                    t.push((self.time, addr as u16, value, true));
                }
                self.io_write(addr as u16, value)
            }
            Target::Open { .. } => {
                if let Some(t) = &mut self.open_trace {
                    t.push((addr, true, value));
                }
            }
            Target::Rom { .. } | Target::CardRom(_) => {}
        }
        self.after_slot_window_access(addr);
    }

    /// Touching `$C3xx` with internal 80-column firmware selects the internal `$C800` ROM until
    /// `$CFFF` is touched. Both happen on reads and writes, in the Apple II view only.
    fn after_slot_window_access(&mut self, addr: u32) {
        let bank = addr >> 16;
        if !matches!(bank, 0 | 1 | 0xE0 | 0xE1) {
            return;
        }
        match addr as u16 {
            0xC300..=0xC3FF if !self.sw.slotc3rom => self.sw.intc8rom = true,
            0xCFFF => self.sw.intc8rom = false,
            _ => {}
        }
    }

    /// Read a byte without side effects or time passing (for debuggers and tests).
    pub fn peek(&self, addr: u32) -> u8 {
        match self.map(addr & 0xFF_FFFF, false) {
            Target::Fast { index, .. } => self.fast_ram[index],
            Target::Slow(index) => self.slow_ram[index],
            Target::Rom { index, .. } => self.rom[index],
            Target::CardRom(v) => v,
            Target::Io | Target::Open { .. } => 0,
        }
    }

    /// Write a byte as the CPU would see the address, but with no time passing and no I/O effects
    /// (for DMA-like firmware emulation).
    pub fn poke(&mut self, addr: u32, value: u8) {
        match self.map(addr & 0xFF_FFFF, true) {
            Target::Fast { index, shadow } => {
                self.fast_ram[index] = value;
                if let Some(s) = shadow {
                    self.slow_ram[s] = value;
                }
            }
            Target::Slow(index) => self.slow_ram[index] = value,
            _ => {}
        }
    }

    /// A byte of physical RAM, ignoring every switch: banks `$00`-`$0F`... for fast RAM, or
    /// `$E0`/`$E1` for slow RAM. For debuggers and tests.
    pub fn peek_ram(&self, addr: u32) -> u8 {
        match addr >> 16 {
            0xE0 | 0xE1 => {
                self.slow_ram[(addr as usize & 0xFFFF) | ((addr as usize >> 16) & 1) << 16]
            }
            _ => self.fast_ram.get(addr as usize).copied().unwrap_or(0),
        }
    }

    /// The IRQ line.
    pub(crate) fn irq_line(&mut self) -> bool {
        let time = self.time;
        let slow = &self.slow_ram;
        let newvideo = self.newvideo;
        self.irq.advance(time, |line| {
            // Scan-line interrupts exist only in Super Hi-Res; the control byte for each line
            // is at $E1:9D00 and bit 6 asks for the interrupt.
            newvideo & 0x80 != 0 && slow[0x1_9D00 + line as usize] & 0x40 != 0
        });
        self.sound.advance(time);
        self.adb.set_time(time);
        self.scc.advance(time);
        self.irq.irq() || self.adb.irq() || self.sound.doc.irq() || self.scc.irq()
    }
}

impl Hw {
    /// The 40-column text page 1 as 24 lines of text, read from the Mega II's slow RAM.
    /// Inverse and flashing characters are shown as their plain ASCII.
    pub fn text_page1(&self) -> Vec<String> {
        (0..24)
            .map(|line| {
                let base = 0x400 + (line % 8) * 0x80 + (line / 8) * 0x28;
                (0..40)
                    .map(|col| text_char(self.slow_ram[base + col]))
                    .collect()
            })
            .collect()
    }
}

fn text_char(code: u8) -> char {
    match code & 0x7F {
        c @ 0x20..=0x7E => c as char,
        c @ 0x00..=0x1F => (c + 0x40) as char,
        _ => '?',
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::clock;

    #[test]
    fn a_running_disk_motor_slows_the_cpu_when_the_slot_bit_is_set() {
        let mut hw = Hw::new(vec![0; 0x40000], 1024).unwrap();
        hw.speed = 0x84; // fast, slot 6 slows
        assert!(hw.cpu_fast());
        hw.iwm.access(0x9, 0); // motor on, 5.25" drive selected
        assert!(!hw.cpu_fast(), "the 5.25-inch motor is on");
        hw.speed = 0x80;
        assert!(hw.cpu_fast(), "the slot bit is clear");
        hw.speed = 0x84;
        hw.iwm.access(0x8, 0);
        assert!(hw.cpu_fast(), "motor off again");
    }

    #[test]
    fn resizing_ram_clears_it_and_checks_the_size() {
        let mut hw = Hw::new(vec![0; 0x40000], 1024).unwrap();
        hw.fast_ram[5] = 9;
        hw.resize_ram(4096).unwrap();
        assert_eq!((hw.ram_kb(), hw.fast_ram[5]), (4096, 0));
        assert!(hw.resize_ram(100).is_err());
        assert!(hw.resize_ram(16384).is_err());
    }

    #[test]
    fn bad_sizes_are_described() {
        let Err(e) = Hw::new(vec![0; 1000], 1024) else {
            panic!()
        };
        assert!(e.to_string().contains("1000"));
        let Err(e) = Hw::new(vec![0; 0x20000], 100) else {
            panic!()
        };
        assert!(e.to_string().contains("100 KB"));
        assert!(Hw::new(vec![0; 0x20000], 1024).is_ok(), "ROM 01 is 128 KB");
    }

    fn hw() -> Hw {
        let rom: Vec<u8> = (0..0x40000u32).map(|i| (i >> 8) as u8 ^ i as u8).collect();
        Hw::new(rom, 1024).unwrap()
    }

    #[test]
    fn banks_map_to_ram_rom_or_nothing() {
        let mut h = hw();
        // Fast RAM in the low banks, ROM at the top, open bus in between, slow RAM in E0/E1.
        h.poke(0x01_1234, 0x42);
        assert_eq!(h.peek(0x01_1234), 0x42);
        assert_eq!(h.peek_ram(0x01_1234), 0x42);
        assert_eq!(h.peek(0x80_0000), 0, "open bus");
        h.poke(0x80_0000, 1);
        assert_eq!(h.peek(0xFF_0000), h.rom[0x30000]);
        h.poke(0xFF_0000, 5);
        assert_eq!(h.peek(0xFF_0000), h.rom[0x30000], "ROM ignores writes");
        h.poke(0xE1_2345, 0x99);
        assert_eq!(h.peek(0xE1_2345), 0x99);
        assert_eq!(h.peek_ram(0xE1_2345), 0x99);
        assert_eq!(h.peek_ram(0xE0_2345), 0, "bank E0 is a different byte");
        assert_eq!(h.peek_ram(0x7F_0000), 0, "beyond installed RAM");
        // Slot window and I/O read as zero without side effects.
        assert_eq!(h.peek(0xE0_C000), 0);
    }

    #[test]
    fn the_language_card_and_zero_page_switches_select_ram_or_rom() {
        let mut h = hw();
        let rom_byte = h.peek(0x00_D123);
        assert_eq!(rom_byte, h.rom[h.apple_rom_index(0xD123)]);
        // Read and write RAM in the card, bank 1 then bank 2 above $E000 sharing.
        h.io_read(0xC08B);
        h.io_read(0xC08B);
        h.poke(0x00_D123, 0xA1);
        h.poke(0x00_E123, 0xB2);
        assert_eq!(h.peek(0x00_D123), 0xA1);
        assert_eq!(h.peek(0x00_E123), 0xB2);
        h.io_read(0xC083);
        h.io_read(0xC083);
        h.poke(0x00_D123, 0xC3);
        assert_eq!(h.peek(0x00_D123), 0xC3, "bank 2 is a different byte");
        h.io_read(0xC08B);
        assert_eq!(h.peek(0x00_D123), 0xA1);
        // Write-protected RAM with ROM read: a write is lost, a read is ROM.
        h.io_read(0xC082);
        h.poke(0x00_D123, 0x11);
        assert_eq!(h.peek(0x00_D123), rom_byte);
        // Alternate zero page and stack.
        h.io_write(0xC009, 0);
        h.poke(0x00_0010, 0x77);
        h.io_write(0xC008, 0);
        assert_eq!(h.peek(0x00_0010), 0);
    }

    #[test]
    fn auxiliary_memory_switches_and_page_two_shadowing() {
        let mut h = hw();
        h.io_write(0xC005, 0); // RAMWRT
        h.poke(0x00_3000, 0x5A);
        h.io_write(0xC004, 0);
        assert_eq!(h.peek(0x00_3000), 0, "main is untouched");
        h.io_write(0xC003, 0); // RAMRD
        assert_eq!(h.peek(0x00_3000), 0x5A);
        h.io_write(0xC002, 0);
        // 80STORE with PAGE2 steers the display pages to aux.
        h.io_write(0xC001, 0);
        h.io_read(0xC055);
        h.poke(0x00_0400, 0x31);
        h.io_read(0xC054);
        assert_eq!(h.peek(0x00_0400), 0);
        h.io_write(0xC000, 0);
    }

    #[test]
    fn the_slot_window_shows_internal_rom_or_the_card_and_c3_selects_the_c8_rom() {
        let mut h = hw();
        h.io_write(0xC007, 0); // INTCXROM on
        assert_eq!(h.peek(0x00_C500), h.rom[h.apple_rom_index(0xC500)]);
        h.io_write(0xC006, 0);
        h.slot_reg = 0x20; // slot 5 is a card
        assert_eq!(h.peek(0x00_C500), 0, "no card there");
        h.cpu_read(0xC300);
        assert!(h.sw.intc8rom, "touching $C3xx claims $C800");
        h.cpu_read(0xCFFF);
        assert!(!h.sw.intc8rom);
        h.io_write(0xC00B, 0); // SLOTC3ROM
        h.cpu_read(0xC300);
        assert!(!h.sw.intc8rom);
        h.cpu_write(0xC800, 1);
        h.smartport.insert(vec![0; 512], false, None);
        h.slot_reg = 0x80;
        assert_ne!(h.peek(0x00_C7F0), 0xFF);
    }

    #[test]
    fn io_and_open_bus_accesses_can_be_traced() {
        let mut h = hw();
        h.io_trace = Some(Vec::new());
        h.open_trace = Some(Vec::new());
        h.cpu_read(0xC030);
        h.cpu_write(0xC030, 0);
        h.cpu_read(0x80_0000);
        h.cpu_write(0x80_0000, 7);
        assert_eq!(h.io_trace.as_ref().unwrap().len(), 2);
        assert_eq!(h.open_trace.as_ref().unwrap().len(), 2);
    }

    #[test]
    fn writes_to_the_shr_screen_catch_the_raster_up_and_the_text_page_reads_back() {
        let mut h = hw();
        h.io_write(0xC029, 0xC1); // SHR on, linear
        h.time = clock::TICKS_PER_LINE * 40;
        h.cpu_write(0xE1_2000, 0x11);
        assert_eq!(h.peek(0xE1_2000), 0x11);
        for (i, ch) in b"HELLO".iter().enumerate() {
            h.slow_ram[0x400 + i] = ch | 0x80;
        }
        h.slow_ram[0x405] = 0x01; // control character shown as a letter
        h.slow_ram[0x406] = 0xFF;
        let page = h.text_page1();
        assert_eq!(page.len(), 24);
        assert!(page[0].starts_with("HELLO"));
        assert_eq!(page[0].chars().nth(5), Some('A'));
        assert_eq!(page[0].chars().nth(6), Some('?'));
    }
}
