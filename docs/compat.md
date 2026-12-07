# Compatibility status

| Area | State |
|---|---|
| ROM 03 boot to start screen | Works (integration test) |
| ROM 01 | Memory map supported; not booted (no image available) |
| Text, lo-res, hi-res, double modes, Super Hi-Res | Rendered per scanline as the beam passes (SHR palette/pixel changes, Apple II mode and page changes mid-frame all show); hi-res is block colour, not NTSC artifacts |
| Keyboard | ASCII only via ADB keyboard register |
| Mouse | Relative ADB mouse, captured automatically while the pointer is over the screen (or click to capture and F9 to release, with Input > Capture automatically off); untested with real software beyond the Tour |
| Joystick, paddles | Game-port timers (`$C070`, `$C064-$C067`) and buttons; the Input menu maps the arrow keys to a joystick. No real controller support |
| Slot-7 block device (ProDOS/SmartPort, firmware level) | Boots a synthetic image and the Tour of the Apple IIGS 2.0 disk (to its loading screen); GS/OS untested |
| 3.5" bit-level IWM (`--floppy`) | Implemented, writable (see D22); System 6 and two FTA demos load through the ROM's own driver |
| 5.25" Disk II (`--floppy`: .dsk .do .po .nib .woz) | Implemented, writes saved to the file (not `.woz`); the ROM's slot-6 firmware boots synthetic images (sector 0 verified); real software untested |
| Ensoniq DOC, sound GLU | Implemented from the datasheet; unit tested; ROM beep verified; demo music checked against real-hardware recordings |
| Speaker | Implemented |
| SCC serial | Register file only; no data transfer |
| Interrupts (VBL, 1 s, 1/4 s, scan line) | Implemented |
| Fast/slow speed, 14M-accurate timing | Implemented |
| Save states | Implemented (File menu, F6/F7); not portable across versions |
| Raster-effects timing | Super Hi-Res beam-synchronised; fast-RAM refresh modelled (about 4% fast against a recording); DMA and VGC bus stalls not modelled |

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

## Running the FTA demos

Both are 800K images run from the built-in drive: `apple2gs ROM3.bin --floppy MODULAE.2MG` (press ESC at the
intro for the music player) and `apple2gs ROM3.bin --floppy Nucleus.2mg` (press a key at the title).
**Nucleus needs 2 MB of RAM or more** (Hardware > Memory); at the stock 1 MB it stops with "Not Enough
Memory". It ejects its own disk once loaded, so Hardware > Power cycle (and a RAM change) puts the floppy back.
Each was checked against a real-hardware recording for pitch, timing and the basic effects, and both are close.
Frame-exact raster effects have not been compared.

## Prince of Persia (Apple II, 5.25" and 3.5")

