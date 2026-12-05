//! A SmartPort / ProDOS block device in slot 7, emulated at the firmware level.
//!
//! The slot has a 256-byte firmware page (`$C700`) that boots block 0 of unit 1. Its ProDOS
//! entry point (`$C7F0`) and SmartPort entry point (`$C7F3`, always entry + 3) are just `RTS`
//! instructions: [`Gs::step`](super::Gs::step) notices the CPU arriving there and performs the call in Rust, so
//! no disk hardware is emulated at the bit level. This is how most emulators run hard-disk and
//! 800K images; Disk II and bit-level 3.5" drives come separately.
//!
//! Disk images are raw 512-byte blocks in ProDOS order (`.po`, `.hdv`, `.2mg` with a header).

use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Where the slot-7 firmware page lives.
pub const SLOT_ROM_BASE: u16 = 0xC700;
/// The ProDOS block-device entry point; SmartPort is entry + 3.
pub const PRODOS_ENTRY: u16 = 0xC7F0;
pub const SMARTPORT_ENTRY: u16 = PRODOS_ENTRY + 3;
/// The same two entry points in the IIGS's built-in slot 5 (the 3.5" drives), at `$C50A` and `$C50D`:
/// the ROM's `$C5FF` holds `$0A`. Software that boots from a floppy, like the FTA demo Modulae, calls
/// them directly, so they read and write the same units.
pub const SLOT5_PRODOS_ENTRY: u16 = 0xC50A;
pub const SLOT5_SMARTPORT_ENTRY: u16 = SLOT5_PRODOS_ENTRY + 3;

/// SmartPort and ProDOS error codes.
pub mod err {
    pub const OK: u8 = 0x00;
    pub const BAD_COMMAND: u8 = 0x01;
    pub const BAD_PARAM_COUNT: u8 = 0x04;
    pub const BAD_UNIT: u8 = 0x11;
    pub const IO_ERROR: u8 = 0x27;
    pub const NO_DEVICE: u8 = 0x28;
    pub const WRITE_PROTECTED: u8 = 0x2B;
    pub const BAD_BLOCK: u8 = 0x2D;
}

/// Byte access for the emulator to a 24-bit address space, with no side effects on timing.
pub trait Memory {
    fn read(&self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, value: u8);
}

/// One disk image. The whole image is held in memory for reads; every block the guest writes is also
/// written straight through to the image file (see [`Unit::persist`]), so the file is never behind.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Unit {
    pub data: Vec<u8>,
    pub writable: bool,
    pub path: Option<PathBuf>,
    /// Where the block data starts in the file: 0, or the header length of a 2IMG image.
    pub data_offset: u64,
    /// The image file, opened for writing on first use. Not saved in a save state.
    #[serde(skip)]
    file: Option<File>,
}

impl Unit {
    pub fn blocks(&self) -> u32 {
        (self.data.len() / 512) as u32
    }

    /// The image file, opened for writing the first time it is needed.
    fn open_file(&mut self) -> std::io::Result<Option<&mut File>> {
        if self.file.is_none() {
            let Some(path) = &self.path else {
                return Ok(None);
            };
            self.file = Some(OpenOptions::new().write(true).open(path)?);
        }
        Ok(self.file.as_mut())
    }

    /// Write `bytes` into the image file at `offset` bytes into the block data. A unit with no file
    /// (a synthetic image in a test) has nowhere to write and succeeds.
    fn persist(&mut self, offset: usize, bytes: &[u8]) -> std::io::Result<()> {
        let start = self.data_offset + offset as u64;
        if let Some(file) = self.open_file()? {
            file.seek(SeekFrom::Start(start))?;
            file.write_all(bytes)?;
        }
        Ok(())
    }
}

