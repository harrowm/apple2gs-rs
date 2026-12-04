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
        let Some(path) = Self::path() else {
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
        let path = Self::path().ok_or("no home folder to save the settings in")?;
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
}
