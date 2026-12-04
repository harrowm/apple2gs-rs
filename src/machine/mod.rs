//! The Apple IIGS: memory map, soft switches, timing and the CPU glue.
//!
//! [`Hw`] is everything except the CPU and implements [`m65c816::Bus`]: each bus call is one
//! CPU cycle, which first advances the machine clock by the time that cycle takes. [`Gs`] pairs
//! a CPU with an `Hw`.

pub mod adb;
pub mod clock;
pub mod debug;
pub mod doc5503;
pub mod drive35;
pub mod drive525;
mod font;
pub mod gameport;
pub mod gcr35;
pub mod gcr525;
pub mod interrupts;
mod io;
pub mod iwm;
pub mod memory;
pub mod ntsc;
pub mod rtc;
pub mod scc;
pub mod smartport;
pub mod snapshot;
pub mod sound;
pub mod switches;
pub mod video;

use m65c816::{Bus, Cpu, W65C816};
use std::collections::BTreeMap;

pub use memory::{Hw, RomError};

impl smartport::Memory for Hw {
    fn read(&self, addr: u32) -> u8 {
        self.peek(addr)
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.poke(addr, value);
    }
}

/// Which of the four disk entry points the CPU is at.
#[derive(Clone, Copy)]
struct DiskEntry {
    slot5: bool,
    smartport: bool,
}

impl Hw {
    fn prodos_call(&mut self, regs: &mut smartport::CallRegs) {
        let mut sp = std::mem::take(&mut self.smartport);
        sp.prodos_call(self, regs);
        self.smartport = sp;
    }

    fn smartport_call(
        &mut self,
        regs: &mut smartport::CallRegs,
        inline: u32,
        enumerates: bool,
    ) -> u32 {
        let mut sp = std::mem::take(&mut self.smartport);
        let skip = sp.smartport_call(self, regs, inline, enumerates);
        self.smartport = sp;
        skip
    }
}

/// Which floppy drive an image went into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloppySlot {
    ThreeFive,
    /// 5.25" drive 0 or 1 (slot 6 drives 1 and 2).
    FiveTwentyFive(usize),
}

/// A whole Apple IIGS: the 65C816 and the rest of the machine.
pub struct Gs {
    pub cpu: Cpu<W65C816>,
    pub hw: Hw,
    /// The image last put in the 3.5" drive, as it was before the program ran. Some demos eject their
    /// own disk once loaded; a power cycle puts it back, as the user would.
    floppy35: Option<Vec<u8>>,
    /// The same for the two 5.25" drives: the file's bytes and its extension.
    floppy525: [Option<(Vec<u8>, String)>; 2],
}

fn bytes_and_ext(bytes: Vec<u8>, ext: String) -> (Vec<u8>, String) {
    (bytes, ext)
}

impl Gs {
    /// Build a machine from a ROM image (128 KB for ROM 01, 256 KB for ROM 03) and an amount of
    /// RAM in KB (256 or a multiple of 64; ROM 03 ships with 1024).
    pub fn new(rom: Vec<u8>, ram_kb: usize) -> Result<Gs, RomError> {
        let mut gs = Gs {
            cpu: Cpu::new(),
            hw: Hw::new(rom, ram_kb)?,
            floppy35: None,
            floppy525: [None, None],
        };
        gs.reset();
        Ok(gs)
    }

    /// Press the reset button.
    pub fn reset(&mut self) {
        self.hw.reset();
        self.cpu.reset(&mut self.hw);
    }

    /// Power-cycle with `ram_kb` of fast RAM: RAM is cleared, so the ROM does a full start-up and
    /// recounts memory. Inserted disks are kept.
    pub fn set_ram_kb(&mut self, ram_kb: usize) -> Result<(), RomError> {
        self.hw.resize_ram(ram_kb)?;
        self.power_cycle();
        Ok(())
    }