/// Why an image could not be loaded.
#[derive(Debug, PartialEq, Eq)]
pub enum ImageError {
    Io(String),
    /// Not a multiple of 512 bytes, or empty.
    BadSize(usize),
    /// A 2IMG file whose sector order is not ProDOS (DOS-order and nibble images need translation).
    Unsupported2Img(&'static str),
}

/// Where the block data starts in an image file: after the header of a 2IMG, else at the start.
pub fn image_data_offset(bytes: &[u8]) -> u64 {
    if bytes.len() >= 64 && &bytes[0..4] == b"2IMG" {
        u64::from(u32::from_le_bytes(bytes[24..28].try_into().unwrap()))
    } else {
        0
    }
}

/// Strip a `2IMG` header if present and return the block data.
pub fn parse_image(bytes: Vec<u8>) -> Result<Vec<u8>, ImageError> {
    let data = if bytes.len() >= 64 && &bytes[0..4] == b"2IMG" {
        let le32 = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let format = le32(12);
        if format != 1 {
            return Err(ImageError::Unsupported2Img(
                "only ProDOS-order 2IMG images are supported",
            ));
        }
        let (offset, length) = (le32(24), le32(28));
        bytes
            .get(offset..offset + length)
            .ok_or(ImageError::BadSize(bytes.len()))?
            .to_vec()
    } else {
        bytes
    };
    if data.is_empty() || data.len() % 512 != 0 {
        return Err(ImageError::BadSize(data.len()));
    }
    Ok(data)
}

/// An empty, formatted ProDOS volume of `blocks` blocks (at most 65535) called `name`: boot blocks
/// zeroed, a four-block root directory at blocks 2-5, and the free-space bitmap from block 6.
pub fn blank_prodos_volume(name: &str, blocks: u32) -> Vec<u8> {
    let blocks = blocks.clamp(64, 65_535);
    let mut data = vec![0u8; blocks as usize * 512];
    let put16 =
        |d: &mut Vec<u8>, at: usize, v: u16| d[at..at + 2].copy_from_slice(&v.to_le_bytes());
    // Root directory: blocks 2..=5 chained both ways.
    for b in 2..=5usize {
        let at = b * 512;
        put16(&mut data, at, if b == 2 { 0 } else { b as u16 - 1 });
        put16(&mut data, at + 2, if b == 5 { 0 } else { b as u16 + 1 });
    }
    let name: Vec<u8> = name
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric() || *b == b'.')
        .take(15)
        .map(|b| b.to_ascii_uppercase())
        .collect();
    let h = 2 * 512 + 4;
    data[h] = 0xF0 | name.len() as u8; // volume directory header, name length
    data[h + 1..h + 1 + name.len()].copy_from_slice(&name);
    data[h + 0x1C] = 0; // version
    data[h + 0x1D] = 0; // minimum version
    data[h + 0x1E] = 0xC3; // access
    data[h + 0x1F] = 0x27; // entry length
    data[h + 0x20] = 0x0D; // entries per block
    put16(&mut data, h + 0x23, 6); // bitmap pointer (file count at +0x21 stays 0)
    put16(&mut data, h + 0x25, blocks as u16); // total blocks
    // Bitmap: a set bit is a free block, bit 7 of the first byte being block 0.
    let bitmap_blocks = blocks.div_ceil(4096) as usize;
    let used = 6 + bitmap_blocks;
    for b in 0..blocks as usize {
        if b >= used {
            data[6 * 512 + b / 8] |= 0x80 >> (b % 8);
        }
    }
    data
}

/// The slot-7 device: up to two units.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct SmartPort {
    pub units: Vec<Unit>,
}

impl SmartPort {
    pub fn insert(&mut self, data: Vec<u8>, writable: bool, path: Option<PathBuf>) {
        self.insert_at(data, writable, path, 0);
    }

    /// Insert an image whose block data starts `data_offset` bytes into its file.
    fn insert_at(
        &mut self,
        data: Vec<u8>,
        writable: bool,
        path: Option<PathBuf>,
        data_offset: u64,
    ) {
        self.units.push(Unit {
            data,
            writable,
            path,
            data_offset,
            file: None,
        });
    }

    pub fn load(&mut self, path: &Path, writable: bool) -> Result<(), ImageError> {
        let bytes = std::fs::read(path).map_err(|e| ImageError::Io(e.to_string()))?;
        let data_offset = image_data_offset(&bytes);
        self.insert_at(
            parse_image(bytes)?,
            writable,
            Some(path.to_path_buf()),
            data_offset,
        );
        Ok(())
    }

    /// Blocks 0-1 (the ProDOS boot code) of the first unit, if it has any. A freshly made volume
    /// has none, so it cannot start up; borrowing them from a bootable disk at run time avoids
    /// shipping Apple's code in this repository.
    pub fn boot_blocks(&self) -> Option<&[u8]> {
        let first = self.units.first()?.data.get(..1024)?;
        first.iter().any(|&b| b != 0).then_some(first)
    }

    pub fn present(&self) -> bool {
        !self.units.is_empty()
    }

    /// Write every writable image out to its file in full. Needed only after a save state is
    /// restored: the images in memory then differ from the files, which write-through had kept
    /// in step until then.
    pub fn write_all_to_files(&mut self) -> std::io::Result<()> {
        for u in self.units.iter_mut().filter(|u| u.writable) {
            let data = std::mem::take(&mut u.data);
            let result = u.persist(0, &data);
            u.data = data;
            result?;
        }
        Ok(())
    }

