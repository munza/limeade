//! The programs that this one needs: which are there, and how to get the others.

use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{process::Command, sync::mpsc};

use crate::{
    Engine, EngineError, ErrorCode, Host,
    host::is_program,
    lock::Lock,
    plugins,
    run::{Cancel, Job},
};

/// macOS looks at a new program before it runs for the first time.
const FIRST_RUN_TIMEOUT: Duration = Duration::from_secs(60);
/// Of Homebrew's output, in an error.
const LAST_LINES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tool {
    Colima,
    Docker,
    Compose,
    Buildx,
}

impl Tool {
    pub const ALL: [Self; 4] = [Self::Colima, Self::Docker, Self::Compose, Self::Buildx];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Colima => "Colima",
            Self::Docker => "Docker command line",
            Self::Compose => "Docker Compose",
            Self::Buildx => "Docker Buildx",
        }
    }

    #[must_use]
    pub fn purpose(self) -> &'static str {
        match self {
            Self::Colima => "Runs Linux and Docker on this Mac",
            Self::Docker => "Colima needs it to start",
            Self::Compose => "For Compose up and down",
            Self::Buildx => "For building images",
        }
    }

    /// Its name in Homebrew.
    #[must_use]
    pub fn formula(self) -> &'static str {
        match self {
            Self::Colima => "colima",
            Self::Docker => "docker",
            Self::Compose => "docker-compose",
            Self::Buildx => "docker-buildx",
        }
    }

    /// Whether nothing works without it.
    #[must_use]
    pub fn is_needed(self) -> bool {
        matches!(self, Self::Colima | Self::Docker)
    }

    fn check(self) -> &'static [&'static str] {
        match self {
            Self::Colima => &["version"],
            Self::Docker => &["--version"],
            Self::Compose => &["compose", "version"],
            Self::Buildx => &["buildx", "version"],
        }
    }

    /// Compose and Buildx are plugins, so only Docker can say whether they are there.
    fn program(self, host: &Host) -> Option<&Path> {
        match self {
            Self::Colima => host.colima.as_deref(),
            Self::Docker | Self::Compose | Self::Buildx => host.docker.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolState {
    Found {
        version: String,
    },
    Missing,
    /// It is there and does not work.
    Failed(EngineError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    /// All four, in the order of [`Tool::ALL`].
    pub states: Vec<(Tool, ToolState)>,
    pub has_homebrew: bool,
}

impl Tools {
    #[must_use]
    pub fn missing(&self) -> Vec<Tool> {
        let missing =
            |(tool, state): &(Tool, ToolState)| (*state == ToolState::Missing).then_some(*tool);
        self.states.iter().filter_map(missing).collect()
    }

    #[must_use]
    pub fn has(&self, tool: Tool) -> bool {
        let found = |(other, state): &(Tool, ToolState)| {
            *other == tool && matches!(state, ToolState::Found { .. })
        };
        self.states.iter().any(found)
    }

    /// What a person can run to get what is missing.
    #[must_use]
    pub fn install_command(&self) -> Option<String> {
        let missing = self.missing();
        let formulas: Vec<_> = missing.iter().map(|tool| tool.formula()).collect();
        (!formulas.is_empty()).then(|| format!("brew install {}", formulas.join(" ")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallStep {
    Tool(Tool),
    /// Homebrew's plugins are installed, and Docker does not look there.
    TellDocker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallProgress {
    Step(InstallStep),
    /// A line of Homebrew's output.
    Line(String),
    /// Always the last one.
    Ended(Result<(), EngineError>),
}

pub(crate) async fn check(host: &Host, timeout: Duration) -> Tools {
    let states = Tool::ALL.map(|tool| async move { (tool, state(tool, host, timeout).await) });
    Tools {
        states: futures_util::future::join_all(states).await,
        has_homebrew: host.brew.is_some(),
    }
}

pub(crate) async fn state(tool: Tool, host: &Host, timeout: Duration) -> ToolState {
    match tool.program(host) {
        Some(program) => ask(tool, program, host, timeout).await,
        None => ToolState::Missing,
    }
}

/// Runs it: a file with the right name can still be broken.
async fn ask(tool: Tool, program: &Path, host: &Host, timeout: Duration) -> ToolState {
    let failed = |cause: String| {
        ToolState::Failed(
            EngineError::new(
                ErrorCode::ToolFailed,
                format!("{} does not work", tool.name()),
            )
            .cause(cause)
            .fix(format!("Check {}", program.display())),
        )
    };
    let mut command = Command::new(program);
    command
        .args(tool.check())
        .envs(host.tool_env())
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = match tokio::time::timeout(timeout, command.output()).await {
        Err(_elapsed) => {
            return failed(format!("It gave no answer in {} s", timeout.as_secs()));
        }
        Ok(Err(error)) => return failed(error.to_string()),
        Ok(Ok(output)) => output,
    };
    let version = version(&String::from_utf8_lossy(&output.stdout));
    match version {
        Some(version) if output.status.success() => ToolState::Found { version },
        // Docker knows no such command.
        _ if matches!(tool, Tool::Compose | Tool::Buildx) => ToolState::Missing,
        _ => failed(format!("It ended with {}", output.status)),
    }
}

/// The first word that is a version, such as `v5.8.1` or `29.1.3,`.
fn version(output: &str) -> Option<String> {
    output.split_whitespace().find_map(|word| {
        let word = word.trim_start_matches('v').trim_end_matches(',');
        let is_version = word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.');
        is_version.then(|| word.to_owned())
    })
}

/// Installs what is missing with Homebrew. Goes on when nobody listens any more.
pub(crate) fn install(engine: Engine) -> Result<mpsc::Receiver<InstallProgress>, EngineError> {
    let host = engine.host();
    let brew = host.brew.clone().ok_or_else(|| {
        EngineError::new(ErrorCode::ToolMissing, "Homebrew is not installed")
            .fix("Follow the steps on https://brew.sh, then try again")
    })?;
    // No profile can have this name.
    let lock = Lock::take(&host.files.join("locks"), "the tools", "install")?;
    let (send, receive) = mpsc::channel(256);
    tokio::spawn(async move {
        let work = Install {
            engine,
            brew,
            lock,
            log: host.files.join("logs/install.log"),
        };
        let result = work.run(&send).await;
        // Free before the end is told: the listener may try again at once.
        drop(work);
        drop(send.send(InstallProgress::Ended(result)).await);
    });
    Ok(receive)
}

struct Install {
    engine: Engine,
    brew: PathBuf,
    lock: Lock,
    log: PathBuf,
}

impl Install {
    async fn run(&self, send: &mpsc::Sender<InstallProgress>) -> Result<(), EngineError> {
        // An earlier try may have got some of them.
        let missing = self.engine.tools().await.missing();
        for tool in missing {
            drop(
                send.send(InstallProgress::Step(InstallStep::Tool(tool)))
                    .await,
            );
            self.brew(tool, send).await?;
        }
        self.engine.find_again();
        let host = self.engine.host();
        let mut tools = check(&host, FIRST_RUN_TIMEOUT).await;
        let plugin_missing = |tools: &Tools| tools.missing().iter().any(|tool| !tool.is_needed());
        if tools.has(Tool::Docker) && plugin_missing(&tools) {
            drop(
                send.send(InstallProgress::Step(InstallStep::TellDocker))
                    .await,
            );
            self.tell_docker(&host).await?;
            tools = check(&host, FIRST_RUN_TIMEOUT).await;
        }
        let left: Vec<_> = tools.missing().iter().map(|tool| tool.name()).collect();
        if left.is_empty() {
            return Ok(());
        }
        Err(EngineError::new(
            ErrorCode::InstallFailed,
            format!("{} still cannot be used", left.join(" and ")),
        )
        .cause("Homebrew installed it, and it was not found afterwards")
        .fix("Run `brew doctor` in a terminal"))
    }

    async fn brew(
        &self,
        tool: Tool,
        send: &mpsc::Sender<InstallProgress>,
    ) -> Result<(), EngineError> {
        let failed = |cause: String| {
            EngineError::new(
                ErrorCode::InstallFailed,
                format!("{} was not installed", tool.name()),
            )
            .cause(cause)
        };
        let host = self.engine.host();
        let mut env = host.tool_env();
        env.extend([
            ("NONINTERACTIVE", "1".into()),
            ("HOMEBREW_NO_ENV_HINTS", "1".into()),
            ("HOMEBREW_NO_COLOR", "1".into()),
        ]);
        let job = Job {
            program: &self.brew,
            // There is also an app with the name `docker`.
            args: ["install", "--formula", tool.formula()]
                .map(Into::into)
                .into(),
            env,
            lock: &self.lock,
            log: &self.log,
            folder: None,
            cancel: Cancel::default(),
        };
        let told = job
            .run(send, |line| vec![InstallProgress::Line(line)])
            .await;
        let (ended, log) = told.map_err(|error| failed(error.to_string()))?;
        if ended.success() {
            return Ok(());
        }
        let lines: Vec<_> = log.lines().filter(|line| !line.trim().is_empty()).collect();
        let last = lines.len().saturating_sub(LAST_LINES);
        let cause = match &lines[last..] {
            [] => format!("Homebrew ended with {ended}"),
            lines => lines.join("\n"),
        };
        Err(failed(cause)
            .fix("Try again, or run it in a terminal")
            .raw(log))
    }

    /// Homebrew's folder differs between Macs, so ask for it.
    async fn tell_docker(&self, host: &Host) -> Result<(), EngineError> {
        let mut command = Command::new(&self.brew);
        command
            .arg("--prefix")
            .envs(host.tool_env())
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(FIRST_RUN_TIMEOUT, command.output()).await;
        let output = output.unwrap_or_else(|elapsed| Err(io::Error::other(elapsed)));
        let prefix = output.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
        let prefix = prefix.ok().filter(|prefix| prefix.starts_with('/'));
        let prefix = prefix.ok_or_else(|| {
            EngineError::new(
                ErrorCode::InstallFailed,
                "Homebrew did not say where its folder is",
            )
            .fix("Run `brew --prefix` in a terminal to see why")
        })?;
        let folder = format!("{prefix}/lib/docker/cli-plugins");
        plugins::add_folder(&host.docker_config.join("config.json"), &folder)
    }
}

/// Colima and Docker in a folder that was chosen, as far as they work there.
pub(crate) async fn in_folder(host: &Host, folder: &Path) -> Vec<(Tool, PathBuf)> {
    let mut found = Vec::new();
    for tool in [Tool::Colima, Tool::Docker] {
        let program = folder.join(tool.formula());
        if is_program(&program)
            && matches!(
                ask(tool, &program, host, FIRST_RUN_TIMEOUT).await,
                ToolState::Found { .. }
            )
        {
            found.push((tool, program));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use testkit::FakeTools;

    use super::*;
    use crate::{Config, HostEnv};

    fn engine(tools: &FakeTools) -> Engine {
        let mut env = HostEnv::bare(tools.home());
        env.folders.insert(0, tools.bin());
        // A busy Mac is slow to run a new script, and only one test is about that.
        env.check_timeout = FIRST_RUN_TIMEOUT;
        Engine::new(&Config::default(), &env).unwrap()
    }

    async fn installed(engine: &Engine) -> (Vec<InstallStep>, Result<(), EngineError>) {
        let mut progress = engine.install_tools().unwrap();
        let mut steps = Vec::new();
        loop {
            match progress.recv().await.unwrap() {
                InstallProgress::Step(step) => steps.push(step),
                InstallProgress::Line(_) => {}
                InstallProgress::Ended(result) => return (steps, result),
            }
        }
    }

    #[test]
    fn finds_the_version() {
        for (output, expected) in [
            ("colima version 0.10.3\ngit commit: abc", Some("0.10.3")),
            ("Docker version 29.1.3, build f52", Some("29.1.3")),
            ("Docker Compose version v5.8.1", Some("5.8.1")),
            ("github.com/docker/buildx v0.39.1 9e1", Some("0.39.1")),
            ("colima version HEAD", None),
            ("", None),
        ] {
            assert_eq!(version(output).as_deref(), expected, "{output}");
        }
    }

    #[tokio::test]
    async fn says_which_tool_is_missing() {
        for missing in Tool::ALL {
            let fake = FakeTools::new();
            for tool in Tool::ALL.iter().filter(|tool| **tool != missing) {
                fake.add(tool.formula());
            }
            let tools = engine(&fake).tools().await;
            let expected = match missing {
                // Nobody can say it of the plugins then.
                Tool::Docker => vec![Tool::Docker, Tool::Compose, Tool::Buildx],
                one => vec![one],
            };
            assert_eq!(tools.missing(), expected);
            assert!(tools.has_homebrew);
        }
    }

    fn cause(tools: &Tools, index: usize) -> String {
        match &tools.states[index].1 {
            ToolState::Failed(error) => error.cause.clone().unwrap(),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_tool_that_does_not_work_is_not_missing() {
        let fake = FakeTools::new();
        fake.add("colima");
        fake.program("docker", "exit 3");
        let tools = engine(&fake).tools().await;
        assert!(cause(&tools, 1).contains('3'));
        assert_eq!(tools.missing(), [Tool::Compose, Tool::Buildx]);
    }

    #[tokio::test]
    async fn a_check_that_hangs_ends() {
        let fake = FakeTools::new();
        fake.program("colima", "sleep 30");
        let mut env = HostEnv::bare(fake.home());
        env.folders.insert(0, fake.bin());
        env.check_timeout = Duration::from_secs(1);
        let engine = Engine::new(&Config::default(), &env).unwrap();
        assert_eq!(cause(&engine.tools().await, 0), "It gave no answer in 1 s");
    }

    #[tokio::test]
    async fn installs_everything_and_tells_docker() {
        let fake = FakeTools::new();
        let engine = engine(&fake);
        assert_eq!(engine.tools().await.missing(), Tool::ALL);
        let (steps, result) = installed(&engine).await;
        assert_eq!(result, Ok(()));
        let tools = Tool::ALL.map(InstallStep::Tool);
        assert_eq!(steps[..4], tools);
        assert_eq!(steps[4..], [InstallStep::TellDocker]);
        assert!(engine.tools().await.missing().is_empty());
        assert!(engine.host().colima.is_some(), "without a new start");
        assert_eq!(fake.installs().len(), 4);
        // Nothing is missing now, so nothing happens.
        assert_eq!(installed(&engine).await, (vec![], Ok(())));
        assert_eq!(fake.installs().len(), 4);
    }

    #[tokio::test]
    async fn a_failed_install_goes_on_where_it_was() {
        let fake = FakeTools::new();
        fake.fails("docker");
        let engine = engine(&fake);
        let (steps, result) = installed(&engine).await;
        assert_eq!(steps.len(), 2);
        let error = result.unwrap_err();
        assert_eq!(error.code, ErrorCode::InstallFailed);
        assert_eq!(error.message, "Docker command line was not installed");
        assert_eq!(error.cause.unwrap(), "two\nthree\nError: it broke");
        fake.works_again();
        let (steps, result) = installed(&engine).await;
        assert_eq!(result, Ok(()));
        assert_eq!(steps[0], InstallStep::Tool(Tool::Docker));
    }

    #[tokio::test]
    async fn needs_homebrew() {
        let fake = FakeTools::new();
        fake.remove("brew");
        let engine = engine(&fake);
        assert!(!engine.tools().await.has_homebrew);
        assert_eq!(
            engine.install_tools().unwrap_err().code,
            ErrorCode::ToolMissing
        );
    }

    #[tokio::test]
    async fn a_chosen_folder_is_saved_when_its_tools_work() {
        let fake = FakeTools::new();
        let engine = engine(&fake);
        let elsewhere = fake.home().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let error = engine.use_folder(&elsewhere).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::ToolMissing);
        for tool in ["colima", "docker"] {
            fake.add(tool);
            std::fs::rename(fake.bin().join(tool), elsewhere.join(tool)).unwrap();
        }
        let path = fake.home().join(".config/colima-gui/config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "# mine\ntheme = \"dark\"\n").unwrap();
        let tools = engine.use_folder(&elsewhere).await.unwrap();
        assert!(tools.has(Tool::Colima) && tools.has(Tool::Docker));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# mine\ntheme = \"dark\"\n"), "{text}");
        let config = Config::load(&HostEnv::bare(fake.home())).unwrap();
        assert_eq!(config.colima, Some(elsewhere.join("colima")));
        assert_eq!(config.docker, Some(elsewhere.join("docker")));
    }
}
