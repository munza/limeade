//! A window with made-up containers.

use std::{cell::RefCell, future::ready, path::PathBuf, rc::Rc, sync::Arc};

use colima_gui::{
    actions,
    saved::Saved,
    shell::Shell,
    source::{Answer, Backend, Source},
};
use engine::{
    Action, Config, Confirmed, Container, ContainerDetails, ContainerState, Engine, EngineError,
    Group, Health, HostEnv, LogLine, LogStream, LogUpdate, Loop, Outcome, Plan, Port, ProfileState,
    Reading, Secret, Snapshot, Stats, Target, Variable,
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Entity, Pixels, Size, Task, WindowBounds,
    WindowOptions,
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

pub(crate) fn snapshot(containers: Vec<Container>) -> Snapshot {
    Snapshot {
        profile: "default".into(),
        state: ProfileState::Connected,
        taken_at: None,
        containers: Arc::from(containers),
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
    let env = HostEnv {
        home: "/nonexistent".into(),
        path: None,
        colima_home: None,
    };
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
type Acting = (Vec<Target>, mpsc::Sender<Outcome>);

/// Takes the engine's place: notes what is asked, and answers when the test says so.
#[derive(Clone, Default)]
pub(crate) struct Fake {
    pub(crate) asked: Rc<RefCell<Vec<String>>>,
    /// Actions that wait for their outcomes.
    pub(crate) acting: Rc<RefCell<Vec<Acting>>>,
    pub(crate) token: Rc<RefCell<String>>,
    /// Open logs, by container.
    pub(crate) logs: Rc<RefCell<Vec<(String, LogSender)>>>,
    pub(crate) stats: Rc<RefCell<Vec<StatsSender>>>,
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

impl Fake {
    fn plan(&self, ids: Vec<String>) -> Plan {
        let target = |id: String| Target {
            name: id.clone(),
            id,
        };
        Plan {
            items: ids.into_iter().map(target).collect(),
            warnings: vec!["It keeps data in an unnamed volume.".into()],
            token: self.token.borrow().clone(),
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
