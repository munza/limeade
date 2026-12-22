use std::{collections::BTreeMap, io, process::ExitCode, time::Duration};

use engine::{
    Action, Client, Confirmed, Container, ContainerState, Engine, EngineError, Goal, LogRequest,
    LogUpdate, Outcome, ResourceKind, Target, find_container,
};
use futures_util::StreamExt;

use crate::{
    args::{Args, Command, WaitFor, Which},
    compose,
    failure::Failure,
    output::{Output, Text},
    profile, resources, tools, view,
};

/// Two readings a second apart are enough. More only against a hang.
const STATS_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) async fn run(args: &Args, output: &Output) -> io::Result<ExitCode> {
    // `profiles` is about all of them.
    let profile = match &args.command {
        Command::Profiles | Command::Tools { .. } => None,
        Command::Profile(command) => Some(command.names().unwrap_or(&args.profile)),
        _ => Some(args.profile.as_str()),
    };
    let followed = match &args.command {
        Command::Logs {
            container,
            tail,
            follow: true,
            ..
        } => Some(follow_logs(args, output, container, usize::from(*tail)).await),
        Command::Stats {
            containers,
            project,
            follow: true,
        } => Some(follow_stats(args, output, containers, project.as_ref()).await),
        _ => None,
    };
    if let Some(followed) = followed {
        return match followed {
            Ok(code) => code,
            Err(error) => output.failure(profile, &error.into()),
        };
    }
    match read(args, output).await {
        Ok(data) => data.print(output, profile),
        Err(error) => output.failure(profile, &error.into()),
    }
}

/// The result of any command.
pub(crate) trait Printable {
    fn print(&self, output: &Output, profile: Option<&str>) -> io::Result<ExitCode>;
}

impl<T: Text> Printable for T {
    fn print(&self, output: &Output, profile: Option<&str>) -> io::Result<ExitCode> {
        output.result(profile, self)
    }
}

/// A result with a failure next to it.
pub(crate) struct Failed<T>(pub(crate) T, pub(crate) Failure);

impl<T: Text> Printable for Failed<T> {
    fn print(&self, output: &Output, profile: Option<&str>) -> io::Result<ExitCode> {
        output.failed_result(profile, &self.0, &self.1)
    }
}

/// The containers a command is about. Of a project, only those that `applies` lets through.
fn pick<'a>(
    containers: &'a [Container],
    which: &Which,
    applies: impl Fn(&Container) -> bool,
) -> Result<Vec<&'a Container>, EngineError> {
    let Some(project) = &which.project else {
        return which
            .containers
            .iter()
            .map(|query| find_container(containers, query))
            .collect();
    };
    let mut inside = containers
        .iter()
        .filter(|container| container.project.as_ref() == Some(project))
        .peekable();
    if inside.peek().is_none() {
        return Err(EngineError::no_such_project(project));
    }
    Ok(inside.filter(|container| applies(container)).collect())
}

pub(crate) fn outcomes(done: &'static str, outcomes: Vec<Outcome>) -> Box<dyn Printable> {
    let outcomes = view::Outcomes::new(done, outcomes);
    match outcomes.failure() {
        Some(failure) => Box::new(Failed(outcomes, failure)),
        None => Box::new(outcomes),
    }
}

/// All containers. Also remembers their projects, for an `up` after they are gone.
async fn containers(engine: &Engine, client: &Client) -> Result<Vec<Container>, EngineError> {
    let containers = client.containers().await?;
    // `projects` and `up` say what is wrong with that list. Here it is not what was asked.
    drop(engine.known_projects(client, &containers).await);
    Ok(containers)
}

async fn act(
    engine: &Engine,
    profile: &str,
    action: Action,
    which: &Which,
) -> Result<Box<dyn Printable>, EngineError> {
    let client = engine.connect(profile).await?;
    let containers = containers(engine, &client).await?;
    let targets = pick(&containers, which, |container| action.applies_to(container))?;
    let targets = targets.into_iter().map(Target::from).collect();
    let done = client.act(action, targets).collect().await;
    Ok(outcomes(view::done(action), done))
}