    /// The 256-byte firmware page for `$C700`.
    ///
    /// It carries the ProDOS and SmartPort signature bytes (`$Cn01=$20, $Cn03=$00, $Cn05=$03,
    /// $Cn07=$00`), boot code that reads block 0 of unit 1 to `$0800` and jumps to `$0801` with
    /// X = `$70`, and `RTS`s at the two entry points (the emulator intercepts those).
    pub fn firmware() -> [u8; 256] {
        let mut rom = [0u8; 256];
        #[rustfmt::skip]
        let boot: [u8; 0x2B] = [
            0xA2, 0x20,             // C700 LDX #$20   } signature: $C701 = $20
            0xA0, 0x00,             // C702 LDY #$00   }            $C703 = $00
            0xA2, 0x03,             // C704 LDX #$03   }            $C705 = $03
            0x86, 0x00,             // C706 STX $00    }            $C707 = $00 (SmartPort)
            0xA9, 0x01, 0x85, 0x42, // C708 command = read
            0xA9, 0x70, 0x85, 0x43, // C70C unit = slot 7, drive 1
            0xA9, 0x00, 0x85, 0x44, // C710 buffer = $0800
            0xA9, 0x08, 0x85, 0x45, // C714
            0xA9, 0x00, 0x85, 0x46, // C718 block = 0
            0x85, 0x47,             // C71C
            0x20, 0xF0, 0xC7,       // C71E JSR $C7F0 (ProDOS entry)
            0xB0, 0x05,             // C721 BCS fail (skips LDX/JMP below)
            0xA2, 0x70,             // C723 LDX #$70
            0x4C, 0x01, 0x08,       // C725 JMP $0801
            0x4C, 0x28, 0xC7,       // C728 fail: JMP fail (spin, like a Disk II with no disk)
        ];
        rom[..boot.len()].copy_from_slice(&boot);
        rom[0xF0] = 0x60; // ProDOS entry: RTS
        rom[0xF3] = 0x60; // SmartPort entry: RTS
        rom[0xFE] = 0x17; // status: removable(bit 7 clear), read+write+format... *(verify)*
        rom[0xFF] = (PRODOS_ENTRY & 0xFF) as u8;
        rom
    }
}

/// CPU registers the call reads and sets.
pub struct CallRegs {
    pub a: u16,
    pub x: u16,
    pub y: u16,
    pub carry: bool,
}

impl SmartPort {
    /// A ProDOS block-device call. Parameters are in zero page: command `$42` (0 status, 1 read,
    /// 2 write, 3 format), unit `$43` (bit 7 = drive 2), buffer `$44/$45`, block `$46/$47`.
    pub fn prodos_call(&mut self, mem: &mut impl Memory, regs: &mut CallRegs) {
        let command = mem.read(0x42);
        let drive = (mem.read(0x43) >> 7) as usize;
        let buffer = u32::from(mem.read(0x44)) | u32::from(mem.read(0x45)) << 8;
        let block = u32::from(mem.read(0x46)) | u32::from(mem.read(0x47)) << 8;
        let result = match command {
            0 => match self.units.get(drive) {
                Some(u) => {
                    regs.x = (u.blocks() & 0xFF) as u16;
                    regs.y = (u.blocks() >> 8 & 0xFF) as u16;
                    Ok(())
                }
                None => Err(err::NO_DEVICE),
            },
            1 => self.read_block(mem, drive, block, buffer),
            2 => self.write_block(mem, drive, block, buffer),
            3 => Ok(()),
            _ => Err(err::BAD_COMMAND),
        };
        finish(regs, result);
    }

    fn read_block(
        &self,
        mem: &mut impl Memory,
        unit: usize,
        block: u32,
        buffer: u32,
    ) -> Result<(), u8> {
        let u = self.units.get(unit).ok_or(err::NO_DEVICE)?;
        if block >= u.blocks() {
            return Err(err::BAD_BLOCK);
        }
        let at = block as usize * 512;
        for (i, &b) in u.data[at..at + 512].iter().enumerate() {
            mem.write(buffer + i as u32, b);
        }
        Ok(())
    }

