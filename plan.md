# Apple IIGS Emulator in Rust: Plan

> **Status (2026-12-08):** this is the original plan and is kept for the reasoning. The milestones below are done and
> released (0.6.3). What is current: `CLAUDE.md` (state, working agreements, release steps), `docs/todo.md` (open work),
> `docs/decisions.md`, `docs/verify.md` and the README's compatibility table.

A pure-Rust Apple IIGS emulator. Its second job is to be a **testbed for the `m65c816` crate**
(https://github.com/harrowm/m65c816, on crates.io): the IIGS is the real machine that crate's
`W65C816` variant was named for, and it exercises things the SNES test host in m65c816 does not
(variable-speed cycles, bank-switched memory, `RDY` stalls, IRQ from many sources, `MVN`/`MVP`
under interrupts, emulation/native mode switching by a real OS).

Same principles as `atom-rs` and `electron-rs`:

- **The CPU is a separate crate.** Depend on `m65c816` from crates.io; never copy CPU code in.
  Bugs found here are fixed in `~/m65c816`, released there, then `cargo update -p m65c816`.
  CPU test suites stay in that repo.
- **Cycle accurate by construction.** The machine *is* the `Bus`. Every `read`/`write`/`idle`
  call is one CPU cycle and first advances the rest of the machine (video, timers, sound) by the
  time that cycle takes.
- **Readability beats cleverness.** A doc comment on every module saying what hardware it models.
- **Layers:** `ui` -> `machine` -> `cpu` (m65c816). `machine` never imports `ui`.
- **Per-module coverage floors** (`coverage-floors.txt`, only go up), CI with lint/test/coverage,
  badges, GitHub Releases for 6 targets, then crates.io when asked.
- **Test data is external and git-ignored**; tests that need it print SKIPPED and pass, and
  `REQUIRE_TEST_DATA=1` (set in CI) makes them fail.
- **ROMs are Apple's.** They are never committed or published; the user supplies them
  (`roms/`, git-ignored, excluded from the crate package).

## 1. Requirements (as understood)

| # | Requirement | Notes |
|---|-------------|-------|
| R1 | Pure Rust Apple IIGS emulator | Standard tooling: cargo fmt/clippy/test; no C dependencies |
| R2 | Testbed for `m65c816` | Use `Cpu<W65C816>` via the `Bus` trait; report/fix CPU bugs upstream |
| R3 | Boots real software | ROM 01 and ROM 03 to the Finder/GS/OS; Apple II mode (ProDOS, DOS 3.3) as well |
| R4 | Cycle accurate where it matters | Fast/slow cycle timing, scanline-synced slow cycles, refresh stalls, so raster tricks and Ensoniq timing work |
| R5 | Rust-native UI, audio, dialogs | `eframe`/`egui`, `cpal`, `rfd` as in atom-rs |
| R6 | Debugger | Registers, memory, disassembly, breakpoints, single-step, DOC/VGC/IWM views |
| R7 | Very readable code | Small functions, comments on the *why* |

### Points to confirm or note

- **Name and licence.** Working name `apple2gs-rs` (directory is `apple_ii_gs_rs`). If we adapt
  code from GSplus/KEGS (GPL-2.0), the project must stay GPL-2.0-only, as atom-rs did with
  Atomulator. If we write everything from documentation and use GSplus/MAME only as a
  behavioural reference, we could pick MIT/Apache. **Decision needed before any adapted code lands.**
- **Which ROMs.** ROM 01 (128 KB, banks $FE-$FF) and ROM 03 (256 KB, banks $FC-$FF). Target
  ROM 03 first (what most software expects, 1 MB RAM, fixes bugs); ROM 01 second.
- **"The URLs in the brief"** (GSplus, the Ensoniq 5503 datasheet, buchty.net, whatisthe2gs):
  reference material. Read in M0 and note which facts are verified and where from. Anything in
  this plan marked *(verify)* comes from memory and must be checked against a source before use.
- **Not a goal (initially):** accelerators (Transwarp, ZipGS), Apple II cards other than the
  essentials, the 80-column/memory-expansion variants of the Apple II side beyond what the IIGS
  itself provides, networking (AppleTalk), the real SCC serial hardware.

## 2. What is in an Apple IIGS

| Chip / block | Role | Emulation approach |
|---|---|---|
| WDC 65C816 @ 2.8 MHz (slow 1.023 MHz) | CPU | `m65c816` crate |
| **FPI** (Fast Processor Interface) | Memory controller: fast RAM, ROM, shadowing, speed switching, refresh | `machine/fpi.rs` (memory map + timing) |
| **Mega II** | The whole Apple IIe/IIc inside one chip: 128 KB slow RAM (banks $E0/$E1), soft switches, text/lores/hires/dhires video, keyboard, slots, speaker | `machine/mega2.rs` + `soft_switches.rs` |
| **VGC** (Video Graphics Controller) | Super Hi-Res video, scanline interrupts, VBL, border/text colours, palettes | `machine/vgc.rs`, `video.rs` |
| **Ensoniq 5503 DOC** + sound GLU | 32-oscillator wavetable synth, 64 KB private sound RAM, reached through 4 registers `$C03C-$C03F` | `machine/doc5503.rs`, `sound_glu.rs` |
| **IWM** | Disk II (5.25") and Sony (3.5") drive controller | `machine/iwm.rs`, `disk/` |
| **ADB micro (GLU + 6502-ish)** | Keyboard, mouse, game controllers over the Apple Desktop Bus | `machine/adb.rs` (emulate at the register level) |
| **Zilog 8530 SCC** | 2 serial ports | `machine/scc.rs` (register stub first, later null-modem/pty) |
| **Battery RAM + RTC** | 256 bytes BRAM + clock, via `$C033/$C034` | `machine/rtc.rs` (persisted to a file) |
| Slot cards | Slots 1-7: 5.25"/3.5" ports, SmartPort/ProDOS HD, Mouse/Memory expansion | Minimal set; hard-disk via emulated ProDOS block device |

### Memory map (to verify against the Hardware Reference, *(verify)*)

- Banks $00-$01: fast RAM, with I/O + language card behaviour that mirrors the Apple II.
- Banks $02-$7F: expansion RAM (ROM 03 base is 1 MB, so $00-$0F).
- Banks $E0-$E1: **slow** RAM owned by the Mega II (128 KB). Apple II video, I/O at `$E0C000`.
  SHR video lives in `$E1:2000-9FFF`.
- Banks $FC-$FF (ROM 03) or $FE-$FF (ROM 01): ROM.
- **Shadowing** (`$C035`): writes to banks $00/$01 are mirrored into $E0/$E1 per inhibit bits
  (text page 1/2, hires 1/2, SHR, aux). This is the most error-prone piece; get it right early.
- **State register** (`$C068`) mirrors the Apple II soft switches: ALTZP, PAGE2, RAMRD, RAMWRT, LCRAM, ROMBANK, INTCXROM.
- Other registers in `$C0xx` *(verify each against the reference)*: `$C022` text/background colour,
  `$C023` VGC interrupts, `$C025`-`$C027` ADB, `$C029` NEWVIDEO, `$C02D` slot ROM select,
  `$C02E/F` vert/horiz counters, `$C030` speaker, `$C031` disk register, `$C032` scanline-interrupt clear,
  `$C033/4` clock/border, `$C035` shadow, `$C036` speed, `$C041/46/47` interrupt enable/flag/clear, `$C068` state.

### Timing model

- Master clock **28.636 MHz** ("14M" is the Apple II 14.318 MHz; the GS runs on 2x).
  The machine keeps one monotonic counter in master-clock ticks. *(verify the exact ratios.)*
- A **fast cycle** (RAM in banks $00-$7F, ROM) is ~2.864 MHz; a **slow cycle** (Mega II RAM,
  I/O, `$E0/$E1`, shadowed writes) is ~1.023 MHz and is **synchronised to the Mega II's
  scanline clock** (65 slow cycles per line, the 65th a long one; 262 lines NTSC/312 PAL).
  An access to slow memory stalls the CPU until the next slow-cycle boundary.
- `Bus` methods `read_opcode`/`read_program`/`read_vector`/`idle` all call one `tick(addr)`
  that decides fast vs slow from the address and the speed register, adds the right number
  of master-clock ticks, and steps video/DOC/IWM/timers to that time. The m65c816 docs
  already say `idle` must be overridden for exactly this reason.
- **Refresh** stalls in fast mode (one cycle every so many cycles) are modelled once the basics boot.
- The CPU's `rdy`/`stalled` hooks are available for DMA-like stalls (e.g. IWM-fast modes).

## 3. Architecture

A **single Cargo crate** (library + binary), modules cleanly layered. Splitting out `doc5503`
or the IWM into their own crates later is an option, as `m6502` was split from atom-rs.

```
apple2gs-rs/
├── Cargo.toml                 # m65c816 = "0.2" from crates.io
├── plan.md  README.md  CLAUDE.md  coverage-floors.txt  rustfmt.toml
├── .github/workflows/{ci,release}.yml
├── scripts/                   # fetch_tests.sh, check_coverage.sh, make_badge.sh
├── roms/                      # git-ignored: user-supplied ROM 01 / ROM 03
├── testdata/                  # git-ignored: downloaded disk images, reference dumps
├── docs/                      # screenshots
├── examples/                  # headless boot, DOC wav dump, bench
├── src/
│   ├── main.rs  lib.rs  cli.rs
│   ├── machine/
│   │   ├── mod.rs             # `Gs`: owns everything, implements `m65c816::Bus`
│   │   ├── clock.rs           # master clock, fast/slow cycle accounting, scanline position
│   │   ├── fpi.rs             # banks, RAM size, ROM, shadowing, speed register
│   │   ├── mega2.rs           # Mega II: soft switches, slow RAM, language card
│   │   ├── soft_switches.rs   # the Apple II switch set + `$C068` state register
│   │   ├── vgc.rs             # VGC registers, scanline/VBL interrupts, palettes
│   │   ├── video.rs           # text/lores/hires/dhires/SHR scanline renderer -> RGBA
│   │   ├── font.rs            # character ROM (user supplied) + fallback
│   │   ├── doc5503.rs         # Ensoniq oscillators (pure, no I/O)
│   │   ├── sound_glu.rs       # `$C03C-$C03F` interface + 64 KB sound RAM
│   │   ├── iwm.rs             # IWM state machine
│   │   ├── disk/              # woz.rs, nib.rs, po_do.rs, twomg.rs, sony35.rs, disk2.rs
│   │   ├── smartport.rs       # ProDOS block-device / SmartPort traps
│   │   ├── adb.rs             # keyboard, mouse, GLU registers
│   │   ├── scc.rs             # 8530 (stub -> null modem)
│   │   ├── rtc.rs             # clock + BRAM, persisted
│   │   ├── interrupts.rs      # IRQ sources aggregated for `Bus::irq_asserted`
│   │   ├── debug.rs  snapshot.rs
│   └── ui/                    # eframe app, display, audio (cpal), debugger windows, settings
└── tests/
```

### Key design decisions

1. **`Gs` implements `m65c816::Bus`.** Reads/writes go through a *page table* of 256-byte pages
   (65,536 entries, one per 24-bit page, rebuilt when shadow/state/LC registers change) so the
   hot path is an index plus a match, not a chain of `if`s. Slow-memory and I/O pages are
   flagged so the timing code knows without re-decoding.
2. **One time base.** All devices implement `advance_to(master_clock)` or are stepped by the
   clock module; no device keeps its own free-running counter.
3. **Video is scanline-rendered** into an RGBA framebuffer at the *correct raster time* (each
   scanline is drawn when the beam passes it), so mid-frame palette/mode changes (very common
   in IIGS demos and games) work from day one. SHR per-scanline control bytes (`$E1:9D00`) and
   palettes (`$E1:9E00`) are sampled per line.
4. **Audio** is generated at the DOC's native sample rate in the machine (deterministic, testable
   headless), put in a ring buffer, and resampled in `ui/audio.rs`. `cpal` is only in `ui`.
