use std::{
    env,
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use crate::Config;

/// The parts of the environment that decide where things are. Kept as a value so that tests, and
/// an app opened from Finder, do not depend on the shell's environment.
#[derive(Debug, Clone)]
pub struct HostEnv {
    pub home: PathBuf,
    pub path: Option<OsString>,
    pub colima_home: Option<PathBuf>,
}

impl HostEnv {
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            home: env::home_dir().unwrap_or_else(|| PathBuf::from("/")),
            path: env::var_os("PATH"),
            colima_home: env::var_os("COLIMA_HOME")
                .filter(|home| !home.is_empty())
                .map(Into::into),
        }
    }
}

/// Where the tools and Colima's files are on this Mac.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub colima: Option<PathBuf>,
    pub docker: Option<PathBuf>,
    pub colima_home: PathBuf,
    /// Our own folder, with the config, locks and logs of starts.
    pub files: PathBuf,
    /// `PATH` for the programs we start. Colima looks up `docker`, `limactl` and `sw_vers` itself.
    pub path: OsString,
}

impl Host {
    pub(crate) fn find(config: &Config, env: &HostEnv) -> Self {
        let user_bin = env
            .home
            .file_name()
            .map(|user| Path::new("/etc/profiles/per-user").join(user).join("bin"));
        let mut folders: Vec<PathBuf> = Vec::new();
        folders.extend(
            [&config.colima, &config.docker]
                .into_iter()
                .flatten()
                .filter_map(|program| {
                    is_program(program)
                        .then(|| program.parent().map(Path::to_path_buf))
                        .flatten()
                }),
        );
        folders.extend(env.path.iter().flat_map(env::split_paths));
        folders.extend(user_bin);
        folders.extend(
            [
                "/run/current-system/sw/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin",
            ]
            .map(PathBuf::from),
        );
        // A relative entry would depend on the folder the app was started from.
        folders.retain(|folder| folder.is_absolute());
        let mut unique: Vec<PathBuf> = Vec::with_capacity(folders.len());
        for folder in folders {
            if !unique.contains(&folder) {
                unique.push(folder);
            }
        }

        let find = |configured: &Option<PathBuf>, name: &str| {
            configured
                .clone()
                .filter(|program| is_program(program))
                .or_else(|| {
                    unique
                        .iter()
                        .map(|folder| folder.join(name))
                        .find(|p| is_program(p))
                })
        };
        Self {
            colima: find(&config.colima, "colima"),
            docker: find(&config.docker, "docker"),
            colima_home: colima_home(config, env),
            files: env.home.join(".config/colima-gui"),
            path: env::join_paths(&unique).unwrap_or_default(),
        }
    }
}

fn colima_home(config: &Config, env: &HostEnv) -> PathBuf {
    let xdg = env.home.join(".config/colima");
    config
        .colima_home
        .clone()
        .or_else(|| env.colima_home.clone())
        .or_else(|| xdg.is_dir().then_some(xdg))
        .unwrap_or_else(|| env.home.join(".colima"))
}

fn is_program(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn program(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn env(home: &Path, path: Option<&Path>) -> HostEnv {
        HostEnv {
            home: home.to_path_buf(),
            path: path.map(Into::into),
            colima_home: None,
        }
    }

    #[test]
    fn config_wins_over_path() {
        let dir = tempfile::tempdir().unwrap();
        let (configured, on_path) = (dir.path().join("a/colima"), dir.path().join("b/colima"));
        program(&configured);
        program(&on_path);
        let env = env(dir.path(), on_path.parent());

        assert_eq!(
            Host::find(&Config::default(), &env).colima,
            Some(on_path.clone())
        );
        let config = Config {
            colima: Some(configured.clone()),
            ..Config::default()
        };
        assert_eq!(Host::find(&config, &env).colima, Some(configured));
        let gone = Config {
            colima: Some("/gone/colima".into()),
            ..Config::default()
        };
        assert_eq!(Host::find(&gone, &env).colima, Some(on_path));
    }

    #[test]
    fn a_file_that_cannot_run_is_not_a_program() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("colima");
        fs::write(&file, "").unwrap();
        assert!(!is_program(&file));
        assert!(!is_program(dir.path()));
    }

    #[test]
    fn child_path_has_the_system_folders_without_an_environment() {
        let host = Host::find(&Config::default(), &env(Path::new("/Users/someone"), None));
        let folders: Vec<_> = env::split_paths(&host.path).collect();
        assert_eq!(folders[0], Path::new("/etc/profiles/per-user/someone/bin"));
        assert!(
            folders.contains(&"/usr/bin".into()) && folders.contains(&"/opt/homebrew/bin".into())
        );
    }

    #[test]
    fn colima_home_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = env(dir.path(), None);
        let home = |config: &Config, env: &HostEnv| Host::find(config, env).colima_home;
        let none = Config::default();
        assert_eq!(home(&none, &env), dir.path().join(".colima"));
        fs::create_dir_all(dir.path().join(".config/colima")).unwrap();
        assert_eq!(home(&none, &env), dir.path().join(".config/colima"));
        env.colima_home = Some("/from/env".into());
        assert_eq!(home(&none, &env), Path::new("/from/env"));
        let config = Config {
            colima_home: Some("/from/config".into()),
            ..Config::default()
        };
        assert_eq!(home(&config, &env), Path::new("/from/config"));
    }
}
