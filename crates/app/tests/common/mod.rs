//! A window with made-up containers.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    future::ready,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use engine::{
    Action, Cancel, Compose, ComposeProgress, ComposeRun, Config, Confirmed, Container,
    ContainerDetails, ContainerState, DiskPart, DiskRow, DiskUse, DownConfirmed, Engine,
    EngineError, ErrorCode, Group, Health, HostEnv, InstallProgress, KnownProject, LogLine,
    LogStream, LogUpdate, Loop, Mount, MountKind, NewProfile, Outcome, Owner, Plan, Port, Profile,
    ProfileChange, ProfileConfirmed, ProfileInfo, ProfileOverview, ProfilePlan, ProfileState,
    Progress, Reading, Resource, ResourceKind, ResourceStatus, Secret, Sizes, Snapshot, Stats,
    Target, Tool, ToolState, Tools, Variable, Volumes,
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Entity, Pixels, PlatformInput, ScrollDelta,
    ScrollEvent, Size, Task, Window, WindowBounds, WindowOptions, point, px,
};
use limeade_app::{
    actions,
    saved::Saved,
    shell::Shell,
    source::{Answer, Backend, Source},
};
use time::{Duration, OffsetDateTime};
use tokio::sync::{mpsc, watch};

pub(crate) fn container(project: Option<&str>, service: &str, state: ContainerState) -> Container {
    let name = project.map_or_else(|| service.to_owned(), |p| format!("{p}-{service}-1"));
    Container {
        id: format!("id-{name}"),
        name,
        service: project.map(|_| service.to_owned()),
        project: project.map(str::to_owned),
        image: format!("{service}:dev"),
        image_id: "sha256:1".into(),
        state,
        health: None,
        looping: if state == ContainerState::Restarting {
            Loop::Yes
        } else {
            Loop::No
        },
        exit_code: (state != ContainerState::Running).then_some(1),
        started_at: Some(OffsetDateTime::now_utc() - Duration::hours(3)),
        finished_at: (state != ContainerState::Running)
            .then(|| OffsetDateTime::now_utc() - Duration::minutes(5)),
        ports: vec![],
        mounts: vec![],
        networks: vec![],
        compose: None,
    }
}

/// One big project, worktrees nested in it, and a container on its own.
pub(crate) fn containers() -> Vec<Container> {
    use ContainerState::{Exited, Restarting, Running};
    let shop = Some("shop");
    let mut server = container(shop, "server", Running);
    server.ports = vec![Port {
        private: 5000,
        public: Some(5100),
        protocol: "tcp",
    }];
    server.networks = vec!["shop_default".into()];
    server.mounts = vec![Mount {
        kind: MountKind::Volume,
        name: Some("packages".into()),
        source: "/v".into(),
        destination: "/packages".into(),
        writable: true,
    }];
    let mut sick = container(Some("shop-wt-fix_102_0123abcd"), "server", Running);
    sick.health = Some(Health::Unhealthy);
    vec![
        server,
        container(shop, "db", Running),
        container(shop, "admin", Exited),
        container(shop, "mailer", Restarting),
        container(Some("blog"), "web", Running),
        container(Some("archive"), "web", Exited),
        container(Some("shop-wt-fix_101_0123abcd"), "server", Running),
        sick,
        container(None, "search-mock", Exited),
    ]
}

/// Of an unnamed volume.
pub(crate) const UNNAMED: &str = "5b20e4c1a7d38f96020b4d6e8fa1c3b5d7e9f1032547698badcfe1032547691c";

/// `owner` is a project, or `*` for several and nothing for none.
pub(crate) fn resource(
    kind: ResourceKind,
    id: &str,
    owner: &str,
    status: ResourceStatus,
    users: &[&str],
) -> Resource {
    let user = |name: &&str| Target {
        id: format!("id-{name}"),
        name: (*name).to_owned(),
    };
    Resource {
        kind,
        id: id.into(),
        name: if id == UNNAMED { &id[..12] } else { id }.into(),
        tags: vec![],
        owner: match owner {
            "*" => Owner::Shared,
            "" => Owner::Nobody,
            project => Owner::Project(project.into()),
        },
        status,
        likely_data: false,
        used_by: users.iter().map(user).collect(),
        size: (kind == ResourceKind::Image).then_some(700 << 20),
        created_at: None,
        driver: (kind != ResourceKind::Image).then(|| "local".into()),
        folder: (kind == ResourceKind::Volume).then(|| "/var/lib/docker/volumes".into()),
        subnets: vec![],
    }
}

