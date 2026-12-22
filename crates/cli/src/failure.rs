use std::fmt::Display;

use engine::{EngineError, ErrorCode};
use serde::Serialize;

/// An error as it is printed. `code` is a promise to scripts and agents.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Failure {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) cause: Option<String>,
    pub(crate) fix: Option<String>,
    #[serde(skip)]
    pub(crate) exit: u8,
}

impl Failure {
    pub(crate) fn internal(error: &impl Display) -> Self {
        Self {
            code: "internal",
            message: "limeade could not start".into(),
            cause: Some(error.to_string()),
            fix: None,
            exit: 1,
        }
    }
}

impl Failure {
    fn own(code: &'static str, exit: u8, message: String, fix: &str) -> Self {
        Self {
            code,
            message,
            cause: None,
            fix: Some(fix.into()),
            exit,
        }
    }

    pub(crate) fn some_failed(failed: usize, total: usize) -> Self {
        let message = format!("{failed} of {total} failed");
        Self::own(
            "some_failed",
            5,
            message,
            "See the result of each container",
        )
    }

    pub(crate) fn needs_confirmation() -> Self {
        Self::own(
            "needs_confirmation",
            4,
            "Nothing was changed yet".into(),
            "Check the items and warnings, then run the same command with --confirm and the token",
        )
    }

    pub(crate) fn needs_yes() -> Self {
        Self::own(
            "needs_confirmation",
            4,
            "Nothing was installed yet".into(),
            "Ask the user, then run the same command with --yes",
        )
    }

    /// Only a person can go on from here.
    pub(crate) fn name_needed(profile: &str, command: &str) -> Self {
        Self::own(
            "name_needed",
            4,
            "Nothing was deleted, because this deletes data".into(),
            &format!(
                "Ask the user to run this in a terminal: limeade --profile {profile} {command}"
            ),
        )
    }

    pub(crate) fn data_goes_alone(name: &str) -> Self {
        Self::own(
            "name_needed",
            4,
            format!("{name} may hold data, so it is only removed alone"),
            "Leave it out, or remove it by itself",
        )
    }

    pub(crate) fn plan_changed() -> Self {
        Self::own(
            "plan_changed",
            4,
            "Nothing was changed, because something is different now".into(),
            "Check the new items and warnings, and use the new token",
        )
    }
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        let (code, exit) = codes(error.code);
        let fix = match error.code {
            ErrorCode::DiskLocked => Some("Run `profile start --force-stop`".to_owned()),
            _ => error.fix,
        };
        Self {
            code,
            message: error.message,
            cause: error.cause,
            fix,
            exit,
        }
    }
}

/// Every error code and its exit code, in one place.
fn codes(code: ErrorCode) -> (&'static str, u8) {
    match code {
        ErrorCode::ConfigInvalid => ("config_invalid", 1),
        ErrorCode::ToolMissing => ("tool_missing", 3),
        ErrorCode::LimaMissing => ("lima_missing", 3),
        ErrorCode::ColimaFailed => ("colima_failed", 3),
        ErrorCode::NoSuchProfile => ("no_such_profile", 3),
        ErrorCode::NotRunning => ("not_running", 3),
        ErrorCode::UnsupportedRuntime => ("unsupported_runtime", 3),
        ErrorCode::DockerUnreachable => ("docker_unreachable", 3),
        ErrorCode::DockerFailed => ("docker_failed", 1),
        ErrorCode::NoSuchContainer => ("no_such_container", 1),
        ErrorCode::AmbiguousContainer => ("ambiguous_container", 1),
        ErrorCode::GoalImpossible => ("goal_impossible", 1),
        ErrorCode::TimedOut => ("timed_out", 7),
        ErrorCode::NoSuchProject => ("no_such_project", 1),
        ErrorCode::StillRunning => ("still_running", 1),
        ErrorCode::StartFailed => ("start_failed", 1),
        ErrorCode::ExitedAtOnce => ("exited_at_once", 1),
        ErrorCode::ContainerStopped => ("container_stopped", 1),
        ErrorCode::ToolFailed => ("tool_failed", 3),
        ErrorCode::InstallFailed => ("install_failed", 3),
        ErrorCode::ComposeFailed => ("compose_failed", 1),
        ErrorCode::Cancelled => ("cancelled", 1),
        ErrorCode::FileMissing => ("file_missing", 1),
        ErrorCode::Busy => ("busy", 6),
        ErrorCode::InvalidName => ("invalid_name", 1),
        ErrorCode::InvalidSize => ("invalid_size", 1),
        ErrorCode::ProfileExists => ("profile_exists", 1),
        ErrorCode::LastProfile => ("last_profile", 1),
        ErrorCode::NoSuchResource => ("no_such_resource", 1),
        ErrorCode::AmbiguousResource => ("ambiguous_resource", 1),
        ErrorCode::InUse => ("in_use", 1),
        ErrorCode::NameNeeded => ("name_needed", 4),
        ErrorCode::DiskLocked => ("disk_locked", 3),
        ErrorCode::WrongRuntime => ("wrong_runtime", 3),
        ErrorCode::NoSpace => ("no_space", 3),
        ErrorCode::NoNetwork => ("no_network", 3),
        ErrorCode::Internal => ("internal", 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scripts depend on these. Changing one raises the version of the JSON output.
    #[test]
    fn codes_do_not_change() {
        use ErrorCode as E;
        let expected = [
            (E::ConfigInvalid, "config_invalid", 1),
            (E::ToolMissing, "tool_missing", 3),
            (E::LimaMissing, "lima_missing", 3),
            (E::ColimaFailed, "colima_failed", 3),
            (E::NoSuchProfile, "no_such_profile", 3),
            (E::NotRunning, "not_running", 3),
            (E::UnsupportedRuntime, "unsupported_runtime", 3),
            (E::DockerUnreachable, "docker_unreachable", 3),
            (E::DockerFailed, "docker_failed", 1),
            (E::NoSuchContainer, "no_such_container", 1),
            (E::AmbiguousContainer, "ambiguous_container", 1),
            (E::GoalImpossible, "goal_impossible", 1),
            (E::TimedOut, "timed_out", 7),
            (E::NoSuchProject, "no_such_project", 1),
            (E::StillRunning, "still_running", 1),
            (E::StartFailed, "start_failed", 1),
            (E::ExitedAtOnce, "exited_at_once", 1),
            (E::ContainerStopped, "container_stopped", 1),
            (E::ToolFailed, "tool_failed", 3),
            (E::InstallFailed, "install_failed", 3),
            (E::NoSuchResource, "no_such_resource", 1),
            (E::AmbiguousResource, "ambiguous_resource", 1),
            (E::InUse, "in_use", 1),
            (E::ComposeFailed, "compose_failed", 1),
            (E::Cancelled, "cancelled", 1),
            (E::FileMissing, "file_missing", 1),
            (E::Busy, "busy", 6),
            (E::InvalidName, "invalid_name", 1),
            (E::InvalidSize, "invalid_size", 1),
            (E::ProfileExists, "profile_exists", 1),
            (E::LastProfile, "last_profile", 1),
            (E::NameNeeded, "name_needed", 4),
            (E::DiskLocked, "disk_locked", 3),
            (E::WrongRuntime, "wrong_runtime", 3),
            (E::NoSpace, "no_space", 3),
            (E::NoNetwork, "no_network", 3),
            (E::Internal, "internal", 1),
        ];
        for (code, name, exit) in expected {
            assert_eq!(codes(code), (name, exit));
        }
    }
}
