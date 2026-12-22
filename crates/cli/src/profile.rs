//! `colimactl profile …`: changes to a whole profile. The steps go to stderr.

use std::io::{self, Write};

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use engine::{
    Data, Engine, EngineError, NewProfile, Processor, ProfileChange, ProfileConfirmed, Progress,
    Sizes, Step,
};
use tokio::sync::mpsc;

use crate::{
    commands::{Failed, Printable},
    failure::Failure,
    output::Output,
    view,
};

#[derive(Debug, Subcommand)]
pub(crate) enum ProfileCommand {
    /// Start it. The sizes are kept for later starts too
    Start {
        #[command(flatten)]
        sizes: SizeArgs,
        /// First end what is left of a machine that crashed. For the error `disk_locked`
        #[arg(long)]
        force_stop: bool,
    },
    /// Stop it, with every container in it
    ///
    /// Asks first. Without a terminal or with --json it changes nothing, and gives a token for
    /// --confirm. So do restart and delete.
    Stop {
        #[command(flatten)]
        confirm: Confirm,
    },
    /// Stop and start it, for example with other sizes
    Restart {
        #[command(flatten)]
        sizes: SizeArgs,
        #[command(flatten)]
        confirm: Confirm,
    },
    /// Keep sizes for the next start. Without sizes, forget them
    Set {
        #[command(flatten)]
        sizes: SizeArgs,
    },
    /// Create a profile and start it. The Docker context stays as it is
    Create {
        /// Lowercase letters, digits and dashes
        name: String,
        #[command(flatten)]
        sizes: SizeArgs,
        /// Intel is emulated on Apple silicon, so slower
        #[arg(long, value_enum, default_value_t = ProcessorArg::Apple)]
        processor: ProcessorArg,
    },
    /// Delete it. Its images, containers and volumes stay for a new profile with this name
    Delete {
        /// Delete the data too. Asks for the profile's name, so it needs a terminal
        #[arg(long, conflicts_with = "confirm")]
        delete_data: bool,
        #[command(flatten)]
        confirm: Confirm,
    },
}

#[derive(Debug, ClapArgs)]
pub(crate) struct SizeArgs {
    #[arg(long)]
    cpus: Option<u32>,
    /// In GB
    #[arg(long)]
    memory: Option<u32>,
    /// In GB. It can only grow
    #[arg(long)]
    disk: Option<u32>,
}