`apple2gs ROM3.bin --floppy "Prince of Persia (PopMaker) Side A (IIe Keyboard Fix).woz"` (or the Debug Keys side A, or the
cracked 3.5" IIc+ `.po`) boots through the ROM's own slot-6 or slot-5 firmware: Brøderbund logo, story screens, the
attract demo, and (after a key press) level 1 with the game polling the game port and flipping pages every frame.
The slow-fall/flash colour effect works in the real game: with its `vibes` flag set it writes `$C05E` on each page
flip and the picture changes from blue/orange to violet/green (checked by setting the flag in memory, not by drinking
the potion). Compared with an hour-long Apple II longplay recording (composite video, not a IIGS): the intro screens appear in the same
order, and the gaps between them match within about 1% (14.5 / 8.9 / 14.3 s in the recording, 14.7 / 9.0 / 14.3 s ours; the
longer gaps 34.3 / 14.6 s against 34.2 / 14.4 s), so speed is right. The colours differ by design: on composite video the
dithered double hi-res art blends into an orange sky and blue mountains, while the IIGS RGB output (what we model) shows
each 4-dot group as its own colour. Not yet checked: the colours on a real IIGS, hi-res artifact colour, the easter eggs,
side B, saving and sound.

## Montezuma GS (V5 bootable 800K image)

Needs more than the default 1 MB: with 1 MB the START application fails (a blue screen, then back to the Finder); with
8 MB (Hardware > Memory) it runs. The image's own disk is full and has no `/System/Tools/Tool018` (QuickDraw II Aux), so
booting it by itself stops with "Could not handle error $0044"; boot from a System 6 hard disk with the game as a second
volume instead (`apple2gs ROM3.bin harddisk.po MontezumaGS-V5-Bootable-800K.po`, then open `System.Disk`, `SYSTEM`, and
double-click `Start`). Why booting it alone fails is not understood *(verify)*: the ROM reports no tool set `$12`.

## X-Mas demo (FTA, 800K floppy image)
`apple2gs ROM3.bin --floppy XMASDEMO.2MG` with 2 MB of RAM. It decrunches its data first (the red bar says
DECRUNCHING); click the mouse only after it says CLICK MOUSE, which takes about 35 s here. A click earlier is ignored.
After the click it decrunches again, then shows the menu (Bullwinkle: The Sequel, The Split Demo, ... with snow over
the X-MAS logo) and plays the carol.
- **Compared with a recording of the real machine** (an MP4 kept in `disks/`, not committed): the screens match in order
  and content: the title and scroller, DECRUNCHING, CLICK MOUSE, DECRUNCHING, then the menu. The recording has a few
  glitchy green and white strips at the bottom of the menu, which is what the demo's switch from Super Hi-Res to the
  Apple II modes near row 190 looks like on a real monitor.
- **The flicker to a grey or black screen with a coloured border (found in the window, not in the recording):** the
  renderer threw away the Super Hi-Res frame as soon as the demo switched it off, so any host frame drawn in the short
  window showed a blank Apple II screen. Fixed by drawing both kinds of mode into one canvas as the beam passes (D23). A
  scan of every frame of a 200 s headless run found no such frame afterwards. *(verify in the window)*
- Not yet compared: the tearing to the right of the zooming X-MAS word in the intro, and the music against the recording.

## Modulae (FTA demo, 800K floppy image)
Status: **loads and shows its first picture** with the real 3.5" drive emulated (`--floppy disks/MODULAE.2MG`,
or Disk → Insert 3.5" floppy then Reset). Running on past the first picture (animated letters); DOC music and exact timing still to check.
What the disk does, found by tracing it headless (no other emulator's source consulted):
- Block 0 boots, then the demo's loader calls **slot 5** (`JSR $C50D`, the built-in 3.5" SmartPort) directly,
  and stage 2 (`$9400`) loads the rest of the disk with **its own track loader**, which reads the ROM 3.5" driver's
  workspace in `$E1:0F2C-$0FCC`. That needs the real ROM driver on a real IWM and drive, so a firmware-level
  shortcut is not enough.
- Stage 2 also checks that banks `$00-$0F` are distinct RAM, replaces the `$E1:0000` jump table with `CLC; RTL`
  stubs and clears the SHR screen.
- Now: `iwm.rs` (read shifter, state lines), `drive35.rs` (status/control functions, stepping, motor, tachometer,
  head select) and `gcr35.rs` (GCR 6-and-2 tracks built from the block image: zoned 12 to 8 sectors, 394 to 590 rpm).
  While a 3.5" disk is in the IWM the slot-5 hook is off and the ROM's driver does everything; it boots the System
  6 Installer from the emulated drive in real time (about 45 s of emulated time for the first screen).
- Super Hi-Res is drawn as the beam passes (`video.rs`, `raster_to`), so mid-frame palette/SCB changes and
  mid-line palette writes show where the real machine shows them. With that the demo's globe and spinning letters
  draw. The other video modes are still drawn a frame at a time.
- DOC (checked by tracing the demo's sound-chip traffic): it loads about 60 KB of samples into DOC RAM during the
  disk phase, runs oscillator 0 as a **53 Hz timer** (free-run, interrupt enabled, frequency `$00FA`, 30 oscillators
  enabled: 894,886 slots/s / 32 / (2^17/250) = 53.3 Hz, and the demo's measured 107 interrupts in 2 s agrees), and
  its handler acknowledges each interrupt through `$E0` (reads `$41`) and reads oscillator 31's control. That
  matches the datasheet model (unit test added).
- **The music needed one DOC fix.** The ROM's interrupt handler reads `$E0` (getting `$41`) and then calls the
  demo's handler, which reads `$E0` *again*, ignores bit 7 and takes the oscillator number from bits 5:1. Our
  register returned `$FF` the second time (nothing pending), so the demo took it for oscillator 31 and never ran
  its music tick. The register now keeps the last oscillator number after the interrupt is cleared (bit 7 reads 1:
  IRQ line high). With that the player programs swap-mode voice pairs and the audio is present all the way
  through (steady level checked over 20 s). *(verify against hardware)*
- Timing: fast-RAM refresh now steals one fast cycle about every 3.5 us (Hardware Reference: about 8% for programs
  in RAM, none in ROM); the slow-clock synchronisation and the long first cycle of each line were already modelled.
  The demo still runs, music and visualiser included.
- **Checked against a recording of the real machine** (an MP4 of Modulae on real hardware, kept in `disks/`, not
  committed). Intro music: the pitch-class profile matches with zero transposition (C-sharp dominant, 69 Hz drone vs
  the recording's 68.8 Hz). Tempo was first 2.8% fast; the cause was the DOC's oscillator count, which is the enable
  register's bits 5:1 **plus one** (datasheet: 62 enables all 32, 34 slots), not bits 5:1. The demo's timer is then
  33 slots / (2^17/250) = 51.7 Hz and the beat period matches the recording within 0.2% (1.084 s vs 1.082 s over four
  beats). Stage 2 (ESC) plays other tracks than the segment I compared, so it is not yet checked.
- **Effects timing vs the recording** (`examples/frame_metrics.rs`; the recording is not in the repo). A frame-by-frame
  match is not possible: the ring text and its rotation angle depend on how long the intro has been running, and our
  frames and the recording's never coincide. What can be compared is the *cadence*: the ring pauses between messages
  at fixed points of the intro. In the recording the pauses are 18.75 s, 9.95 s and 18.7 s apart (centre to centre);
  ours were 17.8 / 9.6 / 17.8 s with refresh only on fast-RAM cycles (5% fast), 19.5 / 10.7 / 19.7 s when refresh was
  charged on every cycle (4-8% slow) and 16.5 / 9.0 / 16.5 s with no refresh at all (12% fast). The demo's speed depends
  on the CPU's real speed, so this checks the timing model. Now: refresh is absorbed by ROM and slow-clock cycles
  and costs a cycle on fast-RAM and internal cycles; ours are 18.0 / 9.6 / 18.0 s, about 4% fast. The rest is unexplained
  (candidates: the refresh stall length, bus stalls we do not model).
- Still to do: compare stage 2 track by track, compare the effects' timing with real hardware (we have none
  to hand), DMA/VGC bus stalls, the border.

### How the 3.5" drive was verified
No sector was written from memory: the ROM's own driver is the oracle. It rejected our first tracks until (1) the
gap between address and data field was long enough for its 25-byte window, (2) the data checksum bytes were in
the order c3, c2, c1, and (3) status function `$0C` read 1 for "disk changed" (the programming note says the
opposite). Each of those was found by reading which check in the ROM routine (`$FF4C4F`, `$FF4CDD`, `$FF49CF`)
failed.

## Apple IIgs Dealer Diagnostics v3.0 (3.5" disk)

Run headless by typing keys at its menus. Passing (no failure screen): ROM Test, System Speed/Interrupts, MMU/IOU,
Serial Crystal and Serial Internal (the SCC's baud generator zero-count interrupt and local loopback, `scc.rs`), Main Logic Board RAM (about 205 s of emulated time; it crashed through an ADB interrupt until ADB answers were given a delay, see below), Sound Circuitry (the ROM's interrupt test needs a `$E0` read to flush events held for a disabled interrupt), Clock RAM (needed three RTC fixes: the chip stays selected between bytes, commands ignore their low two
bits, and the seconds counter runs). Failing or incomplete:

- Disk Port (see below), Memory Expansion (1.25, 1.5 or 2 MB card), Video, and the interactive Keyboard, Mouse and Joystick tests have been run and pass. The External Serial Ports Test needs a loopback cable: answer N.

The window used to leave the any-key-down flag set forever and let a second key in one frame overwrite the first; both fixed.

Character Generator Test: it opens `CHARS/<language>` for each of nine languages (Swedish first) and the image has no
`CHARS` folder (the eight 8 KB language files sit in the root). That is a disk-layout problem, not a language setting:
BRAM is not involved. Moving those files into a new `CHARS` folder (done on a copy, outside the repo, as `disks/` is
git-ignored) makes the test run and show "Language: Swedish". It uses our own font, since the Mega II character ROM
is not readable from the system ROM (D11a).

Keyboard/Mouse tests: the Dealer Diagnostics also expects `CKBDS/` and `RKBDS/` folders (the keyboard layout files for each
language sit in the root of the image), made the same way as `CHARS/`. Standard, Extended IIe and Numeric Keypad keyboard
tests then start and wait for keys (Control-C leaves). The ADB Keyboard Test reads the keyboard micro's own ROM
(`$1400`-`$1FFF`, command `$09`, three kilobytes) and checks it; the emulator has no copy of that ROM, so the test cannot
pass. The mouse and joystick tests are interactive (they report button and position).
ADB responses now arrive after a delay (about 0.5 ms, then 0.1 ms per byte): with the answer there at once, the ROM's
interrupt handler took it from the polling read that was about to collect it, and the test crashed.

The External Serial Ports Test asks whether a loopback cable is fitted; there is no real serial port, so answer N (or skip it).

Disk Port Test: it creates, writes, reads and deletes a `testfile` on every writable ProDOS volume it finds, so it needs a
second disk. Either of these passes it (answer Y at the prompt):
- Boot the diagnostic from the 3.5" drive and put a blank volume in 3.5" drive 2 (the library API `iwm.insert35(1, ..)`;
  the window has one 3.5" slot). The ROM's own driver writes through the IWM.
- Boot the diagnostic as the first disk and add a blank slot-7 volume as the second (`cargo run --release --example mkblank --
  blank.po BLANK 1600`, then `apple2gs roms/ROM3.bin diag.po blank.po`).
With nothing else attached it fails: it removes the boot disk's own unit from the ProDOS device list and finds nothing else.
It briefly writes `testfile` to the diagnostic image itself, so use a copy.

ADB Keyboard Test: its first step is the ROM's own microcontroller self-test (ROM routine at `$FF6F11`). It sends command `$0D`
and takes the byte as the micro's version (6 or more: the ROM starts at `$1000`, else `$1400`), reads the whole micro ROM a
byte at a time with command `$09` (address low, high), adds up its 16-bit words from offset 0 with the carry chained, and
accepts `$2672` (or `$F772`). We do not have the micro's ROM, so the emulator serves a stand-in that is all zero but the first
word (`$2672`), which passes. After that the test shows its keyboard layout screen and waits for keys (press Control-C to exit).
If you have a dump of your own machine's micro ROM (4096 bytes from `$1000`, or 3072 from `$1400`), put it beside the ROM as
`roms/adbrom.bin` and the emulator serves that instead (never committed). Found by tracing the diagnostic and disassembling
the ROM.

Memory Expansion Card Test (Choose Tests > RAM Tests > b): it looks for RAM in banks `$10` and up (ROM 03's own 1 MB is below),
so the Memory menu must be set to a card size: 1.25 MB (256 KB card), 1.5 MB (512 KB) or 2 MB (1 MB). At the stock 1 MB it says
the card was not detected and fails (as a machine without one would); at 4 MB or 5 MB it says "wrong amount of RAM" (it only
accepts 256K, 512K or 1024K cards). With a valid size it tests each bank and finishes ("Testing finished"): about 30 s emulated
for 4 banks, a few minutes for 16. No emulator change was needed.
