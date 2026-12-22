//! Docker and Colima access, with no UI code.
//!
//! This is an async library that starts no runtime of its own. A single command reads once with
//! [`Engine::snapshot`]; a program that stays open follows changes with [`Engine::watch`].

mod actions;
mod client;
mod colima;
mod compose;
mod config;
mod disk;
mod docker;
mod error;
mod files;
mod follow;
mod group;
mod host;
mod known;
mod lock;
mod logs;
mod looping;
mod model;
mod output;
mod plugins;
mod profile;
mod query;
mod resources;
mod run;
mod sizes;
mod stats;
mod store;
mod terminal;
mod token;
mod tools;
mod wait;
mod watch;

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use tokio::sync::mpsc;

pub use actions::{Action, Confirmed, Outcome, Plan, Target};
pub use client::{Client, ContainerDetails, Secret, Variable};
pub use colima::Profile;
pub use compose::{ComposeEnd, ComposeProgress, ComposeRun, DownConfirmed};
pub use config::{Config, ConfigChange, ConfigValue, change_config};
pub use disk::{DiskPart, DiskRow, DiskUse};
pub use error::{EngineError, ErrorCode};
pub use follow::{Ended, LogUpdate};
pub use group::{Group, Project};
pub use host::{Host, HostEnv};
pub use known::KnownProject;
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
pub use resources::{Owner, Resource, ResourceKind, ResourceStatus, find_resource};
pub use run::Cancel;
pub use sizes::Sizes;
pub use stats::{Reading, Stats};
pub use tools::{InstallProgress, InstallStep, Tool, ToolState, Tools};
pub use wait::Goal;
pub use watch::Watch;

use colima::Colima;
use group::Grouping;
use resources::Rules;

#[derive(Debug, Clone)]
/// Its clones share one view of where the tools are.
pub struct Engine {
    found: Arc<RwLock<Found>>,
    grouping: Arc<Grouping>,
    rules: Rules,
}

#[derive(Debug)]
struct Found {
    config: Config,
    env: HostEnv,
    host: Arc<Host>,
}

impl Engine {
    /// Reads the config file and finds the tools, using this process's environment.
    pub fn discover() -> Result<Self, EngineError> {
        let env = HostEnv::from_process();
        let config = Config::load(&env)?;
        Self::new(&config, &env)
    }

    /// Missing tools are not an error here: they show up as [`ProfileState::ToolMissing`].
    /// Only a wrong pattern in the config fails.
    pub fn new(config: &Config, env: &HostEnv) -> Result<Self, EngineError> {
        let wrong = |key: &str, cause: String| {
            EngineError::new(
                ErrorCode::ConfigInvalid,
                format!("A pattern of {key} in the config is wrong"),
            )
            .cause(cause)
            .fix(format!("Correct {}", Config::path(env).display()))
        };
        let grouping = Grouping::new(&config.group)
            .map_err(|error| wrong("project_pattern", error.to_string()))?;
        let rules = Rules::new(&config.rebuildable)
            .map_err(|error| wrong("rebuildable", error.to_string()))?;
        Ok(Self {
            found: Arc::new(RwLock::new(Found {
                config: config.clone(),
                env: env.clone(),
                host: Arc::new(Host::find(config, env)),
            })),
            grouping: Arc::new(grouping),
            rules,
        })
    }

    #[must_use]
    pub fn host(&self) -> Arc<Host> {
        let found = self.found.read().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(&found.host)
    }

    /// Looks again where the tools are. A [`Watch`] goes on with what it had, so start a new one.
    pub fn find_again(&self) {
        let mut found = self.found.write().unwrap_or_else(PoisonError::into_inner);
        found.host = Arc::new(Host::find(&found.config, &found.env));
    }

    /// Runs each tool once to see whether it works.
    pub async fn tools(&self) -> Tools {
        self.find_again();
        let host = self.host();
        tools::check(&host, host.check_timeout).await
    }

