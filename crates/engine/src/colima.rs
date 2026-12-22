use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::Deserialize;
use tokio::process::Command;

use crate::{EngineError, ErrorCode, Host, disk::Filled, output};

const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// One line of `colima list --json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Profile {
    pub name: String,
    /// Colima's own word, such as `Running`, `Stopped` or `Broken`.
    pub status: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub cpus: u32,
    /// In bytes.
    #[serde(default)]
    pub memory: u64,
    /// In bytes.
    #[serde(default)]
    pub disk: u64,
    /// May be empty when the profile is stopped.
    #[serde(default)]
    pub runtime: String,
}

impl Profile {
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.status == "Running"
    }

    /// Only the Docker runtime is supported. An empty runtime is not known yet.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        self.runtime.is_empty() || self.runtime == "docker"
    }
}

#[derive(Debug)]
pub(crate) struct Colima<'a> {
    host: &'a Host,
    program: &'a PathBuf,
}

impl<'a> Colima<'a> {
    pub(crate) fn new(host: &'a Host) -> Result<Self, EngineError> {
        let program = host
            .colima
            .as_ref()
            .ok_or_else(EngineError::colima_missing)?;
        Ok(Self { host, program })
    }

    pub(crate) fn program(&self) -> &'a Path {
        self.program
    }

    pub(crate) async fn list(&self) -> Result<Vec<Profile>, EngineError> {
        const WHAT: &str = "Colima's profiles could not be read";
        let output = self.read(WHAT, &["list", "--json"]).await?;
        output
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| parse(WHAT, line))
            .collect()
    }

    pub(crate) async fn socket(&self, profile: &str) -> Result<PathBuf, EngineError> {
        #[derive(Deserialize)]
        struct Status {
            docker_socket: String,
        }
        const WHAT: &str = "Colima did not say where Docker's socket is";
        let output = self
            .read(WHAT, &["status", "--profile", profile, "--json"])
            .await?;
        let status: Status = parse(WHAT, &output)?;
        let path = status
            .docker_socket
            .strip_prefix("unix://")
            .unwrap_or(&status.docker_socket);
        Ok(path.into())
    }

    /// How much of the disk with Docker's files is in use, asked inside the virtual machine.
    pub(crate) async fn filled(&self, profile: &str) -> Result<Filled, EngineError> {
        const WHAT: &str = "The profile's disk could not be read";
        let df = ["df", "-B1", "/var/lib/docker"];
        let args = [&["ssh", "--profile", profile, "--"][..], &df].concat();
        let output = self.read(WHAT, &args).await?;
        Filled::parse(&output)
            .ok_or_else(|| EngineError::new(ErrorCode::ColimaFailed, WHAT).raw(output))
    }

    async fn read(&self, what: &str, args: &[&str]) -> Result<String, EngineError> {
        let failed = || EngineError::new(ErrorCode::ColimaFailed, what);
        let mut command = Command::new(self.program);
        command
            .args(args)
            .env("PATH", &self.host.path)
            .env("COLIMA_HOME", &self.host.colima_home)
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_HOST")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(READ_TIMEOUT, command.output())
            .await
            .map_err(|_elapsed| {
                failed().cause(format!(
                    "Colima gave no answer in {} s",
                    READ_TIMEOUT.as_secs()
                ))
            })?
            .map_err(|error| failed().cause(error.to_string()))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        if let Some(known) = output::known_failure(what, &log) {
            return Err(known);
        }
        let cause = output::last_error(&log)
            .unwrap_or_else(|| format!("Colima ended with {}", output.status));
        Err(failed().cause(cause).raw(log))
    }
}

fn parse<'de, T: Deserialize<'de>>(what: &str, text: &'de str) -> Result<T, EngineError> {
    serde_json::from_str(text).map_err(|error| {
        EngineError::new(ErrorCode::ColimaFailed, what)
            .cause(format!("Its output was not understood ({error})"))
            .fix("Check that Colima is version 0.10 or later")
            .raw(text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_runtime_is_not_unsupported() {
        let profile = |text| parse::<Profile>("x", text).unwrap();
        assert!(profile(r#"{"name":"a","status":"Stopped"}"#).is_supported());
        assert!(
            !profile(r#"{"name":"a","status":"Running","runtime":"containerd"}"#).is_supported()
        );
    }
}
