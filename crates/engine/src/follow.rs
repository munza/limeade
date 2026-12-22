//! A container's log as it grows, across restarts.

use std::{
    future::Future,
    pin::pin,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use time::OffsetDateTime;
use tokio::sync::mpsc;

use crate::{
    EngineError, ErrorCode, LogLine,
    docker::{Connection, Run},
    logs::LineBuffer,
};

/// Lines are sent together, so that a busy log does not wake its reader for each one.
const BATCH_TIME: Duration = Duration::from_millis(50);
const BATCH_LINES: usize = 2_000;
/// Few, because a reader that is behind has to slow down the reading.
const BATCHES: usize = 4;
/// How soon to look whether a container runs again.
const LOOK_RESTARTING: Duration = Duration::from_millis(250);
const LOOK_STOPPED: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogUpdate {
    /// In the order they were written.
    Lines(Vec<LogLine>),
    /// The container ended. Its next run follows, if there is one.
    Ended(Ended),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// `None` when it already ran again.
    pub exit_code: Option<i64>,
    pub ran_for: Option<Duration>,
    pub at: Option<OffsetDateTime>,
    /// Docker starts it again by itself.
    pub restarting: bool,
}

type Sender = mpsc::Sender<Result<LogUpdate, EngineError>>;

/// The reader is gone.
struct Closed;

/// Ends when the reader is dropped, the container is removed, or Docker fails.
pub(crate) fn follow(
    connection: Connection,
    id: String,
    tail: usize,
) -> mpsc::Receiver<Result<LogUpdate, EngineError>> {
    let (send, receive) = mpsc::channel(BATCHES);
    tokio::spawn(async move {
        let result = tokio::select! {
            // Also while nothing is written, or its stream would stay open.
            () = send.closed() => return,
            result = run(&connection, &id, tail, &send) => result,
        };
        if let Err(Some(error)) = result.map_err(|Stop(error)| error) {
            // Nobody listens anymore, and then nobody needs the error.
            drop(send.send(Err(error)).await);
        }
    });
    receive
}

/// Why following ended before its time.
struct Stop(Option<EngineError>);

impl From<Closed> for Stop {
    fn from(_: Closed) -> Self {
        Self(None)
    }
}

impl From<EngineError> for Stop {
    fn from(error: EngineError) -> Self {
        // Removed: the log is complete.
        Self(Some(error).filter(|error| error.code != ErrorCode::NoSuchContainer))
    }
}

async fn run(connection: &Connection, id: &str, tail: usize, send: &Sender) -> Result<(), Stop> {
    let mut last = None;
    let mut tail = Some(tail);
    let mut now = connection.run(id).await?;
    loop {
        read(connection, id, tail.take(), &mut last, send).await?;
        let mut after = connection.run(id).await?;
        // Docker can end the stream a moment before it knows that the container ended.
        for _ in 0..4 {
            if !after.same_and_up(&now) {
                break;
            }
            tokio::time::sleep(LOOK_RESTARTING).await;
            after = connection.run(id).await?;
        }
        if after.same_and_up(&now) {
            // It still runs, so only the stream broke. Go on from the last line.
            continue;
        }
        if let Some(ended) = now.ended(&after) {
            let update = Ok(LogUpdate::Ended(ended));
            send.send(update).await.map_err(|_closed| Closed)?;
        }
        // Until the next run. That can have ended too by the time it is seen.
        while after.started_at == now.started_at {
            let pause = if after.restarting {
                LOOK_RESTARTING
            } else {
                LOOK_STOPPED
            };
            tokio::time::sleep(pause).await;
            after = connection.run(id).await?;
        }
        now = after;
    }
}

impl Run {
    fn same_and_up(&self, before: &Self) -> bool {
        self.running && self.started_at == before.started_at
    }

    /// How this run ended, from what Docker says afterwards.
    fn ended(&self, after: &Self) -> Option<Ended> {
        // Never started.
        let started = self.started_at?;
        let same = after.started_at == self.started_at;
        let ran = after.finished_at.map(|finished| finished - started);
        Some(Ended {
            exit_code: after.exit_code.filter(|_| same),
            ran_for: ran.and_then(|ran| Duration::try_from(ran).ok()),
            at: after.finished_at,
            restarting: after.restarting || !same,
        })
    }
}

/// Sends what is written until the stream ends. `last` is the time of the last line sent: a later
/// call starts from there, and Docker only knows whole seconds.
async fn read(
    connection: &Connection,
    id: &str,
    tail: Option<usize>,
    last: &mut Option<OffsetDateTime>,
    send: &Sender,
) -> Result<(), Stop> {
    let mut pieces = pin!(connection.follow_logs(id, tail, *last));
    let seen = *last;
    let mut buffer = LineBuffer::new(usize::MAX);
    let mut flush_at: Option<Instant> = None;
    loop {
        let piece = match flush_at {
            Some(at) => tokio::time::timeout_at(at.into(), pieces.next()).await,
            None => Ok(pieces.next().await),
        };
        let ended = match piece {
            Ok(Some(piece)) => {
                let (stream, bytes) = piece?;
                buffer.push(stream, &bytes);
                flush_at.get_or_insert_with(|| Instant::now() + BATCH_TIME);
                if buffer.len() < BATCH_LINES && flush_at.is_some_and(|at| Instant::now() < at) {
                    continue;
                }
                false
            }
            Ok(None) => true,
            Err(_time_to_send) => false,
        };
        flush_at = None;
        let mut lines = if ended {
            std::mem::replace(&mut buffer, LineBuffer::new(usize::MAX))
                .into_logs()
                .lines
        } else {
            buffer.take_lines()
        };
        lines.retain(|line| line.at.is_none() || line.at > seen);
        if let Some(at) = lines.iter().filter_map(|line| line.at).max() {
            *last = Some(at);
        }
        if !lines.is_empty() {
            let update = Ok(LogUpdate::Lines(lines));
            send.send(update).await.map_err(|_closed| Closed)?;
        }
        if ended {
            return Ok(());
        }
    }
}

/// Drives `work` until it ends or nobody reads `send` anymore.
pub(crate) async fn while_read<T>(send: &mpsc::Sender<T>, work: impl Future<Output = ()>) {
    tokio::select! {
        () = send.closed() => {}
        () = work => {}
    }
}

#[cfg(test)]
mod tests {
    use testkit::{FakeDocker, container};

    use super::*;

    #[test]
    fn says_how_a_run_ended() {
        let at = |second| OffsetDateTime::from_unix_timestamp(second).ok();
        let run = Run {
            running: true,
            restarting: false,
            started_at: at(10),
            finished_at: None,
            exit_code: Some(0),
        };
        let stopped = Run {
            running: false,
            finished_at: at(14),
            exit_code: Some(3),
            ..run
        };
        let ended = run.ended(&stopped).unwrap();
        assert_eq!((ended.exit_code, ended.restarting), (Some(3), false));
        assert_eq!(ended.ran_for, Some(Duration::from_secs(4)));

        // The next run began before anyone looked, so the exit code is not this run's.
        let next = Run {
            started_at: at(15),
            finished_at: at(14),
            ..run
        };
        let ended = run.ended(&next).unwrap();
        assert_eq!((ended.exit_code, ended.restarting), (None, true));

        let never = Run {
            started_at: None,
            ..stopped
        };
        assert_eq!(never.ended(&never), None);
    }

    async fn docker(folder: &tempfile::TempDir) -> (FakeDocker, Connection) {
        let socket = folder.path().join("docker.sock");
        let docker = FakeDocker::start(&socket);
        docker.set(&[container("a", "running")]);
        let connection = Connection::open(&socket).await.unwrap();
        (docker, connection)
    }

    async fn texts(
        updates: &mut mpsc::Receiver<Result<LogUpdate, EngineError>>,
        count: usize,
    ) -> Vec<String> {
        let mut texts = Vec::new();
        while texts.len() < count {
            let next = tokio::time::timeout(Duration::from_secs(20), updates.recv());
            match next.await.expect("more lines").unwrap().unwrap() {
                LogUpdate::Lines(lines) => texts.extend(lines.into_iter().map(|line| line.text)),
                LogUpdate::Ended(ended) => texts.push(format!("{:?}", ended.exit_code)),
            }
        }
        texts
    }

    #[tokio::test]
    async fn dropping_the_reader_closes_the_streams() {
        let folder = tempfile::tempdir().unwrap();
        let (docker, connection) = docker(&folder).await;
        let updates = follow(connection.clone(), "a".into(), 10);
        let readings = crate::stats::stats(connection, vec!["a".into(), "b".into()]);
        docker
            .until(|docker| (docker.log_streams(), docker.stats_streams()) == (1, 2))
            .await;
        drop((updates, readings));
        docker
            .until(|docker| (docker.log_streams(), docker.stats_streams()) == (0, 0))
            .await;
    }

    #[tokio::test]
    async fn goes_on_after_a_broken_stream_without_repeating() {
        let folder = tempfile::tempdir().unwrap();
        let (docker, connection) = docker(&folder).await;
        docker.set_logs(&[
            (1, "2026-01-01T10:00:01.1Z one\n"),
            (1, "2026-01-01T10:00:01.2Z two\n"),
        ]);
        let mut updates = follow(connection, "a".into(), 10);
        assert_eq!(texts(&mut updates, 2).await, ["one", "two"]);
        docker.until(|docker| docker.log_streams() == 1).await;
        docker.end_logs();
        docker.until(|docker| docker.log_streams() == 0).await;
        docker.until(|docker| docker.log_streams() == 1).await;
        docker.log(1, "2026-01-01T10:00:01.3Z three\n");
        assert_eq!(texts(&mut updates, 1).await, ["three"]);
    }

    #[tokio::test]
    async fn a_busy_log_comes_in_batches() {
        const LINES: usize = 20_000;
        let folder = tempfile::tempdir().unwrap();
        let (docker, connection) = docker(&folder).await;
        let mut updates = follow(connection, "a".into(), 10);
        docker.until(|docker| docker.log_streams() == 1).await;
        for block in 0..LINES / 100 {
            let line = |line| format!("2026-01-01T10:00:01.{:09}Z x\n", block * 100 + line);
            for line in (1..=100).map(line) {
                docker.log(1, &line);
            }
            tokio::task::yield_now().await;
        }
        let (mut lines, mut batches) = (0, 0);
        while lines < LINES {
            let next = tokio::time::timeout(Duration::from_secs(20), updates.recv());
            if let LogUpdate::Lines(batch) = next.await.expect("more lines").unwrap().unwrap() {
                assert!(batch.len() <= BATCH_LINES + 1);
                lines += batch.len();
                batches += 1;
            }
        }
        assert_eq!(lines, LINES);
        assert!(batches < LINES / 50, "{batches} batches");
    }
}