    fn write_block(
        &mut self,
        mem: &mut impl Memory,
        unit: usize,
        block: u32,
        buffer: u32,
    ) -> Result<(), u8> {
        let u = self.units.get_mut(unit).ok_or(err::NO_DEVICE)?;
        if !u.writable {
            return Err(err::WRITE_PROTECTED);
        }
        if block >= u.blocks() {
            return Err(err::BAD_BLOCK);
        }
        let at = block as usize * 512;
        let mut bytes = [0u8; 512];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = mem.read(buffer + i as u32);
        }
        // File first: if it cannot be written the guest gets an I/O error and memory is unchanged.
        u.persist(at, &bytes).map_err(|_| err::IO_ERROR)?;
        u.data[at..at + 512].copy_from_slice(&bytes);
        Ok(())
    }

    /// A SmartPort call. `inline` is the address of the byte after the `JSR`: the command byte, then
    /// a 2-byte (standard) or 4-byte (extended, command >= `$40`) pointer to the parameter list.
    /// Returns how many inline bytes to skip on return.
    pub fn smartport_call(
        &mut self,
        mem: &mut impl Memory,
        regs: &mut CallRegs,
        inline: u32,
        enumerates: bool,
    ) -> u32 {
        let raw = mem.read(inline);
        let extended = raw & 0x40 != 0;
        let command = raw & 0x3F;
        let ptr_len = if extended { 4 } else { 2 };
        let mut list = 0u32;
        for i in 0..ptr_len {
            list |= u32::from(mem.read(inline + 1 + i)) << (8 * i);
        }
        let result = self.dispatch(mem, regs, command, extended, list, enumerates);
        finish(regs, result);
        1 + ptr_len
    }

    fn dispatch(
        &mut self,
        mem: &mut impl Memory,
        regs: &mut CallRegs,
        command: u8,
        extended: bool,
        list: u32,
        enumerates: bool,
    ) -> Result<(), u8> {
        let unit = mem.read(list + 1);
        let word = |mem: &dyn Memory, at: u32, n: u32| {
            (0..n).fold(0u32, |v, i| v | u32::from(mem.read(at + i)) << (8 * i))
        };
        let ptr_len = if extended { 4 } else { 2 };
        let buffer = word(mem, list + 2, ptr_len);
        let after = list + 2 + ptr_len;
        match command {
            // STATUS
            0 => {
                let code = mem.read(after);
                let bytes = self.status(unit, code, extended, enumerates)?;
                for (i, b) in bytes.iter().enumerate() {
                    mem.write(buffer + i as u32, *b);
                }
                regs.x = bytes.len() as u16;
                regs.y = 0;
                Ok(())
            }
            // READBLOCK / WRITEBLOCK
            1 | 2 => {
                let block = word(mem, after, if extended { 4 } else { 3 });
                let index = unit.checked_sub(1).ok_or(err::BAD_UNIT)? as usize;
                if command == 1 {
                    self.read_block(mem, index, block, buffer)
                } else {
                    self.write_block(mem, index, block, buffer)
                }
            }
            // FORMAT, CONTROL, INIT, OPEN, CLOSE
            3..=6 => Ok(()),
            _ => Err(err::BAD_COMMAND),
        }
    }

    /// Status code 0 (device status), 3 (device information block) for a unit; unit 0 is the host.
    /// `enumerates` is false for the slot-5 entry, which answers calls for a unit it is told about but
    /// reports no devices, so GS/OS finds each image once (at slot 7) and not twice.
    fn status(&self, unit: u8, code: u8, extended: bool, enumerates: bool) -> Result<Vec<u8>, u8> {
        if unit == 0 {
            return match code {
                // Host status: number of devices, then interface details.
                0 => Ok(vec![
                    if enumerates {
                        self.units.len() as u8
                    } else {
                        0
                    },
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ]),
                _ => Err(err::BAD_COMMAND),
            };
        }
        let u = self.units.get(unit as usize - 1).ok_or(err::BAD_UNIT)?;
        // Block device, read allowed, online, write-protected if the image is read-only.
        let general = 0b1011_0000 | if u.writable { 0b0100_0000 } else { 0b0000_0100 };
        let blocks = u.blocks();
        let size: Vec<u8> = (0..if extended { 4 } else { 3 })
            .map(|i| (blocks >> (8 * i)) as u8)
            .collect();
        match code {
            0 => Ok([vec![general], size].concat()),
            3 => {
                let mut name = *b"APPLE2GS-RS     ";
                name[10] = b'0' + unit;
                Ok([
                    vec![general],
                    size,
                    vec![16],
                    name.to_vec(),
                    vec![0x02, 0x20, 0x01, 0x00],
                ]
                .concat())
            }
            _ => Err(err::BAD_COMMAND),
        }
    }
}

fn finish(regs: &mut CallRegs, result: Result<(), u8>) {
    let code = result.err().unwrap_or(err::OK);
    regs.a = regs.a & 0xFF00 | u16::from(code);
    regs.carry = code != err::OK;
}

#[cfg(test)]
mod tests {
    #[test]
    fn boot_blocks_come_from_the_first_unit_only_when_non_zero() {
        let mut sp = SmartPort::default();
        assert!(sp.boot_blocks().is_none());
        sp.insert(vec![0; 2048], false, None);
        assert!(sp.boot_blocks().is_none());
        sp.units[0].data[5] = 7;
        assert_eq!(sp.boot_blocks().map(<[u8]>::len), Some(1024));
    }

    #[test]
    fn blank_volume_has_a_root_directory_and_a_bitmap() {
        let v = blank_prodos_volume("new disk!", 1600);
        assert_eq!(v.len(), 1600 * 512);
        assert_eq!(v[2 * 512 + 4], 0xF7, "volume header, 7-letter name");
        assert_eq!(&v[2 * 512 + 5..2 * 512 + 12], b"NEWDISK");
        assert_eq!(
            u16::from_le_bytes([v[2 * 512 + 4 + 0x25], v[2 * 512 + 4 + 0x26]]),
            1600
        );
        assert_eq!(
            v[6 * 512],
            0x01,
            "blocks 0-6 in use (boot, root, bitmap), 7 free"
        );
        assert_eq!(v[6 * 512 + 1], 0xFF, "blocks 8-15 free");
        assert_eq!(
            u16::from_le_bytes([v[5 * 512 + 2], v[5 * 512 + 3]]),
            0,
            "directory chain ends"
        );
    }

