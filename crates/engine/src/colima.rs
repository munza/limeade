use std::{path::PathBuf, process::Stdio, time::Duration};

use serde::Deserialize;
use tokio::process::Command;

use crate::{EngineError, ErrorCode, Host};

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
        let program = host.colima.as_ref().ok_or_else(|| {
            EngineError::new(ErrorCode::ToolMissing, "Colima was not found")
                .fix("Install Colima, or set `colima` in the config file to its full path")
        })?;
        Ok(Self { host, program })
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
        if log.contains("lima") && log.contains("not found") {
            return Err(EngineError::new(ErrorCode::LimaMissing, what)
                .cause("Lima, which Colima needs, is missing")
                .fix("Run `brew install lima`")
                .raw(log));
        }
        let cause =
            last_error(&log).unwrap_or_else(|| format!("Colima ended with {}", output.status));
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

/// The message of the last `fatal` or `error` line in Colima's log, or else its last line.
fn last_error(log: &str) -> Option<String> {
    let line = log
        .lines()
        .rfind(|line| line.contains("level=fatal") || line.contains("level=error"))
        .or_else(|| log.lines().rfind(|line| !line.trim().is_empty()))?;
    let message = line
        .split_once("msg=")
        // The value is quoted as a Go string, which JSON can read for ordinary messages.
        .map(|(_, value)| serde_json::from_str(value).unwrap_or_else(|_| value.to_owned()));
    Some(message.unwrap_or_else(|| line.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_message_of_the_last_error() {
        let log =
            "time=\"x\" level=warning msg=\"a\"\ntime=\"x\" level=fatal msg=\"say \\\"hi\\\"\"\n";
        assert_eq!(last_error(log).as_deref(), Some("say \"hi\""));
        assert_eq!(last_error("plain text\n\n").as_deref(), Some("plain text"));
        assert_eq!(last_error(""), None);
    }

    #[test]
    fn unknown_runtime_is_not_unsupported() {
        let profile = |text| parse::<Profile>("x", text).unwrap();
        assert!(profile(r#"{"name":"a","status":"Stopped"}"#).is_supported());
        assert!(
            !profile(r#"{"name":"a","status":"Running","runtime":"containerd"}"#).is_supported()
        );
    }
}
