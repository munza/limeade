use std::{path::PathBuf, pin::pin, sync::Arc, time::Duration};

use futures_util::StreamExt;
use time::OffsetDateTime;
use tokio::{
    sync::{Notify, watch},
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};

use crate::{
    Client, Container, EngineError, ErrorCode, Host, ProfileState, Snapshot,
    colima::Colima,
    docker::{self, Change, Connection, DetailsCache, Listed},
    looping::{LoopFacts, LoopTracker},
};

/// Waiting times, in one place so that tests can shorten them.
#[derive(Debug, Clone)]
pub(crate) struct Timings {
    /// A new list is read after this long without events...
    pub(crate) quiet: Duration,
    /// ...or this long after the first one, if they keep coming.
    pub(crate) max_wait: Duration,
    /// Never read lists faster than this.
    pub(crate) min_gap: Duration,
    /// See [`Session::run`].
    pub(crate) resync: Duration,
    pub(crate) ping_every: Duration,
    pub(crate) ping_timeout: Duration,
    /// Waits between attempts to reconnect. The last one repeats.
    pub(crate) retry: Vec<Duration>,
    /// How often to look whether a stopped profile was started.
    pub(crate) stopped_poll: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(200),
            max_wait: Duration::from_secs(1),
            min_gap: Duration::from_millis(500),
            resync: Duration::from_secs(1),
            ping_every: Duration::from_secs(5),
            ping_timeout: Duration::from_secs(3),
            retry: [1, 2, 4, 8, 15].map(Duration::from_secs).to_vec(),
            stopped_poll: Duration::from_secs(5),
        }
    }
}

