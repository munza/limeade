//! `colimactl`: what the engine knows, for people, scripts and AI agents.
//!
//! The output contract is in `docs/features/13-cli.md`.

mod args;
mod commands;
mod compose;
mod failure;
mod output;
mod profile;
mod resources;
mod tools;
mod view;

use std::process::ExitCode;

use clap::Parser;

use args::Args;
use output::Output;

fn main() -> ExitCode {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) => {
            // Also `--help` and `--version`. Nothing is left to do if this cannot be written.
            drop(error.print());
            return ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(1));
        }
    };
    let output = Output::new(args.json);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let written = match runtime {
        Ok(runtime) => runtime.block_on(commands::run(&args, &output)),
        Err(error) => output.failure(None, &failure::Failure::internal(&error)),
    };
    written.unwrap_or_else(|error| output::write_failed(&error))
}