5. **Devices are pure state machines** with small public APIs, so each can be unit-tested
   without a CPU. `Gs` is thin glue.
6. **Disk images:** WOZ is the accurate format (bit-level, 5.25" and 3.5"); `.po`/`.do`/`.2mg`
   are converted to nibbles on the fly. Hard disks are `.2mg`/`.hdv` served through
   SmartPort/ProDOS firmware hooks (as GSplus and most emulators do) rather than SCSI.
7. **ROM checksums** identify ROM 01 vs ROM 03 and choose the memory map / machine variant.
8. **Snapshots** via `serde` (m65c816 has a `serde` feature that saves a `Cpu`).

## 4. Milestones

Each milestone ends with `cargo test`, `cargo clippy --all-targets -- -D warnings`, and
`cargo fmt --all --check` clean, with coverage floors raised.

### M0: Research and project setup
- Read the four reference links; produce `docs/hardware-notes.md`: register map, memory map,
  clock ratios, with a source for each fact. Resolve every *(verify)* above.
- Decide licence and crate name (see §1). `cargo init`, rustfmt, clippy, CLAUDE.md (port the
  atom-rs one: PATH note, working agreements, release recipe), `.gitignore`, CI skeleton,
  `scripts/fetch_tests.sh`, coverage tooling copied from atom-rs.
