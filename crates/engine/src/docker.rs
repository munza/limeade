use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    pin::pin,
    time::Duration,
};

use bollard::{
    API_DEFAULT_VERSION, Docker,
    container::LogOutput,
    models::{
        ContainerInspectResponse, ContainerStatsResponse, ContainerSummary,
        ContainerSummaryHealthStatusEnum, ContainerSummaryStateEnum, EventMessage,
        EventMessageTypeEnum, ImageSummary, MountPoint, Network, PortSummary, PortSummaryTypeEnum,
        Volume,
    },
    query_parameters::{
        DataUsageOptionsBuilder, ListContainersOptionsBuilder, ListImagesOptions,
        ListVolumesOptions, LogsOptionsBuilder, RemoveContainerOptionsBuilder,
        RemoveImageOptionsBuilder, RemoveVolumeOptionsBuilder, StatsOptionsBuilder,
        WaitContainerOptionsBuilder,
    },
};
use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    Compose, Container, ContainerDetails, ContainerState, EngineError, ErrorCode, Health,
    LogRequest, LogStream, Logs, Loop, Mount, MountKind, Port, Secret, Target, Variable, Volumes,
    disk::{self, Usage},
    logs::LineBuffer,
    resources::Raw,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const LOGS_TIMEOUT: Duration = Duration::from_secs(30);
