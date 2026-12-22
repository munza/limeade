use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Duration,
};

use bollard::{
    API_DEFAULT_VERSION, Docker,
    container::LogOutput,
    models::{
        ContainerInspectResponse, ContainerSummary, ContainerSummaryHealthStatusEnum,
        ContainerSummaryStateEnum, EventMessage, EventMessageTypeEnum, MountPoint, PortSummary,
        PortSummaryTypeEnum,
    },
    query_parameters::{ListContainersOptionsBuilder, LogsOptionsBuilder},
};
use futures_util::{Stream, StreamExt, stream};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    Compose, Container, ContainerDetails, ContainerState, EngineError, ErrorCode, Health,
    LogRequest, LogStream, Logs, Loop, Mount, MountKind, Port, Secret, Variable, logs::LineBuffer,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const LOGS_TIMEOUT: Duration = Duration::from_secs(30);
/// Upper limit for bollard's own timeout. Ours are shorter.
const CLIENT_TIMEOUT_SECS: u64 = 120;
const PARALLEL_INSPECTS: usize = 16;

#[derive(Debug, Clone)]
pub(crate) struct Connection {
    docker: Docker,
}

/// Details that the container list leaves out.
#[derive(Debug, Clone, Copy, Default)]
struct Details {
    exit_code: Option<i64>,
    started_at: Option<OffsetDateTime>,
    finished_at: Option<OffsetDateTime>,
    restarts: i64,
}

/// Inspect results, so that a change to one container does not inspect all of them again. An entry
/// is dropped when Docker reports anything about its container.
#[derive(Debug, Default)]
pub(crate) struct DetailsCache(HashMap<String, (ContainerState, Details)>);

impl DetailsCache {
    pub(crate) fn forget(&mut self, id: &str) {
        self.0.remove(id);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// A container before its loop status is known.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub(crate) container: Container,
    pub(crate) restarts: i64,
}

impl Connection {
    pub(crate) async fn open(socket: &Path) -> Result<Self, EngineError> {
        let connect = async {
            Docker::connect_with_unix(
                &socket.to_string_lossy(),
                CLIENT_TIMEOUT_SECS,
                API_DEFAULT_VERSION,
            )?
            .negotiate_version()
            .await
        };
        match tokio::time::timeout(CONNECT_TIMEOUT, connect).await {
            Ok(Ok(docker)) => Ok(Self { docker }),
            Ok(Err(error)) => Err(unreachable(error.to_string())),
            Err(_elapsed) => Err(no_answer(CONNECT_TIMEOUT)),
        }
    }

    pub(crate) async fn ping(&self, timeout: Duration) -> Result<(), EngineError> {
        match tokio::time::timeout(timeout, self.docker.ping()).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(unreachable(error.to_string())),
            Err(_elapsed) => Err(no_answer(timeout)),
        }
    }

    /// The request is sent when the stream is first polled, not here.
    pub(crate) fn events(
        &self,
    ) -> impl Stream<Item = Result<EventMessage, bollard::errors::Error>> + use<> {
        self.docker.events(None)
    }

    pub(crate) async fn containers(
        &self,
        cache: &mut DetailsCache,
    ) -> Result<Vec<Listed>, EngineError> {
        tokio::time::timeout(LIST_TIMEOUT, self.read_containers(cache))
            .await
            .unwrap_or_else(|_elapsed| Err(no_answer(LIST_TIMEOUT)))
    }

    pub(crate) async fn details(&self, id: &str) -> Result<ContainerDetails, EngineError> {
        let inspect = self.docker.inspect_container(id, None);
        let inspected = tokio::time::timeout(LIST_TIMEOUT, inspect)
            .await
            .map_err(|_elapsed| no_answer(LIST_TIMEOUT))?
            .map_err(|error| failed("The container could not be read", &error))?;
        let config = inspected.config.unwrap_or_default();
        let mut environment: Vec<Variable> = config
            .env
            .unwrap_or_default()
            .iter()
            .map(|variable| {
                let (name, value) = variable.split_once('=').unwrap_or((variable, ""));
                Variable {
                    name: name.to_owned(),
                    value: Secret::new(value),
                }
            })
            .collect();
        environment.sort_by(|a, b| a.name.cmp(&b.name));
        let policy = inspected.host_config.and_then(|host| host.restart_policy);
        Ok(ContainerDetails {
            environment,
            command: inspected
                .path
                .into_iter()
                .chain(inspected.args.unwrap_or_default())
                .collect(),
            restart_policy: policy
                .and_then(|policy| policy.name)
                .map(|name| name.to_string())
                .filter(|name| !name.is_empty()),
            restart_count: inspected.restart_count.unwrap_or(0),
        })
    }