/// Every status, a project that only left a network, and things that several projects use.
fn resources() -> BTreeMap<ResourceKind, Vec<Resource>> {
    use ResourceKind::{Image, Network, Volume};
    use ResourceStatus::{InUse, LikelyData, Rebuildable, Unknown, Unused};
    let worktree = "shop-wt-fix_101_0123abcd";
    let both = ["shop-server-1", "shop-wt-fix_101_0123abcd-server-1"];
    let mut server = resource(Image, "sha256:1", "*", InUse, &both);
    server.name = "server:dev".into();
    server.tags = vec!["server:dev".into()];
    let mut old = resource(Image, "sha256:2", "", Unused, &[]);
    old.name = "tools:1".into();
    old.tags = vec!["tools:1".into(), "tools:latest".into()];
    let volumes = vec![
        resource(Volume, UNNAMED, "", Unknown, &[]),
        resource(Volume, "fix_101-venv", worktree, Rebuildable, &[]),
        resource(Volume, "old_postgres", "shop", LikelyData, &[]),
        resource(Volume, "packages", "*", InUse, &both),
        resource(Volume, "shop-venv", "shop", Rebuildable, &[]),
        resource(Volume, "shop_node_modules", "shop", Rebuildable, &[]),
        resource(Volume, "shop_pgdata", "shop", InUse, &["shop-db-1"]),
    ];
    let networks = vec![
        resource(Network, "left_default", "left", Unused, &[]),
        resource(Network, "shop_default", "shop", InUse, &["shop-server-1"]),
    ];
    [
        (Volume, volumes),
        (Image, vec![server, old]),
        (Network, networks),
    ]
    .into()
}

/// Turns the wheel over the middle of the window, far enough to reach the end of a page.
pub(crate) fn scroll_down(window: &mut Window, cx: &mut App) {
    let size = window.viewport_size();
    let event = ScrollEvent {
        position: point(size.width * 0.6, size.height * 0.5),
        delta: ScrollDelta::Pixels(point(px(0.), px(-5000.))),
        ..ScrollEvent::default()
    };
    window.dispatch_event(PlatformInput::Scroll(event), cx);
}

pub(crate) fn snapshot(containers: Vec<Container>) -> Snapshot {
    Snapshot {
        profile: "default".into(),
        state: ProfileState::Connected,
        taken_at: None,
        containers: Arc::from(containers),
        resource_changes: 0,
    }
}

pub(crate) fn engine() -> Engine {
    let config = Config {
        group: vec![Group {
            project_pattern: "^shop-wt-(?<ticket>.+)_[0-9a-f]{8}$".into(),
            parent: Some("shop".into()),
        }],
        ..Config::default()
    };
    let env = HostEnv::bare("/nonexistent".into());
    Engine::new(&config, &env).expect("the pattern is right")
}

const SECRET: &str = "marked-secret-value";

fn details() -> Result<ContainerDetails, EngineError> {
    let variable = |name: &str, value: &str| Variable {
        name: name.into(),
        value: Secret::new(value),
    };
    Ok(ContainerDetails {
        environment: vec![variable("PASSWORD", SECRET), variable("PORT", "5000")],
        command: vec!["node".into(), "server.js".into()],
        restart_policy: Some("unless-stopped".into()),
        restart_count: 0,
    })
}

/// The containers that are read, and where the readings go.
type StatsSender = (Vec<String>, mpsc::Sender<Reading>);
type LogSender = mpsc::Sender<Result<LogUpdate, EngineError>>;
/// A profile that the window went to, and what tells the window about it.
type Switched = (String, watch::Sender<Snapshot>);
/// Where the output goes, and whether the window wants it to stop.
type Composing = (mpsc::Sender<ComposeProgress>, Cancel);
type Acting = (Vec<Target>, mpsc::Sender<Outcome>);

