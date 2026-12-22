//! A window with made-up containers.

use std::{path::PathBuf, sync::Arc};

use colima_gui::{actions, saved::Saved, shell::Shell, source::Source};
use engine::{
    Config, Container, ContainerDetails, ContainerState, Engine, EngineError, Group, Health,
    HostEnv, Loop, Port, ProfileState, Secret, Snapshot, Variable,
};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Entity, Pixels, Size, Task, WindowBounds,
    WindowOptions,
};
use time::{Duration, OffsetDateTime};
use tokio::sync::watch;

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

fn details(_: &str) -> Result<ContainerDetails, EngineError> {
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

pub(crate) type Opening = Task<gpui_kit::Result<(AnyWindowHandle, Entity<Shell>)>>;

pub(crate) fn open(
    size: Size<Pixels>,
    saved: Saved,
    saved_path: Option<PathBuf>,
    snapshots: watch::Receiver<Snapshot>,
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
        let source = Source::fixed(engine(), snapshots, details);
        cx.new(|cx| Shell::new(source, saved, saved_path, None, window, cx))
    })
}