/// A profile being followed. Dropping it closes the connection.
#[derive(Debug)]
pub struct Watch {
    snapshots: watch::Receiver<Snapshot>,
    connection: watch::Receiver<Option<Connection>>,
    retry: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Watch {
    pub(crate) fn start(host: Arc<Host>, profile: &str, timings: Timings) -> Self {
        let (sender, snapshots) = watch::channel(empty(profile, ProfileState::Connecting));
        let (connected, connection) = watch::channel(None);
        let retry = Arc::new(Notify::new());
        let watcher = Watcher {
            host,
            profile: profile.to_owned(),
            timings,
            sender,
            connected,
            retry: Arc::clone(&retry),
            loops: LoopTracker::new(Instant::now()),
        };
        Self {
            snapshots,
            connection,
            retry,
            task: tokio::spawn(watcher.run()),
        }
    }

    /// The latest snapshot, and a way to wait for the next. Can be used from any executor.
    #[must_use]
    pub fn snapshots(&self) -> watch::Receiver<Snapshot> {
        self.snapshots.clone()
    }

    /// Reads and acts through the connection that is already open, and fails while there is none.
    pub fn client(&self) -> Result<Client, EngineError> {
        let connection = self.connection.borrow().clone();
        let profile = self.snapshots.borrow().profile.clone();
        connection
            .map(|open| Client::new(open, &profile))
            .ok_or_else(|| {
                EngineError::new(ErrorCode::DockerUnreachable, "Docker is not connected")
                    .fix("Try again when the profile is running")
            })
    }

    /// Try to connect now instead of at the next planned attempt.
    pub fn retry_now(&self) {
        self.retry.notify_one();
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Where to connect, or why not.
pub(crate) enum Target {
    Socket(PathBuf),
    None(ProfileState),
}

pub(crate) async fn target(host: &Host, profile: &str) -> Result<Target, EngineError> {
    let colima = match Colima::new(host) {
        Ok(colima) => colima,
        Err(error) if error.code == ErrorCode::ToolMissing => {
            return Ok(Target::None(ProfileState::ToolMissing));
        }
        Err(error) => return Err(error),
    };
    // Each takes about half a second, so ask both at once. The socket's error only matters if the
    // profile turns out to be running.
    let (profiles, socket) = tokio::join!(colima.list(), colima.socket(profile));
    let profiles = profiles?;
    let Some(found) = profiles.into_iter().find(|found| found.name == profile) else {
        return Ok(Target::None(ProfileState::NoProfile));
    };
    if !found.is_supported() {
        return Ok(Target::None(ProfileState::Unsupported {
            runtime: found.runtime,
        }));
    }
    if !found.is_running() {
        return Ok(Target::None(ProfileState::Stopped));
    }
    socket.map(Target::Socket)
}

pub(crate) fn missing(profile: &str) -> EngineError {
    EngineError::new(
        ErrorCode::NoSuchProfile,
        format!("Colima has no profile named {profile}"),
    )
    .fix("List the profiles, or start Colima to create the default one")
}

fn empty(profile: &str, state: ProfileState) -> Snapshot {
    Snapshot {
        profile: profile.to_owned(),
        state,
        taken_at: None,
        containers: Arc::new([]),
        resource_changes: 0,
    }
}

pub(crate) async fn read_once(host: &Host, profile: &str) -> Result<Snapshot, EngineError> {
    let socket = match target(host, profile).await? {
        Target::Socket(socket) => socket,
        Target::None(state) => return Ok(empty(profile, state)),
    };
    let connection = Connection::open(&socket).await?;
    let (now, containers) = list_once(&connection).await?;
    Ok(Snapshot {
        profile: profile.to_owned(),
        state: ProfileState::Connected,
        taken_at: Some(now),
        containers: containers.into(),
        resource_changes: 0,
    })
}

/// The containers, with the best guess about loops that a single read allows.
pub(crate) async fn list_once(
    connection: &Connection,
) -> Result<(OffsetDateTime, Vec<Container>), EngineError> {
    let listed = connection.containers(&mut DetailsCache::default()).await?;
    let now = OffsetDateTime::now_utc();
    let containers = listed
        .into_iter()
        .map(|item| {
            let looping = facts(&item, now).check_once();
            Container {
                looping,
                ..item.container
            }
        })
        .collect();
    Ok((now, containers))
}

fn facts(item: &Listed, now: OffsetDateTime) -> LoopFacts {
    LoopFacts {
        state: item.container.state,
        restarts: item.restarts,
        started_at: item.container.started_at,
        now,
    }
}

struct Watcher {
    host: Arc<Host>,
    profile: String,
    timings: Timings,
    sender: watch::Sender<Snapshot>,
    connected: watch::Sender<Option<Connection>>,
    retry: Arc<Notify>,
    loops: LoopTracker,
}

impl Watcher {
    async fn run(mut self) {
        let mut attempt = 0;
        loop {
            let wait = match target(&self.host, &self.profile).await {
                Ok(Target::Socket(socket)) => {
                    let (connected, error) = self.follow(&socket).await;
                    if connected {
                        attempt = 0;
                    }
                    self.lost(error);
                    self.next_retry(&mut attempt)
                }
                Ok(Target::None(state)) => {
                    attempt = 0;
                    self.sender.send_if_modified(|snapshot| {
                        let new = empty(&snapshot.profile, state);
                        let changed = *snapshot != new;
                        *snapshot = new;
                        changed
                    });
                    self.timings.stopped_poll
                }
                Err(error) => {
                    self.lost(error);
                    self.next_retry(&mut attempt)
                }
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.retry.notified() => {}
            }
        }
    }

    fn next_retry(&self, attempt: &mut usize) -> Duration {
        let last = self.timings.retry.len().saturating_sub(1);
        let wait = self
            .timings
            .retry
            .get((*attempt).min(last))
            .copied()
            .unwrap_or_default();
        *attempt += 1;
        wait
    }

    /// Keeps the last list. Without one, there is nothing to have lost: the attempt failed.
    fn lost(&self, error: EngineError) {
        tracing::warn!(profile = %self.profile, %error, "not connected");
        self.sender.send_if_modified(|snapshot| {
            let new = match (&snapshot.state, snapshot.taken_at) {
                (ProfileState::Lost { .. }, _) => return false,
                (_, Some(_)) => ProfileState::Lost {
                    since: OffsetDateTime::now_utc(),
                },
                (_, None) => ProfileState::Failed(error),
            };
            let changed = snapshot.state != new;
            snapshot.state = new;
            changed
        });
    }

    /// Follows one connection until it breaks. Returns whether a list was read, and what broke it.
    async fn follow(&mut self, socket: &std::path::Path) -> (bool, EngineError) {
        let connection = match Connection::open(socket).await {
            Ok(connection) => connection,
            Err(error) => return (false, error),
        };
        self.connected.send_replace(Some(connection.clone()));
        self.loops.reconnected(Instant::now());
        let mut session = Session {
            watcher: self,
            connection,
            cache: DetailsCache::default(),
            listed: None,
        };
        let error = session.run().await;
        let listed = session.listed.is_some();
        self.connected.send_replace(None);
        (listed, error)
    }
}

struct Session<'a> {
    watcher: &'a mut Watcher,
    connection: Connection,
    cache: DetailsCache,
    listed: Option<Vec<Listed>>,
}

impl Session<'_> {
    /// Events only say when to read a new list; they never change one. So a missed event delays a
    /// change, but cannot leave the list wrong.
    async fn run(&mut self) -> EngineError {
        let timings = self.watcher.timings.clone();
        if let Err(error) = self.refresh().await {
            return error;
        }
        let mut last_list = Instant::now();
        let mut events = pin!(self.connection.events());
        // The event request is sent by the first poll below, so a change between the first list and
        // Docker accepting that request would go unseen. One more full read covers it.
        let mut resync = Some(last_list + timings.resync);
        // The first and the latest event since the last list.
        let mut pending: Option<(Instant, Instant)> = None;
        let mut ping = tokio::time::interval(timings.ping_every);
        ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
        ping.reset();

        loop {
            let after_events = pending.map(|(first, latest)| {
                (latest + timings.quiet)
                    .min(first + timings.max_wait)
                    .max(last_list + timings.min_gap)
            });
            let due = [after_events, resync].into_iter().flatten().min();
            tokio::select! {
                event = events.next() => {
                    let now = Instant::now();
                    let relevant = match &event {
                        Some(Ok(event)) => match docker::change(event) {
                            Some(Change::Container { id, action }) => {
                                self.watcher.loops.record(id, action, now);
                                self.cache.forget(id);
                                true
                            }
                            Some(Change::Other) => {
                                self.resources_changed();
                                true
                            }
                            Some(Change::Resources) => {
                                self.resources_changed();
                                false
                            }
                            None => false,
                        },
                        // An event we cannot read may still be a change.
                        Some(Err(bollard::errors::Error::JsonDataError { .. })) => {
                            self.cache.clear();
                            true
                        }
                        Some(Err(error)) => return ended(&error.to_string()),
                        None => return ended("Docker closed the connection"),
                    };
                    if relevant {
                        pending = Some((pending.map_or(now, |(first, _)| first), now));
                    }
                }
                () = tokio::time::sleep_until(due.unwrap_or(last_list)), if due.is_some() => {
                    if resync.is_some_and(|at| at <= Instant::now()) {
                        resync = None;
                        self.cache.clear();
                    }
                    pending = None;
                    if let Err(error) = self.refresh().await {
                        return error;
                    }
                    last_list = Instant::now();
                }
                _ = ping.tick() => {
                    if let Err(error) = self.connection.ping(timings.ping_timeout).await {
                        return error;
                    }
                    // A loop status also changes with time alone.
                    self.publish(OffsetDateTime::now_utc());
                }
            }
        }
    }

    fn resources_changed(&self) {
        let sender = &self.watcher.sender;
        sender.send_modify(|snapshot| snapshot.resource_changes += 1);
    }

    async fn refresh(&mut self) -> Result<(), EngineError> {
        self.listed = Some(self.connection.containers(&mut self.cache).await?);
        self.publish(OffsetDateTime::now_utc());
        Ok(())
    }

    fn publish(&self, now: OffsetDateTime) {
        let instant = Instant::now();
        let containers: Arc<[Container]> = self
            .listed
            .iter()
            .flatten()
            .map(|item| {
                let container = item.container.clone();
                let looping = self
                    .watcher
                    .loops
                    .check(&container.id, &facts(item, now), instant);
                Container {
                    looping,
                    ..container
                }
            })
            .collect();
        self.watcher.sender.send_if_modified(|snapshot| {
            // The time alone is no reason to draw again.
            snapshot.taken_at = Some(now);
            if snapshot.state == ProfileState::Connected && snapshot.containers == containers {
                return false;
            }
            snapshot.state = ProfileState::Connected;
            snapshot.containers = containers;
            true
        });
    }
}

fn ended(cause: &str) -> EngineError {
    EngineError::new(
        ErrorCode::DockerUnreachable,
        "The connection to Docker ended",
    )
    .cause(cause)
}

#[cfg(test)]
mod tests {
    use testkit::{FakeColima, FakeDocker, container};

