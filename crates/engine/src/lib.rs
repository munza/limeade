//! Docker and Colima access, with no UI code.
//!
//! This is an async library that starts no runtime of its own. A single command reads once with
//! [`Engine::snapshot`]; a program that stays open follows changes with [`Engine::watch`].

mod client;
mod colima;
mod config;
mod docker;
mod error;
mod host;
mod logs;
mod looping;
mod model;
mod query;
mod wait;
mod watch;

use std::{sync::Arc, time::Duration};

pub use client::{Client, ContainerDetails};
pub use colima::Profile;
pub use config::Config;
pub use error::{EngineError, ErrorCode};
pub use host::{Host, HostEnv};
pub use logs::{LogLine, LogRequest, LogStream, Logs};
pub use model::{
    Compose, Container, ContainerState, Health, Loop, Mount, MountKind, Port, ProfileState,
    Snapshot,
};
pub use query::{ContainerStatus, Project, find_container, projects};
pub use wait::Goal;
pub use watch::Watch;

use colima::Colima;

#[derive(Debug, Clone)]
pub struct Engine {
    host: Arc<Host>,
}

impl Engine {
    /// Reads the config file and finds the tools, using this process's environment.
    pub fn discover() -> Result<Self, EngineError> {
        let env = HostEnv::from_process();
        let config = Config::load(&env)?;
        Ok(Self::new(&config, &env))
    }

    /// Missing tools are not an error here: they show up as [`ProfileState::ToolMissing`].
    #[must_use]
    pub fn new(config: &Config, env: &HostEnv) -> Self {
        Self {
            host: Arc::new(Host::find(config, env)),
        }
    }

    #[must_use]
    pub fn host(&self) -> &Host {
        &self.host
    }

    pub async fn profiles(&self) -> Result<Vec<Profile>, EngineError> {
        Colima::new(&self.host)?.list().await
    }

    /// Reads one profile once. A profile that is not running is a state, not an error.
    pub async fn snapshot(&self, profile: &str) -> Result<Snapshot, EngineError> {
        watch::read_once(&self.host, profile).await
    }

    /// Connects for a few reads. A profile that is not running is an error here.
    pub async fn connect(&self, profile: &str) -> Result<Client, EngineError> {
        Client::open(&self.host, profile).await
    }

    /// Waits until a container reaches `goal`, and fails as soon as it no longer can.
    pub async fn wait(
        &self,
        profile: &str,
        container: &str,
        goal: Goal,
        timeout: Duration,
    ) -> Result<Container, EngineError> {
        wait::wait(&self.watch(profile), container, goal, timeout).await
    }

    /// Follows one profile until the returned [`Watch`] is dropped. Call it inside a Tokio runtime.
    #[must_use]
    pub fn watch(&self, profile: &str) -> Watch {
        Watch::start(Arc::clone(&self.host), profile, watch::Timings::default())
    }
}
