use std::{io, process::ExitCode};

use engine::{
    Action, Confirmed, Container, Engine, EngineError, Goal, LogRequest, Outcome, Target,
    find_container,
};
use futures_util::StreamExt;

use crate::{
    args::{Args, Command, WaitFor, Which},
    failure::Failure,
    output::{Output, Text},
    view,
};

pub(crate) async fn run(args: &Args, output: &Output) -> io::Result<ExitCode> {
    // `profiles` is about all of them.
    let profile = (!matches!(args.command, Command::Profiles)).then_some(args.profile.as_str());
    match read(args, output).await {
        Ok(data) => data.print(output, profile),
        Err(error) => output.failure(profile, &error.into()),
    }
}

/// The result of any command.
trait Printable {
    fn print(&self, output: &Output, profile: Option<&str>) -> io::Result<ExitCode>;
}

impl<T: Text> Printable for T {
    fn print(&self, output: &Output, profile: Option<&str>) -> io::Result<ExitCode> {
        output.result(profile, self)
    }
}

/// A result with a failure next to it.
struct Failed<T>(T, Failure);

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

fn outcomes(done: &'static str, outcomes: Vec<Outcome>) -> Box<dyn Printable> {
    let outcomes = view::Outcomes::new(done, outcomes);
    match outcomes.failure() {
        Some(failure) => Box::new(Failed(outcomes, failure)),
        None => Box::new(outcomes),
    }
}

async fn act(
    engine: &Engine,
    profile: &str,
    action: Action,
    which: &Which,
) -> Result<Box<dyn Printable>, EngineError> {
    let client = engine.connect(profile).await?;
    let containers = client.containers().await?;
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
    let containers = client.containers().await?;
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

async fn read(args: &Args, output: &Output) -> Result<Box<dyn Printable>, EngineError> {
    let engine = Engine::discover()?;
    let profile = args.profile.as_str();
    Ok(match &args.command {
        Command::Status => {
            let snapshot = engine.snapshot(profile).await?;
            Box::new(view::Status::new(&snapshot, engine.host()))
        }
        Command::Profiles => Box::new(view::Profiles::from(engine.profiles().await?)),
        Command::Ps { project, problems } => {
            let mut containers = engine.connect(profile).await?.containers().await?;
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
            let containers = engine.connect(profile).await?.containers().await?;
            Box::new(view::Projects::new(engine.projects(&containers)))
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
        Command::Start(which) => act(&engine, profile, Action::Start, which).await?,
        Command::Stop(which) => act(&engine, profile, Action::Stop, which).await?,
        Command::Restart(which) => act(&engine, profile, Action::Restart, which).await?,
        Command::Kill(which) => act(&engine, profile, Action::Kill, which).await?,
        Command::Rm { which, confirm } => {
            remove(&engine, profile, which, confirm.as_deref(), output).await?
        }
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