    use super::*;
    use crate::{Config, ContainerState, HostEnv, Loop};

    fn timings() -> Timings {
        Timings {
            ping_every: Duration::from_millis(100),
            ping_timeout: Duration::from_millis(200),
            retry: vec![Duration::from_millis(50)],
            stopped_poll: Duration::from_millis(50),
            ..Timings::default()
        }
    }

    fn host(colima: &FakeColima) -> Arc<Host> {
        let config = Config {
            colima: Some(colima.program()),
            ..Config::default()
        };
        let env = HostEnv::bare(colima.home());
        Arc::new(Host::find(&config, &env))
    }

    async fn until(watch: &Watch, what: &str, check: impl FnMut(&Snapshot) -> bool) -> Snapshot {
        let mut snapshots = watch.snapshots();
        tokio::time::timeout(Duration::from_secs(10), snapshots.wait_for(check))
            .await
            .unwrap_or_else(|_| panic!("waited too long for: {what}"))
            .unwrap()
            .clone()
    }

    fn connected(snapshot: &Snapshot) -> bool {
        snapshot.state == ProfileState::Connected
    }

    #[tokio::test]
    async fn lost_keeps_the_list_and_reconnects() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        docker.set(&[container("a", "running")]);
        colima.running("default");
        let watch = Watch::start(host(&colima), "default", timings());
        until(&watch, "connected", connected).await;