    pub(crate) async fn logs(
        &self,
        id: &str,
        request: LogRequest,
        now: OffsetDateTime,
    ) -> Result<Logs, EngineError> {
        // One more than asked, to know whether there were more.
        let tail = request.tail.saturating_add(1).to_string();
        let mut options = LogsOptionsBuilder::new()
            .stdout(true)
            .stderr(true)
            .timestamps(true)
            .tail(&tail);
        if let Some(since) = request.since {
            let from = (now - since).unix_timestamp().max(0);
            options = options.since(i32::try_from(from).unwrap_or(i32::MAX));
        }
        let read = async {
            let mut buffer = LineBuffer::new(request.tail);
            let mut pieces = std::pin::pin!(self.docker.logs(id, Some(options.build())));
            while let Some(piece) = pieces.next().await {
                match piece {
                    Ok(LogOutput::StdErr { message }) => buffer.push(LogStream::Stderr, &message),
                    Ok(
                        LogOutput::StdOut { message }
                        | LogOutput::Console { message }
                        | LogOutput::StdIn { message },
                    ) => buffer.push(LogStream::Stdout, &message),
                    Err(error) => return Err(failed("The logs could not be read", &error)),
                }
            }
            Ok(buffer.into_logs())
        };
        tokio::time::timeout(LOGS_TIMEOUT, read)
            .await
            .unwrap_or_else(|_elapsed| Err(no_answer(LOGS_TIMEOUT)))
    }

    async fn read_containers(&self, cache: &mut DetailsCache) -> Result<Vec<Listed>, EngineError> {
        let options = ListContainersOptionsBuilder::new().all(true).build();
        let summaries = self
            .docker
            .list_containers(Some(options))
            .await
            .map_err(|error| {
                EngineError::new(
                    ErrorCode::DockerFailed,
                    "The containers could not be listed",
                )
                .cause(error.to_string())
            })?;
        let mut listed: Vec<Listed> = summaries
            .into_iter()
            .filter_map(container)
            .map(|container| Listed {
                container,
                restarts: 0,
            })
            .collect();

        let ids: HashSet<&str> = listed
            .iter()
            .map(|item| item.container.id.as_str())
            .collect();
        cache.0.retain(|id, _| ids.contains(id.as_str()));
        let missing: Vec<(String, ContainerState)> = listed
            .iter()
            .map(|item| (item.container.id.clone(), item.container.state))
            .filter(|(id, state)| cache.0.get(id).is_none_or(|(cached, _)| cached != state))
            .collect();
        let fresh: Vec<_> = stream::iter(missing)
            .map(|(id, state)| async move {
                let inspected = self.docker.inspect_container(&id, None).await;
                (id, state, inspected)
            })
            .buffer_unordered(PARALLEL_INSPECTS)
            .collect()
            .await;
        for (id, state, inspected) in fresh {
            match inspected {
                Ok(inspected) => {
                    cache.0.insert(id, (state, details(&inspected)));
                }
                // Usually removed since the list was read; an event will trigger a new list.
                Err(error) => {
                    cache.forget(&id);
                    tracing::debug!(%id, %error, "inspect failed");
                }
            }
        }

        for item in &mut listed {
            let details = cache
                .0
                .get(&item.container.id)
                .map_or_else(Details::default, |(_, d)| *d);
            item.restarts = details.restarts;
            item.container.started_at = details.started_at;
            item.container.finished_at = details.finished_at;
            if has_exited(item.container.state) {
                item.container.exit_code = details.exit_code;
            }
        }
        listed.sort_by(|a, b| {
            (&a.container.name, &a.container.id).cmp(&(&b.container.name, &b.container.id))
        });
        Ok(listed)
    }
}

/// What an event means for us, or `None` if it changes nothing we show.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Change<'a> {
    Container {
        id: &'a str,
        action: &'a str,
    },
    /// A network was connected, for example.
    Other,
}

pub(crate) fn change(event: &EventMessage) -> Option<Change<'_>> {
    let action = event.action.as_deref()?;
    let id = event.actor.as_ref().and_then(|actor| actor.id.as_deref());
    match event.typ? {
        EventMessageTypeEnum::CONTAINER => {
            // Every health check sends 3 `exec_*` events: most of the traffic, and no change.
            let noise = [
                "exec_", "top", "attach", "detach", "resize", "archive-", "copy", "export",
            ];
            if noise.iter().any(|prefix| action.starts_with(prefix)) {
                return None;
            }
            Some(id.map_or(Change::Other, |id| Change::Container { id, action }))
        }
        EventMessageTypeEnum::NETWORK => Some(Change::Other),
        _ => None,
    }
}

fn failed(what: &str, error: &bollard::errors::Error) -> EngineError {
    let code = match error {
        bollard::errors::Error::DockerResponseServerError {
            status_code: 404, ..
        } => ErrorCode::NoSuchContainer,
        _ => ErrorCode::DockerFailed,
    };
    EngineError::new(code, what).cause(error.to_string())
}

fn unreachable(cause: String) -> EngineError {
    EngineError::new(ErrorCode::DockerUnreachable, "Docker does not answer")
        .cause(cause)
        .fix("Restart the Colima profile if this goes on")
}

fn no_answer(after: Duration) -> EngineError {
    unreachable(format!("No answer in {} s", after.as_secs()))
}