    /// The names of the terminal programs on this Mac that a shell can open in.
    #[must_use]
    pub fn terminals(&self) -> Vec<String> {
        let found = self.found.read().unwrap_or_else(PoisonError::into_inner);
        let home = found.env.home.clone();
        drop(found);
        terminal::installed(&home)
    }

    /// Installs what is missing with Homebrew. The work goes on when the receiver is dropped.
    /// Needs a Tokio runtime.
    pub fn install_tools(&self) -> Result<mpsc::Receiver<InstallProgress>, EngineError> {
        tools::install(self.clone())
    }

    /// Saves that Colima and Docker are in this folder, for those that work there.
    pub async fn use_folder(&self, folder: &Path) -> Result<Tools, EngineError> {
        let programs = tools::in_folder(&self.host(), folder).await;
        if programs.is_empty() {
            return Err(EngineError::new(
                ErrorCode::ToolMissing,
                format!("No working colima or docker in {}", folder.display()),
            )
            .fix("Choose the folder that has the program itself, often named bin"));
        }
        {
            let mut found = self.found.write().unwrap_or_else(PoisonError::into_inner);
            let keys: Vec<_> = programs
                .iter()
                .map(|(tool, program)| (tool.formula(), program.as_path()))
                .collect();
            config::save_programs(&found.env, &keys)?;
            for (tool, program) in &programs {
                match tool {
                    Tool::Colima => found.config.colima = Some(program.clone()),
                    _ => found.config.docker = Some(program.clone()),
                }
            }
        }
        Ok(self.tools().await)
    }

    /// Sums the containers up by Compose project, nested as the config says.
    #[must_use]
    pub fn projects(&self, containers: &[Container]) -> Vec<Project> {
        self.grouping.projects(containers, [])
    }

    /// With projects that have no container, such as those that only left a volume behind. `None`
    /// stands for what has no project.
    #[must_use]
    pub fn projects_with<'a>(
        &self,
        containers: &[Container],
        names: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Vec<Project> {
        self.grouping.projects(containers, names)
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
        Colima::new(&self.host())?.list().await
    }

    /// All profiles with how many containers run in each. Connects to each that runs, so only for
    /// when someone looks.
    pub async fn profile_overview(&self) -> Result<Vec<ProfileOverview>, EngineError> {
        profile::overview(&self.host()).await
    }

    pub async fn profile_info(&self, profile: &str) -> Result<ProfileInfo, EngineError> {
        profile::info(&self.host(), profile).await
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
        profile::start(&self.host(), profile, sizes, force_stop).await
    }

    /// Creates a profile and starts it. The Docker context stays as it is.
    pub async fn create_profile(
        &self,
        new: NewProfile,
    ) -> Result<mpsc::Receiver<Progress>, EngineError> {
        profile::create(&self.host(), new).await
    }

    /// What a stop, restart or delete would do.
    pub async fn plan_profile_change(
        &self,
        profile: &str,
        change: &ProfileChange,
    ) -> Result<ProfilePlan, EngineError> {
        profile::plan(&self.host(), profile, change).await
    }

    /// Does what a plan showed, if it is still true.
    pub async fn change_profile(
        &self,
        profile: &str,
        change: ProfileChange,
        token: &str,
    ) -> Result<ProfileConfirmed, EngineError> {
        profile::change(&self.host(), profile, change, token).await
    }

    /// Sizes that the next start of a profile will use.
    pub fn waiting_sizes(&self, profile: &str) -> Result<Sizes, EngineError> {
        sizes::waiting(&self.host().files, profile)
    }

    /// Keeps sizes for the next start. Empty ones forget what was kept.
    pub async fn save_sizes(&self, profile: &str, sizes: Sizes) -> Result<(), EngineError> {
        profile::save_sizes(&self.host(), profile, sizes).await
    }