    /// Switch off and on: reset, and put the 3.5" floppy back if the program ejected it.
    pub fn power_cycle(&mut self) {
        if let Some(image) = self.floppy35.clone() {
            self.hw.iwm.insert35(0, image);
        }
        for (n, f) in self.floppy525.clone().into_iter().enumerate() {
            if let Some((bytes, ext)) = f
                && let Ok(disk) = gcr525::parse_image(&bytes, &ext)
            {
                self.hw.iwm.insert525(n, disk);
            }
        }
        self.reset();
    }

    /// Run one instruction; returns its length in CPU cycles.
    pub fn step(&mut self) -> u64 {
        if self.hw.smartport.present()
            && let Some(entry) = self.at_disk_entry()
        {
            return self.disk_call(entry);
        }
        let cycles = self.cpu.step(&mut self.hw);
        self.hw.raster_to(self.hw.time);
        cycles
    }

    /// Insert a disk image (raw ProDOS-order blocks, or a ProDOS-order 2IMG) as the next slot-7 unit.
    pub fn insert_disk(
        &mut self,
        path: &std::path::Path,
        writable: bool,
    ) -> Result<(), smartport::ImageError> {
        self.hw.smartport.load(path, writable)
    }

    /// Put a 400K/800K block image in 3.5" drive 1 of the IWM (read-only for now), so the ROM's own
    /// driver reads it. Call before reset.
    pub fn insert_disk35(&mut self, path: &std::path::Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let data = smartport::parse_image(bytes).map_err(|e| format!("{e:?}"))?;
        let len = data.len();
        if self.hw.iwm.insert35(0, data.clone()) {
            self.floppy35 = Some(data);
            Ok(())
        } else {
            Err(format!("{len} bytes is not a 400K or 800K disk"))
        }
    }