#[derive(Debug, ClapArgs)]
pub(crate) struct Confirm {
    /// Do what an earlier call showed, if it is still the same
    #[arg(long, value_name = "TOKEN")]
    confirm: Option<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum ProcessorArg {
    Apple,
    Intel,
}

impl From<&SizeArgs> for Sizes {
    fn from(args: &SizeArgs) -> Self {
        Self {
            cpus: args.cpus,
            memory: args.memory,
            disk: args.disk,
        }
    }
}

impl ProfileCommand {
    /// The profile it is about, when that is not the selected one.
    pub(crate) fn names(&self) -> Option<&str> {
        match self {
            Self::Create { name, .. } => Some(name),
            _ => None,
        }
    }
}

pub(crate) async fn run(
    engine: &Engine,
    profile: &str,
    command: &ProfileCommand,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    match command {
        ProfileCommand::Start { sizes, force_stop } => {
            let progress = engine
                .start_profile(profile, sizes.into(), *force_stop)
                .await?;
            follow(progress).await?;
            Ok(Box::new(view::ProfileDone::new(profile, "started")))
        }
        ProfileCommand::Create {
            name,
            sizes,
            processor,
        } => {
            let new = NewProfile {
                name: name.clone(),
                sizes: sizes.into(),
                processor: match processor {
                    ProcessorArg::Apple => Processor::Apple,
                    ProcessorArg::Intel => Processor::Intel,
                },
            };
            follow(engine.create_profile(new).await?).await?;
            Ok(Box::new(view::ProfileDone::new(name, "created")))
        }
        ProfileCommand::Set { sizes } => {
            engine.save_sizes(profile, sizes.into()).await?;
            Ok(Box::new(view::ProfileDone::new(profile, "saved")))
        }
        ProfileCommand::Stop { confirm } => {
            change(engine, profile, ProfileChange::Stop, confirm, output).await
        }
        ProfileCommand::Restart { sizes, confirm } => {
            let restart = ProfileChange::Restart(sizes.into());
            change(engine, profile, restart, confirm, output).await
        }
        ProfileCommand::Delete {
            delete_data,
            confirm,
        } => {
            let keep = ProfileChange::Delete(Data::Keep);
            if !delete_data {
                let plan = engine.plan_profile_change(profile, &keep).await?;
                if plan.can_keep_data {
                    return change(engine, profile, keep, confirm, output).await;
                }
            }
            delete_data_too(engine, profile, output).await
        }
    }
}

async fn change(
    engine: &Engine,
    profile: &str,
    change: ProfileChange,
    confirm: &Confirm,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    let token = if let Some(token) = &confirm.confirm {
        token.clone()
    } else {
        let plan = engine.plan_profile_change(profile, &change).await?;
        let token = plan.token.clone();
        let plan = view::ProfilePlan::new(profile, &change, plan);
        // A question that could not be asked is a no.
        let asked = output.can_ask() && output.ask(&plan, "Go on?").unwrap_or(false);
        if !asked {
            return Ok(Box::new(Failed(plan, Failure::needs_confirmation())));
        }
        token
    };
    apply(engine, profile, change, &token).await
}

/// Data goes only when a person types the name. There is no flag or token for it.
async fn delete_data_too(
    engine: &Engine,
    profile: &str,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    let typed = |typed_name| ProfileChange::Delete(Data::Delete { typed_name });
    let change = typed(String::new());
    let plan = engine.plan_profile_change(profile, &change).await?;
    let token = plan.token.clone();
    let plan = view::ProfilePlan::new(profile, &change, plan);
    let name = if output.can_ask() {
        let question = format!("Type {profile} to delete it with all its data: ");
        output.ask_text(&plan, &question).unwrap_or_default()
    } else {
        String::new()
    };
    if name != profile {
        return Ok(Box::new(Failed(
            plan,
            Failure::name_needed(profile, "profile delete --delete-data"),
        )));
    }
    apply(engine, profile, typed(name), &token).await
}

async fn apply(
    engine: &Engine,
    profile: &str,
    change: ProfileChange,
    token: &str,
) -> Result<Box<dyn Printable>, EngineError> {
    let done = match change {
        ProfileChange::Stop => "stopped",
        ProfileChange::Restart(_) => "restarted",
        ProfileChange::Delete(_) => "deleted",
    };
    let answer = engine
        .change_profile(profile, change.clone(), token)
        .await?;
    Ok(match answer {
        ProfileConfirmed::Started(progress) => {
            follow(progress).await?;
            Box::new(view::ProfileDone::new(profile, done))
        }
        ProfileConfirmed::Changed(plan) => {
            let plan = view::ProfilePlan::new(profile, &change, plan);
            Box::new(Failed(plan, Failure::plan_changed()))
        }
    })
}

async fn follow(mut progress: mpsc::Receiver<Progress>) -> Result<(), EngineError> {
    let mut last = None;
    while let Some(progress) = progress.recv().await {
        match progress {
            Progress::Step(step) if last != Some(step) => {
                last = Some(step);
                let text = match step {
                    Step::Settings => "Checking the settings",
                    Step::Machine => "Starting the virtual machine",
                    Step::Docker => "Starting Docker",
                    Step::Connect => "Connecting",
                    Step::Stop => "Stopping",
                    Step::Delete => "Deleting",
                };
                // Nobody reading is no reason to stop.
                drop(writeln!(io::stderr(), "{text}"));
            }
            Progress::Step(_) | Progress::Line(_) => {}
            Progress::Ended(result) => return result,
        }
    }
    Err(EngineError::stopped())
}
