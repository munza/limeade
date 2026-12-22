//! What is printed. These types are the JSON contract, so they are kept apart from the engine's.

use std::path::Path;

use engine::{
    Action, Container, ContainerDetails, ContainerState, ContainerStatus, Health, Host, LogStream,
    Loop, MountKind, ProfileState, Snapshot,
};
use serde::Serialize;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    failure::Failure,
    output::{Color, Style, Text, table},
};

fn rfc3339(at: OffsetDateTime) -> Option<String> {
    at.replace_nanosecond(0).ok()?.format(&Rfc3339).ok()
}

fn show(path: &Path) -> String {
    path.display().to_string()
}

#[derive(Debug, Serialize)]
pub(crate) struct Status {
    state: &'static str,
    /// Why, when `state` is `failed`.
    error: Option<Failure>,
    running: usize,
    containers: usize,
    colima: Option<String>,
    docker: Option<String>,
    colima_home: String,
}

impl Status {
    pub(crate) fn new(snapshot: &Snapshot, host: &Host) -> Self {
        let mut error = None;
        let state = match &snapshot.state {
            ProfileState::Connecting => "connecting",
            ProfileState::ToolMissing => "tool_missing",
            ProfileState::NoProfile => "no_profile",
            ProfileState::Stopped => "stopped",
            ProfileState::Unsupported { .. } => "unsupported",
            ProfileState::Connected => "connected",
            ProfileState::Lost { .. } => "lost",
            ProfileState::Failed(failed) => {
                error = Some(failed.clone().into());
                "failed"
            }
        };
        let is_running = |container: &&Container| container.state == ContainerState::Running;
        Self {
            state,
            error,
            running: snapshot.containers.iter().filter(is_running).count(),
            containers: snapshot.containers.len(),
            colima: host.colima.as_deref().map(show),
            docker: host.docker.as_deref().map(show),
            colima_home: show(&host.colima_home),
        }
    }
}

