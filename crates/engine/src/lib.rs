//! Docker and Colima access, with no UI code.
//!
//! This is an async library that starts no runtime of its own. A single command reads once with
//! [`Engine::snapshot`]; a program that stays open follows changes with [`Engine::watch`].

mod actions;
mod client;
mod colima;
mod config;
mod docker;
mod error;
mod follow;
mod group;
mod host;
mod lock;
mod logs;
mod looping;
mod model;
mod output;
mod profile;
mod query;
mod sizes;
mod stats;
mod token;
mod wait;
mod watch;

use std::{sync::Arc, time::Duration};

use tokio::sync::mpsc;

pub use actions::{Action, Confirmed, Outcome, Plan, Target};
pub use client::{Client, ContainerDetails, Secret, Variable};
pub use colima::Profile;
pub use config::Config;
pub use error::{EngineError, ErrorCode};
pub use follow::{Ended, LogUpdate};
pub use group::{Group, Project};
pub use host::{Host, HostEnv};
pub use logs::{LogLine, LogRequest, LogStream, Logs};
pub use model::{
    Compose, Container, ContainerState, Health, Loop, Mount, MountKind, Port, ProfileState,
    Snapshot,
};
pub use profile::{
    Data, NewProfile, Processor, ProfileChange, ProfileConfirmed, ProfileInfo, ProfileOverview,
    ProfilePlan, Progress, Step, Volumes,
};
pub use query::{ContainerStatus, find_container};
pub use sizes::Sizes;
pub use stats::{Reading, Stats};
pub use wait::Goal;
pub use watch::Watch;

use colima::Colima;
use group::Grouping;

#[derive(Debug, Clone)]
pub struct Engine {
    host: Arc<Host>,
    grouping: Arc<Grouping>,
}

impl Engine {
    /// Reads the config file and finds the tools, using this process's environment.
    pub fn discover() -> Result<Self, EngineError> {
        let env = HostEnv::from_process();
        let config = Config::load(&env)?;
        Self::new(&config, &env)
    }

    /// Missing tools are not an error here: they show up as [`ProfileState::ToolMissing`].
    /// Only a `[[group]]` with a wrong pattern fails.
    pub fn new(config: &Config, env: &HostEnv) -> Result<Self, EngineError> {
        let grouping = Grouping::new(&config.group).map_err(|error| {
            EngineError::new(
                ErrorCode::ConfigInvalid,
                "A project_pattern in the config is wrong",
            )
            .cause(error.to_string())
            .fix(format!("Correct {}", Config::path(env).display()))
        })?;
        Ok(Self {
            host: Arc::new(Host::find(config, env)),
            grouping: Arc::new(grouping),
        })
    }

    #[must_use]
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Sums the containers up by Compose project, nested as the config says.
    #[must_use]
    pub fn projects(&self, containers: &[Container]) -> Vec<Project> {
        self.grouping.projects(containers)
    }

    /// The Docker context that Colima makes for a profile, for commands the user can copy.
    #[must_use]
    pub fn docker_context(profile: &str) -> String {
        match profile {
            "default" => "colima".into(),
            other => format!("colima-{other}"),
        }
    }

    pub async fn profiles(&self) -> Result<Vec<Profile>, EngineError> {
        Colima::new(&self.host)?.list().await
    }

    /// All profiles with how many containers run in each. Connects to each that runs, so only for
    /// when someone looks.
    pub async fn profile_overview(&self) -> Result<Vec<ProfileOverview>, EngineError> {
        profile::overview(&self.host).await
    }

    pub async fn profile_info(&self, profile: &str) -> Result<ProfileInfo, EngineError> {
        profile::info(&self.host, profile).await
    }

    /// Starts a stopped profile, with these sizes and those that wait for the next start. The work
    /// goes on when the receiver is dropped, and Colima finishes when this program ends. Needs a
    /// Tokio runtime, as do the other changes.
    ///
    /// `force_stop` first ends what is left of a machine that crashed, for
    /// [`ErrorCode::DiskLocked`]. It never stops a profile that runs.
    pub async fn start_profile(
        &self,
        profile: &str,
        sizes: Sizes,
        force_stop: bool,
    ) -> Result<mpsc::Receiver<Progress>, EngineError> {
        profile::start(&self.host, profile, sizes, force_stop).await
    }

    /// Creates a profile and starts it. The Docker context stays as it is.
    pub async fn create_profile(
        &self,
        new: NewProfile,
    ) -> Result<mpsc::Receiver<Progress>, EngineError> {
        profile::create(&self.host, new).await
    }

    /// What a stop, restart or delete would do.
    pub async fn plan_profile_change(
        &self,
        profile: &str,
        change: &ProfileChange,
    ) -> Result<ProfilePlan, EngineError> {
        profile::plan(&self.host, profile, change).await
    }

    /// Does what a plan showed, if it is still true.
    pub async fn change_profile(
        &self,
        profile: &str,
        change: ProfileChange,
        token: &str,
    ) -> Result<ProfileConfirmed, EngineError> {
        profile::change(&self.host, profile, change, token).await
    }

    /// Sizes that the next start of a profile will use.
    pub fn waiting_sizes(&self, profile: &str) -> Result<Sizes, EngineError> {
        sizes::waiting(&self.host.files, profile)
    }

    /// Keeps sizes for the next start. Empty ones forget what was kept.
    pub async fn save_sizes(&self, profile: &str, sizes: Sizes) -> Result<(), EngineError> {
        profile::save_sizes(&self.host, profile, sizes).await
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
