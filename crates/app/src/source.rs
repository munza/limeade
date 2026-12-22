//! Where the window gets its data and sends its commands. The engine runs on Tokio threads; GPUI
//! only reads channels.

use std::{cell::RefCell, collections::BTreeMap, fmt, future::Future, io, path::PathBuf, pin::Pin};

use engine::{
    Action, Client, ComposeRun, Confirmed, Container, ContainerDetails, DiskUse, DownConfirmed,
    Engine, EngineError, InstallProgress, KnownProject, LogUpdate, NewProfile, Outcome, Plan,
    ProfileChange, ProfileConfirmed, ProfileInfo, ProfileOverview, ProfilePlan, Progress, Reading,
    Resource, ResourceKind, Sizes, Snapshot, Target, Tools, Watch,
};
use futures_util::StreamExt;
use tokio::{
    runtime::Runtime,
    sync::{mpsc, watch},
};

const FIRST_LINES: usize = 1_000;

pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, EngineError>>>>;

/// What the window asks of the engine. Tests answer in its place.
pub trait Backend {
    fn retry_now(&self);
    fn details(&self, id: &str) -> Answer<ContainerDetails>;
    /// One outcome per target, as each finishes. The channel closes after the last.
    fn act(&self, action: Action, targets: Vec<Target>) -> mpsc::Receiver<Outcome>;
    /// A container's log, from its last 1,000 lines on. Dropping the receiver closes it.
    fn follow(&self, id: &str) -> mpsc::Receiver<Result<LogUpdate, EngineError>>;
    /// CPU and memory of running containers. Dropping the receiver closes the streams.
    fn stats(&self, ids: Vec<String>) -> mpsc::Receiver<Reading>;
    fn plan_removal(&self, ids: Vec<String>) -> Answer<Plan>;
    fn remove(&self, ids: Vec<String>, token: String) -> Answer<Confirmed>;
    fn resources(&self, kind: ResourceKind) -> Answer<Vec<Resource>>;
    /// Can take many seconds, as the next one.
    fn disk_use(&self) -> Answer<DiskUse>;
    /// By the name of the volume.
    fn volume_sizes(&self) -> Answer<BTreeMap<String, u64>>;
    fn plan_resources(&self, kind: ResourceKind, ids: Vec<String>) -> Answer<Plan>;
    /// `typed` is what the user wrote, when the plan asks for a name.
    fn remove_resources(
        &self,
        kind: ResourceKind,
        ids: Vec<String>,
        token: String,
        typed: Option<String>,
    ) -> Answer<Confirmed>;
    /// Follows another profile from now on, and lets go of the last one.
    fn switch(&self, profile: &str) -> watch::Receiver<Snapshot>;
    fn profiles(&self) -> Answer<Vec<ProfileOverview>>;
    fn profile(&self, name: &str) -> Answer<ProfileInfo>;
    fn start_profile(
        &self,
        name: &str,
        sizes: Sizes,
        force_stop: bool,
    ) -> Answer<mpsc::Receiver<Progress>>;
    fn create_profile(&self, new: NewProfile) -> Answer<mpsc::Receiver<Progress>>;
    fn plan_profile(&self, name: &str, change: ProfileChange) -> Answer<ProfilePlan>;
    fn change_profile(
        &self,
        name: &str,
        change: ProfileChange,
        token: String,
    ) -> Answer<ProfileConfirmed>;
    fn save_sizes(&self, name: &str, sizes: Sizes) -> Answer<()>;
    fn tools(&self) -> Answer<Tools>;
    fn terminals(&self) -> Answer<Vec<String>>;
    /// The projects that can be brought up. Remembers those of `containers`, which are all.
    fn known_projects(&self, containers: Vec<Container>) -> Answer<Vec<KnownProject>>;
    fn forget_project(&self, project: &str) -> Answer<()>;
    fn compose_up(&self, project: &str) -> Answer<ComposeRun>;
    fn plan_down(&self, project: &str) -> Answer<Plan>;
    fn compose_down(&self, project: &str, token: String) -> Answer<DownConfirmed>;
    /// `terminal` is the name of the program, or `None` for the default one.
    fn open_shell(&self, profile: &str, container: Target, terminal: Option<String>) -> Answer<()>;
    fn install_tools(&self) -> Answer<mpsc::Receiver<InstallProgress>>;
    fn use_folder(&self, folder: PathBuf) -> Answer<Tools>;
}

