use std::{path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{EngineError, ErrorCode};

/// Everything known about one profile at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub profile: String,
    pub state: ProfileState,
    /// When the containers were last read. `None` if they never were.
    pub taken_at: Option<OffsetDateTime>,
    /// Sorted by name. In [`ProfileState::Lost`] this is the last list that was read.
    pub containers: Arc<[Container]>,
    /// Goes up when a volume, an image or a network came or went.
    pub resource_changes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProfileState {
    /// Nothing is known yet.
    Connecting,
    ToolMissing,
    /// Colima has no profile with this name.
    NoProfile,
    Stopped,
    /// The profile runs something other than Docker.
    Unsupported {
        runtime: String,
    },
    Connected,
    /// Was connected, and Docker stopped answering.
    Lost {
        since: OffsetDateTime,
    },
    /// Never connected.
    Failed(EngineError),
}

impl ProfileState {
    /// Why nothing can be read in this state, or `None` if it can, or soon may.
    pub(crate) fn error(&self, profile: &str) -> Option<EngineError> {
        Some(match self {
            Self::Connected | Self::Connecting | Self::Lost { .. } => return None,
            Self::Failed(error) => error.clone(),
            Self::ToolMissing => EngineError::colima_missing(),
            Self::NoProfile => crate::watch::missing(profile),
            Self::Stopped => EngineError::new(
                ErrorCode::NotRunning,
                format!("The profile {profile} is stopped"),
            )
            .fix(format!("Run `colima start {profile}`")),
            Self::Unsupported { runtime } => EngineError::new(
                ErrorCode::UnsupportedRuntime,
                format!("The profile {profile} runs {runtime}, not Docker"),
            )
            .fix("Choose a profile that uses the docker runtime"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub service: Option<String>,
    pub project: Option<String>,
    pub image: String,
    pub image_id: String,
    pub state: ContainerState,
    /// `None` without a health check, and when it is not running: Docker keeps the old value.
    pub health: Option<Health>,
    pub looping: Loop,
    /// Of the last exit. `None` while it runs.
    pub exit_code: Option<i64>,
    pub started_at: Option<OffsetDateTime>,
    pub finished_at: Option<OffsetDateTime>,
    pub ports: Vec<Port>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<String>,
    pub compose: Option<Compose>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerState {
    Created,
    Running,
    Paused,
    Restarting,
    Stopping,
    Exited,
    Removing,
    Dead,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Starting,
    Healthy,
    Unhealthy,
}

/// Whether a container keeps exiting and starting again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loop {
    Yes,
    /// It looks like one, but it was not watched long enough to be sure.
    Possible,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Port {
    pub private: u16,
    /// `None` when the port is not reachable from the Mac.
    pub public: Option<u16>,
    pub protocol: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub kind: MountKind,
    /// The volume's name.
    pub name: Option<String>,
    pub source: String,
    pub destination: String,
    pub writable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountKind {
    Volume,
    Bind,
    Other,
}

/// Where a Compose project came from, read from the container's labels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compose {
    pub config_files: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environment_files: Vec<PathBuf>,
}
