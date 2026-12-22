//! The app's part of `config.toml`. The engine reads its own part of the same file.

use std::{
    io,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    time::SystemTime,
};

use engine::{ConfigChange, ConfigValue};
use gpui_kit::{App, Global, SharedString, WindowAppearance};
use toml::{Table, Value};

pub const UI_SIZES: RangeInclusive<u16> = 12..=16;
pub const MONO_SIZES: RangeInclusive<u16> = 10..=18;
/// In the file and in the window.
const SYSTEM: &str = "system";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// `None` is the system's own, here and below.
    pub ui_font: Option<SharedString>,
    pub ui_size: u16,
    pub mono_font: Option<SharedString>,
    pub mono_size: u16,
    /// What a shell opens in.
    pub terminal: Option<SharedString>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            ui_font: None,
            ui_size: 13,
            mono_font: None,
            mono_size: 12,
            terminal: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Theme,
    UiFont,
    UiSize,
    MonoFont,
    MonoSize,
    Terminal,
}

impl Key {
    pub const ALL: [Self; 6] = [
        Self::Theme,
        Self::UiFont,
        Self::UiSize,
        Self::MonoFont,
        Self::MonoSize,
        Self::Terminal,
    ];

    /// In `config.toml`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::UiFont => "ui_font",
            Self::UiSize => "ui_size",
            Self::MonoFont => "mono_font",
            Self::MonoSize => "mono_size",
            Self::Terminal => "terminal",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::UiFont => "Interface font",
            Self::UiSize => "Interface size",
            Self::MonoFont => "Terminal font",
            Self::MonoSize => "Terminal size",
            Self::Terminal => "Open shell in",
        }
    }
}

impl Global for Settings {}

/// When the file changed last, and its length.
pub type Stamp = Option<(SystemTime, u64)>;

#[must_use]
pub fn stamp(path: &Path) -> Stamp {
    let meta = path.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl Settings {
    #[must_use]
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// With what is wrong in the file. Those settings have their default.
    ///
    /// # Errors
    ///
    /// When the file cannot be read, or is no TOML.
    pub fn load(path: &Path) -> Result<(Self, Vec<String>), String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::read(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok((Self::default(), vec![])),
            Err(error) => Err(error.to_string()),
        }
    }

    fn read(text: &str) -> Result<(Self, Vec<String>), String> {
        let table: Table = text
            .parse()
            .map_err(|error: toml::de::Error| error.to_string())?;
        let mut settings = Self::default();
        let mut wrong = vec![];
        for key in Key::ALL {
            if let Some(value) = table.get(key.name())
                && let Err(expected) = settings.set(key, value)
            {
                wrong.push(format!("`{}` has to be {expected}", key.name()));
            }
        }
        Ok((settings, wrong))
    }

    fn set(&mut self, key: Key, value: &Value) -> Result<(), String> {
        let name = || {
            let name = value.as_str().filter(|name| !name.trim().is_empty());
            let name = name.ok_or_else(|| "a name in quotes".to_owned())?;
            Ok::<_, String>((name != SYSTEM).then(|| name.to_owned().into()))
        };
        let size = |sizes: RangeInclusive<u16>| {
            let size = value.as_integer().and_then(|size| u16::try_from(size).ok());
            size.filter(|size| sizes.contains(size))
                .ok_or_else(|| format!("a whole number from {} to {}", sizes.start(), sizes.end()))
        };
        match key {
            Key::Theme => {
                let choice = ThemeChoice::ALL
                    .into_iter()
                    .find(|choice| value.as_str() == Some(choice.key()));
                self.theme = choice.ok_or("system, light or dark")?;
            }
            Key::UiFont => self.ui_font = name()?,
            Key::UiSize => self.ui_size = size(UI_SIZES)?,
            Key::MonoFont => self.mono_font = name()?,
            Key::MonoSize => self.mono_size = size(MONO_SIZES)?,
            Key::Terminal => self.terminal = name()?,
        }
        Ok(())
    }

    /// What to write. With `add`, also when the file does not have it yet.
    #[must_use]
    pub fn change(&self, key: Key, add: bool) -> ConfigChange {
        let name = |name: &Option<SharedString>| {
            ConfigValue::Text(name.as_deref().unwrap_or(SYSTEM).to_owned())
        };
        let value = match key {
            Key::Theme => ConfigValue::Text(self.theme.key().to_owned()),
            Key::UiFont => name(&self.ui_font),
            Key::UiSize => ConfigValue::Number(self.ui_size.into()),
            Key::MonoFont => name(&self.mono_font),
            Key::MonoSize => ConfigValue::Number(self.mono_size.into()),
            Key::Terminal => name(&self.terminal),
        };
        ConfigChange {
            key: key.name(),
            value,
            add,
        }
    }

    #[must_use]
    pub fn name(&self, key: Key) -> Option<&SharedString> {
        match key {
            Key::UiFont => self.ui_font.as_ref(),
            Key::MonoFont => self.mono_font.as_ref(),
            Key::Terminal => self.terminal.as_ref(),
            Key::Theme | Key::UiSize | Key::MonoSize => None,
        }
    }

    pub fn set_name(&mut self, key: Key, name: Option<SharedString>) {
        match key {
            Key::UiFont => self.ui_font = name,
            Key::MonoFont => self.mono_font = name,
            Key::Terminal => self.terminal = name,
            Key::Theme | Key::UiSize | Key::MonoSize => {}
        }
    }

    /// Goes back to the system's own for what is not on this Mac, and returns those names. An
    /// empty list means that it is not known what there is.
    pub fn drop_missing(&mut self, keys: &[Key], installed: &[SharedString]) -> Vec<SharedString> {
        let mut gone = vec![];
        for key in keys {
            if let Some(name) = self.name(*key).cloned()
                && !installed.is_empty()
                && !installed.contains(&name)
            {
                self.set_name(*key, None);
                gone.push(name);
            }
        }
        gone
    }
}

