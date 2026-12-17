# apple2gs-rs

[![CI](https://github.com/harrowm/apple2gs-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/harrowm/apple2gs-rs/actions/workflows/ci.yml)
![tests](https://raw.githubusercontent.com/harrowm/apple2gs-rs/main/badges/tests.svg)
![coverage](https://raw.githubusercontent.com/harrowm/apple2gs-rs/main/badges/coverage.svg)
[![crates.io](https://img.shields.io/crates/v/apple2gs-rs.svg)](https://crates.io/crates/apple2gs-rs)
[![docs.rs](https://docs.rs/apple2gs-rs/badge.svg)](https://docs.rs/apple2gs-rs)
[![Licence: MIT OR Apache-2.0](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/harrowm/apple2gs-rs/blob/main/LICENSE-MIT)
![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-orange.svg)

A cycle-accurate Apple IIGS emulator in Rust, built on the
[`m65c816`](https://crates.io/crates/m65c816) CPU crate ([source](https://github.com/harrowm/m65c816)),
which it also serves as a testbed for. **Work in progress** (see `plan.md` and
`docs/compat.md` for what works).

Licence: MIT OR Apache-2.0.

## Download

Built programs for Windows, macOS and Linux are on the
[Releases](https://github.com/harrowm/apple2gs-rs/releases) page, or build it yourself with `cargo run --release`.

## What you need

The ROM and the System software are Apple's, so they are not included. Both are on the
[apple2.org.za mirror of the asimov archive](https://mirrors.apple2.org.za/ftp.apple.asimov.net/):

| What | Where | Put it at |
|---|---|---|
| ROM 03 (256 KB) | [`emulators/rom_images/rom03.zip`](https://mirrors.apple2.org.za/ftp.apple.asimov.net/emulators/rom_images/rom03.zip) | `roms/ROM3.bin` (unzip, then rename the one file inside) |
| System 6.0.2, the 8 install disks | [`images/gs/os/gsos/system_6.0.2.zip`](https://mirrors.apple2.org.za/ftp.apple.asimov.net/images/gs/os/gsos/system_6.0.2.zip) | `disks/` (unzip; the `.2mg` and `.po` copies are the same disks, use either) |

When the ROM works, the start-up screen says "ROM Version 3". Disk images can be `.po`, `.2mg`,
`.2img` or `.hdv`; a hard-disk volume is just a ProDOS image, so `.po` is fine at any size.

## Run it

```sh
cargo run --release -- roms/ROM3.bin disks/YourDisk.po
```

`--floppy` also takes 5.25" images (`.dsk`, `.do`, `.po`, `.nib`, `.woz`) for Apple II software; writes go to the file (except `.woz`), and a read-only file is write-protected. The CPU slows to 1 MHz while a drive motor runs, as the IIgs does. The Input menu can turn the arrow keys into a joystick.

The FTA demos Modulae and Nucleus run with `--floppy`; Nucleus needs 2 MB of RAM (Hardware > Memory). See
`docs/compat.md`.

`--doc-wrap keep|restart` is an experiment for the sound chip: what a free-running oscillator does at the end of its table (`keep` carries the overshoot into the next loop, the default; `restart` begins at the first byte, which makes noise drums that change pitch every frame sound more tonal). Which is right is not known.

The first disk on the command line is the boot disk. `--floppy FILE` puts an 800K/400K image in the built-in
3.5" drive instead (the ROM's own driver reads and writes it; writes go to the file, so work on a copy), for demos that load raw tracks. The window has menus for running, disks, sound,
hardware (RAM size, power cycle), input, view and debugging. F12 resets the machine, F9 lets go of the mouse until you leave the screen and return (it is captured whenever the pointer is over the screen), F11 is full screen.

**Keys:** Delete and Backspace both send the IIgs delete code, Control-letter sends control codes, and Open Apple is
Command on a Mac (Alt elsewhere) with Option as the Mac's Option key. The host's Caps Lock cannot be read, so Input > Caps Lock
(on by default) makes typed letters capitals. Optional real text font: put `charrom.bin` beside the ROM
(see `examples/charrom_from_dealer_disk.rs`).

Disk images are changed in place: every block the emulated machine writes goes straight into the image
file, so there is no save step and no "eject to save". That also means the Installer disks are modified if
you let anything write to them, so **keep a copy of any image you care about**. Settings (speed, RAM size, volume and so on) are remembered
in `~/.config/apple2gs-rs/settings.json`. The Control Panel's battery RAM is kept in `bram.bin` beside it (delete it for the ROM defaults).

## Install System 6.0.2 onto a hard disk

This gives you an empty 32 MB hard-disk image with GS/OS on it that boots by itself. You need the ROM and
the 8 disks above. Start from the folder with the disks in it.

1. **Start with the Install disk (Disk 1) only:**
   ```sh
   cargo run --release -- roms/ROM3.bin "disks/IIGS System 6.0.2 - Disk 1 Install.2mg"
   ```
   It is unit 1, the boot disk.
2. **Make the blank hard disk:** Disk menu → **New blank 32 MB volume...**, and give it a name, for example
   `harddisk.po` in `disks/`. The name becomes the volume name (`HARDDISK`). It is inserted as unit 2.
   It copies the boot blocks from the disk in unit 1, so make it *after* loading Disk 1 and not before.
   A volume made earlier or by another tool has no boot blocks and will not start up.
3. **Add the other seven disks:** Disk menu → **Insert disk images...**, and select Disks 2 to 8 together.
   The Installer will ask for them by name ("SystemTools1" and so on); with every disk already
   present it finds them itself and you never have to swap.
4. **Restart:** Run menu → **Reset (F12)**. GS/OS only looks for disks when it starts, so this step is
   needed after inserting. The Installer opens after a little while (about 2.5 minutes of emulated time;
   the **Max** button in the Run menu gets there faster).
5. **Check the target.** The Easy Update screen says which disk it will install on. It should say
   `:HARDDISK`. If it says `:Install`, click **Change Disk** (with only two volumes it just toggles between them).
6. **Install:**
   - *Easy Update* is the simple button, and it copies System 6 onto the disk.
   - *Customize* is the route Apple's own help recommends for a hard disk: keep "\*System 6: Hard Disk
     or FDHD" selected, check "Disk to update" says `:HARDDISK`, click **Install**, then **Perform This
     Update**. (If "Disk to update" says `:Install` here, use the Easy Update arrow button to go back,
     use Change Disk, and come back.)

   Either way it runs for a few minutes. If a "Please insert the disk" box appears, click OK. It ends with
   "The Installation script has been successfully executed."
7. **Quit the Installer** (you will land in the System 6 Program Launcher, which is normal), then close
   the emulator.
8. **Boot from the hard disk.** Start again with only the hard disk:
   ```sh
   cargo run --release -- roms/ROM3.bin disks/harddisk.po
   ```
   You should get the Finder desktop with a `HARDDISK` icon.

### If something goes wrong

- *It stops at a black or green text screen showing `BRK` and `00/0801`*: the volume has no boot blocks.
  Make it again (step 2) with Disk 1 loaded first.
- *The Installer's target never changes from `:Install`*: you inserted the volume after the machine had
  started. Press Reset (F12) so GS/OS sees it.
- *More memory:* Run → Memory (256 KB to 8 MB; 1 MB is a ROM 03's own RAM). Changing it restarts the machine.
- Details of what was tried and verified are in `docs/compat.md`.

## What has been tried

Checked by running them in the emulator (the demos against videos of a real machine). Details are in `docs/compat.md`.
**TBC** means not tried yet: we will work through those as disks turn up.

| What | Tried for | Status | Result |
|---|---|---|---|
| Tom Harte's SingleStepTests 65816 | CPU instructions, flags and bus cycles (in the `m65c816` crate) | Tested | 5.08 million cases pass |
| Apple Dealer Diagnostics disk | ROM, speed and interrupts, memory banks, ADB, disk drives, sound | Tested | All the tests run |
| Apple IIgs Diagnostics v2.2, v3.0, v3.1 | The same subsystems on the other dealer disks | TBC | |
| Apple Service Diagnostic v4.1 | Hardware checks shared by the IIe, IIc and IIgs | TBC | |
| ROM self-test (Open Apple + Option + Control + Reset) | Mega II, VGC and motherboard RAM start-up | TBC | |
| GS/OS (System 6.0.2) | Installing onto a hard disk and booting from it: SmartPort, ProDOS blocks, mouse, Super Hi-Res | Tested | Works |
| Hard disk (SCSI card) | Creating a volume, reading and writing files | Tested | Works |
| 3.5" disk | Reading and writing (GS/OS, formatting, copying) | Tested | Works; writes go to the image file |
| 5.25" disk | Reading and writing (DOS 3.3, ProDOS) | Tested | Works; writes go to the image file |
| CPU Speed (`Gsinf32b.2mg`) | Clock speed, and the effect of the speed settings | Tested | Runs; the disk motor slows the CPU to 1 MHz |
| FTA demos: Modulae, Nucleus | Sound and graphics, compared with YouTube videos of a real IIgs | Tested | Run; Nucleus needs 2 MB |
| FTA X-Mas Demo | Screens in order against a video of a real IIgs; the menu with snow and the carol | Partly | Runs; the periodic blank-screen flicker is fixed. Intro tearing and the music are still TBC |
| The Gate (Seven Hills Software) | Synchronised audio and Super Hi-Res | Tested | Plays into the dungeon with stereo music (Sound > Stereo). Music tempo is 5-10% faster than the two recordings we have, one of which is also lower in pitch, so left alone |
| SynthLAB, NoiseTracker, SoundSmith | Multi-voice playback on the Ensoniq chip: oscillators, interrupts, sound RAM | TBC | |
| Prince of Persia | Apple II compatibility, changing the CPU speed, the falling-potion colour effect | Tested | Works |
| Pirates! | An 8-bit Apple II game: keyboard and joystick, the copy-protection questions | Tested | Works (the menu drift is fixed) |
| Montezuma GS | A modern IIgs game | Tested | Runs from a System 6 hard disk with 8 MB of RAM |
| Rastan, Out of This World, Task Force | Native 16-bit games: shadowed Super Hi-Res, tight vertical-blank timing | TBC | |
| California demo (GSA, 1990) | A demo: graphics and sound | Partly | Boots on ROM 3 with 1 MB and runs through the title, the licence plate and the chessboard scroller. Sound and timing are not yet compared with a recording |
| Arkanoid, Arkanoid II | Games: a mouse click to start, the mouse as the paddle | Tested | Work; the paddle follows the mouse left and right across the whole playfield |
| Gauntlet (Mindscape) | A simple 8-bit game: basic Super Hi-Res rendering and standard system calls | TBC | |

## Tests

`cargo test` runs the unit tests. Tests that need the ROM skip themselves when `roms/ROM3.bin` is absent;
`REQUIRE_TEST_DATA=1` makes them fail instead. `cargo run --release --example boot -- roms/ROM3.bin 2` boots headless and prints the text screen.
`cargo build --no-default-features` builds the library
without the window.