async fn remove(
    engine: &Engine,
    profile: &str,
    which: &Which,
    confirm: Option<&str>,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    let client = engine.connect(profile).await?;
    let containers = containers(engine, &client).await?;
    let picked = pick(&containers, which, |container| !container.is_up())?;
    let ids: Vec<String> = picked
        .into_iter()
        .map(|container| container.id.clone())
        .collect();
    if ids.is_empty() {
        return Ok(outcomes("removed", vec![]));
    }
    let token = if let Some(token) = confirm {
        token.to_owned()
    } else {
        let plan = client.plan_removal(&ids).await?;
        let token = plan.token.clone();
        let plan = view::Plan::from(plan);
        // A question that could not be asked is a no.
        let asked = output.can_ask() && output.ask(&plan, "Remove them?").unwrap_or(false);
        if !asked {
            return Ok(Box::new(Failed(plan, Failure::needs_confirmation())));
        }
        token
    };
    Ok(match client.remove(&ids, &token).await? {
        Confirmed::Done(done) => outcomes("removed", done),
        Confirmed::Changed(plan) => {
            Box::new(Failed(view::Plan::from(plan), Failure::plan_changed()))
        }
    })
}

/// Ends when the container does, unless Docker starts it again.
async fn follow_logs(
    args: &Args,
    output: &Output,
    container: &str,
    tail: usize,
) -> Result<io::Result<ExitCode>, EngineError> {
    let profile = args.profile.as_str();
    let client = Engine::discover()?.connect(profile).await?;
    let containers = client.containers().await?;
    let found = find_container(&containers, container)?;
    let mut updates = client.follow(&found.id, tail);
    while let Some(update) = updates.recv().await {
        let printed = match update? {
            LogUpdate::Lines(lines) => lines.into_iter().try_for_each(|line| {
                output
                    .result(Some(profile), &view::LogLine::from(line))
                    .map(drop)
            }),
            LogUpdate::Ended(ended) => {
                let printed = output
                    .result(Some(profile), &view::LogEnd::from(ended))
                    .map(drop);
                if printed.is_ok() && !ended.restarting {
                    return Ok(Ok(ExitCode::SUCCESS));
                }
                printed
            }
        };
        if let Err(error) = printed {
            return Ok(Err(error));
        }
    }
    Ok(Ok(ExitCode::SUCCESS))
}

/// The running containers asked for, or all of them.
async fn running(
    client: &Client,
    asked: &[String],
    project: Option<&String>,
) -> Result<BTreeMap<String, String>, EngineError> {
    let containers = client.containers().await?;
    let picked: Vec<&Container> = if asked.is_empty() && project.is_none() {
        containers.iter().collect()
    } else {
        let which = Which {
            containers: asked.to_vec(),
            project: project.cloned(),
        };
        pick(&containers, &which, |_| true)?
    };
    let runs = |container: &Container| container.state == ContainerState::Running;
    if let Some(stopped) = picked
        .iter()
        .find(|container| !asked.is_empty() && !runs(container))
    {
        return Err(EngineError::container_stopped(&stopped.name));
    }
    let picked = picked.into_iter().filter(|container| runs(container));
    Ok(picked
        .map(|container| (container.id.clone(), container.name.clone()))
        .collect())
}

async fn follow_stats(
    args: &Args,
    output: &Output,
    asked: &[String],
    project: Option<&String>,
) -> Result<io::Result<ExitCode>, EngineError> {
    let profile = args.profile.as_str();
    let client = Engine::discover()?.connect(profile).await?;
    let names = running(&client, asked, project).await?;
    let mut readings = client.stats(names.keys().cloned().collect());
    while let Some(reading) = readings.recv().await {
        let Some(name) = names.get(&reading.id) else {
            continue;
        };
        let usage = view::Usage::new(name, &reading);
        if let Err(error) = output.result(Some(profile), &usage) {
            return Ok(Err(error));
        }
    }
    Ok(Ok(ExitCode::SUCCESS))
}

/// One reading of each.
async fn stats_once(
    client: &Client,
    asked: &[String],
    project: Option<&String>,
) -> Result<view::Usages, EngineError> {
    let names = running(client, asked, project).await?;
    let mut readings = client.stats(names.keys().cloned().collect());
    let mut found = BTreeMap::new();
    let read = async {
        while found.len() < names.len()
            && let Some(reading) = readings.recv().await
        {
            if let Some(name) = names.get(&reading.id) {
                found
                    .entry(name.clone())
                    .or_insert_with(|| view::Usage::new(name, &reading));
            }
        }
    };
    // Out of time or not, what is missing is named.
    drop(tokio::time::timeout(STATS_TIMEOUT, read).await);
    let missing = names
        .into_values()
        .filter(|name| !found.contains_key(name))
        .collect();
    Ok(view::Usages::new(found.into_values().collect(), missing))
}