/// The path of the config next to the app's own file.
#[must_use]
pub fn beside(saved: &Path) -> PathBuf {
    saved.with_file_name("config.toml")
}

impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::System => SYSTEM,
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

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
        let (settings, wrong) = Settings::read("theme = \"light\"\ncolima = \"/x\"").unwrap();
        assert!(wrong.is_empty());
        assert!(!settings.theme.is_dark(WindowAppearance::Dark));
        assert!(ThemeChoice::System.is_dark(WindowAppearance::Dark));
        assert!(!ThemeChoice::System.is_dark(WindowAppearance::Light));
    }

    #[test]
    fn a_wrong_value_is_named_and_the_others_still_count() {
        let text =
            "theme = \"blue\"\nui_size = 40\nmono_size = 11.5\nui_font = 3\nterminal = \"Ghostty\"";
        let (settings, wrong) = Settings::read(text).unwrap();
        let expected = Settings {
            terminal: Some("Ghostty".into()),
            ..Settings::default()
        };
        assert_eq!(settings, expected);
        assert_eq!(wrong.len(), 4);
        assert_eq!(wrong[0], "`theme` has to be system, light or dark");
        assert!(wrong[2].contains("`ui_size` has to be a whole number from 12 to 16"));
    }

    #[test]
    fn a_missing_file_gives_the_defaults_and_a_broken_one_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        assert_eq!(Settings::load(&path), Ok((Settings::default(), vec![])));
        std::fs::write(&path, "theme = ").unwrap();
        assert!(Settings::load(&path).is_err());
    }

    #[test]
    fn what_is_gone_from_the_mac_is_named() {
        let mut settings = Settings {
            ui_font: Some("Gone".into()),
            mono_font: Some("Menlo".into()),
            ..Settings::default()
        };
        let keys = [Key::UiFont, Key::MonoFont];
        assert!(settings.drop_missing(&keys, &[]).is_empty(), "not known");
        assert_eq!(settings.drop_missing(&keys, &["Menlo".into()]), ["Gone"]);
        assert_eq!(settings.ui_font, None);
        assert_eq!(settings.mono_font.as_deref(), Some("Menlo"));
    }
}
