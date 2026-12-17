# Facts to verify

Things written from memory that the ROM or a document has not yet confirmed. Remove a line when
it is checked (say where).

Source for checks: `testdata/docs/hwref_hires.txt` (the Internet Archive hi-res Hardware Reference, clean text,
extracted with `pdftotext -layout`). The older `hwref_Apple_IIgs_Hardware_Reference.txt` is garbled OCR; do not
use it. The Hardware Reference does not cover `$C041`/`$C046`/`$C047` or the scan counters (Firmware Reference).
Checked against hwref_hires so far: Sound Control register bits (`sound.rs`), mouse data byte format
(bit 7 button-up, bit 6 sign) in `adb.rs`. The manual says Y is read first; the ROM's reader (FE:B1E1) takes the
first byte as X, which is what `adb.rs` follows.

- `$C019` polarity: bit 7 = 1 DURING vertical blank (Apple IIgs Technical Note #40, revised July 1989: the IIgs is the
  reverse of the IIe). The Hardware Reference table says "1 = not VBL", which is wrong for the IIgs. (checked: TN #40, and
  the X-Mas demo, which waits on it, stops tearing)
- Vertical blank starts at display line 192, and the VBL interrupt with it (TN #40). *(verify: against a real machine)*
- VBL start line, VERTCNT/HORIZCNT bit layout (`io.rs`): from memory, not yet checked.
- RTC command encoding (`rtc.rs`): from memory; the ROM accepts the resulting BRAM.
- ADB micro command parameter counts (`adb.rs`): only SYNC (8 bytes) observed; the rest are from memory.
- `$C041` INTEN / `$C046` INTFLAG bit meanings (`io.rs`): from memory; ROM tests only bit 7 so far.
- Speed register bit 4 (shadow all banks) is stored but not acted on.
- Double hi-res colour mapping and double lo-res aux-nibble rotation (`video.rs`): from memory.
- Apple II hi-res colours use the simple parity model (no NTSC fringing) (`video.rs`).
- VBL starts after 200 display lines (frame line 206); real timing for the Apple II modes may be 192.
- Slot-7 status byte `$C7FE` and the SmartPort DIB device type/subtype (`smartport.rs`): from memory.
- DOC: whether free-run wraps raise interrupts; exact sync/AM semantics; zero-byte halt in every mode; the value
  `$E0` returns when no interrupt is pending (we return `$FF`) (`doc5503.rs`). Datasheet pages read: 1-18.
- Sound GLU: which pointer-register write triggers the read-ahead fetch (we fetch on each data read) (`sound.rs`).
- DOC output level vs real hardware (`doc5503.rs::mix`).
- Vector pulls always read ROM, even with LC RAM mapped (D16): confirmed only by the Tour and System 6 Installer booting; no document found (`memory.rs::cpu_read_vector`).
- Mouse: units of `Event::MouseMoved` on macOS (points vs device counts) and the counts-per-pixel the IIGS expects (`bin/apple2gs.rs`, mouse speed slider); INTFLAG `$C046` bit 7 (mouse button) is not modelled; ADB micro mouse-enable modes are not modelled.
- DOC output level and mix divisor; whether the Tour's tune is rendered at the right pitches (ear-check needed).

- Slot-5 SmartPort entries at `$C50A`/`$C50D`: taken from `$C5FF = $0A` in ROM 03 and the demo's calls; the
  routine at `$C50A` does `SEC; BCS`, so it is the ProDOS entry and `$C50D` (after a `CLC`) the SmartPort one. *(verify)*

- 3.5" drive (`drive35.rs`, `gcr35.rs`): the tachometer's 60 pulses a revolution, 12 ms step time, spin-up delay and
  the exact gap lengths are chosen to satisfy the ROM driver, not measured; status `$0B` ("ready") is a guess;
  the interleave (2:1) and tag bytes (zero) are assumptions the ROM accepts. Writing to the floppy is not modelled.
- DOC `$E0` keeps the last interrupting oscillator number after it is read (bit 7 = IRQ line); inferred from what the Modulae demo's handler needs, not documented (`doc5503.rs::read_interrupt`).
- Fast-RAM refresh: period 50 ticks and one fast cycle each are from the Hardware Reference's 3.5 us and about 8%; the phase against the video line is unknown (`memory.rs::charge_access`).
- DOC oscillator count = `$E1` bits 5:1 plus one (reset value 0 = one oscillator): from the datasheet's "62 enables all 32" and confirmed by the tempo of a real-hardware recording of Modulae (`doc5503.rs::active`).

- Disk II: the DOS and ProDOS sector-order tables (`gcr525.rs`) are from memory of the published tables and are checked
  only for sector 0 (the ROM boots it); check another sector against a real DOS 3.3 or ProDOS disk.
- Disk II: the order of the 86 low-bit values in the data field is confirmed only by the ROM decoding sector 0.
- Disk II: head stepping model (one half-track per phase step, neighbour magnet wins) and the 4 us bit cell with no
  separate rpm; timing-critical copy protection may need the real rotation speed. No motor spin-up delay.

- Hi-res with AN3 cleared and 80COL off: we drop the high-bit shift (orange/blue become violet/green), as reported for
  the //e and wanted by Prince of Persia's potion effect. Needs a real IIGS recording of that effect to confirm.
- AN3 is set after reset (double hi-res off until a program clears it).

- Game port: paddle timer 24 us + 11 us per unit is the usual figure; check against a program that calibrates it.

- NTSC colour: subcarrier phase, saturation and the one-dot double hi-res delay are matched by eye to the PoP longplay (phase 0.4, saturation 0.9; blue still reads lighter and the red bands more magenta than the recording), not
  derived from the IIGS or //e video circuits. Compare more screens, and check how a real IIGS RGB monitor differs.
- DOC `$E0` read discards an event held for an oscillator whose interrupt is disabled (the ROM's sound test flushes with 35 reads); inferred from that test, not documented (`doc5503.rs::read_interrupt`).
- The Mega II text font: the `charrom.bin` option (D11b) is cut from the Dealer Diagnostics' English picture, so the glyph cell offsets (7x8, column 0 = bit 6) are inferred from how that test lays out its screen; MouseText order $40-$5F is assumed to follow the picture left to right.
- SCC local loopback: a byte comes back after 10 baud-generator cycles (the x16 clock-mode divide is ignored), because the ROM's test waits only about 3 ms. PCLK is taken as a quarter of the master clock (`scc.rs`).

- 3.5" writes: the IWM write shifter timing (29 ticks a byte in fast mode) against the drive's 28.636-tick bit cell, and the
  rule that back-to-back bytes follow each other on the track; erase-head behaviour. Only checked against the ROM driver's
  one-block write and the Dealer Diagnostics Disk Port Test.

- ADB micro: command `$0D` answers the version (6). Previously guessed as "keyboard layouts"; the ROM's self-test uses it as the
  version. `$0B` still answers 6 and `$0C` 0 (purpose unverified). The stand-in micro ROM image exists only to pass the ROM's
  word-sum check; real contents are unknown to the emulator.

- Disk II writes: the CPU slow-down trigger (IWM motor on and speed-register bit 1 for the 3.5" drives, bit 2 for the
  5.25" drives) is inferred from the ROM leaving `$84`; the 56-tick write bit cell, the 8-12 cell self-sync gap rule, and
  the sense line going high with phases 1 and 3 on and a disk inserted (the ROM's start-up probe) are fitted to the ROM and
  a test loop, not measured. Half-track writes and erase behaviour are not modelled.

- Montezuma GS image: booting it alone fails because the Tool Locator asks for tool `$12` (QuickDraw II Aux) at version 3.0
  and the ROM does not offer it; whether a real ROM 03 does is unchecked.

- Stereo: even channel address plays left and odd right. The Hardware Reference does not say which side the demultiplexer
  puts channel 0 on, and The Gate's left and right levels are balanced in its recording, so that does not tell us either.
  Folding channels 2-7 onto 0 and 1 is how two-channel cards are described, not checked against software that uses them.
  Listening test by the project owner: the left/right assignment (even left, odd right) sounds right with The Gate, so the
  side is settled for the software we have; the Hardware Reference still does not state it.

- `$C069`: not in the Hardware Reference. The California Demo reads and writes it straight after `$C068`: traced, it is
  `TSB`/`TRB $C068` with a 16-bit accumulator (high byte 0), so `$C069` is the incidental high byte of a 16-bit
  read-modify-write and the value written back equals the value read. We return the floating bus (the last byte on the data bus) for a read
  and ignore a write; whether the real bus holds the `$C068` byte or something else is not checked.

- ADB service request for a key while autopoll is off (D34): the first byte `$08`, and the second being the 7-bit key rather than an ADB
  key code with a key-up bit, are modelled from a description of another emulator, not checked against the Firmware Reference or the ROM.

- DOC free-run wrap (D35): a free-running oscillator restarts from the first table byte at the end of its table (0.6.6 on; before
  that the overshoot carried into the next loop). The restart matches another emulator's drum sound; neither is checked against the chip.
