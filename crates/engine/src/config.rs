use std::{
    io,
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::{EngineError, ErrorCode, Group, HostEnv};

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

fn expand_home(path: &Path, home: &Path) -> PathBuf {
    path.strip_prefix("~")
        .map_or_else(|_| path.to_path_buf(), |rest| home.join(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> (Result<Config, EngineError>, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let env = HostEnv {
            home: home.path().to_path_buf(),
            path: None,
            colima_home: None,
        };
        let path = Config::path(&env);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        (Config::load(&env), env.home)
    }

    #[test]
    fn missing_file_gives_defaults() {
        let env = HostEnv {
            home: "/nonexistent".into(),
            path: None,
            colima_home: None,
        };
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
}