        drop(docker);
        let lost = until(&watch, "lost", |s| {
            matches!(s.state, ProfileState::Lost { .. })
        })
        .await;
        assert_eq!(lost.containers.len(), 1);
        assert!(lost.taken_at.is_some());

        let docker = FakeDocker::start(&colima.socket());
        docker.set(&[container("a", "running"), container("b", "exited")]);
        let back = until(&watch, "connected again", connected).await;
        assert_eq!(back.containers.len(), 2);
    }

    #[tokio::test]
    async fn docker_that_hangs_is_lost() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        colima.running("default");
        let watch = Watch::start(host(&colima), "default", timings());
        until(&watch, "connected", connected).await;
        docker.hang();
        until(&watch, "lost", |s| {
            matches!(s.state, ProfileState::Lost { .. })
        })
        .await;
    }

    #[tokio::test]
    async fn follows_a_profile_that_stops_and_starts() {
        let colima = FakeColima::new();
        colima.stopped("default");
        let watch = Watch::start(host(&colima), "default", timings());
        until(&watch, "stopped", |s| s.state == ProfileState::Stopped).await;

        let docker = FakeDocker::start(&colima.socket());
        docker.set(&[container("a", "running")]);
        colima.running("default");
        until(&watch, "connected", connected).await;

        colima.stopped("default");
        drop(docker);
        let stopped = until(&watch, "stopped", |s| s.state == ProfileState::Stopped).await;
        assert!(stopped.containers.is_empty());
    }

    #[tokio::test]
    async fn states_without_a_connection() {
        let colima = FakeColima::new();
        let state = async |host: Arc<Host>| read_once(&host, "default").await.map(|s| s.state);
        let found = host(&colima);
        assert_eq!(state(Arc::clone(&found)).await, Ok(ProfileState::NoProfile));
        colima.stopped("default");
        assert_eq!(state(Arc::clone(&found)).await, Ok(ProfileState::Stopped));
        colima.runtime("default", "containerd");
        let unsupported = ProfileState::Unsupported {
            runtime: "containerd".into(),
        };
        assert_eq!(state(Arc::clone(&found)).await, Ok(unsupported));
        colima.fails("limactl: executable file not found in $PATH");
        let error = state(Arc::clone(&found)).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::LimaMissing);

        let missing = Host {
            colima: None,
            ..Host::clone(&found)
        };
        assert_eq!(
            state(Arc::new(missing)).await,
            Ok(ProfileState::ToolMissing)
        );
    }

    #[tokio::test]
    async fn running_profile_without_docker_failed_rather_than_lost() {
        let colima = FakeColima::new();
        colima.running("default");
        let watch = Watch::start(host(&colima), "default", timings());
        let failed = until(&watch, "failed", |s| {
            matches!(s.state, ProfileState::Failed(_))
        })
        .await;
        assert_eq!(failed.taken_at, None);
    }

    #[tokio::test]
    async fn many_events_read_few_lists() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        docker.set(&[container("a", "running")]);
        colima.running("default");
        let watch = Watch::start(host(&colima), "default", timings());
        until(&watch, "connected", connected).await;
        docker.wait_for_listener().await;

        let before = docker.lists();
        let start = Instant::now();
        for number in 0..1000 {
            docker.event("a", "rename");
            if number % 10 == 0 {
                tokio::time::sleep(Duration::from_millis(9)).await;
            }
        }
        docker.set(&[container("a", "running"), container("b", "running")]);
        docker.event("b", "start");
        until(&watch, "the last change", |s| s.containers.len() == 2).await;
        let allowed = usize::try_from(start.elapsed().as_millis() / 500).unwrap() + 1;
        let lists = docker.lists() - before;
        assert!(lists <= allowed, "{lists} lists in {:?}", start.elapsed());
    }

    #[tokio::test]
    async fn health_check_events_read_nothing() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        docker.set(&[container("a", "running")]);
        colima.running("default");
        let quick = Timings {
            resync: Duration::from_millis(1),
            ..timings()
        };
        let watch = Watch::start(host(&colima), "default", quick);
        until(&watch, "connected", connected).await;
        docker.wait_for_listener().await;
        tokio::time::sleep(Duration::from_millis(300)).await;

        let before = docker.lists();
        for action in ["exec_create: x", "exec_start: x", "exec_die"] {
            docker.event("a", action);
        }
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(docker.lists(), before);
    }

    #[tokio::test]
    async fn a_change_inspects_only_that_container() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        docker.set(&[container("a", "running"), container("b", "running")]);
        colima.running("default");
        let slow_resync = Timings {
            resync: Duration::from_mins(1),
            ..timings()
        };
        let watch = Watch::start(host(&colima), "default", slow_resync);
        until(&watch, "connected", connected).await;
        docker.wait_for_listener().await;
        assert_eq!(docker.inspects(), 2);

        docker.set(&[container("a", "running"), container("b", "exited")]);
        docker.event("b", "die");
        until(&watch, "exited", |s| {
            s.containers[1].state == ContainerState::Exited
        })
        .await;
        assert_eq!(docker.inspects(), 3);
    }

    #[tokio::test]
    async fn repeated_exits_become_a_loop() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        docker.set(&[container("a", "running")]);
        colima.running("default");
        let watch = Watch::start(host(&colima), "default", timings());
        let first = until(&watch, "connected", connected).await;
        assert_eq!(first.containers[0].looping, Loop::No);
        docker.wait_for_listener().await;
        for _ in 0..3 {
            docker.event("a", "die");
            docker.event("a", "start");
        }
        until(&watch, "looping", |s| s.containers[0].looping == Loop::Yes).await;
    }

    #[tokio::test]
    async fn dropping_the_watch_closes_the_event_stream() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        colima.running("default");
        let watch = Watch::start(host(&colima), "default", timings());
        until(&watch, "connected", connected).await;
        docker.wait_for_listener().await;
        drop(watch);
        docker.wait_for_no_listener().await;

        read_once(&host(&colima), "default").await.unwrap();
        assert_eq!(docker.listeners(), 0);
    }

    #[tokio::test]
    async fn reads_what_docker_says_about_a_container() {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        let mut web = container("web", "exited");
        web["Labels"] = testkit::json!({
            "com.docker.compose.project": "shop",
            "com.docker.compose.service": "web",
            "com.docker.compose.project.config_files": "/s/a.yml,/s/b.yml",
            "com.docker.compose.project.working_dir": "/s",
        });
        web["Names"] = testkit::json!(["/proxy/web", "/shop-web-1"]);
        web["Health"] = testkit::json!({ "Status": "unhealthy", "FailingStreak": 3 });
        web["Ports"] = testkit::json!([
            { "IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp" },
            { "IP": "::", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp" },
        ]);
        docker.set(&[web]);
        colima.running("default");

        let snapshot = read_once(&host(&colima), "default").await.unwrap();
        let web = &snapshot.containers[0];
        assert_eq!(
            (web.name.as_str(), web.project.as_deref()),
            ("shop-web-1", Some("shop"))
        );
        assert_eq!(web.ports.len(), 1);
        assert_eq!(web.health, None, "a stopped container has no health");
        assert_eq!(web.exit_code, Some(1));
        assert!(web.started_at.is_some());
        assert_eq!(web.compose.as_ref().unwrap().config_files.len(), 2);
    }
}
