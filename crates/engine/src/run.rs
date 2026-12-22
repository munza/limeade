//! Long work by another program, which has to go on when ours ends.

use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::{process::Command, sync::mpsc};

use crate::lock::Lock;

const READ_LOG_EVERY: Duration = Duration::from_millis(100);
/// After this long, a program that was asked to stop is ended.
const BEFORE_KILL: Duration = Duration::from_secs(10);
/// They change what Docker's programs talk to, or do. An app from Finder does not have them, and a
/// terminal may.
const NOT_FOR_TOOLS: [&str; 4] = [
    "DOCKER_CONTEXT",
    "DOCKER_HOST",
    "DOCKER_TLS_VERIFY",
    "DOCKER_CERT_PATH",
];

/// Asks work that goes on to stop. Dropping it does not.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// The program gets 10 seconds to stop by itself.
    pub fn cancel(&self) {
        self.0.store(true, Relaxed);
    }

    #[must_use]
    pub fn is_asked(&self) -> bool {
        self.0.load(Relaxed)
    }
}

pub(crate) struct Job<'a> {
    pub(crate) program: &'a Path,
    pub(crate) args: Vec<String>,
    pub(crate) env: Vec<(&'static str, OsString)>,
    pub(crate) lock: &'a Lock,
    pub(crate) log: &'a Path,
    /// `None` keeps the one of this program.
    pub(crate) folder: Option<PathBuf>,
    pub(crate) cancel: Cancel,
}

impl Job<'_> {
    /// Runs it to its end, and returns all it wrote. It writes to a file and not to us: many
    /// programs die when their output cannot be written any more.
    pub(crate) async fn run<T>(
        self,
        send: &mpsc::Sender<T>,
        tell: impl Fn(String) -> Vec<T>,
    ) -> io::Result<(ExitStatus, String)> {
        let (mut log, mut child) = self.spawn()?;
        let group = child.id().and_then(|id| i32::try_from(id).ok());
        let group = group.and_then(Pid::from_raw);
        let mut kill_at = None;
        let mut tail = Tail::default();
        loop {
            let ended = tokio::select! {
                ended = child.wait() => Some(ended?),
                () = tokio::time::sleep(READ_LOG_EVERY) => None,
            };
            for line in tail.read(&mut log, ended.is_some())? {
                for one in tell(line) {
                    // Goes on when nobody listens any more.
                    drop(send.send(one).await);
                }
            }
            if ended.is_none()
                && self.cancel.is_asked()
                && let Some(group) = group
            {
                let now = Instant::now();
                let signal = match kill_at {
                    None => Some(Signal::INT),
                    Some(at) => (now >= at).then_some(Signal::KILL),
                };
                if let Some(signal) = signal {
                    if let Err(error) = kill_process_group(group, signal) {
                        // It is gone, which the next round sees.
                        tracing::debug!(%error, "nothing to stop");
                    }
                    kill_at = Some(now + BEFORE_KILL);
                }
            }
            if let Some(ended) = ended {
                return Ok((ended, tail.text));
            }
        }
    }

    fn spawn(&self) -> io::Result<(File, tokio::process::Child)> {
        if let Some(folder) = self.log.parent() {
            fs::create_dir_all(folder)?;
        }
        let write = File::create(self.log)?;
        let log = File::open(self.log)?;
        let mut command = Command::new(self.program);
        for name in NOT_FOR_TOOLS {
            command.env_remove(name);
        }
        for (name, _) in env::vars_os() {
            if name.to_string_lossy().starts_with("COMPOSE_") {
                command.env_remove(name);
            }
        }
        if let Some(folder) = &self.folder {
            // Compose files may use it.
            command.current_dir(folder).env("PWD", folder);
        }
        let child = command
            .args(&self.args)
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(self.lock.share()?)
            .stdout(write.try_clone()?)
            .stderr(write)
            // Closing a terminal or pressing ⌃C there must not end it halfway.
            .process_group(0)
            .spawn()?;
        Ok((log, child))
    }
}

/// Reads whole lines from a file that grows.
#[derive(Default)]
struct Tail {
    text: String,
    rest: Vec<u8>,
}

impl Tail {
    fn read(&mut self, log: &mut File, last: bool) -> io::Result<Vec<String>> {
        log.read_to_end(&mut self.rest)?;
        let whole = if last {
            self.rest.len()
        } else {
            self.rest
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |end| end + 1)
        };
        let new: Vec<u8> = self.rest.drain(..whole).collect();
        let new = String::from_utf8_lossy(&new);
        self.text.push_str(&new);
        // A progress bar goes back to the start of its line. Its last state counts.
        let lines = new
            .lines()
            .map(|line| line.rsplit('\r').next().unwrap_or(line));
        Ok(lines.map(str::to_owned).collect())
    }
}