    use super::*;

    struct Ram(Vec<u8>);
    impl Memory for Ram {
        fn read(&self, a: u32) -> u8 {
            self.0[a as usize]
        }
        fn write(&mut self, a: u32, v: u8) {
            self.0[a as usize] = v;
        }
    }

    fn device(blocks: usize) -> SmartPort {
        let mut data = vec![0u8; blocks * 512];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i / 512) as u8 ^ (i as u8);
        }
        let mut sp = SmartPort::default();
        sp.insert(data, true, None);
        sp
    }

    fn regs() -> CallRegs {
        CallRegs {
            a: 0xAB00,
            x: 0,
            y: 0,
            carry: false,
        }
    }

    #[test]
    fn firmware_has_the_smartport_signature_and_entry_offset() {
        let rom = SmartPort::firmware();
        assert_eq!([rom[1], rom[3], rom[5], rom[7]], [0x20, 0x00, 0x03, 0x00]);
        assert_eq!(rom[0xFF], 0xF0);
        assert_eq!(rom[0xF0], 0x60);
        // The BCS skips LDX #$70 / JMP $0801 and lands on the spin loop.
        assert_eq!(rom[0x21], 0xB0);
        assert_eq!(0x23 + rom[0x22] as usize, 0x28);
        assert_eq!(&rom[0x28..0x2B], &[0x4C, 0x28, 0xC7]);
    }

    #[test]
    fn prodos_read_copies_a_block_to_the_buffer() {
        let mut sp = device(4);
        let mut m = Ram(vec![0; 0x10000]);
        m.0[0x42] = 1; // read
        m.0[0x43] = 0x70;
        m.0[0x44] = 0x00;
        m.0[0x45] = 0x08;
        m.0[0x46] = 2;
        let mut r = regs();
        sp.prodos_call(&mut m, &mut r);
        assert!(!r.carry);
        assert_eq!(r.a & 0xFF, 0);
        assert_eq!(m.0[0x0800], 2);
        assert_eq!(m.0[0x0801], 2 ^ 1);
        assert_eq!(m.0[0x09FF], 2 ^ 0xFF);
    }

    #[test]
    fn prodos_errors_set_carry() {
        let mut sp = device(2);
        let mut m = Ram(vec![0; 0x10000]);
        m.0[0x42] = 1;
        m.0[0x46] = 9;
        let mut r = regs();
        sp.prodos_call(&mut m, &mut r);
        assert!(r.carry);
        assert_eq!(r.a & 0xFF, err::BAD_BLOCK as u16);
        m.0[0x46] = 0;
        m.0[0x43] = 0x80; // drive 2: absent
        sp.prodos_call(&mut m, &mut r);
        assert_eq!(r.a & 0xFF, err::NO_DEVICE as u16);
        assert_eq!(r.a >> 8, 0xAB, "the high byte of A is preserved");
    }

    /// Write block `block` from a buffer of `fill` bytes at `$2000`, through the ProDOS entry.
    fn write_through_prodos(sp: &mut SmartPort, block: u8, fill: u8) -> CallRegs {
        let mut m = Ram(vec![fill; 0x10000]);
        m.0[0x42] = 2;
        m.0[0x43] = 0x70;
        (m.0[0x44], m.0[0x45]) = (0, 0x20); // buffer $2000
        (m.0[0x46], m.0[0x47]) = (block, 0);
        let mut r = regs();
        sp.prodos_call(&mut m, &mut r);
        r
    }

    fn temp_image(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("a2gs-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_block_write_reaches_the_file_at_once() {
        let path = temp_image("plain.po", &vec![0u8; 4 * 512]);
        let mut sp = SmartPort::default();
        sp.load(&path, true).unwrap();
        let r = write_through_prodos(&mut sp, 2, 0x5A);
        assert!(!r.carry);
        let file = std::fs::read(&path).unwrap();
        assert_eq!(file.len(), 4 * 512, "the file is not resized");
        assert!(file[..2 * 512].iter().all(|&b| b == 0));
        assert!(file[2 * 512..3 * 512].iter().all(|&b| b == 0x5A));
        assert!(file[3 * 512..].iter().all(|&b| b == 0));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_2img_write_lands_after_the_header() {
        let mut image = vec![0u8; 64 + 4 * 512];
        image[0..4].copy_from_slice(b"2IMG");
        image[12] = 1; // ProDOS order
        image[24..28].copy_from_slice(&64u32.to_le_bytes());
        image[28..32].copy_from_slice(&(4u32 * 512).to_le_bytes());
        let path = temp_image("hdr.2mg", &image);
        let mut sp = SmartPort::default();
        sp.load(&path, true).unwrap();
        write_through_prodos(&mut sp, 1, 0x77);
        let file = std::fs::read(&path).unwrap();
        assert_eq!(&file[..64], &image[..64], "the header is untouched");
        assert!(file[64 + 512..64 + 1024].iter().all(|&b| b == 0x77));
        assert!(file[64..64 + 512].iter().all(|&b| b == 0));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_read_only_unit_never_touches_its_file() {
        let path = temp_image("ro.po", &vec![1u8; 2 * 512]);
        let mut sp = SmartPort::default();
        sp.load(&path, false).unwrap();
        let r = write_through_prodos(&mut sp, 0, 9);
        assert_eq!(r.a & 0xFF, err::WRITE_PROTECTED as u16);
        assert!(std::fs::read(&path).unwrap().iter().all(|&b| b == 1));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn write_all_to_files_brings_a_restored_image_into_step() {
        let path = temp_image("sync.po", &vec![0u8; 2 * 512]);
        let mut sp = SmartPort::default();
        sp.load(&path, true).unwrap();
        sp.units[0].data[600] = 0xEE; // as if a save state had put it there
        sp.write_all_to_files().unwrap();
        assert_eq!(std::fs::read(&path).unwrap()[600], 0xEE);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn prodos_write_respects_write_protect_and_updates_memory() {
        let mut sp = device(2);
        let mut m = Ram(vec![0x5A; 0x10000]);
        m.0[0x42] = 2;
        m.0[0x44] = 0;
        m.0[0x45] = 0x20;
        m.0[0x43] = 0x70;
        m.0[0x46] = 1;
        m.0[0x47] = 0;
        let mut r = regs();
        sp.prodos_call(&mut m, &mut r);
        assert!(!r.carry);
        assert_eq!(sp.units[0].data[512], 0x5A);
        sp.units[0].writable = false;
        sp.prodos_call(&mut m, &mut r);
        assert_eq!(r.a & 0xFF, err::WRITE_PROTECTED as u16);
    }

    #[test]
    fn prodos_status_returns_the_block_count() {
        let mut sp = device(1600);
        let mut m = Ram(vec![0; 0x10000]);
        let mut r = regs();
        sp.prodos_call(&mut m, &mut r);
        assert_eq!((r.y << 8) | r.x, 1600);
    }

    /// Lay out a standard SmartPort call: inline bytes at 0x100, parameter list at 0x200.
    fn smartport_read(sp: &mut SmartPort, m: &mut Ram, unit: u8, block: u32) -> (CallRegs, u32) {
        m.0[0x100] = 1; // READBLOCK
        m.0[0x101] = 0x00;
        m.0[0x102] = 0x02; // parameter list at $0200
        m.0[0x200] = 3;
        m.0[0x201] = unit;
        m.0[0x202] = 0x00;
        m.0[0x203] = 0x30; // buffer $3000
        m.0[0x204] = block as u8;
        m.0[0x205] = (block >> 8) as u8;
        let mut r = regs();
        let skip = sp.smartport_call(m, &mut r, 0x100, true);
        (r, skip)
    }

    #[test]
    fn smartport_readblock_standard() {
        let mut sp = device(4);
        let mut m = Ram(vec![0; 0x10000]);
        let (r, skip) = smartport_read(&mut sp, &mut m, 1, 3);
        assert!(!r.carry);
        assert_eq!(skip, 3);
        assert_eq!(m.0[0x3000], 3);
        let (r, _) = smartport_read(&mut sp, &mut m, 0, 3);
        assert_eq!(r.a & 0xFF, err::BAD_UNIT as u16);
    }

    #[test]
    fn smartport_extended_uses_wider_pointers() {
        let mut sp = device(4);
        let mut m = Ram(vec![0; 0x10000]);
        m.0[0x100] = 0x41; // extended READBLOCK
        m.0[0x101..0x105].copy_from_slice(&[0x00, 0x02, 0, 0]);
        m.0[0x200] = 3;
        m.0[0x201] = 1;
        m.0[0x202..0x206].copy_from_slice(&[0x00, 0x30, 0, 0]); // buffer
        m.0[0x206..0x20A].copy_from_slice(&[2, 0, 0, 0]); // block 2
        let mut r = regs();
        let skip = sp.smartport_call(&mut m, &mut r, 0x100, true);
        assert!(!r.carry);
        assert_eq!(skip, 5);
        assert_eq!(m.0[0x3000], 2);
    }

    #[test]
    fn smartport_status_host_and_unit() {
        let mut sp = device(10);
        let mut m = Ram(vec![0; 0x10000]);
        m.0[0x100] = 0; // STATUS
        m.0[0x101] = 0x00;
        m.0[0x102] = 0x02;
        m.0[0x200] = 3;
        m.0[0x201] = 0; // host
        m.0[0x202] = 0x00;
        m.0[0x203] = 0x30;
        m.0[0x204] = 0;
        let mut r = regs();
        sp.smartport_call(&mut m, &mut r, 0x100, true);
        assert_eq!(m.0[0x3000], 1, "one device");
        assert_eq!(r.x, 8);
        m.0[0x201] = 1;
        sp.smartport_call(&mut m, &mut r, 0x100, true);
        assert_eq!(m.0[0x3000] & 0x80, 0x80, "block device");
        assert_eq!(m.0[0x3001], 10, "block count, low byte");
        m.0[0x204] = 3; // DIB
        sp.smartport_call(&mut m, &mut r, 0x100, true);
        assert_eq!(m.0[0x3004], 16);
        assert_eq!(&m.0[0x3005..0x300F], b"APPLE2GS-R");
    }

    #[test]
    fn two_img_headers_are_stripped() {
        let mut img = vec![0u8; 64 + 1024];
        img[0..4].copy_from_slice(b"2IMG");
        img[12..16].copy_from_slice(&1u32.to_le_bytes());
        img[24..28].copy_from_slice(&64u32.to_le_bytes());
        img[28..32].copy_from_slice(&1024u32.to_le_bytes());
        img[64] = 0x77;
        let data = parse_image(img).unwrap();
        assert_eq!(data.len(), 1024);
        assert_eq!(data[0], 0x77);
        assert_eq!(parse_image(vec![0; 100]), Err(ImageError::BadSize(100)));
        let mut dos = vec![0u8; 64 + 1024];
        dos[0..4].copy_from_slice(b"2IMG");
        assert!(matches!(
            parse_image(dos),
            Err(ImageError::Unsupported2Img(_))
        ));
    }

    #[test]
    fn prodos_unit_calls_and_unknown_commands() {
        let mut sp = device(4);
        let mut m = Ram(vec![0; 0x10000]);
        // Status (0) reports the size in X and Y; format (3) is accepted; the rest are refused.
        m.0[0x43] = 0x70;
        let mut r = regs();
        sp.prodos_call(&mut m, &mut r);
        assert_eq!((r.x, r.y, r.carry), (4, 0, false));
        m.0[0x43] = 0x80;
        sp.prodos_call(&mut m, &mut r);
        assert_eq!(r.a & 0xFF, err::NO_DEVICE as u16);
        m.0[0x42] = 3;
        sp.prodos_call(&mut m, &mut r);
        assert!(!r.carry);
        m.0[0x42] = 9;
        sp.prodos_call(&mut m, &mut r);
        assert_eq!(r.a & 0xFF, err::BAD_COMMAND as u16);
    }

    #[test]
    fn writing_checks_write_protection_the_block_and_the_unit() {
        let mut sp = SmartPort::default();
        sp.insert(vec![0; 4 * 512], false, None);
        let mut m = Ram(vec![0; 0x10000]);
        assert_eq!(
            sp.write_block(&mut m, 0, 1, 0x2000),
            Err(err::WRITE_PROTECTED)
        );
        sp.units[0].writable = true;
        assert_eq!(sp.write_block(&mut m, 0, 9, 0x2000), Err(err::BAD_BLOCK));
        assert_eq!(sp.write_block(&mut m, 3, 0, 0x2000), Err(err::NO_DEVICE));
        assert_eq!(sp.read_block(&mut m, 3, 0, 0x2000), Err(err::NO_DEVICE));
    }

    #[test]
    fn smartport_status_codes_for_the_host_and_for_units() {
        let sp = device(4);
        let host = sp.status(0, 0, false, true).unwrap();
        assert_eq!(host[0], 1, "one device");
        assert_eq!(
            sp.status(0, 0, false, false).unwrap()[0],
            0,
            "slot 5 lists none"
        );
        assert!(sp.status(0, 3, false, true).is_err(), "host has no DIB");
        assert_eq!(
            sp.status(1, 0, true, true).unwrap().len(),
            5,
            "general byte and a 4-byte size"
        );
        let dib = sp.status(1, 3, false, true).unwrap();
        assert_eq!(
            &dib[5..21],
            b"APPLE2GS-R1     ",
            "the unit number is in the name"
        );
        assert_eq!(sp.status(1, 7, false, true), Err(err::BAD_COMMAND));
        assert_eq!(sp.status(5, 0, false, true), Err(err::BAD_UNIT));
    }

    #[test]
    fn the_entry_points_sit_three_bytes_after_the_prodos_entries() {
        assert_eq!(SMARTPORT_ENTRY, 0xC7F3);
        assert_eq!(SLOT5_SMARTPORT_ENTRY, 0xC50D);
    }

    #[test]
    fn a_smartport_is_present_only_once_it_has_a_unit() {
        let mut sp = SmartPort::default();
        assert!(!sp.present());
        sp.insert(vec![0; 1024], false, None);
        assert!(sp.present());
    }

    #[test]
    fn a_blank_volume_chains_its_directory_blocks_and_fills_in_the_header() {
        let v = blank_prodos_volume("a.b-c", 1600);
        let word = |at: usize| u16::from_le_bytes([v[at], v[at + 1]]);
        // Root directory blocks 2-5, each pointing at the one before and the one after.
        for (block, prev, next) in [(2, 0, 3), (3, 2, 4), (4, 3, 5), (5, 4, 0)] {
            assert_eq!(word(block * 512), prev, "block {block} previous");
            assert_eq!(word(block * 512 + 2), next, "block {block} next");
        }
        let h = 2 * 512 + 4;
        assert_eq!(
            v[h],
            0xF0 | 4,
            "the dash is dropped, letters are upper-cased"
        );
        assert_eq!(&v[h + 1..h + 5], b"A.BC");
        assert_eq!((v[h + 0x1C], v[h + 0x1D]), (0, 0), "version");
        assert_eq!(v[h + 0x1E], 0xC3, "access");
        assert_eq!(v[h + 0x1F], 0x27, "entry length");
        assert_eq!(v[h + 0x20], 0x0D, "entries per block");
        assert_eq!(word(h + 0x21), 0, "no files");
        assert_eq!(word(h + 0x23), 6, "bitmap pointer");
        assert_eq!(word(h + 0x25), 1600, "total blocks");
        // A long name is cut to 15 letters.
        let long = blank_prodos_volume("ABCDEFGHIJKLMNOPQRST", 1600);
        assert_eq!(long[h], 0xF0 | 15);
    }

    #[test]
    fn a_big_blank_volume_has_a_bitmap_many_blocks_long() {
        // 65535 blocks need 16 bitmap blocks (6-21), so blocks 0-21 are in use and 22 on are free.
        let v = blank_prodos_volume("big", 65_535);
        assert_eq!(v.len(), 65_535 * 512);
        assert_eq!(v[6 * 512], 0x00);
        assert_eq!(v[6 * 512 + 1], 0x00);
        assert_eq!(v[6 * 512 + 2], 0x03, "blocks 22 and 23 free, 16-21 used");
        assert_eq!(v[6 * 512 + 3], 0xFF);
        // The map runs on into the next block of the file, and stops at the end of the volume.
        assert_eq!(v[7 * 512], 0xFF);
        assert_eq!(
            v[6 * 512 + 65_535 / 8],
            0xFE,
            "the last byte holds blocks 65528-65534"
        );
        assert_eq!(v[6 * 512 + 65_535 / 8 + 1], 0);
        // A tiny request is raised to 64 blocks.
        assert_eq!(blank_prodos_volume("tiny", 10).len(), 64 * 512);
    }

    #[test]
    fn a_prodos_write_copies_the_buffer_it_names_even_above_page_zero_and_into_a_high_block() {
        let mut sp = device(0x103);
        let mut m = Ram((0..0x10000usize).map(|i| (i * 3 + 1) as u8).collect());
        m.0[0x42] = 2;
        m.0[0x43] = 0x70;
        m.0[0x44] = 0x00;
        m.0[0x45] = 0x34; // buffer $3400
        m.0[0x46] = 0x02;
        m.0[0x47] = 0x01; // block $0102
        let expect: Vec<u8> = m.0[0x3400..0x3600].to_vec();
        let mut r = regs();
        sp.prodos_call(&mut m, &mut r);
        assert!(!r.carry, "{:x}", r.a);
        assert_eq!(&sp.units[0].data[0x102 * 512..0x103 * 512], &expect[..]);
        // And a block past the end is refused.
        m.0[0x47] = 0x02;
        sp.prodos_call(&mut m, &mut r);
        assert_eq!(r.a & 0xFF, err::BAD_BLOCK as u16);
    }

    #[test]
    fn status_reports_the_block_count_in_three_or_four_bytes() {
        let sp = device(0x0803);
        let short = sp.status(1, 0, false, true).unwrap();
        assert_eq!(short[1..], [0x03, 0x08, 0x00]);
        let long = sp.status(1, 0, true, true).unwrap();
        assert_eq!(long[1..], [0x03, 0x08, 0x00, 0x00]);
        let dib = sp.status(1, 3, false, true).unwrap();
        assert_eq!(dib[1..4], [0x03, 0x08, 0x00]);
    }

    #[test]
    fn format_control_init_open_and_close_succeed_and_other_commands_do_not() {
        let mut sp = device(2);
        let mut m = Ram(vec![0; 0x10000]);
        for command in 3..=6u8 {
            m.0[0x100] = command;
            m.0[0x101] = 0x00;
            m.0[0x102] = 0x02;
            m.0[0x200] = 3;
            m.0[0x201] = 1;
            let mut r = regs();
            sp.smartport_call(&mut m, &mut r, 0x100, true);
            assert!(!r.carry, "command {command}");
        }
        for command in [7u8, 8, 0x3F] {
            m.0[0x100] = command;
            let mut r = regs();
            sp.smartport_call(&mut m, &mut r, 0x100, true);
            assert!(r.carry, "command {command}");
            assert_eq!(r.a & 0xFF, err::BAD_COMMAND as u16);
        }
    }
}
