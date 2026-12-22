use std::fmt;

use time::OffsetDateTime;
use tokio::sync::mpsc;

use crate::{
    Container, EngineError, Host, LogRequest, LogUpdate, Logs, Reading,
    docker::Connection,
    follow, stats,
    watch::{self, Target},
};

/// A connection to one profile, for a few reads.
#[derive(Debug, Clone)]
pub struct Client {
    pub(crate) connection: Connection,
    pub(crate) profile: String,
}

/// What the container list leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerDetails {
    /// Sorted by name.
    pub environment: Vec<Variable>,
    pub command: Vec<String>,
    pub restart_policy: Option<String>,
    /// Since the container was created. It never resets.
    pub restart_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: Secret,
}

/// Text that often holds a password. It cannot get into a log or a message by accident: only
/// [`Secret::reveal`] gives it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    #[must_use]
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

impl Client {
    pub(crate) fn new(connection: Connection, profile: &str) -> Self {
        Self {
            connection,
            profile: profile.to_owned(),
        }
    }

    pub(crate) async fn open(host: &Host, profile: &str) -> Result<Self, EngineError> {
        match watch::target(host, profile).await? {
            Target::Socket(socket) => Ok(Self {
                connection: Connection::open(&socket).await?,
                profile: profile.to_owned(),
            }),
            Target::None(state) => Err(state
                .error(profile)
                .unwrap_or_else(EngineError::colima_missing)),
        }
    }

    #[must_use]
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// Sorted by name.
    pub async fn containers(&self) -> Result<Vec<Container>, EngineError> {
        watch::list_once(&self.connection)
            .await
            .map(|(_, containers)| containers)
    }

    pub async fn details(&self, id: &str) -> Result<ContainerDetails, EngineError> {
        self.connection.details(id).await
    }

    /// A container's log from its last `tail` lines on, also after it restarts. Dropping the
    /// receiver closes the stream. Needs a Tokio runtime.
    #[must_use]
    pub fn follow(&self, id: &str, tail: usize) -> mpsc::Receiver<Result<LogUpdate, EngineError>> {
        follow::follow(self.connection.clone(), id.to_owned(), tail)
    }

    /// CPU and memory of running containers, about once a second, or every 5 s for more than 30.
    /// Dropping the receiver closes the streams. Needs a Tokio runtime.
    #[must_use]
    pub fn stats(&self, ids: Vec<String>) -> mpsc::Receiver<Reading> {
        stats::stats(self.connection.clone(), ids)
    }

    /// The end of a container's log.
    pub async fn logs(&self, id: &str, request: LogRequest) -> Result<Logs, EngineError> {
        self.connection
            .logs(id, request, OffsetDateTime::now_utc())
            .await
    }
}
