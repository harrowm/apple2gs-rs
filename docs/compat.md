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