const ACTION_TIMEOUT: Duration = Duration::from_secs(60);
/// Docker's own, for a container that sets none.
const DEFAULT_STOP_TIME: Duration = Duration::from_secs(10);
const STOP_MARGIN: Duration = Duration::from_secs(5);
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

    pub(crate) async fn start(&self, target: &Target) -> Result<(), EngineError> {
        let start = self.docker.start_container(&target.id, None);
        act(ACTION_TIMEOUT, start)
            .await
            .map(|_| ())
            .map_err(|problem| problem.into_error(&target.name, "did not start"))
    }

    pub(crate) async fn restart(&self, target: &Target) -> Result<(), EngineError> {
        let limit = self.stop_limit(&target.id).await + ACTION_TIMEOUT;
        let docker = self.docker.clone().with_timeout(limit * 2);
        act(limit, docker.restart_container(&target.id, None))
            .await
            .map_err(|problem| problem.into_error(&target.name, "did not restart"))
    }

    /// Gives the container its own time to end, which Docker keeps to.
    pub(crate) async fn stop(&self, target: &Target) -> Result<(), EngineError> {
        let limit = self.stop_limit(&target.id).await;
        let docker = self.docker.clone().with_timeout(limit * 2);
        act(limit, docker.stop_container(&target.id, None))
            .await
            .map(|_| ())
            .map_err(|problem| problem.into_error(&target.name, "did not stop"))
    }

    /// Docker answers before the container has ended, so this waits for that.
    pub(crate) async fn kill(&self, target: &Target) -> Result<(), EngineError> {
        let into_error = |problem: Problem| problem.into_error(&target.name, "did not stop");
        act(ACTION_TIMEOUT, self.docker.kill_container(&target.id, None))
            .await
            .map_err(into_error)?;
        match self.exit_within(target, DEFAULT_STOP_TIME).await {
            Some(_) => Ok(()),
            None => Err(into_error(Problem::TooLong(DEFAULT_STOP_TIME))),
        }
    }

    /// Never with `force`, and never with its volumes.
    pub(crate) async fn remove(&self, target: &Target) -> Result<(), EngineError> {
        let options = RemoveContainerOptionsBuilder::new()
            .v(false)
            .force(false)
            .build();
        let remove = self.docker.remove_container(&target.id, Some(options));
        act(ACTION_TIMEOUT, remove)
            .await
            .map_err(|problem| problem.into_error(&target.name, "was not removed"))
    }

    /// The exit code, if the container ends within this time.
    pub(crate) async fn exit_within(&self, target: &Target, time: Duration) -> Option<i64> {
        let options = WaitContainerOptionsBuilder::new()
            .condition("not-running")
            .build();
        let mut exits = pin!(self.docker.wait_container(&target.id, Some(options)));
        match tokio::time::timeout(time, exits.next()).await {
            Ok(Some(Ok(exit))) => Some(exit.status_code),
            Ok(Some(Err(bollard::errors::Error::DockerContainerWaitError { code, .. }))) => {
                Some(code)
            }
            // Still running, or not known. The next list tells.
            _ => None,
        }
    }

    /// How long a stop may take: the container's own time, and some for Docker.
    async fn stop_limit(&self, id: &str) -> Duration {
        let inspect = self.docker.inspect_container(id, None);
        let own = match tokio::time::timeout(LIST_TIMEOUT, inspect).await {
            Ok(Ok(inspected)) => inspected.config.and_then(|config| config.stop_timeout),
            _ => None,
        };
        // Negative means forever, which is too long to say nothing.
        let own = own.map_or(DEFAULT_STOP_TIME, |seconds| {
            u64::try_from(seconds).map_or(ACTION_TIMEOUT, Duration::from_secs)
        });
        own + STOP_MARGIN
    }

    pub(crate) async fn list_volumes(&self) -> Result<Vec<Raw>, EngineError> {
        let list = self.docker.list_volumes(None::<ListVolumesOptions>);
        let answer = listed("The volumes could not be read", list).await?;
        let raw = |volume: Volume| Raw {
            unnamed: is_unnamed(&volume.name, &volume.labels),
            project: project(&volume.labels),
            created_at: volume.created_at,
            driver: Some(volume.driver),
            folder: Some(volume.mountpoint),
            id: volume.name,
            ..Raw::default()
        };
        Ok(answer
            .volumes
            .unwrap_or_default()
            .into_iter()
            .map(raw)
            .collect())
    }

    pub(crate) async fn list_images(&self) -> Result<Vec<Raw>, EngineError> {
        let list = self.docker.list_images(None::<ListImagesOptions>);
        let answer = listed("The images could not be read", list).await?;
        let raw = |image: ImageSummary| Raw {
            project: project(&image.labels),
            size: u64::try_from(image.size).ok(),
            created_at: OffsetDateTime::from_unix_timestamp(image.created).ok(),
            // Older versions of Docker write a missing name like this.
            tags: image
                .repo_tags
                .into_iter()
                .filter(|tag| tag != "<none>:<none>")
                .collect(),
            id: image.id,
            ..Raw::default()
        };
        Ok(answer.into_iter().map(raw).collect())
    }

    pub(crate) async fn list_networks(&self) -> Result<Vec<Raw>, EngineError> {
        let list = self.docker.list_networks(None);
        let answer = listed("The networks could not be read", list).await?;
        let raw = |network: Network| Raw {
            id: network.id.unwrap_or_default(),
            tags: network.name.into_iter().collect(),
            project: project(&network.labels.unwrap_or_default()),
            created_at: network.created,
            driver: network.driver,
            subnets: network
                .ipam
                .and_then(|ipam| ipam.config)
                .into_iter()
                .flatten()
                .filter_map(|config| config.subnet)
                .collect(),
            ..Raw::default()
        };
        Ok(answer.into_iter().map(raw).collect())
    }

    /// Never with `force`. Docker refuses one that is in use.
    pub(crate) async fn remove_volume(&self, id: &str, name: &str) -> Result<(), EngineError> {
        let options = RemoveVolumeOptionsBuilder::new().force(false).build();
        act(ACTION_TIMEOUT, self.docker.remove_volume(id, Some(options)))
            .await
            .map_err(|problem| problem.into_error(name, "was not removed"))
    }

    /// Never with `force`, and never with its parents, which nobody agreed to.
    pub(crate) async fn remove_image(&self, id: &str, name: &str) -> Result<(), EngineError> {
        let options = RemoveImageOptionsBuilder::new()
            .force(false)
            .noprune(true)
            .build();
        let remove = self.docker.remove_image(id, Some(options), None);
        act(ACTION_TIMEOUT, remove)
            .await
            .map(drop)
            .map_err(|problem| problem.into_error(name, "was not removed"))
    }

    pub(crate) async fn remove_network(&self, id: &str, name: &str) -> Result<(), EngineError> {
        act(ACTION_TIMEOUT, self.docker.remove_network(id))
            .await
            .map_err(|problem| problem.into_error(name, "was not removed"))
    }

    /// By name. Docker walks through every file, so this can take long.
    pub(crate) async fn volume_sizes(&self) -> Result<BTreeMap<String, u64>, EngineError> {
        let options = DataUsageOptionsBuilder::new().verbose(true).build();
        // The library cannot encode its own `type` option. Without it, Docker counts everything.
        let docker = self.docker.clone().with_request_modifier(|mut request| {
            if let Ok(uri) = format!("{}&type=volume", request.uri()).parse() {
                *request.uri_mut() = uri;
            }
            request
        });
        let usage = tokio::time::timeout(ACTION_TIMEOUT, docker.df(Some(options)))
            .await
            .map_err(|_elapsed| no_answer(ACTION_TIMEOUT))?
            .map_err(|error| failed("The sizes could not be read", &error))?;
        let items = usage.volume_usage.and_then(|volumes| volumes.items);
        Ok(disk::volume_sizes(items.unwrap_or_default()))
    }

    /// Everything that Docker counts. Takes even longer than the volumes alone.
    pub(crate) async fn usage(&self) -> Result<Usage, EngineError> {
        let options = DataUsageOptionsBuilder::new().verbose(true).build();
        let usage = tokio::time::timeout(ACTION_TIMEOUT, self.docker.df(Some(options)))
            .await
            .map_err(|_elapsed| no_answer(ACTION_TIMEOUT))?
            .map_err(|error| failed("The disk use could not be read", &error))?;
        Usage::new(usage).ok_or_else(disk::too_old)
    }

    /// The volumes that Docker made because nobody named one.
    pub(crate) async fn unnamed_volumes(&self) -> Result<HashSet<String>, EngineError> {
        let list = self.docker.list_volumes(None::<ListVolumesOptions>);
        let answer = tokio::time::timeout(LIST_TIMEOUT, list)
            .await
            .map_err(|_elapsed| no_answer(LIST_TIMEOUT))?
            .map_err(|error| failed("The volumes could not be read", &error))?;
        Ok(answer
            .volumes
            .unwrap_or_default()
            .into_iter()
            .filter(|volume| is_unnamed(&volume.name, &volume.labels))
            .map(|volume| volume.name)
            .collect())
    }

    /// How many volumes there are, and their size.
    pub(crate) async fn volumes(&self) -> Result<Volumes, EngineError> {
        let (list, sizes) = tokio::join!(self.list_volumes(), self.volume_sizes());
        Ok(Volumes {
            count: list?.len(),
            size: sizes.ok().map(|sizes| sizes.values().sum()),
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
                let (stream, bytes) = log_piece(piece)?;
                buffer.push(stream, &bytes);
            }
            Ok(buffer.into_logs())
        };
        tokio::time::timeout(LOGS_TIMEOUT, read)
            .await
            .unwrap_or_else(|_elapsed| Err(no_answer(LOGS_TIMEOUT)))
    }

    /// Pieces of a log as they come. With `since`, lines of that same second come again.
    pub(crate) fn follow_logs(
        &self,
        id: &str,
        tail: Option<usize>,
        since: Option<OffsetDateTime>,
    ) -> impl Stream<Item = Result<(LogStream, Bytes), EngineError>> + use<> {
        let tail = tail.map_or_else(|| "all".to_owned(), |tail| tail.to_string());
        let mut options = LogsOptionsBuilder::new()
            .follow(true)
            .stdout(true)
            .stderr(true)
            .timestamps(true)
            .tail(&tail);
        if let Some(since) = since {
            options = options.since(i32::try_from(since.unix_timestamp()).unwrap_or(i32::MAX));
        }
        self.docker.logs(id, Some(options.build())).map(log_piece)
    }

    /// Whether a container runs, and since when.
    pub(crate) async fn run(&self, id: &str) -> Result<Run, EngineError> {
        let inspect = self.docker.inspect_container(id, None);
        let inspected = tokio::time::timeout(LIST_TIMEOUT, inspect)
            .await
            .map_err(|_elapsed| no_answer(LIST_TIMEOUT))?
            .map_err(|error| failed("The container could not be read", &error))?;
        let Details {
            exit_code,
            started_at,
            finished_at,
            ..
        } = details(&inspected);
        let state = inspected.state.unwrap_or_default();
        let restarting = state.restarting.unwrap_or(false);
        Ok(Run {
            // Docker calls a container that waits for its next start running too.
            running: state.running.unwrap_or(false) && !restarting,
            restarting,
            started_at,
            finished_at,
            exit_code,
        })
    }

    pub(crate) fn stats(
        &self,
        id: &str,
    ) -> impl Stream<Item = Result<ContainerStatsResponse, bollard::errors::Error>> + use<> {
        let options = StatsOptionsBuilder::new().stream(true).build();
        self.docker.stats(id, Some(options))
    }

    /// The counters of this moment only, which Docker gives at once.
    pub(crate) async fn stats_now(&self, id: &str) -> Option<ContainerStatsResponse> {
        let options = StatsOptionsBuilder::new()
            .stream(false)
            .one_shot(true)
            .build();
        let mut answers = pin!(self.docker.stats(id, Some(options)));
        let answer = tokio::time::timeout(LIST_TIMEOUT, answers.next()).await;
        answer.ok().flatten()?.ok()
    }

    /// Without what takes a request per container, such as exit codes. Sorted by name.
    pub(crate) async fn containers_in_brief(&self) -> Result<Vec<Container>, EngineError> {
        let mut containers = tokio::time::timeout(LIST_TIMEOUT, self.read_summaries())
            .await
            .unwrap_or_else(|_elapsed| Err(no_answer(LIST_TIMEOUT)))?;
        containers.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        Ok(containers)
    }

    async fn read_summaries(&self) -> Result<Vec<Container>, EngineError> {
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
        Ok(summaries.into_iter().filter_map(container).collect())
    }

    async fn read_containers(&self, cache: &mut DetailsCache) -> Result<Vec<Listed>, EngineError> {
        let mut listed: Vec<Listed> = self
            .read_summaries()
            .await?
            .into_iter()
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

async fn listed<T>(
    what: &str,
    list: impl Future<Output = Result<T, bollard::errors::Error>>,
) -> Result<T, EngineError> {
    tokio::time::timeout(LIST_TIMEOUT, list)
        .await
        .map_err(|_elapsed| no_answer(LIST_TIMEOUT))?
        .map_err(|error| failed(what, &error))
}

fn project(labels: &HashMap<String, String>) -> Option<String> {
    let project = labels.get("com.docker.compose.project");
    project.filter(|name| !name.is_empty()).cloned()
}

/// One run of a container.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    pub(crate) running: bool,
    pub(crate) restarting: bool,
    pub(crate) started_at: Option<OffsetDateTime>,
    pub(crate) finished_at: Option<OffsetDateTime>,
    pub(crate) exit_code: Option<i64>,
}