/// Takes the engine's place: notes what is asked, and answers when the test says so.
#[derive(Clone)]
pub(crate) struct Fake {
    pub(crate) asked: Rc<RefCell<Vec<String>>>,
    /// Actions that wait for their outcomes.
    pub(crate) acting: Rc<RefCell<Vec<Acting>>>,
    pub(crate) token: Rc<RefCell<String>>,
    /// Open logs, by container.
    pub(crate) logs: Rc<RefCell<Vec<(String, LogSender)>>>,
    pub(crate) stats: Rc<RefCell<Vec<StatsSender>>>,
    /// The profiles that the window went to, with what they send.
    pub(crate) switched: Rc<RefCell<Vec<Switched>>>,
    /// Starts, stops and deletes that go on.
    pub(crate) working: Rc<RefCell<Vec<mpsc::Sender<Progress>>>>,
    /// The names and whether they run.
    pub(crate) profiles: Rc<RefCell<Vec<(String, bool)>>>,
    pub(crate) waiting: Rc<Cell<Sizes>>,
    pub(crate) loses_data: Rc<Cell<bool>>,
    pub(crate) tools: Rc<RefCell<Tools>>,
    pub(crate) installing: Rc<RefCell<Vec<mpsc::Sender<InstallProgress>>>>,
    pub(crate) resources: Rc<RefCell<BTreeMap<ResourceKind, Vec<Resource>>>>,
    /// How often the disk use was read.
    pub(crate) counted: Rc<Cell<usize>>,
    /// How often the volumes were listed.
    pub(crate) listed: Rc<Cell<usize>>,
    /// The projects with a file. All that have containers, at first.
    pub(crate) known: Rc<RefCell<Vec<KnownProject>>>,
    /// Compose projects that go up or down.
    pub(crate) composing: Rc<RefCell<Vec<Composing>>>,
    /// Why Compose cannot start.
    pub(crate) no_compose: Rc<RefCell<Option<EngineError>>>,
}

impl Default for Fake {
    fn default() -> Self {
        let profiles = [("default", true), ("sandbox", false)];
        Self {
            asked: Rc::default(),
            acting: Rc::default(),
            token: Rc::default(),
            logs: Rc::default(),
            stats: Rc::default(),
            switched: Rc::default(),
            working: Rc::default(),
            profiles: Rc::new(RefCell::new(
                profiles.map(|(name, up)| (name.to_owned(), up)).into(),
            )),
            waiting: Rc::default(),
            loses_data: Rc::default(),
            tools: Rc::new(RefCell::new(tools(&[], true))),
            installing: Rc::default(),
            resources: Rc::new(RefCell::new(resources())),
            counted: Rc::default(),
            listed: Rc::default(),
            known: Rc::new(RefCell::new(known())),
            composing: Rc::default(),
            no_compose: Rc::default(),
        }
    }
}

fn known() -> Vec<KnownProject> {
    let names: std::collections::BTreeSet<_> = containers()
        .into_iter()
        .filter_map(|one| one.project)
        .collect();
    names.iter().map(|name| known_project(name)).collect()
}

pub(crate) fn known_project(name: &str) -> KnownProject {
    let folder = format!("/code/{name}");
    KnownProject {
        name: name.to_owned(),
        compose: Compose {
            config_files: vec![format!("{folder}/compose.yaml").into()],
            working_dir: Some(folder.into()),
            environment_files: vec![],
        },
        missing: vec![],
    }
}

/// A Mac without these tools.
pub(crate) fn tools(missing: &[Tool], has_homebrew: bool) -> Tools {
    let state = |tool: Tool| {
        if missing.contains(&tool) {
            ToolState::Missing
        } else {
            ToolState::Found {
                version: "1.2.3".into(),
            }
        }
    };
    Tools {
        states: Tool::ALL.map(|tool| (tool, state(tool))).into(),
        has_homebrew,
    }
}

pub(crate) fn error(code: ErrorCode, message: &str, cause: &str) -> EngineError {
    EngineError {
        code,
        message: message.into(),
        cause: Some(cause.into()),
        fix: None,
        raw: None,
    }
}

fn profile(name: &str, up: bool) -> Profile {
    Profile {
        name: name.into(),
        status: if up { "Running" } else { "Stopped" }.into(),
        arch: "aarch64".into(),
        cpus: 4,
        memory: 8 << 30,
        disk: 100 << 30,
        runtime: "docker".into(),
    }
}

impl Backend for Fake {
    fn retry_now(&self) {
        self.asked.borrow_mut().push("retry".into());
    }

    fn details(&self, _: &str) -> Answer<ContainerDetails> {
        Box::pin(ready(details()))
    }

    fn act(&self, action: Action, targets: Vec<Target>) -> mpsc::Receiver<Outcome> {
        let names: Vec<_> = targets.iter().map(|target| target.name.as_str()).collect();
        self.asked
            .borrow_mut()
            .push(format!("{action:?} {}", names.join(" ")));
        let (send, receive) = mpsc::channel(16);
        self.acting.borrow_mut().push((targets, send));
        receive
    }

