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
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#;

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

    pub fn running(&self, profile: &str) {
        self.list(profile, "Running", "docker");
    }

    pub fn stopped(&self, profile: &str) {
        self.list(profile, "Stopped", "");
    }

    pub fn runtime(&self, profile: &str, runtime: &str) {
        self.list(profile, "Running", runtime);
    }

    /// Every call from now on ends with this text and exit code 1.
    pub fn fails(&self, log: &str) {
        self.write("fails", log);
    }

    fn list(&self, name: &str, status: &str, runtime: &str) {
        let profile = json!({
            "name": name, "status": status, "arch": "aarch64",
            "cpus": 2, "memory": 2_147_483_648_u64, "disk": 64_424_509_440_u64, "runtime": runtime,
        });
        self.write("list", &format!("{profile}\n"));
    }

    /// Through a rename, so that a running script never reads half a file.
    fn write(&self, name: &str, text: &str) {
        let path: &Path = self.dir.path();
        fs::write(path.join("new"), text).unwrap();
        fs::rename(path.join("new"), path.join(name)).unwrap();
    }
}
