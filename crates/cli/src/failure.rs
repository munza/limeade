use std::fmt::Display;

use engine::{EngineError, ErrorCode};
use serde::Serialize;

/// An error as it is printed. `code` is a promise to scripts and agents.
#[derive(Debug, Serialize)]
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
            message: "colimactl could not start".into(),
            cause: Some(error.to_string()),
            fix: None,
            exit: 1,
        }
    }
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        let (code, exit) = codes(error.code);
        Self {
            code,
            message: error.message,
            cause: error.cause,
            fix: error.fix,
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
        ];
        for (code, name, exit) in expected {
            assert_eq!(codes(code), (name, exit));
        }
    }
}
