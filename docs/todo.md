# To do

Things we have agreed to do and not done yet. Newest first within each group. Decisions go in `decisions.md`,
unverified facts in `verify.md`, test results in `compat.md` and the README table.

## Sound
- **A stereo sound card.** The IIgs's own Ensoniq chip is mono, so a stereo output needs an expansion card in a slot.
  Investigate the common options and pick one: the Mockingboard (two AY-3-8910 chips and two 6522s, the most common
  Apple II sound card, with software support), Phasor (Mockingboard-compatible with a stereo mode) and any card that
  IIgs software actually uses. Questions to settle first: which IIgs titles use a card, whether the emulator's slot
  model can take one (slots 1-7 are internal or empty today), and how to mix it with the Ensoniq output. *(verify
  which cards the common software supports)*
- **Compare The Gate's audio against its recording.** We have the recording as a stereo MP3 with clean sound. Render
  our audio for the same stretch, then compare pitch, tempo and timbre as was done for Modulae (pitch-class profile and
  beat period), and check the left and right channels against our mono mix. Needs the Gate disk image.

## Video
- **Raster border: done** (D27). The frame is 720 x 480 (picture plus a 40-pixel border) and the border colour is
  drawn as the beam passes. The X-Mas demo's bottom bars now appear where the recording has them. Still to compare
  against the recording: the exact bar positions and lengths.
- **X-Mas demo tearing (open).** Red runs to the right of the X-MAS word on about 1 frame in 7 of the zoom-in (9 of
  the first 63 frames); 900 frames of the recording show none. *Found:* the demo draws the logo with `PEA` stack
  slams (stack in bank 1 via ALTZP, shadowed to Super Hi-Res) from generated code in banks 5 and 6, in two sweeps.
  Fill mode is used, so a row is a red-start edge and a black-terminator edge. For one row the start lands about 13
  rows ahead of the beam and the terminator about 15 rows behind it, so the beam draws the row unterminated and the
  red runs to the end of the line. The demo loops freely (about 2 passes per frame, each starting at a different beam
  row; it only waits for `$C019` to show blank has ended), so a pass that is about 10-15% slower than the real one
  gives exactly this. *Ruled out:* beam offset (display start 0-20, blank end 0-12), refresh interval, fast cycle
  length (the loop's phase and speed against the recording do not move), interrupts (none run in the zoom),
  `$C019` polarity (matches the Hardware Reference), slow-access cost (matches its "nearly 3 fast cycles, half a slow
  cycle average sync" rules). Our logo growth rate (0.0063 of full size per frame) and the moving green marker line
  (0.47 rows per frame; about 0.5-0.6 measured from the video) agree with the recording, so the loop runs at about the
  right overall speed. *Next:* find which cycle cost is too high in the PEA loops (a 16-bit shadowed push costs 28
  ticks plus sync); compare the green marker's absolute row at each zoom size with the recording; then calibrate one
  parameter against both.

## Compatibility testing (README table, rows marked TBC)
- Apple IIgs Diagnostics v2.2, v3.0 and v3.1; Apple Service Diagnostic v4.1; the ROM self-test (Open Apple + Option
  + Control + Reset); SynthLAB, NoiseTracker and SoundSmith; The Gate; Rastan, Out of This World and Task Force.
- Montezuma GS from its own disk alone: fails with `$0044` (tool `$12`, QD Aux, not found); runs from a System 6 hard
  disk with 8 MB. Find the smallest RAM it needs.
- Pirates!: the copy-protection dates are in `Pirates Dates.pdf` (not yet read).

## Quality
- Mutation testing: triage the missed mutants from the sharded run, file by file, with ROM-less tests or by excluding
  equivalent mutants in `.cargo/mutants.toml`. Done: `io.rs`. In progress: `memory.rs`, `doc5503.rs`. Waiting: `iwm.rs`,
  `gcr35.rs`, `smartport.rs`, `interrupts.rs`, `settings.rs`, `scc.rs`, `gcr525.rs`, `mod.rs`, `drive35.rs`,
  `switches.rs`, `adb.rs`, `ntsc.rs`, `sound.rs`, `debug.rs`, `rtc.rs`. Shard 2 of the full run was killed twice
  by the runner; a mutant that allocates tens of GB (`gcr35.rs:43`) is the suspect and is now excluded.
