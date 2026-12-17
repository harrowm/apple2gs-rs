# Decisions log

Decisions made while building, newest last. Each says what, why, and how to revisit.

## D1. Licence: MIT OR Apache-2.0, clean room (2026-12-03)
Owner's choice. **No GSplus, KEGS or MAME source is read.** Facts come from Apple's manuals,
the Ensoniq datasheet and public hardware write-ups, and from running a real ROM (the ROM is a
black-box oracle: if it boots, our hardware model is right enough). Anything recalled from memory
rather than a document is tagged *(verify)* in the code and listed in `docs/verify.md`.

## D2. Crate name `apple2gs-rs`; ROM 03 first (2026-12-03)
Owner's choice. ROM 01 support is a later, smaller step.

## D3. ROM supplied by owner at `roms/ROM3.bin` (256 KB, never committed) (2026-12-03)
Tests that need it print SKIPPED when it is missing (`REQUIRE_TEST_DATA=1` makes them fail).
This lets the real ROM serve as the integration test from M1 on.

## D4. Time base is the 14.318 MHz "14M" clock, not 28.636 MHz (M2)
All IIGS timing is a whole number of 14M ticks: a fast CPU cycle is 5, a slow (1 MHz) cycle is
14, and a scanline is 912 (one long cycle of 16 plus 64 of 14). A coarser unit means smaller
numbers and the same accuracy.

## D5. No page table yet: the memory map is a function (M1)
`Hw::map` decides where an address goes from the switch state on each access. The plan called for
a rebuilt page table; do that only if profiling in M9 shows this is hot.

## D6. Language-card bank 2 lives under the I/O window (M1)
LC bank-2 `$D000` RAM is kept in the physical RAM at `$C000-$CFFF` of the same bank, which is
otherwise unused (I/O sits there). This is a modelling choice; software cannot tell.

## D7. The real ROM is the integration oracle (M3)
Bring-up is driven by running ROM 03 and tracing where it waits (`examples/trace.rs`, `dis.rs`,
`boot.rs` with `TRACE_IO`). Each blocker became a device model: `$C046` bit 7 (mouse button) sent
the ROM to its diagnostics screen; `$C0EF/$C0EE` need an IWM mode register; the IWM write path
needs a shifter underrun; the ADB micro needs the 8-byte `SYNC` command. Unknown I/O reads return 0
(not stale bus data) and are counted in `Hw::unknown_io`.

## D8. ADB micro modelled at command level (M3)
Parameter counts come from observing the ROM (`SYNC` = 8 bytes). Timing of the real micro is not
modelled; commands complete instantly.

## D9. IWM write timing (M3)
A byte takes 8 bit cells (4 us, or 2 us in fast mode) to shift out; the handshake register's
underrun bit goes low when the shifter runs dry. Read path and drives come in M5.

## D10. Fixed 640x400 canvas; whole-frame rendering (M4)
Super Hi-Res fills the canvas; Apple II modes are 560x384 centred in a border of the border
colour (the real border is wider). The frame is rendered from memory in one go, with SHR
control bytes and palettes read per line. Mid-frame raster changes (palette swaps from scan-line
interrupts) are therefore not shown yet: rendering each line as the beam passes is an M9 item.

## D11. Own 5x7 font (M4)
The Mega II's character ROM is not in the system ROM, and no font may be copied (clean room). `font.rs`
is a plain 5x7 face drawn for this project. MouseText ($40-$5F with ALTCHARSET) shows as a block.

## D11a. Is the text font inside ROM 03? Checked: not in a recognisable form (M5)
The owner suggested the character font lives in the system ROM. We scanned `ROM3.bin` for the rows of an
`A` glyph in plain, bit-reversed, inverted and shifted 7-bit forms, and for `3E 22 22` runs: no hits. The
IIGS ROM does carry QuickDraw II fonts (a different, strike-format layout for Super Hi-Res), but not a
text-mode character generator we can read. We keep the project's own 5x7 font (D11) as the default; see D11b
for the optional real font.

## D11b. Optional character generator file `roms/charrom.bin`
If `charrom.bin` sits beside the ROM, the window uses it instead of the built-in font: 160 glyphs of 8 rows
(ASCII `$00`-`$7F`, then 32 MouseText), 7 pixels per row, bit 6 leftmost (`font::CharRom`, `Hw::set_chargen`).
It is git-ignored like the ROM and never committed. `examples/charrom_from_dealer_disk.rs` builds it from the
user's own copy of the Apple IIgs Dealer Diagnostics disk, whose Character Generator Test keeps a hi-res
picture of the test screen per language; the English picture holds every printable ASCII glyph and MouseText.
The Mega II's inverse and flash forms are still derived from the normal glyphs. With it loaded, the test's
flashing shows only the accented characters of the other languages, as on a real machine.

