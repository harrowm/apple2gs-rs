# To do

Things we have agreed to do and not done yet. Newest first within each group. Decisions go in `decisions.md`,
unverified facts in `verify.md`, test results in `compat.md` and the README table.

## Sound
- **Stereo: done** (D31, a hardware option, default on). Left and right confirmed by listening (even channels left, odd
  right). Still open: a four-channel (4soniq) option if any software needs it. Real slot cards (Mockingboard, Phasor) are a different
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

## Quality
- **Mutation testing: triage finished.** The last full run on GitHub (2026-12-07, run 47835076019) had 0 missed of about 2,700
  mutants. Equivalent mutants are excluded, with a reason each, in `.cargo/mutants.toml`; the ones tied to line numbers go
  stale when code above them moves (check `gcr35.rs:346:15` and `adb.rs:291` first). Do not dispatch the workflow again until
  there is a good deal of new code to test (the owner's call, 2026-12-07). Run one file locally with
  `cargo mutants -f src/machine/<file>.rs -j 2`; a full local run is about an hour, so use GitHub for that.
- The minimum Rust version is 1.96 (D32) because of the window's dependencies; the library alone builds on 1.85.

## Mouse
- **Automatic capture: done** (D33), checked on macOS only. To check on Windows and Linux. Possible follow-up if the offset
  between the host and emulated pointers annoys: realign the emulated pointer on entry (needs one count = one pixel).
