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
- **X-Mas demo tearing: fixed** (D28). It was the `$C019` polarity, not CPU timing. Still to check: the intro against the
  recording after the change (Modulae and Nucleus cadence, which were tuned before it).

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
