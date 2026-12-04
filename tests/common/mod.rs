//! Helpers shared by the integration tests.
use apple2gs_rs::machine::Gs;

/// Load ROM 03 from `roms/ROM3.bin`. Returns `None` (after printing SKIPPED) if it is missing,
/// unless `REQUIRE_TEST_DATA` is set, in which case the test fails.
pub fn rom3() -> Option<Vec<u8>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/roms/ROM3.bin");
    match std::fs::read(path) {
        Ok(rom) => Some(rom),
        Err(_) if std::env::var_os("REQUIRE_TEST_DATA").is_some() => {
            panic!("roms/ROM3.bin is required (REQUIRE_TEST_DATA is set)")
        }
        Err(_) => {
            eprintln!("SKIPPED: roms/ROM3.bin not found");
            None
        }
    }
}

/// A machine with ROM 03 and 1 MB, run for `seconds` of emulated time.
#[allow(dead_code)]
pub fn boot(seconds: f64) -> Option<Gs> {
    let mut gs = Gs::new(rom3()?, 1024).unwrap();
    gs.run_ticks((seconds * apple2gs_rs::machine::clock::MASTER_HZ) as u64);
    Some(gs)
}
