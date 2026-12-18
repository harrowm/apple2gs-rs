# apple2gs-rs: notes for Claude

Cycle-accurate Apple IIGS emulator in Rust. Licence MIT OR Apache-2.0, **clean room**: never read
GSplus, KEGS or MAME source. Facts come from Apple's manuals (in `testdata/docs`, fetched with
curl, git-ignored), datasheets, and from running the real ROM as an oracle. See `docs/decisions.md`.

## The CPU is a separate crate
`m65c816` on crates.io (local copy `~/m65c816`). Do not put CPU code here. A CPU bug is fixed
and released there, then `cargo update -p m65c816` here. Layering: `ui` -> `machine` -> `m65c816`.

## Commands
cargo is not on PATH in the Bash tool:
`export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"`

```sh
cargo test
cargo fmt --all --check && cargo clippy --all-targets -- -D warnings
cargo run --release --example boot -- roms/ROM3.bin 2     # headless boot + text screen
cargo mutants -f src/machine/clock.rs -j 2                 # mutation testing of one file (the full run is the
                                                           # sharded GitHub workflow "Mutation testing")
```
ROM 03 goes in `roms/ROM3.bin` (git-ignored, never committed or published). Tests needing it
print SKIPPED; `REQUIRE_TEST_DATA=1` makes them fail.

## Working agreements
- End commits with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`; write messages with `git commit -F file`.
- Document decisions in `docs/decisions.md`; tag unverified facts *(verify)* and list them in `docs/verify.md`.
- Module doc comment on every file saying what hardware it models. Readability over cleverness.

## Where things stand (2026-12-18)
Released: 0.6.6 on GitHub and crates.io (tag v0.6.6; a free-running DOC oscillator restarts from its first table byte at a wrap, D35; 0.6.5 was ADB autopoll, D34). Issues #1 and #2 are closed (cause of #1 unknown: our GS/OS never sets ADB mode bit 0; #2's restart is unverified against the chip; both listed in `docs/verify.md`). Everything is pushed, clean tree, nothing running. Mutation testing has not been run on the 0.6.5/0.6.6 code.
What is open is in `docs/todo.md`; README rows marked TBC are the compatibility work (tell the owner what you tried).

## How the owner likes to work
- **Push, tag, release and workflow dispatches only when asked**, and each batch needs its own go-ahead ("push" once does
  not cover the next push). Do the local steps (commit, tests) without asking.
- **Report what you saw, not what you hope.** Say what you ran and what you could not run (the window cannot be driven
  from here, so GUI changes are "builds and passes tests; please try it").
- **Do not pipe a gate command through `tail`**: it hides the exit status. Check each step.
- Mutation testing: new code gets tests; a mutant is excluded only when provably equivalent (disjoint bit fields joined with
  `|`, a boundary that adds nothing, a match arm that falls to the same default), with the reason in the toml.

## Releasing (what worked)
1. Gate: `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `REQUIRE_TEST_DATA=1 cargo test`,
   `./scripts/check_coverage.sh` (TOTAL 98.4%).
2. Bump `version` in `Cargo.toml`, `cargo build` (updates the lock), commit, `cargo publish --dry-run`.
3. `git fetch; git merge origin/main` (a bot pushes badge commits), push, wait for CI green.
4. `git tag vX.Y.Z; git push origin vX.Y.Z`. The Release workflow builds 5 archives and publishes the GitHub release.
   If the macOS arm64 job reports "not acquired by Runner", it is GitHub capacity: `gh run rerun <id> --failed`.
5. Only when the release is complete: `cargo publish` (tree must be clean: move a stray `mutants.out*` dir out of it).
- `rust-version` is 1.96 (D32); a newer MSRV enables new clippy lints, so run clippy after changing it.
- Scratch work goes in the session scratchpad, not the repo; `examples/zz_*.rs` are throwaway and must not be committed
  (clippy fails on them).

