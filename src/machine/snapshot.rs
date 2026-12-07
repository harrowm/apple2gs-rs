//! Save states: the whole machine, serialised with serde and postcard.
//!
//! The ROM is not stored (it is large and the user has it); the state records a checksum of the ROM and
//! the RAM size and refuses to load into a machine that differs. Disk images mounted in slot 7 *are*
//! stored, so a state taken after a game wrote to its disk restores that disk too.
//!
//! Format: the 4 bytes `A2GS`, a version byte, then a postcard-encoded [`Snapshot`]. Bump
//! [`VERSION`] whenever any serialised field changes.

use super::Gs;
use super::interrupts::Interrupts;
use super::iwm::Iwm;
use super::rtc::Rtc;
use super::scc::Scc;
use super::smartport::SmartPort;
use super::sound::Sound;
use super::switches::{Shadow, Switches};
use super::{adb::Adb, memory::Hw};
use m65c816::{Cpu, W65C816};
use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 4] = b"A2GS";
pub const VERSION: u8 = 10;

/// serde support for the clock chip's 256-byte battery RAM (serde stops at 32-element arrays).
pub mod array256 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(a: &[u8; 256], s: S) -> Result<S::Ok, S::Error> {
        a.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 256], D::Error> {
        let v = Vec::<u8>::deserialize(d)?;
        v.try_into()
            .map_err(|v: Vec<u8>| serde::de::Error::invalid_length(v.len(), &"256 bytes"))
    }
}

/// Everything that is not the ROM. `Serialize` is derived on a borrowing twin ([`SnapshotRef`]) so a
/// save does not copy 1 MB of RAM first.
#[derive(Deserialize)]
struct Snapshot {
    rom_check: u32,
    cpu: Cpu<W65C816>,
    fast_ram: Vec<u8>,
    slow_ram: Vec<u8>,
    sw: Switches,
    shadow: Shadow,
    speed: u8,
    slot_reg: u8,
    newvideo: u8,
    tbcolor: u8,
    monocolor: u8,
    langsel: u8,
    border: u8,
    time: u64,
    bus_latch: u8,
    refresh_due: u64,
    clock_data: u8,
    rtc: Rtc,
    adb: Adb,
    iwm: Iwm,
    smartport: SmartPort,
    sound: Sound,
    scc: Scc,
    irq: Interrupts,
}

#[derive(Serialize)]
struct SnapshotRef<'a> {
    rom_check: u32,
    cpu: &'a Cpu<W65C816>,
    fast_ram: &'a [u8],
    slow_ram: &'a [u8],
    sw: &'a Switches,
    shadow: Shadow,
    speed: u8,
    slot_reg: u8,
    newvideo: u8,
    tbcolor: u8,
    monocolor: u8,
    langsel: u8,
    border: u8,
    time: u64,
    bus_latch: u8,
    refresh_due: u64,
    clock_data: u8,
    rtc: &'a Rtc,
    adb: &'a Adb,
    iwm: &'a Iwm,
    smartport: &'a SmartPort,
    sound: &'a Sound,
    scc: &'a Scc,
    irq: &'a Interrupts,
}

/// A cheap checksum of the ROM image (rotate-and-add), enough to tell ROM 01 from ROM 03.
fn rom_check(hw: &Hw) -> u32 {
    hw.rom
        .iter()
        .fold(hw.rom.len() as u32, |a, &b| a.rotate_left(5) ^ u32::from(b))
}

impl Gs {
    /// Serialise the whole machine.
    pub fn save_state(&self) -> Result<Vec<u8>, String> {
        let hw = &self.hw;
        let snap = SnapshotRef {
            rom_check: rom_check(hw),
            cpu: &self.cpu,
            fast_ram: &hw.fast_ram,
            slow_ram: &hw.slow_ram,
            sw: &hw.sw,
            shadow: hw.shadow,
            speed: hw.speed,
            slot_reg: hw.slot_reg,
            newvideo: hw.newvideo,
            tbcolor: hw.tbcolor,
            monocolor: hw.monocolor,
            langsel: hw.langsel,
            border: hw.border,
            time: hw.time,
            bus_latch: hw.bus_latch,
            refresh_due: hw.refresh_due,
            clock_data: hw.clock_data,
            rtc: &hw.rtc,
            adb: &hw.adb,
            iwm: &hw.iwm,
            smartport: &hw.smartport,
            sound: &hw.sound,
            scc: &hw.scc,
            irq: &hw.irq,
        };
        let mut out = MAGIC.to_vec();
        out.push(VERSION);
        let body = postcard::to_stdvec(&snap).map_err(|e| e.to_string())?;
        out.extend_from_slice(&body);
        Ok(out)
    }