pub struct Source {
    pub engine: Engine,
    pub snapshots: watch::Receiver<Snapshot>,
    pub backend: Box<dyn Backend>,
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("engine", &self.engine)
            .finish_non_exhaustive()
    }
}

impl Source {
    pub fn live(engine: Engine, profile: &str) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("engine")
            .enable_all()
            .build()?;
        let watch = {
            let _inside = runtime.enter();
            engine.watch(profile)
        };
        Ok(Self {
            snapshots: watch.snapshots(),
            backend: Box::new(Live {
                watch: RefCell::new(watch),
                engine: engine.clone(),
                runtime,
            }),
            engine,
        })
    }
}

/// The watch comes first, so that it ends before its runtime.
struct Live {
    watch: RefCell<Watch>,
    engine: Engine,
    runtime: Runtime,
}

impl Live {
    fn ask<T, F>(&self, ask: impl FnOnce(Client) -> F + Send + 'static) -> Answer<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, EngineError>> + Send,
    {
        let client = self.watch.borrow().client();
        self.answer(async move { ask(client?).await })
    }

    fn answer<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, EngineError>> + Send + 'static,
    ) -> Answer<T> {
        let task = self.runtime.spawn(work);
        Box::pin(async move { task.await.unwrap_or_else(|_| Err(EngineError::stopped())) })
    }
}

impl Backend for Live {
    fn retry_now(&self) {
        self.watch.borrow().retry_now();
    }

    fn details(&self, id: &str) -> Answer<ContainerDetails> {
        let id = id.to_owned();
        self.ask(async move |client: Client| client.details(&id).await)
    }

    fn act(&self, action: Action, targets: Vec<Target>) -> mpsc::Receiver<Outcome> {
        let (send, receive) = mpsc::channel(16);
        let client = self.watch.borrow().client();
        self.runtime.spawn(async move {
            let client = match client {
                Ok(client) => client,
                Err(error) => {
                    for target in targets {
                        let result = Err(error.clone());
                        // The window is gone when nobody listens.
                        if send.send(Outcome { target, result }).await.is_err() {
                            return;
                        }
                    }
                    return;
                }
            };
            let mut outcomes = std::pin::pin!(client.act(action, targets));
            let mut listening = true;
            // Goes on without a window, so that a group is not left half done.
            while let Some(outcome) = outcomes.next().await {
                listening = listening && send.send(outcome).await.is_ok();
            }
        });
        receive
    }

    fn follow(&self, id: &str) -> mpsc::Receiver<Result<LogUpdate, EngineError>> {
        let _inside = self.runtime.enter();
        match self.watch.borrow().client() {
            Ok(client) => client.follow(id, FIRST_LINES),
            Err(error) => {
                let (send, receive) = mpsc::channel(1);
                if send.try_send(Err(error)).is_err() {
                    tracing::debug!("a new channel took nothing");
                }
                receive
            }
        }
    }

    fn stats(&self, ids: Vec<String>) -> mpsc::Receiver<Reading> {
        let _inside = self.runtime.enter();
        match self.watch.borrow().client() {
            Ok(client) => client.stats(ids),
            // Closed at once. The next connection asks again.
            Err(_not_connected) => mpsc::channel(1).1,
        }
    }

    fn plan_removal(&self, ids: Vec<String>) -> Answer<Plan> {
        self.ask(async move |client: Client| client.plan_removal(&ids).await)
    }

    fn remove(&self, ids: Vec<String>, token: String) -> Answer<Confirmed> {
        self.ask(async move |client: Client| client.remove(&ids, &token).await)
    }

    fn resources(&self, kind: ResourceKind) -> Answer<Vec<Resource>> {
        let engine = self.engine.clone();
        self.ask(async move |client: Client| engine.resources(&client, kind).await)
    }

    fn disk_use(&self) -> Answer<DiskUse> {
        let engine = self.engine.clone();
        self.ask(async move |client: Client| engine.disk_use(&client).await)
    }

    fn volume_sizes(&self) -> Answer<BTreeMap<String, u64>> {
        let engine = self.engine.clone();
        self.ask(async move |client: Client| engine.volume_sizes(&client).await)
    }

    fn plan_resources(&self, kind: ResourceKind, ids: Vec<String>) -> Answer<Plan> {
        let engine = self.engine.clone();
        self.ask(async move |client: Client| {
            engine.plan_resource_removal(&client, kind, &ids).await
        })
    }

