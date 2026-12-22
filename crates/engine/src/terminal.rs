//! The terminal programs that a shell can be opened in.

use std::{
    ffi::OsStr,
    fs::OpenOptions,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::process::Command;

use crate::{EngineError, ErrorCode, Host, Target, colima::Colima};

/// Bash where there is one.
const SHELL: &str = "command -v bash >/dev/null && exec bash || exec sh";

const ANSWERS_WITHIN: Duration = Duration::from_secs(15);

const KNOWN: [&str; 7] = [
    "Terminal",
    "iTerm",
    "Ghostty",
    "Alacritty",
    "kitty",
    "WezTerm",
    REX,
];
const REX: &str = "Rex";
/// Inside the app.
const REX_PROGRAM: &str = "Contents/Helpers/Rex Server.rex/Contents/MacOS/rex";
/// Rex wants to know the session, so all shells go to one of their own.
const REX_SESSION: &str = "containers";

pub(crate) fn installed(home: &Path) -> Vec<String> {
    find(&folders(home))
}

fn folders(home: &Path) -> Vec<PathBuf> {
    let folders = [
        "/Applications",
        "/Applications/Utilities",
        "/Applications/Nix Apps",
        "/System/Applications/Utilities",
    ];
    let own = ["Applications", "Applications/Home Manager Apps"].map(|folder| home.join(folder));
    folders.map(PathBuf::from).into_iter().chain(own).collect()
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
    let opened = if terminal == Some(REX) {
        let folders = std::env::home_dir().map(|home| folders(&home));
        let app = folders
            .into_iter()
            .flatten()
            .map(|folder| folder.join("Rex.app"));
        match app
            .map(|app| app.join(REX_PROGRAM))
            .find(|path| path.is_file())
        {
            Some(rex) => open_in_rex(&rex, &file).await,
            None => Err("Rex was not found".to_owned()),
        }
    } else {
        let args = open_args(terminal, &file);
        said(Path::new("/usr/bin/open"), &args).await.map(drop)
    };
    let Err(cause) = opened else { return Ok(()) };
    // It did not run, so it did not remove itself.
    drop(std::fs::remove_file(&file));
    Err(failed(cause))
}

/// What it printed, or why it failed.
async fn said(program: &Path, args: &[String]) -> Result<Vec<u8>, String> {
    let output = Command::new(program)
        .args(args)
        // Those of the terminal that this program may have been started from.
        .env_remove("REX_SESSION")
        .env_remove("REX_BLOCK")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(ANSWERS_WITHIN, output).await {
        Ok(Ok(output)) if output.status.success() => Ok(output.stdout),
        Ok(Ok(output)) => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(late) => Err(format!("It did not answer: {late}")),
    }
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

async fn run_in_rex(rex: &Path, file: &str) -> Result<(), String> {
    let run = words(&["run", "-s", REX_SESSION, "--shell=none", "--", file]);
    if said(rex, &run).await.is_err() {
        // There is no such session yet.
        let new = words(&["new", REX_SESSION, "--shell=none", "--", file]);
        said(rex, &new).await?;
    }
    Ok(())
}

async fn open_in_rex(rex: &Path, file: &Path) -> Result<(), String> {
    said(Path::new("/usr/bin/open"), &words(&["-a", REX])).await?;
    run_in_rex(rex, &file.to_string_lossy()).await?;
    // The shell is open by now. Bringing it into view is a courtesy.
    let sessions = said(rex, &words(&["ls", "--json"])).await;
    let clients = said(rex, &words(&["client", "ls", "--json"])).await;
    let (sessions, clients) = (sessions.unwrap_or_default(), clients.unwrap_or_default());
    if let Some((client, session)) = rex_view(&sessions, &clients) {
        let session = format!("session_id={session}");
        let show = words(&["-C", &client, "do", "session.select", &session]);
        if let Err(error) = said(rex, &show).await {
            tracing::debug!(%error, "Rex did not go to the shell");
        }
    }
    Ok(())
}

/// The app of Rex, and the session of the shells.
fn rex_view(sessions: &[u8], clients: &[u8]) -> Option<(String, String)> {
    let read = |text: &[u8]| serde_json::from_slice::<serde_json::Value>(text).ok();
    let (sessions, clients) = (read(sessions)?, read(clients)?);
    let find = |list: &serde_json::Value, is_it: fn(&serde_json::Value) -> bool, key: &str| {
        let found = list.as_array()?.iter().find(|one| is_it(one))?;
        found[key].as_str().map(str::to_owned)
    };
    let client = find(
        &clients["clients"],
        |one| one["info"]["kind"] == "app",
        "client_id",
    )?;
    let session = find(
        &sessions["sessions"],
        |one| one["label"] == REX_SESSION,
        "session_id",
    )?;
    Some((client, session))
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

    #[tokio::test]
    async fn rex_makes_a_session_only_when_there_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let rex = folder.path().join("rex");
        let fake = "#!/bin/sh\necho \"$*\" >> \"$0.said\"\n[ \"$1\" != run ]\n";
        std::fs::write(&rex, fake).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&rex, mode).unwrap();
        run_in_rex(&rex, "/x.command").await.unwrap();
        let said = std::fs::read_to_string(folder.path().join("rex.said")).unwrap();
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            [
                "run -s containers --shell=none -- /x.command",
                "new containers --shell=none -- /x.command",
            ]
        );
    }

    #[test]
    fn finds_the_window_of_rex_and_the_session_of_the_shells() {
        let sessions = br#"{"sessions": [{"session_id": "s1", "label": "work"},
            {"session_id": "s2", "label": "containers"}]}"#;
        let clients = br#"{"clients": [{"client_id": "c1"},
            {"client_id": "c2", "info": {"kind": "app"}}]}"#;
        assert_eq!(
            rex_view(sessions, clients),
            Some(("c2".into(), "s2".into()))
        );
        assert_eq!(rex_view(b"{}", clients), None);
        assert_eq!(rex_view(b"no", b""), None);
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
