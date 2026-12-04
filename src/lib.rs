//! A cycle-accurate Apple IIGS emulator built on the [`m65c816`] CPU crate.
//!
//! The layering is `ui` -> `machine` -> `m65c816`: the machine knows nothing of windows
//! or audio devices, so it can run headless in tests.

pub mod machine;
#[cfg(feature = "gui")]
pub mod settings;
