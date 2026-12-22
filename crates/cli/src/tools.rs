//! `colimactl tools`: what is installed, and Homebrew for the rest.

use std::io::{self, Write};

use clap::Subcommand;
use engine::{Engine, EngineError, InstallProgress, InstallStep};

use crate::{
    commands::{Failed, Printable},
    failure::Failure,
    output::Output,
    view,
};

#[derive(Debug, Subcommand)]
pub(crate) enum ToolsCommand {
    /// Install what is missing with Homebrew, and tell Docker where its plugins are
    Install {
        /// Do not ask first. Needed without a terminal
        #[arg(long, short)]
        yes: bool,
    },
}

pub(crate) async fn run(
    engine: &Engine,
    command: Option<&ToolsCommand>,
    output: &Output,
) -> Result<Box<dyn Printable>, EngineError> {
    let tools = engine.tools().await;
    let Some(ToolsCommand::Install { yes }) = command else {
        return Ok(Box::new(view::Tools::from(&tools)));
    };
    if tools.missing().is_empty() {
        return Ok(Box::new(view::Tools::from(&tools)));
    }
    if tools.has_homebrew && !yes {
        let view = view::Tools::from(&tools);
        // A question that could not be asked is a no.
        let asked = output.can_ask() && output.ask(&view, "Install them?").unwrap_or(false);
        if !asked {
            return Ok(Box::new(Failed(view, Failure::needs_yes())));
        }
    }
    let mut progress = engine.install_tools()?;
    while let Some(progress) = progress.recv().await {
        let line = match progress {
            InstallProgress::Step(InstallStep::Tool(tool)) => {
                format!("Installing {}", tool.name())
            }
            InstallProgress::Step(InstallStep::TellDocker) => {
                "Telling Docker where Homebrew puts its plugins".into()
            }
            InstallProgress::Line(line) => format!("  {line}"),
            InstallProgress::Ended(result) => {
                result?;
                return Ok(Box::new(view::Tools::from(&engine.tools().await)));
            }
        };
        // Nobody reading is no reason to stop.
        drop(writeln!(io::stderr(), "{line}"));
    }
    Err(EngineError::stopped())
}
