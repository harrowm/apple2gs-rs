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
