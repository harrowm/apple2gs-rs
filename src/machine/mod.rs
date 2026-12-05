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
    /// The 3.5" image's file, and where its block data starts (0, or a 2IMG header's length).
    /// Blocks the guest writes go straight to it; with no file or no permission the disk is
    /// write-protected.
    floppy35_file: Option<(std::path::PathBuf, u64)>,
    /// The same for the two 5.25" drives: the file's bytes and its extension.
    floppy525: [Option<(Vec<u8>, String)>; 2],
    /// The 5.25" images' files: written tracks go straight to them. No file or no permission, or a
    /// WOZ image, and the disk is write-protected.
    floppy525_file: [Option<std::path::PathBuf>; 2],
    /// Print each firmware-level disk call to stderr (set by the `DISK_TRACE` environment variable).
    pub disk_trace: bool,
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
            floppy35_file: None,
            floppy525: [None, None],
            floppy525_file: [None, None],
            disk_trace: std::env::var_os("DISK_TRACE").is_some(),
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
            if let Some(disk) = self.hw.iwm.drives[0].disk.as_mut() {
                disk.protected = self.floppy35_file.is_none();
            }
        }
        for (n, f) in self.floppy525.clone().into_iter().enumerate() {
            if let Some((bytes, ext)) = f
                && let Ok(disk) = gcr525::parse_image(&bytes, &ext)
            {
                self.hw.iwm.insert525(n, disk);
                if let Some(d) = self.hw.iwm.drives525[n].disk.as_mut() {
                    d.write_protected |= self.floppy525_file[n].is_none();
                }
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
        if self.hw.iwm.has_changes() {
            self.persist_floppy35();
            self.persist_floppy525();
        }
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

    /// Write the tracks the guest has just written to the 5.25" drives out to their image files, and
    /// keep the power-cycle copies in step.
    fn persist_floppy525(&mut self) {
        use std::io::{Seek, SeekFrom, Write};
        for n in 0..2 {
            let pieces = self.hw.iwm.take_changed525(n);
            if pieces.is_empty() {
                continue;
            }
            if let Some((bytes, _)) = self.floppy525[n].as_mut() {
                for (offset, data) in &pieces {
                    if let Some(dest) = bytes.get_mut(*offset..*offset + data.len()) {
                        dest.copy_from_slice(data);
                    }
                }
            }
            let result = (|| -> std::io::Result<()> {
                let Some(path) = &self.floppy525_file[n] else {
                    return Ok(());
                };
                let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
                for (offset, data) in &pieces {
                    file.seek(SeekFrom::Start(*offset as u64))?;
                    file.write_all(data)?;
                }
                Ok(())
            })();
            if result.is_err() {
                if let Some(d) = self.hw.iwm.drives525[n].disk.as_mut() {
                    d.write_protected = true;
                }
                self.floppy525_file[n] = None;
            }
        }
    }

    /// Write the blocks the guest has just written to the 3.5" drive out to the image file, and keep
    /// the power-cycle copy in step. If the file cannot be written the disk becomes write-protected.
    fn persist_floppy35(&mut self) {
        use std::io::{Seek, SeekFrom, Write};
        let changed = self.hw.iwm.take_changed35();
        let result = (|| -> std::io::Result<()> {
            let Some((path, offset)) = &self.floppy35_file else {
                return Ok(());
            };
            let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
            for (block, data) in &changed {
                file.seek(SeekFrom::Start(offset + *block as u64 * 512))?;
                file.write_all(data)?;
            }
            Ok(())
        })();
        if let Some(image) = self.floppy35.as_mut() {
            for (block, data) in &changed {
                if let Some(dest) = image.get_mut(block * 512..block * 512 + 512) {
                    dest.copy_from_slice(data);
                }
            }
        }
        if result.is_err() {
            if let Some(disk) = self.hw.iwm.drives[0].disk.as_mut() {
                disk.protected = true;
            }
            self.floppy35_file = None;
        }
    }

    /// Put a 400K/800K block image in 3.5" drive 1 of the IWM, so the ROM's own driver reads it.
    /// Writes go through to the file; if it cannot be opened for writing the disk is write-protected.
    /// Call before reset.
    pub fn insert_disk35(&mut self, path: &std::path::Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let offset = smartport::image_data_offset(&bytes);
        let data = smartport::parse_image(bytes).map_err(|e| format!("{e:?}"))?;
        let len = data.len();
        let writable = std::fs::OpenOptions::new().write(true).open(path).is_ok();
        if self.hw.iwm.insert35(0, data.clone()) {
            if let Some(disk) = self.hw.iwm.drives[0].disk.as_mut() {
                disk.protected = !writable;
            }
            self.floppy35_file = writable.then(|| (path.to_path_buf(), offset));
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
        let mut disk = gcr525::parse_image(&bytes, &ext)?;
        let writable = std::fs::OpenOptions::new().write(true).open(path).is_ok()
            && disk.format != gcr525::Format::Other;
        disk.write_protected = !writable;
        self.hw.iwm.insert525(drive, disk);
        self.floppy525_file[drive & 1] = writable.then(|| path.to_path_buf());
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
        if self.disk_trace {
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

    /// Take the audio produced so far as a stereo card on the J25 connector would play it:
    /// `(left, right)` at 48 kHz, -1.0 to 1.0. Taking audio either way discards the other form.
    pub fn take_audio_stereo(&mut self) -> Vec<(f32, f32)> {
        self.hw.sound.advance(self.hw.time);
        self.hw.sound.take_stereo()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine with a synthetic ROM that resets to `$0300`, where `program` is placed.
    fn gs_running(program: &[u8]) -> Gs {
        let mut rom = vec![0u8; 0x40000];
        rom[0x3FFFC] = 0x00;
        rom[0x3FFFD] = 0x03;
        let mut gs = Gs::new(rom, 1024).unwrap();
        for (i, b) in program.iter().enumerate() {
            gs.hw.poke(0x300 + i as u32, *b);
        }
        gs
    }

    /// Eight blocks, block `n` filled with `0x10 + n`.
    fn blocks() -> Vec<u8> {
        (0..8 * 512).map(|i| 0x10 + (i / 512) as u8).collect()
    }

    /// `JSR entry` for a ProDOS read of block 1 into `$2000`, then spin.
    fn prodos_read(entry: u16) -> Vec<u8> {
        vec![
            0xA9,
            0x01,
            0x85,
            0x42, // command: read
            0xA9,
            0x70,
            0x85,
            0x43, // unit: slot 7 drive 1
            0xA9,
            0x00,
            0x85,
            0x44,
            0xA9,
            0x20,
            0x85,
            0x45, // buffer $2000
            0xA9,
            0x01,
            0x85,
            0x46,
            0xA9,
            0x00,
            0x85,
            0x47, // block 1
            0x20,
            entry as u8,
            (entry >> 8) as u8, // JSR entry
            0x4C,
            0x1B,
            0x03, // spin
        ]
    }

    #[test]
    fn a_prodos_call_to_the_slot_7_firmware_reads_a_block() {
        let mut gs = gs_running(&prodos_read(smartport::PRODOS_ENTRY));
        gs.hw.slot_reg = 0x80; // slot 7 is a card, not internal ROM
        gs.hw.smartport.insert(blocks(), true, None);
        gs.run_ticks(20_000);
        assert_eq!(gs.hw.peek(0x2000), 0x11);
        assert_eq!(gs.hw.peek(0x21FF), 0x11);
        assert_eq!(gs.cpu.regs.pc, 0x031B, "returned from the call and spun");
        assert_eq!(gs.cpu.regs.a & 0xFF, 0, "no error");
    }

    #[test]
    fn a_smartport_call_with_inline_parameters_reads_a_block() {
        let mut program = vec![
            0x20,
            smartport::SMARTPORT_ENTRY as u8,
            (smartport::SMARTPORT_ENTRY >> 8) as u8,
            0x01, // READBLOCK
            0x00,
            0x04, // parameter list at $0400
            0x4C,
            0x06,
            0x03, // spin
        ];
        program.resize(0x100, 0);
        let mut gs = gs_running(&program);
        for (i, b) in [3u8, 1, 0x00, 0x30, 2, 0, 0].iter().enumerate() {
            gs.hw.poke(0x400 + i as u32, *b);
        }
        gs.hw.slot_reg = 0x80;
        gs.hw.smartport.insert(blocks(), true, None);
        gs.run_ticks(20_000);
        assert_eq!(gs.hw.peek(0x3000), 0x12, "block 2 arrived");
        assert_eq!(gs.cpu.regs.pc, 0x0306);
    }

    #[test]
    fn the_built_in_slot_5_entries_answer_the_same_calls() {
        let mut gs = gs_running(&prodos_read(smartport::SLOT5_PRODOS_ENTRY));
        gs.hw.smartport.insert(blocks(), true, None);
        gs.run_ticks(20_000);
        assert_eq!(gs.hw.peek(0x2000), 0x11);
        // With a real 3.5" disk in the IWM the ROM's own driver is left to do it.
        let mut gs = gs_running(&prodos_read(smartport::SLOT5_PRODOS_ENTRY));
        gs.hw.smartport.insert(blocks(), true, None);
        gs.hw.iwm.insert35(0, vec![0; 819_200]);
        assert!(gs.at_disk_entry().is_none());
        gs.hw.iwm.drives[0].disk = None;
        gs.cpu.regs.pc = smartport::SLOT5_SMARTPORT_ENTRY;
        assert!(gs.at_disk_entry().is_some());
        gs.run_ticks(5_000);
        assert_eq!(gs.hw.peek(0x2000), 0, "no firmware-level read");
    }

    #[test]
    fn disk_entries_are_ignored_outside_bank_zero_and_elsewhere() {
        let mut gs = gs_running(&[0xEA]);
        gs.hw.slot_reg = 0x80;
        gs.hw.smartport.insert(blocks(), true, None);
        gs.cpu.regs.pc = smartport::PRODOS_ENTRY;
        assert!(gs.at_disk_entry().is_some());
        gs.cpu.regs.pc = smartport::SMARTPORT_ENTRY;
        assert!(gs.at_disk_entry().is_some());
        gs.cpu.regs.pbr = 1;
        assert!(gs.at_disk_entry().is_none());
        gs.cpu.regs.pbr = 0;
        gs.cpu.regs.pc = 0x0300;
        assert!(gs.at_disk_entry().is_none());
    }

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("a2gs_mod_{name}_{}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn floppies_go_in_the_drive_that_fits_them() {
        let mut gs = gs_running(&[0xEA]);
        let big = temp("big.po", &vec![0u8; 819_200]);
        assert_eq!(gs.insert_floppy(&big).unwrap(), FloppySlot::ThreeFive);
        assert!(gs.hw.iwm.has_disk35());
        let small = temp("small.dsk", &vec![0u8; gcr525::DISK_BYTES]);
        assert_eq!(
            gs.insert_floppy(&small).unwrap(),
            FloppySlot::FiveTwentyFive(0)
        );
        assert_eq!(
            gs.insert_floppy(&small).unwrap(),
            FloppySlot::FiveTwentyFive(1)
        );
        assert!(gs.hw.iwm.has_disk525());
        let nib = temp("x.nib", &vec![0u8; gcr525::NIB_BYTES]);
        assert!(gs.insert_floppy(&nib).is_ok());
        // Wrong sizes and missing files are errors, not panics.
        let odd = temp("odd.po", &[1, 2, 3]);
        assert!(gs.insert_floppy(&odd).is_err());
        assert!(gs.insert_disk35(&odd).is_err());
        assert!(gs.insert_disk525(&odd, 0).is_err());
        let missing = std::path::Path::new("/nonexistent/a2gs.dsk");
        assert!(gs.insert_floppy(missing).is_err());
        assert!(gs.insert_disk35(missing).is_err());
        assert!(gs.insert_disk525(missing, 0).is_err());
        assert!(gs.insert_disk(missing, false).is_err());
        for p in [big, small, nib, odd] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn a_hard_disk_image_is_a_slot_7_unit() {
        let mut gs = gs_running(&[0xEA]);
        let p = temp("hd.po", &blocks());
        gs.insert_disk(&p, false).unwrap();
        assert_eq!(gs.hw.smartport.units.len(), 1);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_power_cycle_restores_both_kinds_of_floppy_and_resizes_ram() {
        let mut gs = gs_running(&[0xEA]);
        let a = temp("pc.po", &vec![0u8; 819_200]);
        let b = temp("pc.dsk", &vec![0u8; gcr525::DISK_BYTES]);
        gs.insert_floppy(&a).unwrap();
        gs.insert_floppy(&b).unwrap();
        gs.hw.iwm.drives[0].disk = None;
        gs.hw.iwm.drives525[0].disk = None;
        gs.set_ram_kb(2048).unwrap();
        assert_eq!(gs.hw.ram_kb(), 2048);
        assert!(gs.hw.iwm.has_disk35() && gs.hw.iwm.has_disk525());
        assert!(gs.set_ram_kb(100).is_err(), "not a multiple of 64");
        for p in [a, b] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn disk_calls_can_be_traced_without_changing_what_they_do() {
        for entry in [smartport::PRODOS_ENTRY, smartport::SMARTPORT_ENTRY] {
            let mut program = prodos_read(entry);
            if entry == smartport::SMARTPORT_ENTRY {
                // The same program, but the call is followed by its inline command bytes.
                program.truncate(24);
                program.extend([0x20, entry as u8, (entry >> 8) as u8, 0x01, 0x00, 0x04]);
                program.extend([0x4C, 0x1E, 0x03]);
            }
            let mut gs = gs_running(&program);
            gs.hw.slot_reg = 0x80;
            gs.disk_trace = true;
            for (i, b) in [3u8, 1, 0x00, 0x20, 1, 0, 0].iter().enumerate() {
                gs.hw.poke(0x400 + i as u32, *b);
            }
            gs.hw.smartport.insert(blocks(), true, None);
            gs.run_ticks(20_000);
            assert_eq!(gs.hw.peek(0x2000), 0x11);
        }
    }

    #[test]
    fn a_disk_with_a_wrong_size_for_the_3_5_inch_drive_is_refused_with_its_size() {
        let mut gs = gs_running(&[0xEA]);
        let p = temp("sz.po", &vec![0u8; 4096]);
        let e = gs.insert_disk35(&p).unwrap_err();
        assert!(e.contains("4096"));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stereo_audio_comes_out_at_the_same_rate_as_mono() {
        let mut gs = gs_running(&[0xEA]);
        gs.run_ticks(clock::MASTER_HZ as u64 / 10);
        let stereo = gs.take_audio_stereo();
        gs.run_ticks(clock::MASTER_HZ as u64 / 10);
        let mono = gs.take_audio();
        assert!(stereo.len() > 1000, "{}", stereo.len());
        assert!(
            stereo.len().abs_diff(mono.len()) <= 2,
            "{} {}",
            stereo.len(),
            mono.len()
        );
    }

    #[test]
    fn audio_unknown_io_and_the_bus_plumbing() {
        let mut gs = gs_running(&[0xAD, 0xF5, 0xC0, 0x4C, 0x03, 0x03]); // LDA $C0F5; JMP *
        gs.run_ticks(30_000);
        assert!(gs.unknown_io().contains_key(&0xC0F5));
        assert!(
            gs.take_audio().len() > 100,
            "time has passed, so samples were made"
        );
        // The bus entry points the CPU uses.
        assert_eq!(Bus::read_vector(&mut gs.hw, 0xFFFC), 0x00);
        let t = gs.hw.time;
        Bus::idle(&mut gs.hw, 0);
        assert!(gs.hw.time > t, "an internal cycle takes time");
        let t = gs.hw.time;
        Bus::idle_write_locked(&mut gs.hw, 0, 0);
        assert!(gs.hw.time > t, "so does one with the write lock held");
        assert!(!Bus::take_nmi_edge(&mut gs.hw));
        assert!(!Bus::irq_asserted(&mut gs.hw));
        // An enabled interrupt that is pending asserts the line.
        gs.hw.irq.inten = 0x08; // vertical blank
        gs.hw.irq.flags = 0x08;
        assert!(Bus::irq_asserted(&mut gs.hw));
    }

    #[test]
    fn running_for_no_time_does_nothing_and_a_disk_call_costs_a_little() {
        let mut gs = gs_running(&[0xEA, 0x4C, 0x01, 0x03]);
        let (t, pc) = (gs.hw.time, gs.cpu.regs.pc);
        gs.run_ticks(0);
        assert_eq!(
            (gs.hw.time, gs.cpu.regs.pc),
            (t, pc),
            "not even one instruction"
        );
        // A call to the firmware stub takes about 2,000 ticks, not millions.
        let mut gs = gs_running(&prodos_read(smartport::PRODOS_ENTRY));
        gs.hw.slot_reg = 0x80;
        gs.hw.smartport.insert(blocks(), true, None);
        gs.run_ticks(20_000);
        assert!(
            (20_000..30_000).contains(&gs.hw.time),
            "time is {}",
            gs.hw.time
        );
    }

    /// The host's device count (SmartPort STATUS, unit 0, code 0) is where the slot-7 entry and
    /// the built-in slot-5 entry differ: slot 5 reports no devices.
    #[test]
    fn only_the_slot_7_entry_enumerates_devices() {
        let count = |entry: u16, card: u8| {
            let program = [
                0x20,
                entry as u8,
                (entry >> 8) as u8,
                0x00, // STATUS
                0x00,
                0x04, // parameter list at $0400
                0x4C,
                0x06,
                0x03, // spin
            ];
            let mut gs = gs_running(&program);
            for (i, b) in [3u8, 0, 0x00, 0x30, 0].iter().enumerate() {
                gs.hw.poke(0x400 + i as u32, *b);
            }
            gs.hw.poke(0x3000, 0xEE);
            gs.hw.slot_reg = card;
            gs.hw.smartport.insert(blocks(), true, None);
            gs.run_ticks(20_000);
            assert_eq!(gs.cpu.regs.pc, 0x0306, "the call returned");
            gs.hw.peek(0x3000)
        };
        assert_eq!(count(smartport::SMARTPORT_ENTRY, 0x80), 1);
        assert_eq!(count(smartport::SLOT5_SMARTPORT_ENTRY, 0), 0);
    }

    #[test]
    fn a_slot_5_card_is_not_the_built_in_firmware() {
        let mut gs = gs_running(&[0xEA]);
        gs.hw.smartport.insert(blocks(), true, None);
        gs.cpu.regs.pc = smartport::SLOT5_PRODOS_ENTRY;
        assert!(gs.at_disk_entry().is_some(), "the ROM's firmware");
        gs.hw.slot_reg = 0x20; // slot 5 is a card, so its ROM is the card's
        assert!(gs.at_disk_entry().is_none());
    }

    #[test]
    fn a_read_only_file_or_a_woz_image_is_write_protected() {
        let mut gs = gs_running(&[0xEA]);
        let p = temp("ro.dsk", &vec![0u8; gcr525::DISK_BYTES]);
        gs.insert_disk525(&p, 0).unwrap();
        let protected = |gs: &Gs| {
            gs.hw.iwm.drives525[0]
                .disk
                .as_ref()
                .unwrap()
                .write_protected
        };
        assert!(!protected(&gs), "a writable sector image");
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&p, perms.clone()).unwrap();
        gs.insert_disk525(&p, 0).unwrap();
        assert!(protected(&gs), "a read-only file");
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&p, perms).unwrap();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_140k_image_with_a_header_is_judged_as_a_5_25_inch_disk() {
        let mut gs = gs_running(&[0xEA]);
        let p = temp("hdr.dsk", &vec![0u8; gcr525::DISK_BYTES + 64]);
        let err = gs.insert_floppy(&p).unwrap_err();
        assert!(err.contains("5.25"), "{err}");
        let _ = std::fs::remove_file(p);
    }

    /// A 3.5" write seen by the IWM reaches the image file, the power-cycle copy and the drive's
    /// own copy; a file that cannot be written leaves the disk write-protected.
    #[test]
    fn blocks_written_to_the_3_5_inch_drive_are_saved_to_its_file() {
        let dir = std::env::temp_dir().join(format!("a2gs-w35-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.po");
        std::fs::write(&path, vec![0u8; 819_200]).unwrap();
        let mut gs = gs_running(&[0xEA]);
        gs.insert_disk35(&path).unwrap();
        assert!(gs.hw.iwm.drives[0].status(0x06, 0), "writable");
        // Lay a changed block's track down as the ROM would, then end the write.
        let mut edited = vec![0u8; 819_200];
        edited[5 * 512 + 3] = 0x99;
        let bits = gcr35::build_track(&edited, 2, 0, 0);
        let drive = &mut gs.hw.iwm.drives[0];
        drive.control(0x08, 0);
        for (i, chunk) in bits.chunks(8).enumerate() {
            let byte = chunk.iter().fold(0u8, |a, &b| a << 1 | u8::from(b));
            drive.write_byte(1_000 + i as u64 * 232, byte);
        }
        drive.flush();
        assert!(gs.hw.iwm.has_changes());
        gs.step();
        let file = std::fs::read(&path).unwrap();
        assert_eq!(file[5 * 512 + 3], 0x99, "the file has it");
        assert_eq!(file.len(), 819_200);
        assert_eq!(gs.floppy35.as_ref().unwrap()[5 * 512 + 3], 0x99);
        gs.power_cycle();
        assert_eq!(
            gs.hw.iwm.drives[0].disk.as_ref().unwrap().data[5 * 512 + 3],
            0x99,
            "a power cycle keeps what was written"
        );
        // A file that cannot be opened for writing: protected.
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms).unwrap();
        let mut gs = gs_running(&[0xEA]);
        gs.insert_disk35(&path).unwrap();
        // (root can write to read-only files, so only check where the open really fails)
        if std::fs::OpenOptions::new().write(true).open(&path).is_err() {
            assert!(!gs.hw.iwm.drives[0].status(0x06, 0), "protected");
        }
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&path, perms).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tracks_written_to_the_5_25_inch_drive_are_saved_to_its_file() {
        let dir = std::env::temp_dir().join(format!("a2gs-w525-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.dsk");
        std::fs::write(&path, vec![0u8; gcr525::DISK_BYTES]).unwrap();
        let mut gs = gs_running(&[0xEA]);
        gs.insert_disk525(&path, 0).unwrap();
        assert!(!gs.hw.iwm.drives525[0].write_protected(), "writable");
        // Lay track 0 down with logical sector 5 changed, a byte every 8 bit cells, then end the write.
        let mut edited = vec![0u8; gcr525::DISK_BYTES];
        edited[5 * 256 + 7] = 0x99;
        let bits = gcr525::build_track(&edited, gcr525::Order::Dos, 0, 254);
        let drive = &mut gs.hw.iwm.drives525[0];
        for (i, chunk) in bits.chunks(8).enumerate() {
            let byte = chunk.iter().fold(0u8, |a, &b| a << 1 | u8::from(b)) << (8 - chunk.len());
            drive.write_byte(1_000 + i as u64 * 458, byte);
        }
        drive.flush();
        assert!(gs.hw.iwm.has_changes());
        gs.step();
        let file = std::fs::read(&path).unwrap();
        assert_eq!(file[5 * 256 + 7], 0x99, "the file has it");
        assert_eq!(file.len(), gcr525::DISK_BYTES);
        assert_eq!(gs.floppy525[0].as_ref().unwrap().0[5 * 256 + 7], 0x99);
        // A power cycle puts the disk back as it was written, still writable.
        gs.power_cycle();
        assert!(!gs.hw.iwm.drives525[0].write_protected());
        // A file that can no longer be written to: the disk turns write-protected and the file is dropped.
        gs.floppy525_file[0] = Some(dir.clone());
        let drive = &mut gs.hw.iwm.drives525[0];
        for (i, chunk) in bits.chunks(8).enumerate() {
            let byte = chunk.iter().fold(0u8, |a, &b| a << 1 | u8::from(b)) << (8 - chunk.len());
            drive.write_byte(1_000_000 + i as u64 * 458, byte);
        }
        drive.flush();
        gs.step();
        assert!(gs.hw.iwm.drives525[0].write_protected());
        assert!(gs.floppy525_file[0].is_none());
        // Without a file, a power cycle leaves the disk write-protected.
        gs.power_cycle();
        assert!(gs.hw.iwm.drives525[0].write_protected());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_3_5_inch_disk_without_a_file_is_protected_after_a_power_cycle() {
        let mut gs = gs_running(&[0xEA]);
        gs.floppy35 = Some(vec![0u8; 819_200]);
        gs.power_cycle();
        assert!(!gs.hw.iwm.drives[0].status(0x06, 0), "protected");
    }

    #[test]
    fn a_3_5_inch_file_that_cannot_be_written_protects_the_disk() {
        let dir = std::env::temp_dir().join(format!("a2gs-w35e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("e.po");
        std::fs::write(&path, vec![0u8; 819_200]).unwrap();
        let mut gs = gs_running(&[0xEA]);
        gs.insert_disk35(&path).unwrap();
        gs.floppy35_file = Some((dir.clone(), 0)); // a folder cannot be opened for writing
        let mut edited = vec![0u8; 819_200];
        edited[9] = 1;
        let bits = gcr35::build_track(&edited, 2, 0, 0);
        let drive = &mut gs.hw.iwm.drives[0];
        drive.control(0x08, 0);
        for (i, chunk) in bits.chunks(8).enumerate() {
            let byte = chunk.iter().fold(0u8, |a, &b| a << 1 | u8::from(b));
            drive.write_byte(1_000 + i as u64 * 232, byte);
        }
        drive.flush();
        gs.step();
        assert!(gs.floppy35_file.is_none());
        assert!(!gs.hw.iwm.drives[0].status(0x06, 0), "protected");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_written_5_25_inch_track_with_no_file_still_updates_the_power_cycle_copy() {
        let dir = std::env::temp_dir().join(format!("a2gs-w525n-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.dsk");
        std::fs::write(&path, vec![0u8; gcr525::DISK_BYTES]).unwrap();
        let mut gs = gs_running(&[0xEA]);
        gs.insert_disk525(&path, 0).unwrap();
        gs.floppy525_file[0] = None;
        let mut edited = vec![0u8; gcr525::DISK_BYTES];
        edited[1] = 7;
        let bits = gcr525::build_track(&edited, gcr525::Order::Dos, 0, 254);
        let drive = &mut gs.hw.iwm.drives525[0];
        for (i, chunk) in bits.chunks(8).enumerate() {
            let byte = chunk.iter().fold(0u8, |a, &b| a << 1 | u8::from(b)) << (8 - chunk.len());
            drive.write_byte(1_000 + i as u64 * 458, byte);
        }
        drive.flush();
        gs.step();
        assert_eq!(gs.floppy525[0].as_ref().unwrap().0[1], 7);
        assert_eq!(std::fs::read(&path).unwrap()[1], 0, "the file is untouched");
        std::fs::remove_dir_all(&dir).ok();
    }
}