    fn follow(&self, id: &str) -> mpsc::Receiver<Result<LogUpdate, EngineError>> {
        let (send, receive) = mpsc::channel(4);
        self.logs.borrow_mut().push((id.to_owned(), send));
        receive
    }

    fn stats(&self, ids: Vec<String>) -> mpsc::Receiver<Reading> {
        let (send, receive) = mpsc::channel(64);
        self.stats.borrow_mut().push((ids, send));
        receive
    }

    fn plan_removal(&self, ids: Vec<String>) -> Answer<Plan> {
        Box::pin(ready(Ok(self.plan(ids))))
    }

    fn remove(&self, ids: Vec<String>, token: String) -> Answer<Confirmed> {
        self.asked
            .borrow_mut()
            .push(format!("remove {} {token}", ids.join(" ")));
        let plan = self.plan(ids);
        Box::pin(ready(Ok(if plan.token == token {
            let items = plan.items.into_iter();
            Confirmed::Done(
                items
                    .map(|target| Outcome {
                        target,
                        result: Ok(()),
                    })
                    .collect(),
            )
        } else {
            Confirmed::Changed(plan)
        })))
    }

    fn resources(&self, kind: ResourceKind) -> Answer<Vec<Resource>> {
        if kind == ResourceKind::Volume {
            self.listed.set(self.listed.get() + 1);
        }
        let found = self.resources.borrow().get(&kind).cloned();
        Box::pin(ready(Ok(found.unwrap_or_default())))
    }

    fn disk_use(&self) -> Answer<DiskUse> {
        self.counted.set(self.counted.get() + 1);
        let row = |part, megabytes: u64, count, removable: Option<u64>| DiskRow {
            part,
            size: megabytes << 20,
            count,
            removable: removable.map(|megabytes| megabytes << 20),
        };
        Box::pin(ready(Ok(DiskUse {
            disk: 100 << 30,
            rows: vec![
                row(DiskPart::Images, 28_000, 2, Some(700)),
                row(DiskPart::Volumes, 17_400, 7, Some(3700)),
                row(DiskPart::BuildCache, 7000, 20, None),
                row(DiskPart::Containers, 5000, 9, None),
                row(DiskPart::Other, 1400, 0, None),
            ],
            stopped_containers: 4,
            with_linux: false,
        })))
    }

    fn volume_sizes(&self) -> Answer<BTreeMap<String, u64>> {
        let all = self.resources.borrow();
        let volumes = all.get(&ResourceKind::Volume).into_iter().flatten();
        let sizes = (1..).zip(volumes);
        let sizes = sizes.map(|(count, one): (u64, _)| (one.id.clone(), (count * 300) << 20));
        Box::pin(ready(Ok(sizes.collect())))
    }

    fn plan_resources(&self, kind: ResourceKind, ids: Vec<String>) -> Answer<Plan> {
        Box::pin(ready(Ok(self.resource_plan(kind, &ids))))
    }

    fn remove_resources(
        &self,
        kind: ResourceKind,
        ids: Vec<String>,
        token: String,
        data_agreed: bool,
    ) -> Answer<Confirmed> {
        let data = if data_agreed { " with data" } else { "" };
        self.note(format!("discard {}{data}", ids.join(" ")));
        let plan = self.resource_plan(kind, &ids);
        if plan.token != token {
            return Box::pin(ready(Ok(Confirmed::Changed(plan))));
        }
        let mut all = self.resources.borrow_mut();
        let list = all.entry(kind).or_default();
        list.retain(|one| !ids.contains(&one.id));
        let done = plan.items.into_iter().map(|target| Outcome {
            target,
            result: Ok(()),
        });
        Box::pin(ready(Ok(Confirmed::Done(done.collect()))))
    }

    fn switch(&self, profile: &str) -> watch::Receiver<Snapshot> {
        let (send, receive) = watch::channel(Snapshot {
            profile: profile.into(),
            state: ProfileState::Connecting,
            taken_at: None,
            containers: Arc::from([]),
            resource_changes: 0,
        });
        self.switched.borrow_mut().push((profile.into(), send));
        receive
    }

    fn profiles(&self) -> Answer<Vec<ProfileOverview>> {
        let all = self.profiles.borrow();
        let all = all.iter().map(|(name, up)| ProfileOverview {
            profile: profile(name, *up),
            running: up.then_some(3),
        });
        Box::pin(ready(Ok(all.collect())))
    }

