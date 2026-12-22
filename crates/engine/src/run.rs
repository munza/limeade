//! Long work by another program, which has to go on when ours ends.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::Path,
    process::ExitStatus,
    time::Duration,
};

use tokio::{process::Command, sync::mpsc};

use crate::lock::Lock;

const READ_LOG_EVERY: Duration = Duration::from_millis(100);

pub(crate) struct Job<'a> {
    pub(crate) program: &'a Path,
    pub(crate) args: Vec<String>,
    pub(crate) env: Vec<(&'static str, OsString)>,
    pub(crate) lock: &'a Lock,
    pub(crate) log: &'a Path,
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
        let child = Command::new(self.program)
            .args(&self.args)
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_HOST")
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