    /// Restore a state saved by [`Gs::save_state`]. On error the machine is left unchanged.
    pub fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let body = bytes
            .strip_prefix(MAGIC.as_slice())
            .ok_or("not an apple2gs-rs saved state")?;
        let (&version, body) = body.split_first().ok_or("empty saved state")?;
        if version != VERSION {
            return Err(format!(
                "saved state version {version}, this build reads {VERSION}"
            ));
        }
        let s: Snapshot =
            postcard::from_bytes(body).map_err(|e| format!("corrupt saved state: {e}"))?;
        let hw = &mut self.hw;
        if s.rom_check != rom_check(hw) {
            return Err("this state was saved with a different ROM".into());
        }
        if s.fast_ram.len() != hw.fast_ram.len() || s.slow_ram.len() != hw.slow_ram.len() {
            return Err(format!(
                "this state was saved with {} KB of RAM, the machine has {} KB",
                s.fast_ram.len() / 1024,
                hw.fast_ram.len() / 1024
            ));
        }
        self.cpu = s.cpu;
        hw.fast_ram = s.fast_ram;
        hw.slow_ram = s.slow_ram;
        hw.sw = s.sw;
        hw.shadow = s.shadow;
        hw.speed = s.speed;
        hw.slot_reg = s.slot_reg;
        hw.newvideo = s.newvideo;
        hw.tbcolor = s.tbcolor;
        hw.monocolor = s.monocolor;
        hw.langsel = s.langsel;
        hw.border = s.border;
        // The border's history is not saved: it starts again from the colour it was.
        hw.border_log = vec![(0, s.border & 0xF)];
        hw.time = s.time;
        hw.bus_latch = s.bus_latch;
        hw.refresh_due = s.refresh_due;
        hw.clock_data = s.clock_data;
        hw.rtc = s.rtc;
        hw.adb = s.adb;
        hw.iwm = s.iwm;
        hw.smartport = s.smartport;
        // The restored images replace whatever the files held, so bring the files into step.
        let _ = hw.smartport.write_all_to_files();
        hw.sound = s.sound;
        hw.scc = s.scc;
        hw.irq = s.irq;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> Gs {
        let mut rom = vec![0u8; 0x40000];
        rom[0x3FFFC] = 0x00;
        rom[0x3FFFD] = 0x02;
        // A counting loop at $0200: INC $10 / BRA -4
        let mut gs = Gs::new(rom, 1024).unwrap();
        for (i, b) in [0xE6u8, 0x10, 0x80, 0xFC].iter().enumerate() {
            gs.hw.poke(0x200 + i as u32, *b);
        }
        gs
    }

    #[test]
    fn a_restored_machine_continues_exactly_as_the_original() {
        let mut a = machine();
        a.run_ticks(50_000);
        a.hw.sound.doc.write(0x40, 0x7F);
        a.hw.rtc.bram[5] = 0x99;
        let state = a.save_state().unwrap();
        a.run_ticks(80_000);

        let mut b = machine();
        b.load_state(&state).unwrap();
        assert_eq!(b.hw.rtc.bram[5], 0x99);
        assert_eq!(b.hw.sound.doc.read(0x40), 0x7F);
        b.run_ticks(80_000);

        assert_eq!(a.hw.time, b.hw.time, "same clock");
        assert_eq!(a.hw.peek(0x10), b.hw.peek(0x10), "same counter");
        assert_eq!(a.cpu.regs.pc24(), b.cpu.regs.pc24());
        assert_eq!(a.cpu.cycles, b.cpu.cycles);
    }

    #[test]
    fn disks_travel_with_the_state() {
        let mut a = machine();
        a.hw.smartport.insert(vec![7; 512 * 4], true, None);
        let state = a.save_state().unwrap();
        let mut b = machine();
        b.load_state(&state).unwrap();
        assert_eq!(b.hw.smartport.units.len(), 1);
        assert_eq!(b.hw.smartport.units[0].data[100], 7);
    }

    #[test]
    fn bad_states_are_refused_and_change_nothing() {
        let mut a = machine();
        a.run_ticks(1000);
        let t = a.hw.time;
        assert!(a.load_state(b"hello").is_err());
        assert!(
            a.load_state(b"A2GS\x63junk")
                .unwrap_err()
                .contains("version")
        );
        let mut state = a.save_state().unwrap();
        assert!(
            a.load_state(&state[..state.len() / 2])
                .unwrap_err()
                .contains("corrupt")
        );
        // A state from a different ROM.
        let mut other = Gs::new(vec![1u8; 0x40000], 1024).unwrap();
        assert!(other.load_state(&state).unwrap_err().contains("ROM"));
        // A state from a machine with different RAM.
        let mut small = Gs::new(machine().hw.rom.clone(), 256).unwrap();
        assert!(small.load_state(&state).unwrap_err().contains("RAM"));
        state[4] = 0;
        assert!(a.load_state(&state).is_err());
        assert_eq!(a.hw.time, t, "an unchanged machine");
    }

    /// The ROM checksum is part of the snapshot format, so it is pinned to known values: a rotate-left-5
    /// and XOR over the image, starting from its length.
    #[test]
    fn the_rom_checksum_is_the_rotate_and_xor_of_the_image() {
        let gs = machine();
        assert_eq!(rom_check(&gs.hw), 0x0004_0800);
        let mut rom = vec![0u8; 0x40000];
        rom[0] = 0xAB;
        rom[1] = 0x0F;
        rom[5] = 0x81;
        let gs = Gs::new(rom, 1024).unwrap();
        assert_eq!(rom_check(&gs.hw), 0x5BC4_0201);
    }
}