    /// Reads one profile once. A profile that is not running is a state, not an error.
    pub async fn snapshot(&self, profile: &str) -> Result<Snapshot, EngineError> {
        watch::read_once(&self.host(), profile).await
    }

    /// Connects for a few reads. A profile that is not running is an error here.
    pub async fn connect(&self, profile: &str) -> Result<Client, EngineError> {
        Client::open(&self.host(), profile).await
    }

    /// The Compose projects of this profile that can be brought up, also those without containers.
    /// Remembers the ones that these containers belong to, and forgets those of which nothing is
    /// left: no container, no file and no volume. `containers` are all of the profile.
    pub async fn known_projects(
        &self,
        client: &Client,
        containers: &[Container],
    ) -> Result<Vec<KnownProject>, EngineError> {
        known::projects(&self.host().files, client, containers).await
    }

    /// Takes a project without containers off the list. Its files and volumes stay.
    pub async fn forget_project(&self, client: &Client, project: &str) -> Result<(), EngineError> {
        known::forget(&self.host().files, client, project).await
    }

    /// Creates and starts what a project's files ask for. The work goes on when the receiver is
    /// dropped, and Compose finishes when this program ends. Needs a Tokio runtime.
    pub async fn compose_up(
        &self,
        client: &Client,
        project: &str,
    ) -> Result<ComposeRun, EngineError> {
        compose::up(&self.host(), client, project).await
    }

    /// The containers that a [`Engine::compose_down`] removes.
    pub async fn plan_compose_down(
        &self,
        client: &Client,
        project: &str,
    ) -> Result<Plan, EngineError> {
        compose::plan_down(client, project).await
    }

    /// Removes the containers and networks of a project, if the plan is still true. Volumes and
    /// images always stay.
    pub async fn compose_down(
        &self,
        client: &Client,
        project: &str,
        token: &str,
    ) -> Result<DownConfirmed, EngineError> {
        compose::down(&self.host(), client, project, token).await
    }

    /// Opens a shell of a running container in a terminal program, or in the default one.
    pub async fn open_shell(
        &self,
        profile: &str,
        container: &Target,
        terminal: Option<&str>,
    ) -> Result<(), EngineError> {
        terminal::open(&self.host(), profile, container, terminal).await
    }

    /// All volumes, images or networks, sorted by name.
    pub async fn resources(
        &self,
        client: &Client,
        kind: ResourceKind,
    ) -> Result<Vec<Resource>, EngineError> {
        self.rules.list(client, kind).await
    }

    /// The size of each volume, by its full name. Docker reads every file for it, so this can
    /// take many seconds. It is kept for 5 minutes, also for [`Engine::resources`].
    pub async fn volume_sizes(
        &self,
        client: &Client,
    ) -> Result<BTreeMap<String, u64>, EngineError> {
        self.rules.volume_sizes(client).await
    }

    /// What fills the profile's disk. Reads everything again, which can take many seconds.
    pub async fn disk_use(&self, client: &Client) -> Result<DiskUse, EngineError> {
        disk::read(&self.host(), &self.rules, client).await
    }

    /// What removing these would do. Fails for what is in use, and for data next to other items.
    pub async fn plan_resource_removal(
        &self,
        client: &Client,
        kind: ResourceKind,
        ids: &[String],
    ) -> Result<Plan, EngineError> {
        self.rules.plan(client, kind, ids).await
    }

    /// Removes what a plan showed, if it is still true. Reads each once more right before it goes,
    /// and never uses force. `typed_name` is what a person typed for [`Plan::type_name`].
    pub async fn remove_resources(
        &self,
        client: &Client,
        kind: ResourceKind,
        ids: &[String],
        token: &str,
        typed_name: Option<&str>,
    ) -> Result<Confirmed, EngineError> {
        self.rules
            .remove(client, kind, ids, token, typed_name)
            .await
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
        Watch::start(self.host(), profile, watch::Timings::default())
    }
}