fn log_piece(
    piece: Result<LogOutput, bollard::errors::Error>,
) -> Result<(LogStream, Bytes), EngineError> {
    match piece {
        Ok(LogOutput::StdErr { message }) => Ok((LogStream::Stderr, message)),
        Ok(
            LogOutput::StdOut { message }
            | LogOutput::Console { message }
            | LogOutput::StdIn { message },
        ) => Ok((LogStream::Stdout, message)),
        Err(error) => Err(failed("The logs could not be read", &error)),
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
    /// Only a list of volumes or images is out of date.
    Resources,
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
        // A mount or a push changes no list.
        EventMessageTypeEnum::VOLUME => {
            matches!(action, "create" | "destroy").then_some(Change::Resources)
        }
        EventMessageTypeEnum::IMAGE => {
            (!matches!(action, "push" | "save")).then_some(Change::Resources)
        }
        _ => None,
    }
}

/// Docker before version 23 did not label them, but gave them a name of 64 hex digits too.
fn is_unnamed(name: &str, labels: &HashMap<String, String>) -> bool {
    labels.contains_key("com.docker.volume.anonymous")
        || (name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Why an action did not work.
enum Problem {
    TooLong(Duration),
    Docker(bollard::errors::Error),
}

async fn act<T>(
    limit: Duration,
    action: impl Future<Output = Result<T, bollard::errors::Error>>,
) -> Result<T, Problem> {
    match tokio::time::timeout(limit, action).await {
        Ok(result) => result.map_err(Problem::Docker),
        Err(_elapsed) => Err(Problem::TooLong(limit)),
    }
}

impl Problem {
    fn into_error(self, name: &str, what: &str) -> EngineError {
        let error = match self {
            Self::TooLong(limit) => {
                return EngineError::new(ErrorCode::TimedOut, format!("{name} {what}"))
                    .cause(format!("No result after {} s", limit.as_secs()))
                    .fix("Look at its log, or end it with a force stop");
            }
            Self::Docker(error) => error,
        };
        match &error {
            bollard::errors::Error::DockerResponseServerError {
                status_code,
                message,
            } => {
                // A missing network is also a 404.
                if *status_code == 404 && message.contains("No such container") {
                    return EngineError::no_longer_exists();
                }
                let (cause, fix) = known_cause(message);
                let error = EngineError::new(ErrorCode::StartFailed, format!("{name} {what}"))
                    .cause(cause)
                    .raw(message);
                match fix {
                    Some(fix) => error.fix(fix),
                    None => error,
                }
            }
            _ => EngineError::new(ErrorCode::DockerFailed, format!("{name} {what}"))
                .cause(error.to_string()),
        }
    }
}

/// Docker's message in plain words, for the cases people meet.
pub(crate) fn known_cause(message: &str) -> (String, Option<&'static str>) {
    let has = |part: &str| message.contains(part);
    if has("port is already allocated") || has("address already in use") {
        let cause = match port_in(message) {
            Some(port) => format!("Port {port} is already in use"),
            None => "A port it needs is already in use".into(),
        };
        return (cause, Some("Stop what uses the port, then start it again"));
    }
    if has("volume is in use") {
        return (
            "A container uses it".into(),
            Some("Remove the container first"),
        );
    }
    if has("has active endpoints") {
        return (
            "A running container uses it".into(),
            Some("Stop the container first"),
        );
    }
    if has("No such image") {
        let fix = "Build or pull the image, then create the container again";
        return ("Its image is missing".into(), Some(fix));
    }
    if has("bind source path does not exist")
        || (has("error mounting") && has("no such file or directory"))
    {
        let fix = "Put the folder back, or create the container again";
        return ("A folder it mounts is missing".into(), Some(fix));
    }
    if has("network") && has("not found") {
        let fix = "Create the container again, for example with Compose up";
        return ("Its network is missing".into(), Some(fix));
    }
    (message.trim().to_owned(), None)
}

/// The port in texts such as `Bind for 0.0.0.0:5432 failed`.
fn port_in(message: &str) -> Option<u16> {
    let start = ["Bind for ", "listen tcp ", "listen tcp4 ", "listen udp "]
        .iter()
        .find_map(|before| message.split_once(before))?
        .1;
    let address = start.split([' ', ',']).next()?;
    let port = address.trim_end_matches(':').rsplit(':').next()?;
    port.parse().ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_causes_are_in_plain_words() {
        let cause = |message: &str| known_cause(message).0;
        assert_eq!(
            cause(
                "failed to set up container networking: driver failed programming external \
                 connectivity on endpoint a (b): Bind for 0.0.0.0:5432 failed: port is already \
                 allocated"
            ),
            "Port 5432 is already in use"
        );
        assert_eq!(
            cause("listen tcp4 127.0.0.1:80: bind: address already in use"),
            "Port 80 is already in use"
        );
        assert_eq!(
            cause("bind: address already in use"),
            "A port it needs is already in use"
        );
        assert_eq!(cause("network abc not found"), "Its network is missing");
        assert_eq!(cause("something else\n"), "something else");
    }
}
