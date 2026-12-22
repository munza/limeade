use std::time::Duration;

use clap::{Args as ClapArgs, Parser, Subcommand, ValueEnum};

use crate::{profile::ProfileCommand, resources::ResourceArgs, tools::ToolsCommand};

/// See, check and change what runs in Colima.
///
/// Containers are named by their name, by project/service, or by the start of their ID.
#[derive(Debug, Parser)]
#[command(name = "colimactl", version)]
pub(crate) struct Args {
    /// The Colima profile to read. The Docker context is never used or changed.
    #[arg(
        long,
        global = true,
        env = "COLIMACTL_PROFILE",
        default_value = "default"
    )]
    pub(crate) profile: String,

    /// Print one JSON object, also when the command fails
    #[arg(long, global = true)]
    pub(crate) json: bool,

    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the profile's state and the tools that were found
    Status,
    /// Show the programs that are needed, with their versions
    Tools {
        #[command(subcommand)]
        command: Option<ToolsCommand>,
    },
    /// List every Colima profile
    Profiles,
    /// List containers, also stopped ones
    Ps {
        /// Only this Compose project
        #[arg(long)]
        project: Option<String>,
        /// Only containers that loop, are unhealthy, or exited with an error
        #[arg(long)]
        problems: bool,
    },
    /// List Compose projects with their worst status, also those that are down
    Projects,
    /// Show one container. Environment variables are shown by name only
    Inspect { container: String },
    /// Show the end of a container's log. It may hold secrets
    Logs {
        container: String,
        /// The most lines to show
        #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u16).range(1..=10_000))]
        tail: u16,
        /// Only the last stretch of time, such as 30s, 10m, 2h or 1d
        #[arg(long, value_parser = duration)]
        since: Option<Duration>,
        /// Go on until the container ends for good, through restarts
        #[arg(long, short, conflicts_with = "since")]
        follow: bool,
    },
    /// Show CPU and memory of running containers. CPU is of one core
    Stats {
        containers: Vec<String>,
        /// Every running container of this Compose project
        #[arg(long, conflicts_with = "containers")]
        project: Option<String>,
        /// Go on, with one line per reading
        #[arg(long, short)]
        follow: bool,
    },
    /// Start stopped containers
    Start(Which),
    /// Stop running containers, giving each the time it asks for
    Stop(Which),
    /// Restart running containers
    Restart(Which),
    /// End containers at once. For one that did not stop
    Kill(Which),
    /// Remove stopped containers. Their volumes always stay
    ///
    /// Asks first. Without a terminal or with --json it changes nothing, and gives a token for
    /// --confirm.
    Rm {
        #[command(flatten)]
        which: Which,
        /// Do what an earlier call showed, if it is still the same
        #[arg(long, value_name = "TOKEN")]
        confirm: Option<String>,
    },
    /// Create and start a Compose project, as its files say now
    Up { project: String },
    /// Remove the containers and networks of a Compose project. Its volumes and images stay
    ///
    /// Asks first. Without a terminal or with --json it changes nothing, and gives a token for
    /// --confirm.
    Down {
        project: String,
        /// Do what an earlier call showed, if it is still the same
        #[arg(long, value_name = "TOKEN")]
        confirm: Option<String>,
    },
    /// Take a project without containers off the list. Its files and volumes stay
    Forget { project: String },
    /// List volumes, with what uses them and whether they can go
    Volumes {
        #[command(flatten)]
        args: ResourceArgs,
        /// Read their sizes too. This can take many seconds
        #[arg(long)]
        sizes: bool,
    },
    /// List images, with what uses them
    Images(ResourceArgs),
    /// List networks, with what uses them
    Networks(ResourceArgs),
    /// Show what fills the profile's disk. This can take many seconds
    Disk,
    /// Start, stop, create or delete a whole profile
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// Wait until a container is running, healthy or exited
    Wait {
        container: String,
        #[arg(long = "for", value_enum, default_value_t = WaitFor::Running)]
        goal: WaitFor,
        /// Give up after this long, such as 30s or 5m
        #[arg(long, default_value = "60s", value_parser = duration)]
        timeout: Duration,
    },
}

#[derive(Debug, ClapArgs)]
#[group(required = true, multiple = false)]
pub(crate) struct Which {
    pub(crate) containers: Vec<String>,
    /// Every container of this Compose project that the command can change. Projects nested in it
    /// are left alone
    #[arg(long)]
    pub(crate) project: Option<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum WaitFor {
    Running,
    Healthy,
    Exited,
}

fn duration(text: &str) -> Result<Duration, String> {
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let seconds = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        _ => return Err("use a number and a unit, such as 30s, 10m, 2h or 1d".into()),
    };
    number
        .parse::<u32>()
        .map(|number| Duration::from_secs(u64::from(number) * seconds))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn arguments_are_consistent() {
        Args::command().debug_assert();
    }

    #[test]
    fn durations_need_a_unit() {
        assert_eq!(duration("10m"), Ok(Duration::from_mins(10)));
        assert_eq!(duration("1d"), Ok(Duration::from_hours(24)));
        for wrong in ["", "10", "m", "-1s", "1.5h", "5 m"] {
            assert!(duration(wrong).is_err(), "{wrong}");
        }
    }
}
