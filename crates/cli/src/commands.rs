use std::{io, process::ExitCode};

use engine::{Engine, EngineError, Goal, LogRequest, find_container};

use crate::{
    args::{Args, Command, WaitFor},
    output::{Output, Text},
    view,
};

pub(crate) async fn run(args: &Args, output: &Output) -> io::Result<ExitCode> {
    // `profiles` is about all of them.
    let profile = (!matches!(args.command, Command::Profiles)).then_some(args.profile.as_str());
    match read(args).await {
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

async fn read(args: &Args) -> Result<Box<dyn Printable>, EngineError> {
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