impl Text for Status {
    fn text(&self, style: &Style) -> String {
        let color = if self.state == "connected" {
            Color::Good
        } else {
            Color::Warn
        };
        let missing = || "not found".to_owned();
        format!(
            "State:        {}\nRunning:      {} of {}\nColima:       {}\nDocker:       {}\nColima files: {}\n",
            style.paint(color, &self.state.replace('_', " ")),
            self.running,
            self.containers,
            self.colima.clone().unwrap_or_else(missing),
            self.docker.clone().unwrap_or_else(missing),
            self.colima_home,
        )
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Profiles {
    profiles: Vec<Profile>,
}

#[derive(Debug, Serialize)]
struct Profile {
    name: String,
    running: bool,
    status: String,
    /// Empty when Colima does not say, as for some stopped profiles.
    runtime: String,
    supported: bool,
    arch: String,
    cpus: u32,
    memory_bytes: u64,
    disk_bytes: u64,
}

impl From<Vec<engine::Profile>> for Profiles {
    fn from(profiles: Vec<engine::Profile>) -> Self {
        let profiles = profiles.into_iter().map(|profile| Profile {
            running: profile.is_running(),
            supported: profile.is_supported(),
            name: profile.name,
            status: profile.status,
            runtime: profile.runtime,
            arch: profile.arch,
            cpus: profile.cpus,
            memory_bytes: profile.memory,
            disk_bytes: profile.disk,
        });
        Self {
            profiles: profiles.collect(),
        }
    }
}

impl Text for Profiles {
    fn text(&self, style: &Style) -> String {
        let plain = |text: String| (Color::None, text);
        let rows: Vec<_> = self
            .profiles
            .iter()
            .map(|profile| {
                let color = if profile.running {
                    Color::Good
                } else {
                    Color::None
                };
                vec![
                    plain(profile.name.clone()),
                    (color, profile.status.to_lowercase()),
                    plain(profile.runtime.clone()),
                    plain(profile.cpus.to_string()),
                    plain(format!("{} GB", profile.memory_bytes >> 30)),
                    plain(format!("{} GB", profile.disk_bytes >> 30)),
                ]
            })
            .collect();
        table(
            style,
            &["NAME", "STATUS", "RUNTIME", "CPUS", "MEMORY", "DISK"],
            &rows,
        )
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Containers {
    containers: Vec<ContainerView>,
}

#[derive(Debug, Serialize)]
struct ContainerView {
    id: String,
    name: String,
    project: Option<String>,
    /// The project this one is nested under, as a worktree is.
    parent: Option<String>,
    /// The short name of a nested project.
    ticket: Option<String>,
    service: Option<String>,
    image: String,
    /// The one word to look at first: `unhealthy`, `looping`, `running` or `stopped`.
    status: &'static str,
    state: &'static str,
    health: Option<&'static str>,
    looping: &'static str,
    exit_code: Option<i64>,
    started_at: Option<String>,
    finished_at: Option<String>,
    ports: Vec<Port>,
}

#[derive(Debug, Serialize)]
struct Port {
    private: u16,
    public: Option<u16>,
    protocol: &'static str,
}

impl Containers {
    pub(crate) fn new(containers: &[Container], projects: &[engine::Project]) -> Self {
        Self {
            containers: containers
                .iter()
                .map(|container| ContainerView::new(container, projects))
                .collect(),
        }
    }
}

impl ContainerView {
    fn new(container: &Container, projects: &[engine::Project]) -> Self {
        let project = projects
            .iter()
            .find(|project| project.name == container.project);
        Self {
            id: container.id.clone(),
            name: container.name.clone(),
            project: container.project.clone(),
            parent: project.and_then(|project| project.parent.clone()),
            ticket: project.and_then(|project| project.ticket.clone()),
            service: container.service.clone(),
            image: container.image.clone(),
            status: status(container.status()),
            state: match container.state {
                ContainerState::Created => "created",
                ContainerState::Running => "running",
                ContainerState::Paused => "paused",
                ContainerState::Restarting => "restarting",
                ContainerState::Stopping => "stopping",
                ContainerState::Exited => "exited",
                ContainerState::Removing => "removing",
                ContainerState::Dead => "dead",
                ContainerState::Unknown => "unknown",
            },
            health: container.health.map(|health| match health {
                Health::Starting => "starting",
                Health::Healthy => "healthy",
                Health::Unhealthy => "unhealthy",
            }),
            looping: match container.looping {
                Loop::Yes => "yes",
                Loop::Possible => "possible",
                Loop::No => "no",
            },
            exit_code: container.exit_code,
            started_at: container.started_at.and_then(rfc3339),
            finished_at: container.finished_at.and_then(rfc3339),
            ports: container
                .ports
                .iter()
                .map(|port| Port {
                    private: port.private,
                    public: port.public,
                    protocol: port.protocol,
                })
                .collect(),
        }
    }

    /// The status, with what explains it.
    fn status_text(&self) -> (Color, String) {
        let color = status_color(self.status);
        match (self.status, self.exit_code) {
            ("looping", Some(code)) => (color, format!("looping (exit {code})")),
            ("stopped", Some(0)) => (color, "exited".into()),
            ("stopped", Some(code)) => (color, format!("exited ({code})")),
            ("stopped", None) => (color, self.state.into()),
            ("running", _) if self.looping == "possible" => {
                (Color::Warn, "running (may be looping)".into())
            }
            ("running", _) if self.health.is_some() => {
                (color, self.health.unwrap_or_default().into())
            }
            _ => (color, self.status.into()),
        }
    }

    fn ports_text(&self) -> String {
        let public: Vec<_> = self
            .ports
            .iter()
            .filter_map(|port| Some(format!("{}->{}", port.public?, port.private)))
            .collect();
        public.join(", ")
    }
}

impl Text for Containers {
    fn text(&self, style: &Style) -> String {
        if self.containers.is_empty() {
            return "No containers\n".into();
        }
        let plain = |text: String| (Color::None, text);
        let rows: Vec<_> = self
            .containers
            .iter()
            .map(|container| {
                vec![
                    plain(container.name.clone()),
                    plain(container.project.clone().unwrap_or_else(|| "-".into())),
                    container.status_text(),
                    plain(container.ports_text()),
                ]
            })
            .collect();
        table(style, &["NAME", "PROJECT", "STATUS", "PORTS"], &rows)
    }
}

fn status(status: ContainerStatus) -> &'static str {
    match status {
        ContainerStatus::Unhealthy => "unhealthy",
        ContainerStatus::Looping => "looping",
        ContainerStatus::Running => "running",
        ContainerStatus::Stopped => "stopped",
    }
}

fn status_color(status: &str) -> Color {
    match status {
        "unhealthy" => Color::Bad,
        "looping" => Color::Warn,
        "running" => Color::Good,
        _ => Color::None,
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Projects {
    projects: Vec<Project>,
}

#[derive(Debug, Serialize)]
struct Project {
    /// `null` for the containers without a project.
    name: Option<String>,
    parent: Option<String>,
    ticket: Option<String>,
    status: &'static str,
    running: usize,
    total: usize,
    looping: usize,
    unhealthy: usize,
    /// What `up` needs and is not there.
    missing_files: Vec<String>,
}

impl Projects {
    pub(crate) fn new(projects: Vec<engine::Project>, known: &[engine::KnownProject]) -> Self {
        let missing = |name: Option<&str>| {
            let known = known.iter().find(|known| Some(known.name.as_str()) == name);
            let files = known.into_iter().flat_map(|known| &known.missing);
            files.map(|file| file.display().to_string()).collect()
        };
        let projects = projects.into_iter().map(|project| Project {
            missing_files: missing(project.name.as_deref()),
            name: project.name,
            parent: project.parent,
            ticket: project.ticket,
            status: status(project.status),
            running: project.running,
            total: project.total,
            looping: project.looping,
            unhealthy: project.unhealthy,
        });
        Self {
            projects: projects.collect(),
        }
    }
}

impl Text for Projects {
    fn text(&self, style: &Style) -> String {
        if self.projects.is_empty() {
            return "No projects\n".into();
        }
        let rows: Vec<_> = self
            .projects
            .iter()
            .map(|project| {
                vec![
                    (
                        Color::None,
                        project
                            .name
                            .clone()
                            .unwrap_or_else(|| "(no project)".into()),
                    ),
                    (status_color(project.status), project.status.into()),
                    (
                        Color::None,
                        format!("{}/{}", project.running, project.total),
                    ),
                ]
            })
            .collect();
        table(style, &["PROJECT", "STATUS", "RUNNING"], &rows)
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Inspected {
    #[serde(flatten)]
    container: ContainerView,
    command: Vec<String>,
    restart_policy: Option<String>,
    restart_count: i64,
    /// Names only. Values may hold secrets, so they are never printed.
    environment_names: Vec<String>,
    networks: Vec<String>,
    mounts: Vec<Mount>,
    compose_files: Vec<String>,
    working_dir: Option<String>,
}

#[derive(Debug, Serialize)]
struct Mount {
    kind: &'static str,
    volume: Option<String>,
    source: String,
    destination: String,
    writable: bool,
}

impl Inspected {
    pub(crate) fn new(
        container: &Container,
        projects: &[engine::Project],
        details: ContainerDetails,
    ) -> Self {
        let compose = container.compose.as_ref();
        let mounts = container.mounts.iter().map(|mount| Mount {
            kind: match mount.kind {
                MountKind::Volume => "volume",
                MountKind::Bind => "bind",
                MountKind::Other => "other",
            },
            volume: mount.name.clone(),
            source: mount.source.clone(),
            destination: mount.destination.clone(),
            writable: mount.writable,
        });
        Self {
            container: ContainerView::new(container, projects),
            command: details.command,
            restart_policy: details.restart_policy,
            restart_count: details.restart_count,
            environment_names: details
                .environment
                .into_iter()
                .map(|variable| variable.name)
                .collect(),
            networks: container.networks.clone(),
            mounts: mounts.collect(),
            compose_files: compose
                .map(|compose| compose.config_files.iter().map(|file| show(file)).collect())
                .unwrap_or_default(),
            working_dir: compose
                .and_then(|compose| compose.working_dir.as_deref())
                .map(show),
        }
    }
}

impl Text for Inspected {
    fn text(&self, style: &Style) -> String {
        let container = &self.container;
        let (color, status) = container.status_text();
        let mounts = self.mounts.iter().map(|mount| {
            let from = mount.volume.as_ref().unwrap_or(&mount.source);
            format!("{from} -> {} ({})", mount.destination, mount.kind)
        });
        let none = || "-".to_owned();
        let fields = [
            ("ID", container.id.chars().take(12).collect()),
            ("Status", style.paint(color, &status)),
            ("Project", container.project.clone().unwrap_or_else(none)),
            ("Image", container.image.clone()),
            ("Command", self.command.join(" ")),
            ("Started", container.started_at.clone().unwrap_or_else(none)),
            (
                "Finished",
                container.finished_at.clone().unwrap_or_else(none),
            ),
            ("Restarts", self.restart_count.to_string()),
            ("Policy", self.restart_policy.clone().unwrap_or_else(none)),
            ("Ports", container.ports_text()),
            ("Networks", self.networks.join(", ")),
            ("Mounts", mounts.collect::<Vec<_>>().join("\n             ")),
            ("Compose", self.compose_files.join(", ")),
            ("Environment", self.environment_names.join(", ")),
        ];
        let lines = fields.iter().filter(|(_, value)| !value.is_empty());
        let lines = lines.map(|(label, value)| format!("{:<13}{value}\n", format!("{label}:")));
        format!("{}\n{}", container.name, lines.collect::<String>())
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Logs {
    container: String,
    /// Older lines matched and were left out. Ask for more with `--tail`.
    more: bool,
    lines: Vec<LogLine>,
}

#[derive(Debug, Serialize)]
pub(crate) struct LogLine {
    at: Option<String>,
    stream: &'static str,
    /// Without ANSI codes.
    text: String,
    /// The rest of a very long line was left out.
    cut: bool,
    #[serde(skip)]
    raw: String,
}

impl Logs {
    pub(crate) fn new(container: &str, logs: engine::Logs) -> Self {
        let lines = logs.lines.into_iter().map(LogLine::from);
        Self {
            container: container.to_owned(),
            more: logs.more,
            lines: lines.collect(),
        }
    }
}

impl Text for Logs {
    fn text(&self, style: &Style) -> String {
        let mut text = String::new();
        if self.more {
            text.push_str("[older lines left out, use --tail for more]\n");
        }
        for line in &self.lines {
            text.push_str(&line.text(style));
        }
        text
    }
}

impl From<engine::LogLine> for LogLine {
    fn from(line: engine::LogLine) -> Self {
        Self {
            at: line.at.and_then(|at| at.format(&Rfc3339).ok()),
            stream: match line.stream {
                LogStream::Stdout => "stdout",
                LogStream::Stderr => "stderr",
            },
            text: anstream::adapter::strip_str(&line.text).to_string(),
            cut: line.cut,
            raw: line.text,
        }
    }
}

impl Text for LogLine {
    fn text(&self, style: &Style) -> String {
        let text = if style.terminal {
            &self.raw
        } else {
            &self.text
        };
        let end = if self.cut { " [cut]\n" } else { "\n" };
        format!("{text}{end}")
    }
}

/// Between two runs of a container, in a log that is followed.
#[derive(Debug, Serialize)]
pub(crate) struct LogEnd {
    ended: LogEnded,
}

#[derive(Debug, Serialize)]
struct LogEnded {
    at: Option<String>,
    exit_code: Option<i64>,
    ran_seconds: Option<u64>,
    /// Docker starts it again by itself, and its log goes on.
    restarting: bool,
}

impl From<engine::Ended> for LogEnd {
    fn from(ended: engine::Ended) -> Self {
        Self {
            ended: LogEnded {
                at: ended.at.and_then(|at| at.format(&Rfc3339).ok()),
                exit_code: ended.exit_code,
                ran_seconds: ended.ran_for.map(|ran| ran.as_secs()),
                restarting: ended.restarting,
            },
        }
    }
}

impl Text for LogEnd {
    fn text(&self, _: &Style) -> String {
        let code = self.ended.exit_code;
        let code = code.map_or_else(String::new, |code| format!(" with code {code}"));
        let ran = self.ended.ran_seconds;
        let ran = ran.map_or_else(String::new, |ran| format!(" after {ran} s"));
        format!("[exited{code}{ran}]\n")
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Usage {
    id: String,
    name: String,
    /// Of one core.
    cpu_percent: f64,
    memory_bytes: u64,
    memory_limit_bytes: u64,
}

impl Usage {
    pub(crate) fn new(name: &str, reading: &engine::Reading) -> Self {
        Self {
            id: reading.id.clone(),
            name: name.to_owned(),
            cpu_percent: (reading.stats.cpu_percent * 100.).round() / 100.,
            memory_bytes: reading.stats.memory,
            memory_limit_bytes: reading.stats.memory_limit,
        }
    }

    fn cells(&self) -> Vec<(Color, String)> {
        let megabytes = |bytes: u64| format!("{} MB", bytes >> 20);
        [
            self.name.clone(),
            format!("{:.1}%", self.cpu_percent),
            megabytes(self.memory_bytes),
            megabytes(self.memory_limit_bytes),
        ]
        .map(|text| (Color::None, text))
        .into()
    }
}

impl Text for Usage {
    fn text(&self, _: &Style) -> String {
        let cells = self.cells().into_iter().map(|(_, text)| text);
        cells.collect::<Vec<_>>().join("  ") + "\n"
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Usages {
    containers: Vec<Usage>,
    /// They gave no reading, usually because they ended meanwhile.
    missing: Vec<String>,
}

impl Usages {
    pub(crate) fn new(containers: Vec<Usage>, missing: Vec<String>) -> Self {
        Self {
            containers,
            missing,
        }
    }
}

impl Text for Usages {
    fn text(&self, style: &Style) -> String {
        let rows: Vec<_> = self.containers.iter().map(Usage::cells).collect();
        let mut text = table(style, &["NAME", "CPU", "MEMORY", "LIMIT"], &rows);
        if !self.missing.is_empty() {
            text.push_str(&format!("[no reading: {}]\n", self.missing.join(", ")));
        }
        text
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Outcomes {
    results: Vec<OutcomeView>,
    #[serde(skip)]
    done: &'static str,
}

#[derive(Debug, Serialize)]
struct OutcomeView {
    id: String,
    name: String,
    ok: bool,
    error: Option<Failure>,
}

impl Outcomes {
    pub(crate) fn new(done: &'static str, mut outcomes: Vec<engine::Outcome>) -> Self {
        outcomes.sort_by(|a, b| a.target.name.cmp(&b.target.name));
        let results = outcomes.into_iter().map(|outcome| OutcomeView {
            id: outcome.target.id,
            name: outcome.target.name,
            ok: outcome.result.is_ok(),
            error: outcome.result.err().map(Failure::from),
        });
        Self {
            results: results.collect(),
            done,
        }
    }

    /// The failure of the whole command, if anything failed.
    pub(crate) fn failure(&self) -> Option<Failure> {
        let failed = self.results.iter().filter(|result| !result.ok).count();
        match &self.results[..] {
            [only] => only.error.clone(),
            _ if failed > 0 => Some(Failure::some_failed(failed, self.results.len())),
            _ => None,
        }
    }
}

pub(crate) fn done(action: Action) -> &'static str {
    match action {
        Action::Start => "started",
        Action::Stop => "stopped",
        Action::Restart => "restarted",
        Action::Kill => "killed",
    }
}

impl Text for Outcomes {
    fn text(&self, style: &Style) -> String {
        if self.results.is_empty() {
            return format!("No container had to be {}\n", self.done);
        }
        let line = |result: &OutcomeView| match &result.error {
            None => format!("{} {}\n", style.paint(Color::Good, self.done), result.name),
            Some(error) => format!(
                "{} {}: {}\n",
                style.paint(Color::Bad, "failed"),
                result.name,
                error.cause.as_ref().unwrap_or(&error.message)
            ),
        };
        self.results.iter().map(line).collect()
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Plan {
    items: Vec<PlanItem>,
    warnings: Vec<String>,
    /// For `--confirm`. Data has none: a person has to type its name.
    confirm: Option<String>,
}

#[derive(Debug, Serialize)]
struct PlanItem {
    id: String,
    name: String,
}

impl From<engine::Plan> for Plan {
    fn from(plan: engine::Plan) -> Self {
        let items = plan.items.into_iter().map(|item| PlanItem {
            id: item.id,
            name: item.name,
        });
        Self {
            items: items.collect(),
            warnings: plan.warnings,
            confirm: plan.type_name.is_none().then_some(plan.token),
        }
    }
}

impl Text for Plan {
    fn text(&self, style: &Style) -> String {
        let mut text = String::from("To remove:\n");
        for item in &self.items {
            text.push_str(&format!("  {}\n", item.name));
        }
        for warning in &self.warnings {
            text.push_str(&format!(
                "{} {warning}\n",
                style.paint(Color::Warn, "Warning:")
            ));
        }
        if let Some(token) = self.confirm.as_ref().filter(|_| !style.terminal) {
            text.push_str(&format!("Token: {token}\n"));
        }
        text
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ProjectDone {
    project: String,
    /// `null` when it failed.
    done: Option<&'static str>,
    warnings: Vec<String>,
}

impl ProjectDone {
    pub(crate) fn new(project: &str, done: Option<&'static str>, warnings: Vec<String>) -> Self {
        Self {
            project: project.to_owned(),
            done,
            warnings,
        }
    }
}

impl Text for ProjectDone {
    fn text(&self, style: &Style) -> String {
        let warning = style.paint(Color::Warn, "Warning:");
        let mut text: String = self
            .warnings
            .iter()
            .map(|text| format!("{warning} {text}\n"))
            .collect();
        if let Some(done) = self.done {
            text.push_str(&format!("{} {done}\n", self.project));
        }
        text
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ProfileDone {
    #[serde(skip)]
    profile: String,
    done: &'static str,
}

impl ProfileDone {
    pub(crate) fn new(profile: &str, done: &'static str) -> Self {
        Self {
            profile: profile.to_owned(),
            done,
        }
    }
}

impl Text for ProfileDone {
    fn text(&self, _: &Style) -> String {
        format!("{} {}\n", self.profile, self.done)
    }
}

/// What a stop, restart or delete of a profile would do.
#[derive(Debug, Serialize)]
pub(crate) struct ProfilePlan {
    #[serde(skip)]
    title: String,
    /// The containers that it stops. `null` when they could not be read.
    stops: Option<Vec<PlanItem>>,
    /// Only for a delete of a running profile.
    volumes: Option<usize>,
    volumes_bytes: Option<u64>,
    deletes_data: bool,
    warnings: Vec<String>,
    /// For `--confirm`. `null` when a person has to type the name.
    confirm: Option<String>,
}

impl ProfilePlan {
    pub(crate) fn new(
        profile: &str,
        change: &engine::ProfileChange,
        plan: engine::ProfilePlan,
    ) -> Self {
        use engine::{Data, ProfileChange};
        let deletes_data = matches!(change, ProfileChange::Delete(Data::Delete { .. }));
        let title = match change {
            ProfileChange::Stop => format!("To stop: {profile}"),
            ProfileChange::Restart(_) => format!("To restart: {profile}"),
            ProfileChange::Delete(_) => format!("To delete: {profile}"),
        };
        let mut warnings = Vec::new();
        if plan.running.is_none() {
            warnings.push("Its containers could not be read. Those that run will stop.".into());
        }
        if deletes_data {
            warnings.push("All its images, containers and volumes are deleted for good.".into());
            if plan.volumes.is_none() {
                warnings.push("What is in it could not be read.".into());
            }
            if !plan.can_keep_data {
                warnings.push("Its data is not on a disk of its own, so it cannot be kept.".into());
            }
        }
        let stops = plan.running.map(|running| {
            let items = running.into_iter().map(|item| PlanItem {
                id: item.id,
                name: item.name,
            });
            items.collect()
        });
        Self {
            title,
            stops,
            volumes: plan.volumes.map(|volumes| volumes.count),
            volumes_bytes: plan.volumes.and_then(|volumes| volumes.size),
            deletes_data,
            warnings,
            confirm: (!deletes_data).then_some(plan.token),
        }
    }
}

impl Text for ProfilePlan {
    fn text(&self, style: &Style) -> String {
        let mut text = format!("{}\n", self.title);
        if let Some(stops) = self.stops.as_ref().filter(|stops| !stops.is_empty()) {
            text.push_str("Containers that stop:\n");
            for item in stops {
                text.push_str(&format!("  {}\n", item.name));
            }
        }
        if let Some(count) = self.volumes {
            text.push_str(&format!("Volumes: {count}\n"));
        }
        for warning in &self.warnings {
            let label = style.paint(Color::Warn, "Warning:");
            text.push_str(&format!("{label} {warning}\n"));
        }
        if let Some(token) = self.confirm.as_ref().filter(|_| !style.terminal) {
            text.push_str(&format!("Token: {token}\n"));
        }
        text
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Tools {
    tools: Vec<ToolLine>,
    homebrew: bool,
    /// What installs the missing ones.
    command: Option<String>,
}

#[derive(Debug, Serialize)]
struct ToolLine {
    name: &'static str,
    purpose: &'static str,
    /// `found`, `missing` or `failed`.
    state: &'static str,
    version: Option<String>,
    error: Option<Failure>,
}

impl From<&engine::Tools> for Tools {
    fn from(tools: &engine::Tools) -> Self {
        use engine::ToolState;
        let line = |(tool, state): &(engine::Tool, ToolState)| {
            let (state, version, error) = match state {
                ToolState::Found { version } => ("found", Some(version.clone()), None),
                ToolState::Missing => ("missing", None, None),
                ToolState::Failed(error) => ("failed", None, Some(error.clone().into())),
            };
            ToolLine {
                name: tool.formula(),
                purpose: tool.purpose(),
                state,
                version,
                error,
            }
        };
        Self {
            tools: tools.states.iter().map(line).collect(),
            homebrew: tools.has_homebrew,
            command: tools.install_command(),
        }
    }
}

impl Text for Tools {
    fn text(&self, style: &Style) -> String {
        let rows: Vec<_> = self
            .tools
            .iter()
            .map(|tool| {
                let (color, state) = match (&tool.version, tool.state) {
                    (Some(version), _) => (Color::Good, version.clone()),
                    (None, "failed") => (Color::Warn, "does not work".to_owned()),
                    (None, _) => (Color::Warn, "not installed".to_owned()),
                };
                vec![
                    (Color::None, tool.name.to_owned()),
                    (color, state),
                    (Color::None, tool.purpose.to_owned()),
                ]
            })
            .collect();
        let mut text = table(style, &["TOOL", "VERSION", "FOR"], &rows);
        if let Some(command) = &self.command {
            let how = if self.homebrew {
                format!("Install with: {command}\n")
            } else {
                "First install Homebrew from https://brew.sh\n".to_owned()
            };
            text.push_str(&how);
        }
        text
    }
}

/// In steps of 1024, as the profile's sizes are.
fn bytes(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..MB => format!("{} KB", bytes >> 10),
        _ if bytes >> 30 == 0 => format!("{} MB", bytes >> 20),
        _ => format!("{}.{} GB", bytes >> 30, ((bytes % (1 << 30)) * 10) >> 30),
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Resources {
    #[serde(skip)]
    kind: engine::ResourceKind,
    items: Vec<ResourceLine>,
}

#[derive(Debug, Serialize)]
struct ResourceLine {
    id: String,
    name: String,
    /// All names of an image.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    /// `null` when it belongs to none, or to several.
    project: Option<String>,
    shared: bool,
    /// `in_use`, `unused`, `rebuildable`, `likely_data` or `unknown`.
    status: &'static str,
    /// Whether it can be removed without typing its name.
    removable: bool,
    likely_data: bool,
    /// The names of containers, also of stopped ones.
    used_by: Vec<String>,
    /// `null` when it is not known. Networks have none.
    size_bytes: Option<u64>,
    created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<String>,
    /// Of a volume, inside Colima's machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    subnets: Vec<String>,
}

impl Resources {
    pub(crate) fn new(kind: engine::ResourceKind, all: Vec<engine::Resource>) -> Self {
        let line = |one: engine::Resource| ResourceLine {
            shared: one.owner == engine::Owner::Shared,
            project: match one.owner {
                engine::Owner::Project(name) => Some(name),
                engine::Owner::Shared | engine::Owner::Nobody => None,
            },
            status: crate::resources::status_word(one.status),
            removable: one.status.in_bulk(),
            likely_data: one.likely_data,
            used_by: one.used_by.into_iter().map(|user| user.name).collect(),
            size_bytes: one.size,
            created_at: one.created_at.and_then(rfc3339),
            driver: one.driver,
            folder: one.folder,
            subnets: one.subnets,
            id: one.id,
            name: one.name,
            tags: one.tags,
        };
        Self {
            kind,
            items: all.into_iter().map(line).collect(),
        }
    }
}

impl Text for Resources {
    fn text(&self, style: &Style) -> String {
        if self.items.is_empty() {
            return format!("No {}s\n", self.kind.word());
        }
        let has_size = self.items.iter().any(|item| item.size_bytes.is_some());
        let mut head = vec!["STATUS", "PROJECT", "USED BY"];
        if has_size {
            head.push("SIZE");
        }
        head.push("NAME");
        let rows: Vec<_> = self
            .items
            .iter()
            .map(|item| {
                let color = match item.status {
                    "in_use" => Color::Good,
                    "likely_data" | "unknown" => Color::Warn,
                    _ => Color::None,
                };
                let project = match &item.project {
                    Some(project) => project.clone(),
                    None if item.shared => "(shared)".into(),
                    None => "-".into(),
                };
                let used = match &item.used_by[..] {
                    [] => "-".into(),
                    [one] => one.clone(),
                    several => format!("{} containers", several.len()),
                };
                let mut row = vec![
                    (color, item.status.replace('_', " ")),
                    (Color::None, project),
                    (Color::None, used),
                ];
                if has_size {
                    let size = item.size_bytes.map_or_else(|| "-".into(), bytes);
                    row.push((Color::None, size));
                }
                row.push((Color::None, item.name.clone()));
                row
            })
            .collect();
        table(style, &head, &rows)
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Disk {
    disk_bytes: u64,
    /// The sum of the parts.
    used_bytes: u64,
    /// The profile has no disk of its own for data, so `other` includes Linux.
    includes_linux: bool,
    stopped_containers: usize,
    parts: Vec<DiskLine>,
}

#[derive(Debug, Serialize)]
struct DiskLine {
    /// `images`, `volumes`, `build_cache`, `containers` or `other`. The last one is left out when
    /// the disk itself could not be read.
    kind: &'static str,
    size_bytes: u64,
    count: Option<usize>,
    /// What can be removed without typing a name, at least. Only for images and volumes.
    removable_bytes: Option<u64>,
}

impl Disk {
    pub(crate) fn new(disk: &engine::DiskUse) -> Self {
        let line = |row: &engine::DiskRow| DiskLine {
            kind: match row.part {
                engine::DiskPart::Images => "images",
                engine::DiskPart::Volumes => "volumes",
                engine::DiskPart::BuildCache => "build_cache",
                engine::DiskPart::Containers => "containers",
                engine::DiskPart::Other => "other",
            },
            size_bytes: row.size,
            count: (row.part != engine::DiskPart::Other).then_some(row.count),
            removable_bytes: row.removable,
        };
        Self {
            disk_bytes: disk.disk,
            used_bytes: disk.total(),
            includes_linux: disk.with_linux,
            stopped_containers: disk.stopped_containers,
            parts: disk.rows.iter().map(line).collect(),
        }
    }
}

impl Text for Disk {
    fn text(&self, style: &Style) -> String {
        let none = || "-".to_owned();
        let rows: Vec<_> = self
            .parts
            .iter()
            .map(|part| {
                let count = part.count.map_or_else(none, |count| count.to_string());
                vec![
                    (Color::None, part.kind.replace('_', " ")),
                    (Color::None, bytes(part.size_bytes)),
                    (Color::None, count),
                    (Color::None, part.removable_bytes.map_or_else(none, bytes)),
                ]
            })
            .collect();
        let mut text = table(style, &["KIND", "SIZE", "COUNT", "REMOVABLE"], &rows);
        let (used, disk) = (bytes(self.used_bytes), bytes(self.disk_bytes));
        text.push_str(&format!("\n{used} of {disk}\n"));
        text
    }
}
