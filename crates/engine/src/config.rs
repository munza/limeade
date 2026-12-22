use std::{
    io,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use toml_edit::{DocumentMut, Item, Value};

use crate::{EngineError, ErrorCode, Group, HostEnv, files};

/// The engine's part of `~/.config/colima-gui/config.toml`. Other keys belong to the app and are
/// ignored here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Full path of the `colima` program.
    pub colima: Option<PathBuf>,
    /// Full path of the `docker` program.
    pub docker: Option<PathBuf>,
    pub colima_home: Option<PathBuf>,
    /// Patterns for the names of volumes that can be made again.
    pub rebuildable: Vec<String>,
    pub group: Vec<Group>,
}

impl Config {
    #[must_use]
    pub fn path(env: &HostEnv) -> PathBuf {
        env.home.join(".config/colima-gui/config.toml")
    }

    /// A missing file gives the defaults. A broken one is an error, so it is never mistaken for
    /// an empty one and overwritten.
    pub fn load(env: &HostEnv) -> Result<Self, EngineError> {
        let path = Self::path(env);
        let invalid = |cause: String| {
            EngineError::new(
                ErrorCode::ConfigInvalid,
                "The config file could not be read",
            )
            .cause(cause)
            .fix(format!("Correct {}", path.display()))
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(invalid(error.to_string())),
        };
        let mut config: Self = toml::from_str(&text).map_err(|error| invalid(error.to_string()))?;
        let paths = [
            &mut config.colima,
            &mut config.docker,
            &mut config.colima_home,
        ];
        for path in paths.into_iter().flatten() {
            *path = expand_home(path, &env.home);
        }
        Ok(config)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigValue {
    Text(String),
    Number(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigChange {
    pub key: &'static str,
    pub value: ConfigValue,
    /// Whether to write it when the file does not have the key yet.
    pub add: bool,
}

/// Keeps the rest of the file as the user wrote it. Never overwrites one that it cannot read.
pub fn change_config(path: &Path, changes: &[ConfigChange]) -> Result<(), EngineError> {
    let failed = |cause: String| {
        EngineError::new(
            ErrorCode::ConfigInvalid,
            "The config file could not be changed",
        )
        .cause(cause)
        .fix(format!("Correct {}", path.display()))
    };
    // A link, as with dotfiles, stays one: the file it leads to changes.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = match std::fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(failed(error.to_string())),
    };
    let mut config: DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| failed(error.to_string()))?;
    for change in changes {
        let mut value = match &change.value {
            ConfigValue::Text(text) => Value::from(text),
            ConfigValue::Number(number) => Value::from(*number),
        };
        match config.get_mut(change.key) {
            Some(Item::Value(old)) => {
                // A comment behind it belongs to the value.
                *value.decor_mut() = old.decor().clone();
                *old = value;
            }
            Some(other) if !other.is_none() => {
                return Err(failed(format!("`{}` is a table there", change.key)));
            }
            _ if change.add => config[change.key] = toml_edit::value(value),
            _ => {}
        }
    }
    let new = config.to_string();
    if new == text {
        return Ok(());
    }
    files::replace(&target, &new).map_err(|error| failed(error.to_string()))
}

/// Sets where programs are.
pub(crate) fn save_programs(
    env: &HostEnv,
    programs: &[(&'static str, &Path)],
) -> Result<(), EngineError> {
    let change = |(key, program): &(&'static str, &Path)| {
        let program = program.to_str().ok_or_else(|| {
            EngineError::new(
                ErrorCode::ConfigInvalid,
                "The folder's name has letters that the config cannot hold",
            )
            .fix("Rename the folder")
        })?;
        Ok(ConfigChange {
            key,
            value: ConfigValue::Text(program.to_owned()),
            add: true,
        })
    };
    let changes: Result<Vec<_>, EngineError> = programs.iter().map(change).collect();
    change_config(&Config::path(env), &changes?)
}

fn expand_home(path: &Path, home: &Path) -> PathBuf {
    path.strip_prefix("~")
        .map_or_else(|_| path.to_path_buf(), |rest| home.join(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> (Result<Config, EngineError>, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let env = HostEnv::bare(home.path().to_path_buf());
        let path = Config::path(&env);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        (Config::load(&env), env.home)
    }

    #[test]
    fn missing_file_gives_defaults() {
        let env = HostEnv::bare("/nonexistent".into());
        assert_eq!(Config::load(&env), Ok(Config::default()));
    }

    #[test]
    fn expands_home_and_ignores_the_apps_keys() {
        let (config, home) = load(
            "theme = \"dark\"\ncolima_home = \"~/vm\"\n[[group]]\nname = \"W\"\nproject_pattern = \"x\"",
        );
        assert_eq!(config.unwrap().colima_home, Some(home.join("vm")));
    }

    #[test]
    fn broken_file_is_an_error_that_names_the_file() {
        let error = load("colima_home = ").0.unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigInvalid);
        assert!(error.fix.unwrap().contains("config.toml"));
    }

    fn change(key: &'static str, value: &str, add: bool) -> ConfigChange {
        ConfigChange {
            key,
            value: ConfigValue::Text(value.into()),
            add,
        }
    }

    #[test]
    fn a_change_keeps_comments_and_other_keys() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new/config.toml");
        change_config(&path, &[change("theme", "dark", true)]).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = \"dark\"\n"
        );

        let old =
            "# mine\nunknown = [1,  2]\ntheme = \"dark\" # at night\n\n[[group]]\nname = \"W\"\n";
        std::fs::write(&path, old).unwrap();
        let changes = [
            change("theme", "light", false),
            change("terminal", "system", false),
            change("ui_font", "Verdana", true),
        ];
        change_config(&path, &changes).unwrap();
        let new = std::fs::read_to_string(&path).unwrap();
        assert!(new.contains("# mine\nunknown = [1,  2]\ntheme = \"light\" # at night\n"));
        assert!(
            !new.contains("terminal"),
            "it was not there, and is the default"
        );
        // Before the first table, or it would belong to that.
        assert!(new.find("ui_font").unwrap() < new.find("[[group]]").unwrap());
    }

    #[test]
    fn a_broken_file_is_never_overwritten_and_a_link_stays_one() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        std::fs::write(&path, "theme = ").unwrap();
        let error = change_config(&path, &[change("theme", "dark", true)]).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigInvalid);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme = ");

        std::fs::write(&path, "").unwrap();
        let link = folder.path().join("link.toml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        change_config(&link, &[change("theme", "dark", true)]).unwrap();
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = \"dark\"\n"
        );
    }
}
