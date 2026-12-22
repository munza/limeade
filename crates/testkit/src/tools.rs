use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use tempfile::TempDir;

/// A Mac with only a `brew`, which installs programs that do nothing but say their version.
/// Nothing in it reaches the real Homebrew.
#[derive(Debug)]
pub struct FakeTools {
    dir: TempDir,
}

/// `$dir` is the folder of this fake, and `$3` what to install.
const BREW: &str = r#"
case "$1" in
  --prefix) echo "$dir/prefix" ;;
  install)
    echo "$3" >> "$dir/installs"
    echo "==> Installing $3"
    if [ -f "$dir/fails-$3" ]; then
      printf 'one\ntwo\nthree\nError: it broke\n' >&2
      exit 1
    fi
    case "$3" in
      docker-*) mkdir -p "$dir/prefix/lib/docker/cli-plugins"
                touch "$dir/prefix/lib/docker/cli-plugins/$3" ;;
      *) cp "$dir/parts/$3" "$dir/bin/$3" ;;
    esac ;;
esac
"#;

/// Finds a plugin in its own folder, or where its config says.
const DOCKER: &str = r#"
plugin() {
  [ -f "$dir/plugins/docker-$1" ] || {
    [ -f "$dir/prefix/lib/docker/cli-plugins/docker-$1" ] &&
      grep -q "$dir/prefix/lib/docker/cli-plugins" "$DOCKER_CONFIG/config.json" 2>/dev/null
  }
}
case "$1" in
  --version) echo "Docker version 29.1.3, build f52814d" ;;
  compose|buildx)
    if plugin "$1"; then echo "Docker $1 version v5.8.1"
    else echo "docker: unknown command: docker $1" >&2; exit 1; fi ;;
esac
"#;

impl Default for FakeTools {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeTools {
    #[must_use]
    pub fn new() -> Self {
        let fake = Self {
            dir: TempDir::new().unwrap(),
        };
        for folder in ["bin", "parts", "plugins", "home"] {
            fs::create_dir(fake.dir.path().join(folder)).unwrap();
        }
        fake.write("parts/colima", "echo colima version 0.10.3");
        fake.write("parts/docker", DOCKER);
        fake.program("brew", BREW);
        fake
    }

    #[must_use]
    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// Where its programs are.
    #[must_use]
    pub fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    fn write(&self, path: &str, script: &str) {
        let path = self.dir.path().join(path);
        let dir = self.dir.path().display();
        fs::write(&path, format!("#!/bin/sh\ndir='{dir}'\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub fn program(&self, name: &str, script: &str) {
        self.write(&format!("bin/{name}"), script);
    }

    /// Has a tool from the start, by its name in Homebrew.
    pub fn add(&self, tool: &str) {
        let at = |path: &str| self.dir.path().join(path).join(tool);
        if tool.starts_with("docker-") {
            fs::write(at("plugins"), "").unwrap();
        } else {
            fs::copy(at("parts"), at("bin")).unwrap();
        }
    }

    pub fn remove(&self, name: &str) {
        fs::remove_file(self.bin().join(name)).unwrap();
    }

    /// Homebrew cannot install this one, until [`FakeTools::works_again`].
    pub fn fails(&self, tool: &str) {
        fs::write(self.dir.path().join(format!("fails-{tool}")), "").unwrap();
    }

    pub fn works_again(&self) {
        for entry in fs::read_dir(self.dir.path()).unwrap() {
            let path = entry.unwrap().path();
            if name(&path).starts_with("fails-") {
                fs::remove_file(path).unwrap();
            }
        }
    }

    /// What Homebrew was asked to install, in order.
    #[must_use]
    pub fn installs(&self) -> Vec<String> {
        let installs = fs::read_to_string(self.dir.path().join("installs")).unwrap_or_default();
        installs.lines().map(str::to_owned).collect()
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
