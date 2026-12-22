//! `colimactl up`, `down` and `forget`. Compose's own output goes to stderr.

use std::io::{self, Write};

use engine::{ComposeEnd, ComposeProgress, ComposeRun, DownConfirmed, Engine, EngineError};

use crate::{
    commands::{Failed, Printable},
    failure::Failure,
    output::Output,
    view,
};

pub(crate) async fn up(
    engine: &Engine,
    profile: &str,
    project: &str,
) -> Result<Box<dyn Printable>, EngineError> {
    let client = engine.connect(profile).await?;
    let run = engine.compose_up(&client, project).await?;
    Ok(ended(project, "up", follow(run).await?))
}

pub(crate) async fn down(
    engine: &Engine,
    profile: &str,
    project: &str,
    confirm: Option<&str>,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    let client = engine.connect(profile).await?;
    let token = if let Some(token) = confirm {
        token.to_owned()
    } else {
        let plan = engine.plan_compose_down(&client, project).await?;
        let token = plan.token.clone();
        let plan = view::Plan::from(plan);
        let question =
            format!("Volumes, images and other projects stay as they are. Bring {project} down?");
        // A question that could not be asked is a no.
        let asked = output.can_ask() && output.ask(&plan, &question).unwrap_or(false);
        if !asked {
            return Ok(Box::new(Failed(plan, Failure::needs_confirmation())));
        }
        token
    };
    match engine.compose_down(&client, project, &token).await? {
        DownConfirmed::Started(run) => Ok(ended(project, "down", follow(run).await?)),
        DownConfirmed::Changed(plan) => Ok(Box::new(Failed(
            view::Plan::from(plan),
            Failure::plan_changed(),
        ))),
    }
}

pub(crate) async fn forget(
    engine: &Engine,
    profile: &str,
    project: &str,
) -> Result<Box<dyn Printable>, EngineError> {
    let client = engine.connect(profile).await?;
    engine.forget_project(&client, project).await?;
    Ok(Box::new(view::ProjectDone::new(
        project,
        Some("forgotten"),
        vec![],
    )))
}

fn ended(project: &str, done: &'static str, end: ComposeEnd) -> Box<dyn Printable> {
    match end.result {
        Ok(()) => Box::new(view::ProjectDone::new(project, Some(done), end.warnings)),
        Err(error) => {
            // A variable that is not set is often the reason.
            let result = view::ProjectDone::new(project, None, end.warnings);
            Box::new(Failed(result, error.into()))
        }
    }
}

async fn follow(mut run: ComposeRun) -> Result<ComposeEnd, EngineError> {
    loop {
        let progress = tokio::select! {
            progress = run.progress.recv() => progress,
            asked = tokio::signal::ctrl_c(), if !run.cancel.is_asked() => {
                if asked.is_ok() {
                    drop(writeln!(io::stderr(), "Stopping"));
                    run.cancel.cancel();
                }
                continue;
            }
        };
        match progress {
            // Nobody reading is no reason to stop.
            Some(ComposeProgress::Line(line)) => drop(writeln!(io::stderr(), "{line}")),
            Some(ComposeProgress::Ended(end)) => return Ok(end),
            None => return Err(EngineError::stopped()),
        }
    }
}