fn has_exited(state: ContainerState) -> bool {
    use ContainerState::{Dead, Exited, Restarting};
    matches!(state, Exited | Dead | Restarting)
}

fn details(inspected: &ContainerInspectResponse) -> Details {
    let state = inspected.state.as_ref();
    let time = |value: Option<&String>| {
        // Docker writes "never" as year 1.
        value
            .and_then(|text| OffsetDateTime::parse(text, &Rfc3339).ok())
            .filter(|at| at.year() > 1)
    };
    Details {
        exit_code: state.and_then(|state| state.exit_code),
        started_at: time(state.and_then(|state| state.started_at.as_ref())),
        finished_at: time(state.and_then(|state| state.finished_at.as_ref())),
        restarts: inspected.restart_count.unwrap_or(0),
    }
}

fn container(summary: ContainerSummary) -> Option<Container> {
    let id = summary.id?;
    let labels = summary.labels.unwrap_or_default();
    let label = |name: &str| {
        labels
            .get(&format!("com.docker.compose.{name}"))
            .filter(|value| !value.is_empty())
            .cloned()
    };
    let paths = |name: &str| -> Vec<_> {
        label(name)
            .map(|value| value.split(',').map(Into::into).collect())
            .unwrap_or_default()
    };
    let state = state(summary.state);
    let names = summary.names.unwrap_or_default();
    // Old-style links add names such as `/web/db`.
    let name = names
        .iter()
        .map(|name| name.trim_start_matches('/'))
        .find(|name| !name.contains('/'))
        .map_or_else(|| id.chars().take(12).collect(), str::to_owned);
    let mut networks: Vec<String> = summary
        .network_settings
        .and_then(|settings| settings.networks)
        .map(|networks| networks.into_keys().collect())
        .unwrap_or_default();
    networks.sort();
    let mut ports: Vec<Port> = summary
        .ports
        .unwrap_or_default()
        .into_iter()
        .map(port)
        .collect();
    // The same port is listed once for IPv4 and once for IPv6.
    ports.sort();
    ports.dedup();
    let project = label("project");

    Some(Container {
        service: label("service"),
        compose: project.is_some().then(|| Compose {
            config_files: paths("project.config_files"),
            working_dir: label("project.working_dir").map(Into::into),
            environment_files: paths("project.environment_file"),
        }),
        project,
        name,
        image: summary.image.unwrap_or_default(),
        image_id: summary.image_id.unwrap_or_default(),
        state,
        health: matches!(state, ContainerState::Running | ContainerState::Paused)
            .then(|| {
                summary
                    .health
                    .and_then(|health| self::health(health.status))
            })
            .flatten(),
        looping: Loop::No,
        exit_code: None,
        started_at: None,
        finished_at: None,
        ports,
        mounts: summary
            .mounts
            .unwrap_or_default()
            .into_iter()
            .map(mount)
            .collect(),
        networks,
        id,
    })
}

fn state(state: Option<ContainerSummaryStateEnum>) -> ContainerState {
    use ContainerSummaryStateEnum as Docker;
    match state {
        Some(Docker::CREATED) => ContainerState::Created,
        Some(Docker::RUNNING) => ContainerState::Running,
        Some(Docker::PAUSED) => ContainerState::Paused,
        Some(Docker::RESTARTING) => ContainerState::Restarting,
        Some(Docker::STOPPING) => ContainerState::Stopping,
        Some(Docker::EXITED | Docker::STOPPED) => ContainerState::Exited,
        Some(Docker::REMOVING) => ContainerState::Removing,
        Some(Docker::DEAD) => ContainerState::Dead,
        Some(Docker::EMPTY) | None => ContainerState::Unknown,
    }
}

fn health(status: Option<ContainerSummaryHealthStatusEnum>) -> Option<Health> {
    match status? {
        ContainerSummaryHealthStatusEnum::STARTING => Some(Health::Starting),
        ContainerSummaryHealthStatusEnum::HEALTHY => Some(Health::Healthy),
        ContainerSummaryHealthStatusEnum::UNHEALTHY => Some(Health::Unhealthy),
        ContainerSummaryHealthStatusEnum::EMPTY | ContainerSummaryHealthStatusEnum::NONE => None,
    }
}

#[expect(clippy::needless_pass_by_value, reason = "used as a function in `map`")]
fn port(port: PortSummary) -> Port {
    Port {
        private: port.private_port,
        public: port.public_port,
        protocol: match port.typ {
            Some(PortSummaryTypeEnum::UDP) => "udp",
            Some(PortSummaryTypeEnum::SCTP) => "sctp",
            _ => "tcp",
        },
    }
}

fn mount(mount: MountPoint) -> Mount {
    Mount {
        kind: match mount.typ.as_deref() {
            Some("volume") => MountKind::Volume,
            Some("bind") => MountKind::Bind,
            _ => MountKind::Other,
        },
        name: mount.name.filter(|name| !name.is_empty()),
        source: mount.source.unwrap_or_default(),
        destination: mount.destination.unwrap_or_default(),
        writable: mount.rw.unwrap_or(true),
    }
}
