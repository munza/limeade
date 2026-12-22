use time::OffsetDateTime;

use crate::{
    Container, EngineError, Host, LogRequest, Logs,
    docker::Connection,
    watch::{self, Target},
};

/// A connection to one profile, for a few reads.
#[derive(Debug)]
pub struct Client {
    connection: Connection,
}

/// What the container list leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerDetails {
    /// Only the names: values often hold passwords.
    pub environment_names: Vec<String>,
    pub command: Vec<String>,
    pub restart_policy: Option<String>,
    /// Since the container was created. It never resets.
    pub restart_count: i64,
}

impl Client {
    pub(crate) async fn open(host: &Host, profile: &str) -> Result<Self, EngineError> {
        match watch::target(host, profile).await? {
            Target::Socket(socket) => Ok(Self {
                connection: Connection::open(&socket).await?,
            }),
            Target::None(state) => Err(state
                .error(profile)
                .unwrap_or_else(EngineError::colima_missing)),
        }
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

    /// The end of a container's log.
    pub async fn logs(&self, id: &str, request: LogRequest) -> Result<Logs, EngineError> {
        self.connection
            .logs(id, request, OffsetDateTime::now_utc())
            .await
    }
}