    /// Put a 5.25" disk image (`.dsk`, `.do`, `.po`, `.nib` or `.woz`) in slot-6 drive `drive` (0 or 1).
    pub fn insert_disk525(&mut self, path: &std::path::Path, drive: usize) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let ext = path
            .extension()
            .map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
        let disk = gcr525::parse_image(&bytes, &ext)?;
        self.hw.iwm.insert525(drive, disk);
        self.floppy525[drive & 1] = Some(bytes_and_ext(bytes, ext));
        Ok(())
    }

    /// Put a floppy image in the first free drive of the right kind: 140K/WOZ/NIB images go in a
    /// 5.25" drive, 400K/800K images in the 3.5" drive.
    pub fn insert_floppy(&mut self, path: &std::path::Path) -> Result<FloppySlot, String> {
        let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        let woz = std::fs::read(path)
            .map(|b| b.starts_with(b"WOZ"))
            .unwrap_or(false);
        let is525 = woz
            || len == gcr525::DISK_BYTES as u64
            || len == gcr525::NIB_BYTES as u64
            || len == gcr525::DISK_BYTES as u64 + 64;
        if is525 {
            let drive = usize::from(self.hw.iwm.drives525[0].disk.is_some());
            self.insert_disk525(path, drive)?;
            Ok(FloppySlot::FiveTwentyFive(drive))
        } else {
            self.insert_disk35(path)?;
            Ok(FloppySlot::ThreeFive)
        }
    }

    /// Is the CPU about to execute a ProDOS or SmartPort entry point that we answer? Slot 7 is our
    /// own firmware page; slot 5 is the ROM's built-in 3.5" firmware, whose entries we take over
    /// before the ROM code can reach the IWM (which is not emulated).
    fn at_disk_entry(&self) -> Option<DiskEntry> {
        let r = &self.cpu.regs;
        if r.pbr != 0 {
            return None;
        }
        let target = self.hw.map(r.pc24(), false);
        let (slot5, smartport) = match r.pc {
            smartport::PRODOS_ENTRY => (false, false),
            smartport::SMARTPORT_ENTRY => (false, true),
            smartport::SLOT5_PRODOS_ENTRY => (true, false),
            smartport::SLOT5_SMARTPORT_ENTRY => (true, true),
            _ => return None,
        };
        let present = if slot5 {
            // With a real 3.5" disk in the IWM the ROM's own driver does the work.
            !self.hw.iwm.has_disk35() && matches!(target, memory::Target::Rom { .. })
        } else {
            matches!(target, memory::Target::CardRom(_))
        };
        present.then_some(DiskEntry { slot5, smartport })
    }

    /// Perform a ProDOS or SmartPort call for the firmware stub, then return from it as its `RTS` would.
    fn disk_call(&mut self, entry: DiskEntry) -> u64 {
        use m65c816::flags::CARRY;
        let smartport_call = entry.smartport;
        let r = &self.cpu.regs;
        let mut call = smartport::CallRegs {
            a: r.a,
            x: r.x,
            y: r.y,
            carry: false,
        };
        // JSR pushed the address of its last byte; RTS resumes one past it.
        let sp = r.s;
        let ret = u16::from(self.hw.peek(u32::from(sp.wrapping_add(1))))
            | u16::from(self.hw.peek(u32::from(sp.wrapping_add(2)))) << 8;
        let inline = u32::from(ret.wrapping_add(1));
        let mut resume = inline;
        if std::env::var_os("DISK_TRACE").is_some() {
            let h = &self.hw;
            if smartport_call {
                let list = u32::from(h.peek(inline + 1)) | u32::from(h.peek(inline + 2)) << 8;
                eprintln!(
                    "SMARTPORT cmd={:02X} list={list:04X} unit={:02X} from {:02X}:{:04X} a={:04X} list {:02X?})",
                    h.peek(inline),
                    h.peek(list + 1),
                    r.pbr,
                    ret,
                    r.a,
                    (0..12).map(|i| h.peek(list + i)).collect::<Vec<_>>()
                );
            } else {
                eprintln!(
                    "PRODOS cmd={} unit={:02X} buf={:02X}{:02X} blk={:02X}{:02X} from {:02X}:{:04X}",
                    h.peek(0x42),
                    h.peek(0x43),
                    h.peek(0x45),
                    h.peek(0x44),
                    h.peek(0x47),
                    h.peek(0x46),
                    r.pbr,
                    ret
                );
            }
        }
        if smartport_call {
            resume += self.hw.smartport_call(&mut call, inline, !entry.slot5);
        } else {
            self.hw.prodos_call(&mut call);
        }
        let r = &mut self.cpu.regs;
        r.a = call.a;
        r.x = call.x;
        r.y = call.y;
        r.set_flag(CARRY, call.carry);
        r.s = sp.wrapping_add(2);
        r.pc = resume as u16;
        // A disk call takes a little while.
        self.hw.time += 2_000;
        20
    }

    /// Run until the machine clock has advanced at least `ticks` 14M ticks.
    pub fn run_ticks(&mut self, ticks: u64) {
        let end = self.hw.time + ticks;
        while self.hw.time < end {
            self.step();
        }
    }

    /// Take the audio produced so far: mono samples at 48 kHz, -1.0 to 1.0.
    pub fn take_audio(&mut self) -> Vec<f32> {
        self.hw.sound.advance(self.hw.time);
        self.hw.sound.take_samples()
    }

    /// Unknown or unimplemented I/O touched so far: address -> (reads, writes). Handy during bring-up.
    pub fn unknown_io(&self) -> &BTreeMap<u16, (u64, u64)> {
        &self.hw.unknown_io
    }
}

impl Bus for Hw {
    fn read(&mut self, addr: u32) -> u8 {
        self.cpu_read(addr)
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.cpu_write(addr, value);
    }

    fn read_vector(&mut self, addr: u32) -> u8 {
        self.cpu_read_vector(addr)
    }

    /// An internal cycle: no bus access, but time still passes.
    fn idle(&mut self, _addr: u32) {
        self.charge_internal();
    }

    fn idle_write_locked(&mut self, _addr: u32, _value: u8) {
        self.charge_internal();
    }

    fn irq_asserted(&mut self) -> bool {
        self.irq_line()
    }

    fn take_nmi_edge(&mut self) -> bool {
        false
    }
}
