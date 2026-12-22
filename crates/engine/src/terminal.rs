//! The terminal programs that a shell can be opened in.

use std::{
    ffi::OsStr,
    fs::OpenOptions,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::{SystemTime, UNIX_EPOCH},
};

use tokio::process::Command;

use crate::{EngineError, ErrorCode, Host, Target, colima::Colima};

/// Bash where there is one.
const SHELL: &str = "command -v bash >/dev/null && exec bash || exec sh";

const KNOWN: [&str; 6] = [
    "Terminal",
    "iTerm",
    "Ghostty",
    "Alacritty",
    "kitty",
    "WezTerm",
];

pub(crate) fn installed(home: &Path) -> Vec<String> {
    let folders = [
        "/Applications",
        "/Applications/Utilities",
        "/Applications/Nix Apps",
        "/System/Applications/Utilities",
    ];
    let own = ["Applications", "Applications/Home Manager Apps"].map(|folder| home.join(folder));
    let folders: Vec<PathBuf> = folders.map(PathBuf::from).into_iter().chain(own).collect();
    find(&folders)
}

fn find(folders: &[PathBuf]) -> Vec<String> {
    let is_there = |name: &&str| {
        let app = format!("{name}.app");
        folders.iter().any(|folder| folder.join(&app).is_dir())
    };
    let found = KNOWN.iter().copied().filter(is_there);
    found.map(str::to_owned).collect()
}

/// Through a script, because each terminal takes a command in its own way and all of them can run
/// a program.
pub(crate) async fn open(
    host: &Host,
    profile: &str,
    container: &Target,
    terminal: Option<&str>,
) -> Result<(), EngineError> {
    let docker = host.docker.as_deref().ok_or_else(|| {
        EngineError::new(
            ErrorCode::ToolMissing,
            "Docker's command line was not found",
        )
        .fix("Install it with `brew install docker`")
    })?;
    let socket = Colima::new(host)?.socket(profile).await?;
    let failed = |cause: String| {
        let app = terminal.unwrap_or("The terminal");
        EngineError::new(ErrorCode::ToolFailed, format!("{app} could not be opened"))
            .cause(cause)
            .fix("Choose another terminal in Settings")
    };
    let script = script(docker, &host.docker_config, &socket, &container.id);
    let file = write(&std::env::temp_dir().join("colima-gui"), &script)
        .map_err(|error| failed(error.to_string()))?;
    let opened = Command::new("/usr/bin/open")
        .args(open_args(terminal, &file))
        .stdin(Stdio::null())
        .output()
        .await;
    let cause = match opened {
        Ok(output) if output.status.success() => return Ok(()),
        Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        Err(error) => error.to_string(),
    };
    // It did not run, so it did not remove itself.
    drop(std::fs::remove_file(&file));
    Err(failed(cause))
}

/// What a shell reads as this one word.
fn quote(word: &OsStr) -> String {
    format!("'{}'", word.to_string_lossy().replace('\'', r"'\''"))
}

/// Removes its own file first. A window that closes at once would hide why there is no shell, so
/// then it waits.
fn script(docker: &Path, config: &Path, socket: &Path, id: &str) -> String {
    let [docker, config, socket] = [docker, config, socket].map(|path| quote(path.as_os_str()));
    let (id, shell) = (quote(id.as_ref()), quote(SHELL.as_ref()));
    format!(
        r#"#!/bin/sh
rm -f -- "$0"
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY DOCKER_CERT_PATH
export DOCKER_CONFIG={config}
export DOCKER_HOST=unix://{socket}
{docker} exec -it {id} sh -c {shell}
code=$?
if [ "$code" -ge 125 ] && [ "$code" -le 127 ]; then
  printf 'Press Return to close '
  read -r _
fi
exit "$code"
"#
    )
}

fn write(folder: &Path, script: &str) -> io::Result<PathBuf> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |time| time.as_nanos());
    let path = folder.join(format!("shell-{now}.command"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&path)?;
    file.write_all(script.as_bytes())?;
    Ok(path)
}

/// Terminal and iTerm run a `.command` file that is opened with them. The others take the program
/// as an argument, which only a new instance reads.
fn open_args(terminal: Option<&str>, file: &Path) -> Vec<String> {
    let before: &[&str] = match terminal {
        None => &[],
        Some(name @ ("Terminal" | "iTerm")) => &["-a", name],
        Some(name @ ("Ghostty" | "Alacritty")) => &["-na", name, "--args", "-e"],
        Some(name @ "WezTerm") => &["-na", name, "--args", "start", "--"],
        Some(name) => &["-na", name, "--args"],
    };
    let file = file.to_string_lossy().into_owned();
    let before = before.iter().map(|arg| (*arg).to_owned());
    before.chain([file]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_keeps_each_value_whole_and_removes_itself() {
        let folder = tempfile::tempdir().unwrap();
        let docker = folder.path().join("it's a docker");
        let said = folder.path().join("said");
        let fake = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$DOCKER_HOST\" \"$@\" > {}\nexit 3\n",
            quote(said.as_os_str())
        );
        std::fs::write(&docker, fake).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&docker, mode).unwrap();
        let text = script(&docker, folder.path(), Path::new("/a b/$x.sock"), "abc; rm");
        let file = write(&folder.path().join("temp"), &text).unwrap();
        let ended = std::process::Command::new(&file).status().unwrap();
        assert_eq!(ended.code(), Some(3));
        assert!(!file.exists());
        let said = std::fs::read_to_string(said).unwrap();
        let expected = [
            "unix:///a b/$x.sock",
            "exec",
            "-it",
            "abc; rm",
            "sh",
            "-c",
            SHELL,
        ];
        assert_eq!(said.lines().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn each_terminal_gets_the_script_its_own_way() {
        let args = |terminal| open_args(terminal, Path::new("/x.command")).join(" ");
        assert_eq!(args(None), "/x.command");
        assert_eq!(args(Some("iTerm")), "-a iTerm /x.command");
        assert_eq!(args(Some("Ghostty")), "-na Ghostty --args -e /x.command");
        assert_eq!(args(Some("kitty")), "-na kitty --args /x.command");
        let wezterm = "-na WezTerm --args start -- /x.command";
        assert_eq!(args(Some("WezTerm")), wezterm);
    }

    #[test]
    fn finds_apps_in_any_of_the_folders() {
        let folder = tempfile::tempdir().unwrap();
        let folders = ["one", "two"].map(|name| folder.path().join(name));
        std::fs::create_dir_all(folders[1].join("Ghostty.app")).unwrap();
        std::fs::create_dir_all(folders[0].join("Terminal.app")).unwrap();
        std::fs::create_dir_all(folders[0].join("Other.app")).unwrap();
        assert_eq!(find(&folders), ["Terminal", "Ghostty"]);
        assert!(find(&[]).is_empty());
    }
}
