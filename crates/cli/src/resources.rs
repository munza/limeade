//! `limeade volumes`, `images` and `networks`.

use clap::{Args as ClapArgs, Subcommand};
use engine::{
    Confirmed, Engine, EngineError, Owner, Resource, ResourceKind, ResourceStatus, find_resource,
};

use crate::{
    commands::{Failed, Printable, outcomes},
    failure::Failure,
    output::Output,
    view,
};

#[derive(Debug, ClapArgs)]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct ResourceArgs {
    #[command(subcommand)]
    command: Option<ResourceCommand>,
    /// Only what belongs to this Compose project
    #[arg(long)]
    project: Option<String>,
    /// Only what can be removed together with others
    #[arg(long)]
    removable: bool,
}

#[derive(Debug, Subcommand)]
enum ResourceCommand {
    /// Remove these, when nothing uses them
    ///
    /// Asks first. Without a terminal or with --json it changes nothing, and gives a token for
    /// --confirm. A volume that may hold data needs its name typed at a terminal.
    Rm {
        #[arg(required = true)]
        names: Vec<String>,
        /// Do what an earlier call showed, if it is still the same
        #[arg(long, value_name = "TOKEN")]
        confirm: Option<String>,
    },
}

pub(crate) async fn run(
    engine: &Engine,
    profile: &str,
    kind: ResourceKind,
    args: &ResourceArgs,
    sizes: bool,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    let client = engine.connect(profile).await?;
    if let Some(ResourceCommand::Rm { names, confirm }) = &args.command {
        let all = engine.resources(&client, kind).await?;
        let picked: Result<Vec<&Resource>, _> =
            names.iter().map(|name| find_resource(&all, name)).collect();
        let ids: Vec<String> = picked?.iter().map(|one| one.id.clone()).collect();
        return remove(engine, &client, kind, &ids, confirm.as_deref(), output).await;
    }
    if sizes {
        engine.volume_sizes(&client).await?;
    }
    let mut all = engine.resources(&client, kind).await?;
    if let Some(project) = &args.project {
        let owner = Owner::Project(project.clone());
        all.retain(|one| one.owner == owner);
    }
    if args.removable {
        all.retain(|one| one.status.in_bulk());
    }
    Ok(Box::new(view::Resources::new(kind, all)))
}

async fn remove(
    engine: &Engine,
    client: &engine::Client,
    kind: ResourceKind,
    ids: &[String],
    confirm: Option<&str>,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    let plan = engine.plan_resource_removal(client, kind, ids).await?;
    let token = plan.token.clone();
    let name = plan.data.first().cloned();
    // An agent can run this too, so it stays stricter here than in the app.
    if let Some(name) = &name
        && plan.items.len() > 1
    {
        let refused = Failure::data_goes_alone(name);
        return Ok(Box::new(Failed(view::Plan::from(plan), refused)));
    }
    if let Some(name) = &name {
        // There is no flag or token for data.
        let plan = view::Plan::from(plan);
        let question = format!("Type {name} to remove it with its data: ");
        let typed = output
            .can_ask()
            .then(|| output.ask_text(&plan, &question).unwrap_or_default());
        if typed.as_ref() != Some(name) {
            let command = format!("{}s rm {name}", kind.word());
            return Ok(Box::new(Failed(
                plan,
                Failure::name_needed(client.profile(), &command),
            )));
        }
    } else if confirm.is_none() {
        let plan = view::Plan::from(plan);
        // A question that could not be asked is a no.
        let asked = output.can_ask() && output.ask(&plan, "Remove them?").unwrap_or(false);
        if !asked {
            return Ok(Box::new(Failed(plan, Failure::needs_confirmation())));
        }
    }
    let token = confirm.unwrap_or(&token);
    let done = engine
        .remove_resources(client, kind, ids, token, name.is_some())
        .await?;
    Ok(match done {
        Confirmed::Done(done) => outcomes("removed", done),
        Confirmed::Changed(plan) => {
            Box::new(Failed(view::Plan::from(plan), Failure::plan_changed()))
        }
    })
}

pub(crate) fn status_word(status: ResourceStatus) -> &'static str {
    match status {
        ResourceStatus::InUse => "in_use",
        ResourceStatus::Unused => "unused",
        ResourceStatus::Rebuildable => "rebuildable",
        ResourceStatus::LikelyData => "likely_data",
        ResourceStatus::Unknown => "unknown",
    }
}