## D12. Disks: firmware-level SmartPort/ProDOS first, bit-level IWM later (M5)
A slot-7 card with a 256-byte firmware page (boots block 0 of unit 1) and entry points that the
emulator intercepts (`Gs::step` notices the PC arriving at `$C7F0`/`$C7F3` while the card ROM is mapped and
performs the call in Rust). Gives hard-disk and 800K ProDOS-order images (`.po`, `.hdv`, `.2mg`). Proven by
booting a synthetic image through the real ROM (`tests/disk_boot.rs`). NOT yet done: Disk II (5.25") and 3.5"
at the bit level through the IWM, WOZ, DOS-order images, SCSI. The SmartPort path (GS/OS) is implemented and unit
tested but not exercised by a real GS/OS disk: none is available locally.

## D13. Sound: DOC is a pure state machine; scans are batched; output is mono 48 kHz (M6)
`doc5503.rs` follows the datasheet (register map, modes, address formula, `$E0` format, enable-count rate).
The chip is stepped lazily to the machine clock on every register access and once per instruction by the IRQ
poll. A scan updates all active oscillators at one instant (not slot by slot), which is inaudible. Output is
resampled by sample-and-hold to a fixed 48 kHz mono stream with all oscillators summed (the real chip routes
them to 8 voice channels; the IIGS mixes them for the speaker). The speaker at `$C030` is added as a +/-0.25
square wave. The mix divisor (128 x 255 x `MIX_DIVISOR`) is a loudness choice, not from a document: it was 8, which measured
10-13 dB (RMS) quieter than recordings of real hardware playing the same demos (X-Mas, Modulae, Nucleus); now 2.

## D14. Sync/AM and swap are interpreted from a terse datasheet (M6)
Sync (even oscillator): when it completes a cycle it restarts itself and its odd partner. AM (odd oscillator):
amplitude comes from the previous even oscillator's sample and both volumes are ignored. Swap: halts at the end of
its table and clears the partner's halt bit. A zero sample byte halts in every mode. Free-run raises an
interrupt each time the table wraps. All of these are best readings; see verify.md.

## D15. GUI is a default feature that library users can switch off (M8)
`gui` is on by default, so `cargo run --release -- roms/ROM3.bin disk.po` opens the window; a library user
sets `default-features = false` and CI checks that build. The `gui` feature builds `src/bin/apple2gs.rs` (eframe/egui window, cpal 48 kHz mono audio, typed keys to the
ADB keyboard register, Alt/Cmd as the Apple keys, disks from the command line). The window is not exercised by automated tests; the debugger core (`machine::debug`) is.
Keys are ASCII only for now: no ADB key codes, so no modifier-only or raw-key software.

## D16. `$C071-$C07F` read ROM; interrupt-vector fetches always come from ROM (found with the Tour and System 6)
The ROM's BRK/IRQ/NMI vectors point at `$00:C071-C07F`, where the firmware keeps small stubs that `JML` into
the `$E1:0000` vector table. Those I/O-page addresses return the last ROM bank's bytes. Separately, once a
program turns language-card RAM on, bank-0 `$FFE0-$FFFF` would read RAM, and a VBL interrupt then jumped through
garbage. The first model was "ROM until written per byte", but the System 6 Installer copies a code image over
`$FFE0-$FFFF` (that region holds ordinary code, executed from RAM) with interrupts enabled; the next interrupt
fetched half-copied vectors. So: the CPU's vector-pull cycle (`Bus::read_vector`, VPB low) is always answered by
the ROM, while data and opcode reads of those addresses see the RAM. Unverified against hardware: see verify.md.

## D17. Save states use serde + postcard; the ROM is not stored (M9)
`machine/snapshot.rs`: `Gs::save_state` / `Gs::load_state`. The CPU is serialised through m65c816's own `serde`
feature, so its hidden state (pending interrupt, WAI/STP) comes along. A state records a ROM checksum and the RAM
size and refuses to load into a different machine. Slot-7 disks are included. Format is `A2GS` + version byte +
postcard; bump `VERSION` whenever a serialised field changes. States are not portable across versions. Host
audio and the transient sample queue are cleared on load. GUI: File > Save state / Load state / Quick save (F6) /
Quick load (F7), as in atom-rs; the extension is `.a2gsstate`.

## D18. Mouse: relative motion with capture, like other emulators (M9)
The ADB mouse reports *relative* counts and the IIGS draws its own pointer, so absolute host positions cannot
be mapped. Click the emulated screen (or press F9, or Input > Capture mouse) to capture: the host pointer is
hidden and locked (`CursorGrab::Locked` on macOS, `Confined` elsewhere), raw motion (`Event::MouseMoved`)
divided by the display scale feeds `Adb::mouse_move`, and the primary button feeds `Adb::mouse_button`. F9 or
losing window focus releases it. Esc is not used to release because IIGS software uses it. A "mouse speed"
slider scales the counts. `$C024` format from the Hardware Reference: bit 7 = 1 when the button is up, bits 6-0 a
signed delta. The ROM's own reader takes the first byte (status bit 1 clear) as X and the second as Y, contrary to the manual text, so X is queued first. Deltas beyond +/-63 are
queued over several pairs. Unverified: the units of macOS raw motion (see verify.md).

## D19. Audio: box-filtered output, DC-blocked, paced by the audio device (M9)
Plain sample-and-hold of the 26 kHz DOC scans at 48 kHz was harsh, so the DOC now outputs the *average* of its
piecewise-constant mix over each output period (`Doc::settle`). The speaker (a +/-0.25 step per `$C030`) left a
permanent DC offset, so `Sound::take_samples` runs a one-pole ~4 Hz high-pass. The GUI keeps 50-200 ms of audio
queued and runs extra or fewer emulated ticks to hold that level at 1x speed (an underrun is audible as a click),
and fades out of an underrun instead of cutting to zero. Audio cannot be judged headless: the Tour's music was
checked only for plausible oscillator setups (see `examples/doc_dump.rs`).

## D20. Window settings are remembered in `~/.config/apple2gs-rs/settings.json`
Speed (and Max), fast RAM size, volume, mute, mouse speed and integer scaling are saved as plain JSON when
they change (not while a mouse button is down) and on exit. A missing field takes its default and values out of
range are clamped, so a hand-edited or older file still loads. Same layout as the sibling `atom-rs`
emulator. Disk images are not remembered: they come from the command line.

## D21. Disk writes are written through to the image file
Each image is held in memory for reads, and every block the guest writes is also written to the file at once
(a seek and a 512-byte write; a 2IMG's header offset is respected). The file is therefore never behind the
emulator, a crash loses nothing the OS had accepted, and the earlier "flush every ~2 s" timer, which rewrote
the whole 32 MB image, is gone. If the file cannot be written the guest gets an I/O error and memory is left
unchanged. Restoring a save state writes the restored images out in full, since they replace what the files
held. Reads never touch the file.

**BRAM is remembered.** The 256 bytes of battery-backed RAM are saved to `~/.config/apple2gs-rs/bram.bin` whenever a program
changes a byte (checked every frame, and on exit) and loaded at start, so Control Panel settings last like they do on a real
machine. Delete the file to get the ROM's defaults back. The checksum in `$FC-$FF` is the ROM's business: the file is the
bytes as the ROM left them.

## D22. The 3.5" drive is emulated at bit level; the slot-5 firmware hook is off while a floppy is in it
The IWM reads bits from a track stream built from the block image (`gcr35.rs`), at 2 us a bit, with the drive's
protocol (CA0-CA2 + SEL select a function, LSTRB strobes a control function, the sense line returns status) in
`drive35.rs`. Reasons: demos like Modulae call the ROM's 3.5" driver and read its workspace, and only the real
driver can fill that in. Disks given as SmartPort units (hard disks, the Installer set) still use the firmware-level
slot-7 device, so GS/OS installs are fast. (Writes were added later: see D22.)

**3.5" writes.** The IWM write shifter hands each finished byte to the selected drive, which lays its 8 bit cells on the
cached track (bytes in one write follow each other, since the IWM's 29-tick byte clock and the drive's 28.636-tick bit clock
differ slightly). Leaving write mode, stepping, changing side, stopping the spindle or ejecting decodes the track
(`gcr35::decode_track`: address and data fields, all checksums) and copies the changed sectors into the image; `Gs` writes
those blocks straight to the file, like SmartPort units (D21), and keeps the power-cycle copy in step. A file that cannot be
opened for writing makes the disk write-protected (the sense line reads it). Only 3.5" drive 1 has a file; drive 2 is memory
only. Sectors are accepted in any order and any gap layout, so ROM-formatted tracks work. Erase-head and mid-gap behaviour
are not modelled *(verify)*. 5.25" writes: see D26.

## D23. Super Hi-Res is rendered as the beam passes; other modes are still per frame
`Hw::raster_to` draws the SHR pixels the beam has crossed, from memory as it is at that moment. It runs after every
instruction and before any CPU write into the SHR area (`$E1:2000-9FFF`), so a write splits the line at the beam's
position (display starts at slow cycle 25 of 65). The finished frame is kept for the UI. Cost is a few comparisons
per instruction. Not modelled: the border, DMA/refresh stalls moving the beam, and reads of video RAM by the VGC
seeing shadow-register latency.

*Update (X-Mas demo):* the Apple II modes are drawn by the same beam into the same 640 x 200 canvas, row by row, with
the border colour (as it is when the row is drawn) round the 560-pixel picture. A program that switches Super Hi-Res
off part-way down the frame, as the FTA X-Mas demo does every frame near row 190 (it waits for `$C02E` = `$DF`, writes
`$41` to `$C029`, and restores `$C1` about a millisecond later), now gets Super Hi-Res above the switch and the
Apple II or border below it, as the real beam draws it. Before, an Apple II frame was kept apart and replaced the
whole Super Hi-Res picture, so any host frame that landed in the window showed a black screen with a coloured
border: a flicker every few seconds.

## D27. The frame includes the border, drawn by the beam
The frame is 720 x 480: the 640 x 400 picture (200 scan lines, each drawn twice) with a 40-pixel border all round,
as a real monitor shows it (this supersedes D10's fixed 640 x 400 canvas). `Frame::pixel` still counts from the
picture's corner. Every write to `$C034` is logged with its time (`Hw::border_log`, pruned to a few frames), and a
border pixel is coloured by the log at the time the beam passes it (a pixel is 7/8 of a tick), so a program that
changes the border part-way along a line gets stripes, as the X-Mas demo's scroller does. The canvas is shown once
the bottom border is drawn (`FRAME_END`, scan line 226), not at the end of the 200th row. Apple II pictures leave the
border showing round them. The border history is not saved in a state: a loaded state starts with its saved colour.

## D28. `$C019` is high during vertical blank, and blank starts at display line 192
The Hardware Reference says `$C019` bit 7 is 1 when not in vertical blank. Apple IIgs Technical Note #40 ("VBL
Signal", revised July 1989) says the IIgs is the reverse of the IIe: bit 7 is high while the screen is blanked, and
blanking begins at scan line 192 whatever the mode (eight lines before the bottom of Super Hi-Res), with the VBL
interrupt. We followed the Reference until the X-Mas demo showed red tearing: its draw loop waits for the blanking
bit to *rise* (`LDA $C019 / BPL`), so with the wrong polarity it started its pass at the end of blanking instead of the
start, and wrote about 15 rows behind the beam. With TN #40's polarity the tearing is gone and the loop's speed against the
recording is unchanged. The ROM waits on both edges of the bit in two places, so it does not settle the question.

## D24. Fast-RAM refresh is a one-cycle stall every 50 ticks
The Hardware Reference puts refresh at about 8% for programs in RAM, one cycle about every 3.5 us, hidden when the
CPU runs ROM or the slow clock. `Hw::charge_access` adds one fast cycle (5 ticks) whenever a fast-RAM cycle starts
after the refresh is due, then schedules the next 45 ticks later (about 9%). The phase relative to the scan line is
not known, so it free-runs. Shadowed writes and slow-memory accesses are on the slow clock and never pay it.

Amendment to D24: a refresh that falls due during a ROM or slow-clock cycle is absorbed there for free (the FPI refreshes
alongside them); only fast-RAM and internal cycles pay. Calibrated against the cadence of Modulae's ring animation in a
real-hardware recording: charging every cycle made it 4-8% too slow, charging none 12% too fast, this 4% too fast.

D26: Disk II (5.25") is modelled at the bit level through the same IWM as the 3.5" drive: `drive525.rs` (a four-phase
stepper moving the head in half-tracks, the disk spinning continuously so the bit under the head is a function of
time, 4 us bit cells) and `gcr525.rs` (6-and-2 track encoder; `.dsk`/`.do`, `.po`, `.nib`, `.woz` v1/v2 readers).
`--floppy` and the Disk menu pick the drive kind from the image. The ROM's slot-6 firmware is
the oracle: `tests/disk525_boot.rs` boots synthetic DOS- and ProDOS-order images and the ROM loads the exact sector.

**5.25" writes and the motor slow-down.** Same scheme as the 3.5" drive: the IWM hands each shifted byte to the drive,
which lays it on the track; bytes 8 cells apart go on contiguously, and a byte 9-12 cells after the last leaves the extra
cells as zero bits (the 40-cycle self-sync `$FF`). Leaving write mode, stepping or ejecting decodes the track
(`gcr525::decode_track`: `D5 AA 96` address fields, `D5 AA AD` data fields, checksums) and `Gs` writes the changed
sectors to the file at their offsets (`.dsk`/`.do`/`.po` in the image's own order, `.nib` whole tracks). `.woz` and files
that cannot be opened for writing are write-protected (the sense line reads it); write-protect reads as a bit 7 of
`$C0nE` after `$C0nD`. The IWM write shifter uses a 56-tick bit cell (7 MHz / 28), so a program that loads a byte
every 32 CPU cycles keeps it fed. While a drive motor is on the CPU drops to 1 MHz if the speed register has that
slot's bit set (bit 1 slot 5, bit 2 slot 6): DOS's write loop counts cycles. `tests/disk525_write.rs` writes a track from a
boot sector with a constant 32-cycle loop through the real ROM. The ROM's start-up probe turns phases 1 and 3 on and waits
for the sense line to go high; with a disk in the drive it must (otherwise a writable disk never boots).

D27: Apple II display modes are drawn per scan line like Super Hi-Res: each of the 192 lines is rendered from the switches
and memory as they are when the beam reaches the line (about one instruction's accuracy), and the finished frame is shown.
Mixed mode, page flips and mode changes part-way down the screen therefore appear where the real machine shows them.
Prince of Persia clears AN3 (`$C05E`) with 80COL off to make the screen change colour (slow-fall potion): in single
hi-res this now ignores the high bit's half-dot delay, so orange and blue become violet and green. AN3 starts set at
reset. This is the //e behaviour reported by others; the IIGS's own is unverified *(verify)*.

D28: The game port is a `GamePort` of four axis timers (about 24 us plus 11 us per unit, so 2.8 ms full scale) started
by `$C070`, and four buttons. Buttons 0 and 1 are ORed with the Open Apple/Option key inputs, as on the machine. With
no joystick connected axes read as centred (127): position 0 is full up/left, and Pirates! polls the stick while
played from the keyboard, so its menu selection drifted upward. The UI maps arrow keys to axes 0 and 1 when asked.

D29: NTSC colour (Hardware > "NTSC colour", on by default, saved in the settings). Hi-res and double hi-res are decoded
from their dot stream the way a composite monitor does it (`ntsc.rs`): average four dots for brightness, multiply by the
colour subcarrier for the two colour axes, convert YIQ to RGB. Artifact colours then come out of the maths: lone hi-res
pixels are violet/green or blue/orange by column and high bit, runs are white, dithers blend. The hi-res high bit is a
one-dot delay; double hi-res lags hi-res by one dot. Subcarrier phase was matched to the IIGS colour table's hues
(about 25 degrees rms) and the double hi-res delay to a recording of Prince of Persia on an Apple II. Off gives the
plain RGB colours. Lo-res and text are unchanged.

D30: Coverage is measured on the library, not the window shell. `src/bin/apple2gs.rs` is egui code (menus, window,
audio device, key mapping) that needs a display and a sound card to run, so the tests do not reach it and
`scripts/check_coverage.sh` ignores it (`--ignore-filename-regex 'src/bin/'`). Everything that models hardware, plus the
settings file, is measured without a ROM, as CI does: 98.4% of lines, with a floor per module in `coverage-floors.txt`.
Counting the shell too would read about 85%.

D31: Stereo sound is an option, on by default (Sound > "Stereo", saved in the settings as
`stereo`). The DOC gives every oscillator a channel address in control bits 7-4 and the machine wires the low three to
the 7-pin J25 connector for an optional external demultiplexer (Hardware Reference, Table 5-5 and Figure 5-10); the
built-in jack sums everything to mono. So `doc5503.rs` keeps two extra mixes beside the mono one, left (even channel
address) and right (odd), with the speaker on both, and `Gs::take_audio_stereo` returns them. A stereo card
(2soniq, DarkSound, SuperSonic and so on) splits on the lowest channel bit, so channels 2-7 fold onto 0 and 1; the
four-channel 4soniq is not modelled. The window always opens a two-channel device and sends the mono mix to both sides
when the option is off. Each side keeps the per-oscillator loudness of the mono mix (a voice that is hard left is as
loud as it was in mono), and the mono mix is exactly left plus right. The Gate uses channels 0 and 1: stereo images
measured against its MP3 (left/right balance, left-right correlation 0.53 against 0.49).

D32: The minimum Rust version is 1.96 (`rust-version` in `Cargo.toml`, from 0.6.2). The library alone (`--no-default-features`) builds on
1.85, the minimum for the 2024 edition, but the default build includes the window, and `egui` 0.38 needs 1.95 and one of its
transitive crates (`parlance` 0.1.2) needs 1.96, so a lower number made `cargo install` fail on 1.85-1.95 with a less clear
message. 0.6.1 was released with 1.85 and is otherwise identical.

D33: The mouse is always captured automatically; there is no option and no status message. The ADB mouse is relative, so the host
pointer cannot simply be mapped onto the emulated one. While the pointer is over the emulated screen (and the window has focus and no
menu is in front) the host pointer is hidden and its motion, taken from the change in its position, feeds the emulated mouse; moving it
off the screen releases it, which is why the pointer is never locked. F9 lets go until the pointer has left the screen and come back,
and clicking the screen captures again. The earlier click-to-capture mode with a locked pointer (0.6.x) was removed once this one was
tested. The emulated pointer is not realigned with the host one: it stays wherever the guest left it, so after re-entering the screen
the two are offset. *(verify on Windows and Linux: checked on macOS only)*

D34: Keyboard autopoll follows bit 0 of the ADB micro's mode byte (`Set modes` `$04`, `Clear modes` `$05`). While the bit is set a
key does not reach the `$C000` latch; it is queued as a keyboard service request: `$C027` bit 5 (and the data interrupt, if enabled)
after the micro's delay, then `$C026` reads `$08` and the key (7 bits). The queue holds 32 bytes and drops keys beyond that, as an
unserviced micro does. `Clear modes` `$01` turns autopoll on again. Found because a program that polled `$C000` directly worked here
and saw no key on another emulator. Probe with the real ROM and a GS/OS 6.0.2 hard disk (2026-12-17): the bit is never set during boot,
Finder Quit to the Program Launcher, or launching BASIC.System from the Launcher; only `Set modes`/`Clear modes` `$10` appear. So the
Finder and GS/OS are unaffected here. Launching the S16 key tests (`KEYTEST`, `KEYAUTO`, from `~/firebird/dist/KeyTest.po`) from the Finder shows the same: `Clear modes $10` only, no bit 0, and the plain `KEYTEST` sees its key at `$C000`. So this emulator's GS/OS does not set the bit when the Finder hands over to an S16, which the issue says GS/OS does elsewhere; why is not known.
*(verify: the service-request byte `$08` and payload; the real micro sends ADB register-0 data for the keyboard)*

D35: `--doc-wrap keep|restart` (experimental, default `keep`) chooses what a free-running DOC oscillator does when it reaches the end
of its table. `keep` (what we always did) carries the overshoot into the next loop, so the same table read at a rate that does not
divide it gives a slightly different byte sequence each loop. `restart` sets the accumulator to 0 on the wrap, so every loop plays the
same bytes. The idea came from the reporter of issue #2, who described how another emulator behaves (we did not read its code). A game
that rewrites a noise drum's pitch every frame (Firebird) has sharp spectral lines with `restart` and smeared ones with `keep`: strongest
line over the band's median in the loudest 15% of 1024-sample windows from 65 to 100 s, 25 dB with `restart` and 14 dB with `keep`
(4096-sample windows: 31 and 22 dB); the reporter measured 22-34 dB and 24-31 dB in the other emulator. So `restart` sounds like it,
but that does not say it is what the chip does. The default stays `keep` until that is known. Sample-and-hold output instead of
the box filter (D19) made the lines weaker, not stronger, so it is not the cause. *(verify: needs the datasheet's end-of-table logic or
a recording of real hardware)*
