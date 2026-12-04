# Compatibility status

| Area | State |
|---|---|
| ROM 03 boot to start screen | Works (integration test) |
| ROM 01 | Memory map supported; not booted (no image available) |
| Text, lo-res, hi-res, double modes, Super Hi-Res | Rendered per frame; not raster-timed |
| Keyboard | ASCII only via ADB keyboard register |
| Mouse | Relative ADB mouse via capture (click the screen, F9 releases); untested with real software beyond the Tour |
| Joystick, paddles | Not implemented (axes read as timed out) |
| Slot-7 block device (ProDOS/SmartPort, firmware level) | Boots a synthetic image and the Tour of the Apple IIGS 2.0 disk (to its loading screen); GS/OS untested |
| Disk II / 3.5" bit-level IWM, WOZ | Not implemented (register file only) |
| Ensoniq DOC, sound GLU | Implemented from the datasheet; unit tested; ROM beep verified |
| Speaker | Implemented |
| SCC serial | Register file only; no data transfer |
| Interrupts (VBL, 1 s, 1/4 s, scan line) | Implemented |
| Fast/slow speed, 14M-accurate timing | Implemented |
| Save states | Implemented (File menu, F6/F7); not portable across versions |
| Raster-effects timing | Not implemented |

See `decisions.md` for design choices and `verify.md` for facts to check against hardware or docs.

## System 6.0.2 (Install disk, ROM 03, 1 MB)
- Boots to the Apple IIGS Installer after about 2.5 minutes of emulated time (needs interrupt-vector
  pulls from ROM, D16).
- **Installing to a hard disk works.** Earlier "Easy Update stays greyed" was a misreading: with a blank
  volume in unit 2 the Installer starts on `:HARDDISK` with Easy Update enabled, and Change Disk with only two
  volumes just toggles back to `:Install`. Easy Update is meant for 800K floppies; for a hard disk use
  Customize, keep "*System 6: Hard Disk or FDHD", target the new volume, Install, "Perform This Update".
- The Installer asks for disks 2-8 by volume name. Insert them as extra read-only units so they are already
  online (headless: `EXTRA_RO="disk2,disk3,..."` in `disk_run`; the GUI can insert more than one image).
- The Installer does not write boot blocks 0-1. A new volume therefore needs them before it will boot; the
  GUI's "New blank volume" copies them from the disk in unit 1 (they are identical on Disks 1 and 2). With
  them, the installed volume boots to the Finder desktop (checked headless, about 2 min emulated).
- Disk writes go straight to the image file (D21), so `disk_run` installs persist with no flush step.

## Modulae (FTA demo, 800K floppy image)
Status: **does not run yet.** What the disk does, found by tracing it headless (no other emulator's source consulted):
- Block 0 boots through our slot-7 device, then the demo's loader calls **slot 5** (`JSR $C50D`, the IIGS's
  built-in 3.5" SmartPort) directly. That used to fall into the ROM's real 3.5" firmware, which needs the IWM,
  so the demo printed "MODULAE Loading Error !". We now answer the slot-5 entry points (`$C50A` ProDOS, `$C50D`
  SmartPort) with the same units; host status reports no devices there so GS/OS does not see each image twice.
  With that, stage 1 reads its blocks (block 1 to `$0A00`, blocks 7-12 to `$9400-$9FFF`) and starts.
- Stage 2 (`$9400`) checks that banks `$00-$0F` are distinct RAM (1 MB is enough; more RAM changes nothing),
  replaces the ROM's `$E1:0000` toolbox/interrupt jump table with `CLC; RTL` stubs, clears the SHR screen and
  then loads the rest of the disk with **its own track loader** (`$9899` and friends), which reads the ROM
  3.5" driver's workspace in `$E1:0F2C-$0FCC` and calls slot-5 commands 3 and 4 with `$E1:0F90` set up. Nothing
  is ever read from the disk after that, so the packed data it expects at `$0B:0000`, `$00:1000` and `$0A:0400`
  is never there; the decompressor runs over zeros and the CPU jumps to `$1000` (zeros), a BRK storm in the ROM
  handler, black screen.
- Conclusion: Modulae needs the **real ROM 3.5" driver running against emulated IWM and a 3.5" drive** (GCR
  tracks built from the image), not a firmware-level shortcut. That is the "5.25"/IWM" gap above, enlarged to
  3.5" and bit level. Past that it will also want (a) **per-scan-line palette and SCB changes** (we render each
  frame from the state at the end of it), (b) scan-line interrupts timed per line, and (c) the 32-oscillator DOC
  driven hard (implemented from the datasheet, tested only lightly).
- Next steps, in order: IWM + 3.5" drive with the ROM driver; per-line SHR rendering; DOC checks against the
  demo's music.
