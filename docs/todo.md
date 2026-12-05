# To do

Things we have agreed to do and not done yet. Newest first within each group. Decisions go in `decisions.md`,
unverified facts in `verify.md`, test results in `compat.md` and the README table.

## Sound
- **Stereo: done** (D31, a hardware option, default on). Still open: confirm which side is left (verify.md), and
  a four-channel (4soniq) option if any software needs it. Real slot cards (Mockingboard, Phasor) are a different
  thing and are not modelled.
- **The Gate's audio: compared, closed.** Pitch matches the MP3 and the stereo image matches (it uses channels 0 and 1).
  Tempo is 5-10% fast against the recordings we have (a video, a 2009 MP3) but the video's pitch is low by the same
  amount, so it looks like a slow capture; our DOC rate follows the datasheet and matched other real-hardware
  recordings. Left alone for lack of a third reference.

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