    fn profile(&self, name: &str) -> Answer<ProfileInfo> {
        let all = self.profiles.borrow();
        let found = all.iter().find(|(other, _)| other == name);
        Box::pin(ready(match found {
            Some((_, up)) => Ok(ProfileInfo {
                profile: profile(name, *up),
                waiting: self.waiting.get(),
                socket: up.then(|| format!("/nonexistent/.colima/{name}/docker.sock").into()),
                is_only: all.len() == 1,
            }),
            None => Err(error(ErrorCode::NoSuchProfile, "There is none", "gone")),
        }))
    }

    fn start_profile(
        &self,
        name: &str,
        sizes: Sizes,
        force_stop: bool,
    ) -> Answer<mpsc::Receiver<Progress>> {
        self.note(format!("start {name} {} {force_stop}", text(sizes)));
        Box::pin(ready(Ok(self.work())))
    }

    fn create_profile(&self, new: NewProfile) -> Answer<mpsc::Receiver<Progress>> {
        let sizes = text(new.sizes);
        self.note(format!("create {} {sizes} {:?}", new.name, new.processor));
        Box::pin(ready(Ok(self.work())))
    }

    fn plan_profile(&self, _: &str, change: ProfileChange) -> Answer<ProfilePlan> {
        Box::pin(ready(Ok(self.profile_plan(&change))))
    }

    fn change_profile(
        &self,
        name: &str,
        change: ProfileChange,
        token: String,
    ) -> Answer<ProfileConfirmed> {
        let what = match &change {
            ProfileChange::Stop => "stop".to_owned(),
            ProfileChange::Restart(sizes) => format!("restart {}", text(*sizes)),
            ProfileChange::Delete(data) => format!("delete {data:?}"),
        };
        self.note(format!("{name} {what}"));
        let plan = self.profile_plan(&change);
        Box::pin(ready(Ok(if plan.token == token {
            ProfileConfirmed::Started(self.work())
        } else {
            ProfileConfirmed::Changed(plan)
        })))
    }

    fn tools(&self) -> Answer<Tools> {
        Box::pin(ready(Ok(self.tools.borrow().clone())))
    }

    fn terminals(&self) -> Answer<Vec<String>> {
        Box::pin(ready(Ok(vec!["Terminal".into(), "Ghostty".into()])))
    }

    fn known_projects(&self, _: Vec<Container>) -> Answer<Vec<KnownProject>> {
        Box::pin(ready(Ok(self.known.borrow().clone())))
    }

    fn forget_project(&self, project: &str) -> Answer<()> {
        self.note(format!("forget {project}"));
        self.known
            .borrow_mut()
            .retain(|known| known.name != project);
        Box::pin(ready(Ok(())))
    }

    fn compose_up(&self, project: &str) -> Answer<ComposeRun> {
        self.note(format!("up {project}"));
        let failed = self.no_compose.borrow().clone();
        Box::pin(ready(failed.map_or_else(|| Ok(self.composed()), Err)))
    }

    fn plan_down(&self, project: &str) -> Answer<Plan> {
        Box::pin(ready(Ok(self.down_plan(project))))
    }

    fn compose_down(&self, project: &str, token: String) -> Answer<DownConfirmed> {
        self.note(format!("down {project}"));
        let plan = self.down_plan(project);
        Box::pin(ready(Ok(if plan.token == token {
            DownConfirmed::Started(self.composed())
        } else {
            DownConfirmed::Changed(plan)
        })))
    }

    fn open_shell(&self, profile: &str, container: Target, terminal: Option<String>) -> Answer<()> {
        self.note(format!("shell {profile} {} {terminal:?}", container.name));
        let failed = self.no_compose.borrow().clone();
        Box::pin(ready(failed.map_or(Ok(()), Err)))
    }

    fn install_tools(&self) -> Answer<mpsc::Receiver<InstallProgress>> {
        self.note("install".into());
        let (send, receive) = mpsc::channel(64);
        self.installing.borrow_mut().push(send);
        Box::pin(ready(Ok(receive)))
    }

    fn use_folder(&self, folder: PathBuf) -> Answer<Tools> {
        self.note(format!("folder {}", folder.display()));
        Box::pin(ready(Ok(self.tools.borrow().clone())))
    }

    fn save_sizes(&self, name: &str, sizes: Sizes) -> Answer<()> {
        self.note(format!("save {name} {}", text(sizes)));
        self.waiting.set(sizes);
        Box::pin(ready(Ok(())))
    }
}

