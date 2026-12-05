//! The settings file's place under the home folder, and the load and save that use it.
//!
//! This is its own test program (one test, so one thread) because it changes `HOME`, which every
//! thread of a process shares.
#![cfg(feature = "gui")]

use apple2gs_rs::settings::{Settings, home_folder};

#[test]
fn the_settings_live_under_the_home_folder_and_round_trip_through_it() {
    let home = std::env::temp_dir().join(format!("a2gs_home_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: this is the only test in this program, so no other thread reads the environment.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::remove_var("USERPROFILE");
    }
    assert_eq!(home_folder(), Some(home.clone()));
    let path = Settings::path().unwrap();
    assert_eq!(
        path,
        home.join(".config")
            .join("apple2gs-rs")
            .join("settings.json")
    );
    assert_eq!(
        Settings::bram_path().unwrap(),
        home.join(".config").join("apple2gs-rs").join("bram.bin")
    );

    // Nothing saved yet: the defaults and nothing to report.
    assert_eq!(Settings::load(), (Settings::default(), None));
    let settings = Settings {
        ram_kb: 2048,
        muted: true,
        stereo: false,
        ..Settings::default()
    };
    settings.save().unwrap();
    assert!(path.exists(), "the folder was created and the file written");
    assert_eq!(Settings::load(), (settings, None));

    // With no home folder at all there is nowhere to look or save.
    unsafe {
        std::env::set_var("HOME", "");
    }
    assert_eq!(home_folder(), None);
    assert_eq!(Settings::path(), None);
    assert_eq!(Settings::bram_path(), None);
    assert_eq!(Settings::load(), (Settings::default(), None));
    assert!(Settings::default().save().is_err());
    let _ = std::fs::remove_dir_all(home);
}