async fn read(args: &Args, output: &Output) -> Result<Box<dyn Printable>, EngineError> {
    let engine = Engine::discover()?;
    let profile = args.profile.as_str();
    Ok(match &args.command {
        Command::Status => {
            let snapshot = engine.snapshot(profile).await?;
            Box::new(view::Status::new(&snapshot, &engine.host()))
        }
        Command::Profiles => Box::new(view::Profiles::from(engine.profiles().await?)),
        Command::Ps { project, problems } => {
            let client = engine.connect(profile).await?;
            let mut containers = containers(&engine, &client).await?;
            let projects = engine.projects(&containers);
            containers.retain(|container| {
                project
                    .as_ref()
                    .is_none_or(|name| container.project.as_ref() == Some(name))
                    && (!problems || container.has_problem())
            });
            Box::new(view::Containers::new(&containers, &projects))
        }
        Command::Projects => {
            let client = engine.connect(profile).await?;
            let containers = client.containers().await?;
            let known = engine.known_projects(&client, &containers).await?;
            let names = known.iter().map(|project| Some(project.name.as_str()));
            let projects = engine.projects_with(&containers, names);
            Box::new(view::Projects::new(projects, &known))
        }
        Command::Inspect { container } => {
            let client = engine.connect(profile).await?;
            let containers = client.containers().await?;
            let found = find_container(&containers, container)?;
            let details = client.details(&found.id).await?;
            Box::new(view::Inspected::new(
                found,
                &engine.projects(&containers),
                details,
            ))
        }
        Command::Logs {
            container,
            tail,
            since,
            follow: _,
        } => {
            let client = engine.connect(profile).await?;
            let containers = client.containers().await?;
            let found = find_container(&containers, container)?;
            let request = LogRequest {
                tail: usize::from(*tail),
                since: *since,
            };
            Box::new(view::Logs::new(
                &found.name,
                client.logs(&found.id, request).await?,
            ))
        }
        Command::Stats {
            containers,
            project,
            follow: _,
        } => {
            let client = engine.connect(profile).await?;
            Box::new(stats_once(&client, containers, project.as_ref()).await?)
        }
        Command::Start(which) => act(&engine, profile, Action::Start, which).await?,
        Command::Stop(which) => act(&engine, profile, Action::Stop, which).await?,
        Command::Restart(which) => act(&engine, profile, Action::Restart, which).await?,
        Command::Kill(which) => act(&engine, profile, Action::Kill, which).await?,
        Command::Rm { which, confirm } => {
            remove(&engine, profile, which, confirm.as_deref(), output).await?
        }
        Command::Up { project } => compose::up(&engine, profile, project).await?,
        Command::Down { project, confirm } => {
            compose::down(&engine, profile, project, confirm.as_deref(), output).await?
        }
        Command::Forget { project } => compose::forget(&engine, profile, project).await?,
        Command::Tools { command } => tools::run(&engine, command.as_ref(), output).await?,
        Command::Volumes { args: of, sizes } => {
            let kind = ResourceKind::Volume;
            resources::run(&engine, profile, kind, of, *sizes, output).await?
        }
        Command::Images(of) => {
            resources::run(&engine, profile, ResourceKind::Image, of, false, output).await?
        }
        Command::Networks(of) => {
            resources::run(&engine, profile, ResourceKind::Network, of, false, output).await?
        }
        Command::Disk => {
            let client = engine.connect(profile).await?;
            Box::new(view::Disk::new(&engine.disk_use(&client).await?))
        }
        Command::Profile(command) => profile::run(&engine, profile, command, output).await?,
        Command::Wait {
            container,
            goal,
            timeout,
        } => {
            let goal = match goal {
                WaitFor::Running => Goal::Running,
                WaitFor::Healthy => Goal::Healthy,
                WaitFor::Exited => Goal::Exited,
            };
            let reached = engine.wait(profile, container, goal, *timeout).await?;
            let reached = [reached];
            Box::new(view::Containers::new(&reached, &engine.projects(&reached)))
        }
    })
}