/// Lines as a program writes them, one a second.
pub(crate) fn lines(texts: &[&str]) -> LogUpdate {
    let start = OffsetDateTime::UNIX_EPOCH + Duration::days(20_454);
    let line = |(index, text): (i64, &&str)| LogLine {
        stream: LogStream::Stdout,
        at: Some(start + Duration::seconds(index)),
        text: (*text).to_owned(),
        cut: false,
    };
    LogUpdate::Lines((0..).zip(texts).map(line).collect())
}

pub(crate) fn reading(id: &str, cpu_percent: f64, megabytes: u64) -> Reading {
    Reading {
        id: id.to_owned(),
        stats: Stats {
            cpu_percent,
            memory: megabytes << 20,
            memory_limit: 8 << 30,
        },
    }
}

fn text(sizes: Sizes) -> String {
    let part = |size: Option<u32>| size.map_or("-".to_owned(), |size| size.to_string());
    [sizes.cpus, sizes.memory, sizes.disk].map(part).join("/")
}

impl Fake {
    fn note(&self, what: String) {
        self.asked.borrow_mut().push(what);
    }

    fn work(&self) -> mpsc::Receiver<Progress> {
        let (send, receive) = mpsc::channel(64);
        self.working.borrow_mut().push(send);
        receive
    }

    fn composed(&self) -> ComposeRun {
        let (send, progress) = mpsc::channel(64);
        let cancel = Cancel::default();
        self.composing.borrow_mut().push((send, cancel.clone()));
        ComposeRun { progress, cancel }
    }

    fn down_plan(&self, project: &str) -> Plan {
        let inside = containers().into_iter();
        let inside = inside.filter(|one| one.project.as_deref() == Some(project));
        let names: Vec<_> = inside.map(|one| one.name).collect();
        let mut plan = self.plan(names);
        plan.warnings = vec![format!(
            "{project}-db-1 keeps data in an unnamed volume. The volume stays, but the container \
             will start empty next time."
        )];
        plan
    }

    fn profile_plan(&self, change: &ProfileChange) -> ProfilePlan {
        let target = |name: &str| Target {
            id: name.into(),
            name: name.into(),
        };
        let kind = match change {
            ProfileChange::Delete(engine::Data::Delete { .. }) => "all",
            _ => "some",
        };
        ProfilePlan {
            running: Some(["shop-server-1", "shop-db-1"].map(target).into()),
            volumes: Some(Volumes {
                count: 7,
                size: Some(3 << 30),
            }),
            can_keep_data: !self.loses_data.get(),
            token: format!("{kind} {}", self.token.borrow()),
        }
    }

    fn resource_plan(&self, kind: ResourceKind, ids: &[String]) -> Plan {
        let all = self.resources.borrow();
        let found = all.get(&kind).into_iter().flatten();
        let found: Vec<_> = found.filter(|one| ids.contains(&one.id)).collect();
        let data = found.iter().filter(|one| one.status.may_hold_data());
        let data: Vec<_> = data.collect();
        Plan {
            items: found
                .iter()
                .map(|one| Target {
                    id: one.id.clone(),
                    name: one.name.clone(),
                })
                .collect(),
            warnings: data
                .iter()
                .map(|one| {
                    format!(
                        "{} is named like a database. Its data cannot be brought back.",
                        one.name
                    )
                })
                .collect(),
            token: self.token.borrow().clone(),
            data: data.iter().map(|one| one.name.clone()).collect(),
        }
    }

    fn plan(&self, ids: Vec<String>) -> Plan {
        let target = |id: String| Target {
            name: id.clone(),
            id,
        };
        Plan {
            items: ids.into_iter().map(target).collect(),
            warnings: vec!["It keeps data in an unnamed volume.".into()],
            token: self.token.borrow().clone(),
            data: vec![],
        }
    }
}

pub(crate) type Opening = Task<gpui_kit::Result<(AnyWindowHandle, Entity<Shell>)>>;

pub(crate) fn open(
    size: Size<Pixels>,
    saved: Saved,
    saved_path: Option<PathBuf>,
    snapshots: watch::Receiver<Snapshot>,
    fake: Fake,
    cx: &mut App,
) -> Opening {
    gpui_kit::init(cx);
    actions::init(cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size,
        })),
        focus: false,
        show: false,
        ..WindowOptions::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        let source = Source {
            engine: engine(),
            snapshots,
            backend: Box::new(fake),
        };
        cx.new(|cx| Shell::new(source, saved, saved_path, None, window, cx))
    })
}
