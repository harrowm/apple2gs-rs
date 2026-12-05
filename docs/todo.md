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
- **Raster border (X-Mas demo, bottom of the intro screen).** In the recording the bottom of the screen shows scrolling
  green and white "text". It is the border colour: from line 196 the demo switches Super Hi-Res off and, on lines
  201-215, writes `$C034` (border colour 4, `$C`, `$E`, `$F`) at fixed beam positions inside each line, so the border
  itself is painted into letters. We keep one border colour for the whole frame and only draw 200 rows, so the effect
  shows as a few flickering bars. Needs: the border colour recorded as the beam passes (per line and per position in
  the line, like the Super Hi-Res raster), and a frame that includes the top and bottom border (window size, scale and
  the video tests all assume 640 x 400 today). Also fixes borders for other programs.
- **X-Mas demo tearing**: red streaks to the right of the X-MAS word on some rows while the logo moves in the menu (9 of
  the first 63 frames after the menu appears have 100-1600 red pixels beyond x=616). The demo writes Super Hi-Res rows
  just behind the beam (logged: about a quarter of its writes land on rows the beam has already passed), so the streaks
  are rows drawn before their erase or update. A real machine gets away with it only if the CPU is a little faster
  against the beam than we are, or the beam starts a little later. Candidates: the position of the display inside
  the line (`ACTIVE_START`, 25 of 65 cycles), the cost of shadowed writes, refresh stalls. The same demo's border
  writes (above) are a good ruler: they must land at the same x every frame.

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
