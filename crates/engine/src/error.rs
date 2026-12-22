use std::fmt;

/// What kind of failure this is, for code that has to react to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    ConfigInvalid,
    ToolMissing,
    LimaMissing,
    ColimaFailed,
    NoSuchProfile,
    NotRunning,
    UnsupportedRuntime,
    DockerUnreachable,
    DockerFailed,
    NoSuchContainer,
    /// Several containers match.
    AmbiguousContainer,
    /// A wait that can never end well, such as for health without a health check.
    GoalImpossible,
    TimedOut,
}

/// A failure in words a person can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineError {
    pub code: ErrorCode,
    /// What failed.
    pub message: String,
    /// Why, if known.
    pub cause: Option<String>,
    /// What to do about it.
    pub fix: Option<String>,
    /// The tool's own output, for a log view.
    pub raw: Option<String>,
}

impl EngineError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            cause: None,
            fix: None,
            raw: None,
        }
    }

    pub(crate) fn colima_missing() -> Self {
        Self::new(ErrorCode::ToolMissing, "Colima was not found")
            .fix("Install Colima, or set `colima` in the config file to its full path")
    }

    /// The work ended without an answer, as when the app is closing.
    #[must_use]
    pub fn stopped() -> Self {
        Self::new(ErrorCode::DockerUnreachable, "The request was stopped").fix("Try again")
    }

    pub(crate) fn cause(mut self, cause: impl Into<String>) -> Self {
        self.cause = Some(cause.into());
        self
    }

    pub(crate) fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    pub(crate) fn raw(mut self, raw: impl Into<String>) -> Self {
        self.raw = Some(raw.into());
        self
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(cause) = &self.cause {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for EngineError {}
