use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use serde_json::json;
use tempfile::TempDir;

const SCRIPT: &str = r#"#!/bin/sh
dir="${0%/*}"
if [ -f "$dir/fails" ]; then cat "$dir/fails" >&2; exit 1; fi
case "$1" in
  list) [ ! -f "$dir/list" ] || cat "$dir/list" ;;
  status) cat "$dir/status" ;;
  ssh) cat "$dir/df" ;;
  version) echo "colima version 0.10.3" ;;
  start|stop|delete)
    echo "$*" >> "$dir/calls"
    . "$dir/on-$1" ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#;

/// The lines that Colima 0.10.3 writes without a terminal.
const START: &str = r#"
say() { echo "time=\"2026-12-23T01:00:00+01:00\" level=info msg=\"$1\"$2" >&2; }
say "starting colima"
say "runtime: docker"
say "starting ..." " context=vm"
echo 'time="2026-12-23T01:00:01+01:00" level=info msg="Waiting for \"ssh\""'
say "provisioning ..." " context=docker"
say "starting ..." " context=docker"
say done
"#;
const STOP: &str = r#"
echo 'level=info msg="stopping colima"' >&2
"#;
const DELETE: &str = r#"
case "$*" in *--force*) ;; *) sleep 30 ;; esac
echo 'level=info msg="deleting colima"' >&2
grep -v "\"name\":\"$3\"" "$dir/list" > "$dir/list.new"
mv "$dir/list.new" "$dir/list"
"#;

const DOCKER: &str = r#"#!/bin/sh
dir="${0%/*}"
if [ "$*" = "compose version" ]; then echo "Docker Compose version v5.8.1"; exit; fi
echo "$PWD|$DOCKER_HOST|$DOCKER_CONTEXT|$COMPOSE_FILE|$*" >> "$dir/composed"
. "$dir/on-compose"
"#;

fn set_state(state: &str) -> String {
    format!(
        r#"
grep -q "\"name\":\"$3\"" "$dir/list" 2>/dev/null ||
  echo "{{\"name\":\"$3\",\"status\":\"New\",\"runtime\":\"docker\"}}" >> "$dir/list"
sed "/\"name\":\"$3\"/s/\"status\":\"[A-Za-z]*\"/\"status\":\"{state}\"/" "$dir/list" > "$dir/list.new"
mv "$dir/list.new" "$dir/list"
"#
    )
}

fn line(name: &str, status: &str, runtime: &str) -> String {
    let profile = json!({
        "name": name, "status": status, "arch": "aarch64",
        "cpus": 2, "memory": 2_147_483_648_u64, "disk": 64_424_509_440_u64, "runtime": runtime,
    });
    format!("{profile}\n")
}

/// A `colima` program that answers from files in its own temporary folder.
#[derive(Debug)]
pub struct FakeColima {
    dir: TempDir,
}

impl Default for FakeColima {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeColima {
    #[must_use]
    pub fn new() -> Self {
        // Directly under /tmp: a socket path may have at most 104 bytes on macOS.
        let dir = tempfile::Builder::new()
            .prefix("cg")
            .tempdir_in("/tmp")
            .unwrap();
        let fake = Self { dir };
        fs::write(fake.program(), SCRIPT).unwrap();
        fs::set_permissions(fake.program(), fs::Permissions::from_mode(0o755)).unwrap();
        let status = json!({ "docker_socket": format!("unix://{}", fake.socket().display()) });
        fake.write("status", &status.to_string());
        fake.on("start", &format!("{START}{}", set_state("Running")));
        fake.on("stop", &format!("{STOP}{}", set_state("Stopped")));
        // Without --force, the real one waits for an answer.
        fake.on("delete", DELETE);
        fake
    }

    #[must_use]
    pub fn home(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    #[must_use]
    pub fn program(&self) -> PathBuf {
        self.dir.path().join("colima")
    }

    #[must_use]
    pub fn socket(&self) -> PathBuf {
        self.dir.path().join("docker.sock")
    }

    /// What `start`, `stop` or `delete` does from now on, as a part of a shell script. `$3` is the
    /// profile. Its folder is `$dir`.
    pub fn on(&self, command: &str, script: &str) {
        self.write(&format!("on-{command}"), script);
    }

    /// The arguments of each `start`, `stop` and `delete`.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.dir.path().join("calls")).unwrap_or_default();
        calls.lines().map(str::to_owned).collect()
    }

    /// Adds a `docker` with Compose, in the same folder. An `up` or `down` runs this part of a shell
    /// script. Its folder is `$dir`.
    pub fn compose(&self, script: &str) {
        let program = self.dir.path().join("docker");
        if !program.exists() {
            fs::write(&program, DOCKER).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        self.write("on-compose", script);
    }

    /// Each `up` and `down`: its folder, `DOCKER_HOST`, `DOCKER_CONTEXT`, `COMPOSE_FILE`, and then
    /// the arguments.
    #[must_use]
    pub fn composed(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.dir.path().join("composed")).unwrap_or_default();
        calls.lines().map(str::to_owned).collect()
    }

    /// Writes a file in Colima's folder.
    pub fn file(&self, path: &str, text: &str) {
        let path = self.dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Several profiles, each with its state.
    pub fn profiles(&self, profiles: &[(&str, &str)]) {
        let lines = profiles
            .iter()
            .map(|(name, status)| line(name, status, "docker"));
        self.write("list", &lines.collect::<String>());
    }

    pub fn running(&self, profile: &str) {
        self.list(profile, "Running", "docker");
    }

    pub fn stopped(&self, profile: &str) {
        self.list(profile, "Stopped", "");
    }

    pub fn runtime(&self, profile: &str, runtime: &str) {
        self.list(profile, "Running", runtime);
    }

    /// What `df` says inside the virtual machine. Without it, `ssh` fails.
    pub fn filled(&self, bytes: u64) {
        let line = format!("/dev/vdb1 64424509440 {bytes} 1000 1% /var/lib/docker");
        let title = "Filesystem 1B-blocks Used Available Use% Mounted on";
        self.write("df", &format!("{title}\n{line}\n"));
    }

    /// Every call from now on ends with this text and exit code 1.
    pub fn fails(&self, log: &str) {
        self.write("fails", log);
    }

    fn list(&self, name: &str, status: &str, runtime: &str) {
        self.write("list", &line(name, status, runtime));
    }

    /// Through a rename, so that a running script never reads half a file.
    fn write(&self, name: &str, text: &str) {
        let path: &Path = self.dir.path();
        fs::write(path.join("new"), text).unwrap();
        fs::rename(path.join("new"), path.join(name)).unwrap();
    }
}
