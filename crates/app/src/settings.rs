//! The app's part of `config.toml`. The engine reads its own part of the same file.

use std::{io, path::Path};

use gpui_kit::{Global, WindowAppearance};
use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl Global for Settings {}

impl Settings {
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|error| error.to_string()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
        }
    }
}

impl ThemeChoice {
    #[must_use]
    pub fn is_dark(self, system: WindowAppearance) -> bool {
        match self {
            Self::System => {
                matches!(
                    system,
                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                )
            }
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_theme_wins_over_the_system() {
        let settings: Settings = toml::from_str("theme = \"light\"\ncolima = \"/x\"").unwrap();
        assert!(!settings.theme.is_dark(WindowAppearance::Dark));
        assert!(ThemeChoice::System.is_dark(WindowAppearance::Dark));
        assert!(!ThemeChoice::System.is_dark(WindowAppearance::Light));
    }

    #[test]
    fn a_wrong_value_is_an_error_and_a_missing_file_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        assert_eq!(Settings::load(&path), Ok(Settings::default()));
        std::fs::write(&path, "theme = \"blue\"").unwrap();
        assert!(Settings::load(&path).unwrap_err().contains("blue"));
    }
}