    fn remove_resources(
        &self,
        kind: ResourceKind,
        ids: Vec<String>,
        token: String,
        typed: Option<String>,
    ) -> Answer<Confirmed> {
        let engine = self.engine.clone();
        self.ask(async move |client: Client| {
            engine
                .remove_resources(&client, kind, &ids, &token, typed.as_deref())
                .await
        })
    }

    fn switch(&self, profile: &str) -> watch::Receiver<Snapshot> {
        let _inside = self.runtime.enter();
        let watch = self.engine.watch(profile);
        let snapshots = watch.snapshots();
        drop(self.watch.replace(watch));
        snapshots
    }

    fn profiles(&self) -> Answer<Vec<ProfileOverview>> {
        let engine = self.engine.clone();
        self.answer(async move { engine.profile_overview().await })
    }

    fn profile(&self, name: &str) -> Answer<ProfileInfo> {
        let (engine, name) = (self.engine.clone(), name.to_owned());
        self.answer(async move { engine.profile_info(&name).await })
    }

    fn start_profile(
        &self,
        name: &str,
        sizes: Sizes,
        force_stop: bool,
    ) -> Answer<mpsc::Receiver<Progress>> {
        let (engine, name) = (self.engine.clone(), name.to_owned());
        self.answer(async move { engine.start_profile(&name, sizes, force_stop).await })
    }

    fn create_profile(&self, new: NewProfile) -> Answer<mpsc::Receiver<Progress>> {
        let engine = self.engine.clone();
        self.answer(async move { engine.create_profile(new).await })
    }

    fn plan_profile(&self, name: &str, change: ProfileChange) -> Answer<ProfilePlan> {
        let (engine, name) = (self.engine.clone(), name.to_owned());
        self.answer(async move { engine.plan_profile_change(&name, &change).await })
    }

    fn change_profile(
        &self,
        name: &str,
        change: ProfileChange,
        token: String,
    ) -> Answer<ProfileConfirmed> {
        let (engine, name) = (self.engine.clone(), name.to_owned());
        self.answer(async move { engine.change_profile(&name, change, &token).await })
    }

    fn save_sizes(&self, name: &str, sizes: Sizes) -> Answer<()> {
        let (engine, name) = (self.engine.clone(), name.to_owned());
        self.answer(async move { engine.save_sizes(&name, sizes).await })
    }

    fn tools(&self) -> Answer<Tools> {
        let engine = self.engine.clone();
        self.answer(async move { Ok(engine.tools().await) })
    }

    fn terminals(&self) -> Answer<Vec<String>> {
        let engine = self.engine.clone();
        self.answer(async move { Ok(engine.terminals()) })
    }

    fn known_projects(&self, containers: Vec<Container>) -> Answer<Vec<KnownProject>> {
        let engine = self.engine.clone();
        self.ask(async move |client: Client| engine.known_projects(&client, &containers).await)
    }

    fn forget_project(&self, project: &str) -> Answer<()> {
        let (engine, project) = (self.engine.clone(), project.to_owned());
        self.ask(async move |client: Client| engine.forget_project(&client, &project).await)
    }

    fn compose_up(&self, project: &str) -> Answer<ComposeRun> {
        let (engine, project) = (self.engine.clone(), project.to_owned());
        self.ask(async move |client: Client| engine.compose_up(&client, &project).await)
    }

    fn plan_down(&self, project: &str) -> Answer<Plan> {
        let (engine, project) = (self.engine.clone(), project.to_owned());
        self.ask(async move |client: Client| engine.plan_compose_down(&client, &project).await)
    }

    fn compose_down(&self, project: &str, token: String) -> Answer<DownConfirmed> {
        let (engine, project) = (self.engine.clone(), project.to_owned());
        self.ask(async move |client: Client| engine.compose_down(&client, &project, &token).await)
    }

    fn open_shell(&self, profile: &str, container: Target, terminal: Option<String>) -> Answer<()> {
        let (engine, profile) = (self.engine.clone(), profile.to_owned());
        self.answer(async move {
            engine
                .open_shell(&profile, &container, terminal.as_deref())
                .await
        })
    }

    fn install_tools(&self) -> Answer<mpsc::Receiver<InstallProgress>> {
        let engine = self.engine.clone();
        self.answer(async move { engine.install_tools() })
    }

    fn use_folder(&self, folder: PathBuf) -> Answer<Tools> {
        let engine = self.engine.clone();
        self.answer(async move { engine.use_folder(&folder).await })
    }
}