- Check `m65c816` is sufficient: `Bus` hooks for speed selection, `rdy`/`stalled`, `irq_asserted`.
  List any gaps as issues in that repo.
- **Gate:** a `Gs` that implements `Bus` over flat 16 MB RAM runs a tiny native-mode program.

### M1: Memory system (FPI + Mega II memory), headless
- RAM banks (configurable 256 KB-8 MB), ROM loading and identification, banks $E0/$E1.
- Page table, language card (`$C080-$C08F`), state register and the Apple II bank switches
  (ALTZP, RAMRD/WRT, 80STORE, PAGE2, HIRES), **shadowing** (`$C035`), slot ROM select.
- Unit tests for every switch combination (table-driven: set switches, assert which physical
  byte a logical address reaches), derived from the Hardware Reference.
- **Gate:** the ROM reset vector fetches and the CPU runs the ROM's early boot code without
  wandering off (trace compared against GSplus's trace if available).

### M2: Clock and timing
- Master clock, fast/slow cycle selection, slow-cycle sync to the scanline clock, speed register
  (`$C036`: system speed, shadow-all-banks, slot speed bits, power-on status), refresh stalls.
- Scanline/frame counters, `$C02E/F` read-back, VBL flag, `$C019`, 262-line NTSC (PAL option).
- Tests: cycle totals for known instruction sequences in fast and slow memory; a frame is
  exactly the right number of master-clock ticks; vertical counter read-back matches the beam.
- **Gate:** ROM boot reaches the "Check startup device" screen's code paths with plausible timing.

### M3: Interrupts, timers, RTC, ADB
- `interrupts.rs` aggregates VGC (scanline, 1-second, VBL), DOC, SCC, ADB, mouse, and slot IRQs.
- Battery RAM + clock (`$C033/$C034`), persisted to `bram.dat`.
- ADB micro at register level: keyboard (including modifier/key-up), mouse movement/buttons,
  command set the ROM uses at boot (reset, read/write ADB RAM, set modes).
- **Gate:** ROM sees a keyboard; the control panel and boot-device selection respond to keys.

### M4: Video
1. Apple II modes via Mega II: text 40/80, lores, double lores, hires, double hires, mixed mode,
   flash, the IIGS text/background/border colours (`$C022`, `$C034`), NTSC artifact colour.
2. **Super Hi-Res**: 320 and 640 modes, 4/16 colour dithering in 640 mode, fill mode, per-scanline
   control bytes and palettes, scanline interrupt bit.
3. Border, overscan, pixel aspect ratio, display in `ui/display.rs` (egui texture).
- Tests: render known memory to a framebuffer and compare to golden PNGs (small hand-made
  scenes first; later reference screenshots from GSplus/MAME of Apple's own test patterns).
- **Gate:** ROM 03 boot logo, the Apple IIGS "Check startup device" screen, then disk-error
  screens appear correctly.

### M5: Disks
- IWM state machine; Disk II 5.25" and Sony 3.5" drive models; motor/step/head timing.
- WOZ (v1/v2) reader, then nibblise for `.do/.po/.dsk`, 2IMG container; write support with
  write-back to a copy or in-place (user choice).
- SmartPort/ProDOS block device for hard-disk images; boot-from-slot-7 style.
- Tests: decode a known track and sector from a fixture; round-trip write; WOZ track bit
  stream checks; ProDOS block read of a 2MG fixture.
- **Gate:** boots ProDOS 8 and GS/OS 6.0.x from a disk image to the Finder (video+input working).

### M6: Sound (Ensoniq 5503 DOC)
Reference: the datasheet PDF and buchty.net. Plan from memory, *(verify each against the datasheet)*:
- 32 oscillators; registers per oscillator: frequency lo/hi, volume, current sample (read-only),
  wavetable pointer, control (halt, mode: free-run / one-shot / sync-AM / swap, channel,
  interrupt enable), bank-select/table-size/resolution. Globals: interrupt register, oscillator
  enable count (`$E1`), A/D (`$E2`).
- Sound GLU: `$C03C` control (busy, DOC vs RAM select, auto-increment, volume), `$C03D` data,
  `$C03E/F` address; 64 KB sound RAM.
- Oscillator update rate depends on the enabled count (DOC scans each enabled oscillator in turn),
  8-bit samples with 0 as the "stop" marker, 24-bit-ish phase accumulator, pairs of oscillators
  for swap/sync modes, per-oscillator interrupts with a stack-style "who interrupted" register.
- Output: 8 channels / stereo (output channel bits per oscillator), mix, volume, resample.
- Tests: unit tests per mode with synthetic wavetables (one-shot stops and interrupts at the
  table end, swap alternates partner, sync/AM combines amplitude), frequency accuracy by FFT
  of a generated sine, and **audio golden tests**: render a known Ensoniq demo from a snapshot
  and compare against a reference rendering from GSplus/MAME with a tolerance.
- **Gate:** GS/OS startup sound and a mod/music player (e.g. NinjaTrackerPlus, a NoiseTracker
  player) are audible and sound right.

### M7: Serial, speaker, remaining I/O
- `$C030` speaker click audio, joystick/paddles via ADB, SCC register stub (reads/writes land,
  no data), Apple IIe/IIc-style slot ROM selection, printer port stub.
- Optional: 8530 loopback and TCP "null modem".

### M8: UI and debugger
- eframe window, keyboard (physical-key tracking like atom-rs's `PhysicalKeys`), mouse capture,
  drive menus, ROM/disk dialogs via `rfd`, fullscreen, screenshot, settings persistence.
- Debugger windows: registers (edit), disassembly (uses `m65c816` disassembler), memory by bank,
  breakpoints (PC, read/write watch, conditions), step in/over/out, soft switch and VGC view,
  DOC oscillator view (like a scope), IWM/track view, stack view.
- CLI headless modes for tests and CI: `--rom`, `--disk`, `--run-cycles`, `--screenshot`, `--wav`.

### M9: Compatibility and polish
- Apple II modes via ProDOS 8, DOS 3.3 and a sweep of Apple II software at 1 MHz.
- A compatibility list in `docs/compat.md`: boots / runs / glitches / fails, per title.
- Performance: `lto = "fat"`, `codegen-units = 1`, profile of the hot `Bus` path; target
  real-time at 2.8 MHz on a laptop with a large margin.
- Snapshots, save states, 2MG/WOZ writing, ProDOS clock, PAL option, accelerator option.

## 5. Testing strategy

The CPU is already heavily tested in `m65c816`; here we test the *machine*, and we use the machine
as an integration test for the CPU.

1. **Unit tests per device** (pure state machines): DOC, IWM, VGC, ADB, RTC/BRAM, soft switches.
   Table-driven where the Hardware Reference gives tables.
2. **Memory system golden tests:** a matrix of switch settings vs which physical byte a
   logical address hits (M1).
3. **Timing tests:** exact cycle counts for instruction streams in fast/slow regions, across a
   scanline boundary (slow-cycle sync), and across a frame. The `m65c816` crate reports cycles;
   we check the machine's master clock.
4. **Boot tests (integration):** headless boot of ROM 03 + a fixture disk; assert on text-page
   contents (screen scrape from `$E0:0400`) and SHR framebuffer hashes at fixed cycle counts.
   Gated on ROMs/disks being present (SKIPPED otherwise, required in CI).
5. **Reference comparison against GSplus/MAME** (when available locally): the same program
   run in both, comparing memory dumps, framebuffers, and DOC output at checkpoints.
6. **Software test suites:** Apple's diagnostics disk, the self-test in ROM, community 65816
   tests run as ProDOS/GS/OS programs, Peter Lemon's/other 65816 test ROMs adapted as raw-memory
   runs, "Total Replay"-style compatibility sweeps for Apple II mode.
7. **Upstream feedback loop:** any CPU discrepancy found is reproduced as a minimal case, added to
   `m65c816`'s tests, fixed and released there first.
8. **Coverage floors** per module, ratcheted (`scripts/check_coverage.sh --raise`).
9. **Mutation testing** of the pure device modules (`cargo-mutants`) before the first release,
   as m65c816 did.

## 6. CI and releases

Same as atom-rs: `ci.yml` lint + test + coverage + badge commit (`git pull --rebase` before
pushing), `release.yml` builds 6 targets on a tag. ROMs and copyrighted disks never ship;
release notes say where to get a ROM. Publish to crates.io only when asked.

## 7. Risks and unknowns

| Risk | Mitigation |
|---|---|
| Shadowing and slot/ROM switches are intricate | Table-driven tests from the Hardware Reference; compare against GSplus |
| Exact fast/slow timing and refresh | Start approximate (M2), refine with raster-demo and DOC-timing tests |
| 640-mode colour dithering and artifact colour | Follow the Hardware Reference; compare screenshots |
| IWM bit-level behaviour (3.5" especially) | WOZ images first; reproduce GSplus's tested behaviour; add DOS-style fast paths only if needed |
| DOC accuracy (swap/sync, interrupt ordering, enable-count rate) | Datasheet + buchty.net; golden audio from GSplus/MAME |
| ROM availability | Document clearly; tests that need ROMs skip cleanly |
| CPU bug found in `m65c816` | That is the point: fix upstream, add a regression test there |
| Licence entanglement with GSplus/KEGS (GPL) | Decide in M0; keep a log of anything adapted |

## 8. Open questions for the owner

1. Licence: GPL-2.0-only (free to adapt GSplus ideas/code) or permissive (clean-room from docs)?
2. Crate/repo name: `apple2gs-rs`, `gs-rs`, or other?
3. ROM 03 first, ROM 01 second: agreed?
4. Is Apple II (non-GS) mode a first-class target in M9 or a bonus?
5. Do we want the DOC split into its own publishable crate (like `m6502`/`m65c816`) once stable?
