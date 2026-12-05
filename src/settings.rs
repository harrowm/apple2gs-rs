//! The emulator window's settings that are remembered between runs (no hardware is modelled here).
//!
//! They live in `~/.config/apple2gs-rs/settings.json` as plain JSON you can read or edit. A setting
//! missing from the file takes its default, so a file from an older version still loads. The layout
//! follows the sibling `atom-rs` emulator.

use std::ffi::OsString;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The user's home folder: `HOME` (macOS and Linux), or `USERPROFILE`, which Windows sets instead.
pub fn home_folder() -> Option<PathBuf> {
    home_from(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

fn home_from(home: Option<OsString>, user_profile: Option<OsString>) -> Option<PathBuf> {
    home.or(user_profile)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Fast RAM in KB (256 to 8192, a multiple of 64).
    pub ram_kb: usize,
    /// Emulation speed relative to a real machine.
    pub speed: f64,
    /// Run flat out instead of at `speed`.
    pub max_speed: bool,
    pub volume: f32,
    pub muted: bool,
    pub integer_scaling: bool,
    /// Mouse counts per host point of motion.
    pub mouse_speed: f32,
    /// Show hi-res and double hi-res as a composite (NTSC) monitor does.
    pub ntsc: bool,
    /// A stereo card on the sound connector (J25): oscillators on even channels play left and odd
    /// ones right. Off: the built-in mono jack, everything summed.
    pub stereo: bool,
    /// Type capital letters (the host's Caps Lock state cannot be read).
    pub caps_lock: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ram_kb: 1024,
            speed: 1.0,
            max_speed: false,
            volume: 1.0,
            muted: false,
            integer_scaling: true,
            mouse_speed: 1.0,
            ntsc: true,
            stereo: true,
            caps_lock: true,
        }
    }
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        Some(
            home_folder()?
                .join(".config")
                .join("apple2gs-rs")
                .join("settings.json"),
        )
    }

    /// The battery-backed RAM (256 bytes) lives beside the settings, so Control Panel choices last.
    pub fn bram_path() -> Option<PathBuf> {
        Some(Settings::path()?.with_file_name("bram.bin"))
    }

    /// Values a hand-edited file could get wrong are pulled back into range.
    fn sanitised(mut self) -> Settings {
        let valid_ram = (256..=8192).contains(&self.ram_kb) && self.ram_kb % 64 == 0;
        if !valid_ram {
            self.ram_kb = Settings::default().ram_kb;
        }
        self.speed = self.speed.clamp(0.1, 32.0);
        self.volume = self.volume.clamp(0.0, 1.0);
        self.mouse_speed = self.mouse_speed.clamp(0.25, 4.0);
        self
    }

    /// Load the saved settings, or the defaults if there are none. The message describes a file that
    /// exists but could not be used.
    pub fn load() -> (Settings, Option<String>) {
        Self::load_from(Self::path())
    }

    /// `load` from a given settings file (none: no home folder, so the defaults).
    fn load_from(path: Option<PathBuf>) -> (Settings, Option<String>) {
        let Some(path) = path else {
            return (Settings::default(), None);
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Settings>(&text) {
                Ok(settings) => (settings.sanitised(), None),
                Err(e) => (
                    Settings::default(),
                    Some(format!(
                        "{} is not valid settings ({e}); using the defaults",
                        path.display()
                    )),
                ),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), None),
            Err(e) => (
                Settings::default(),
                Some(format!("cannot read {}: {e}", path.display())),
            ),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(Self::path())
    }

    /// `save` to a given settings file.
    fn save_to(&self, path: Option<PathBuf>) -> Result<(), String> {
        let path = path.ok_or("no home folder to save the settings in")?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_folder_is_home_or_else_the_windows_user_profile() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(home_from(os("/Users/m"), None), Some("/Users/m".into()));
        assert_eq!(
            home_from(None, os(r"C:\Users\M")),
            Some(r"C:\Users\M".into())
        );
        assert_eq!(home_from(os(""), None), None, "an empty HOME is no home");
    }

    #[test]
    fn settings_survive_a_round_trip_and_missing_fields_default() {
        let s = Settings {
            ram_kb: 4096,
            speed: 4.0,
            max_speed: true,
            muted: true,
            ..Settings::default()
        };
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        let old: Settings = serde_json::from_str(r#"{"speed": 2.0}"#).unwrap();
        assert_eq!((old.speed, old.ram_kb), (2.0, 1024));
    }

    #[test]
    fn out_of_range_values_are_pulled_back() {
        let bad = Settings {
            ram_kb: 100,
            speed: 500.0,
            volume: 3.0,
            mouse_speed: 0.0,
            ntsc: true,
            ..Settings::default()
        }
        .sanitised();
        assert_eq!(
            (bad.ram_kb, bad.speed, bad.volume, bad.mouse_speed),
            (1024, 32.0, 1.0, 0.25)
        );
    }

    #[test]
    fn stereo_is_on_unless_the_file_says_otherwise() {
        assert!(Settings::default().stereo);
        let older: Settings = serde_json::from_str(r#"{"ram_kb": 2048}"#).unwrap();
        assert!(older.stereo, "a file from before the option existed");
        let off: Settings = serde_json::from_str(r#"{"stereo": false}"#).unwrap();
        assert!(!off.stereo);
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("a2gs_settings_{name}_{}", std::process::id()))
    }

    #[test]
    fn settings_round_trip_through_a_file_and_create_the_folder() {
        let dir = scratch("rt");
        let path = dir.join("nested").join("settings.json");
        let saved = Settings {
            ram_kb: 2048,
            speed: 2.0,
            muted: true,
            ntsc: false,
            stereo: false,
            caps_lock: false,
            ..Settings::default()
        };
        saved.save_to(Some(path.clone())).unwrap();
        let (loaded, problem) = Settings::load_from(Some(path));
        assert_eq!(problem, None);
        assert_eq!(loaded, saved);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_file_gives_defaults_and_a_bad_one_says_so() {
        let dir = scratch("bad");
        std::fs::create_dir_all(&dir).unwrap();
        let (s, problem) = Settings::load_from(Some(dir.join("none.json")));
        assert_eq!((s, problem), (Settings::default(), None));
        let junk = dir.join("junk.json");
        std::fs::write(&junk, "{ not json").unwrap();
        let (s, problem) = Settings::load_from(Some(junk));
        assert_eq!(s, Settings::default());
        assert!(problem.unwrap().contains("not valid settings"));
        // A directory where the file should be cannot be read.
        let (_, problem) = Settings::load_from(Some(dir.clone()));
        assert!(problem.unwrap().contains("cannot read"));
        assert_eq!(Settings::load_from(None), (Settings::default(), None));
        assert!(Settings::default().save_to(None).is_err());
        // The folder cannot be created under a file.
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        assert!(
            Settings::default()
                .save_to(Some(blocker.join("a").join("s.json")))
                .is_err()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_default_path_and_wrappers_use_the_home_folder() {
        // Whatever the machine's home is, the path ends in the settings file's place.
        if let Some(p) = Settings::path() {
            assert!(p.ends_with(".config/apple2gs-rs/settings.json"));
        }
        let _ = Settings::load();
    }

    #[test]
    fn the_battery_ram_file_sits_beside_the_settings() {
        if let Some(p) = Settings::bram_path() {
            assert!(p.ends_with("bram.bin"));
            assert_eq!(p.parent(), Settings::path().unwrap().parent());
        }
    }

    #[test]
    fn saving_where_the_folder_cannot_be_made_is_an_error() {
        let file = std::env::temp_dir().join(format!("a2gs-set-{}", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        // The settings file's folder would be a regular file.
        let err = Settings::default().save_to(Some(file.join("sub").join("settings.json")));
        assert!(err.is_err());
        std::fs::remove_file(&file).ok();
    }
}
