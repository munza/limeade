//! CPU and memory of running containers, counted as `docker stats` does.

use std::{collections::HashMap, time::Duration};

use bollard::models::ContainerStatsResponse;
use futures_util::{StreamExt, stream};
use tokio::sync::mpsc;

use crate::{docker::Connection, follow::while_read};

/// More containers than this are asked now and then, instead of each having its own stream.
const MOST_STREAMS: usize = 30;
const POLL: Duration = Duration::from_secs(5);
/// The first two rounds are close together, because CPU use is the difference between two.
const FIRST_POLL: Duration = Duration::from_secs(1);
const PARALLEL: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    /// Of one core, so 200 is two full cores.
    pub cpu_percent: f64,
    /// Without the file cache that Docker can drop.
    pub memory: u64,
    /// The machine's memory, for a container without a limit.
    pub memory_limit: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub id: String,
    pub stats: Stats,
}

/// Ends when the reader is dropped, or when no container runs anymore.
pub(crate) fn stats(connection: Connection, ids: Vec<String>) -> mpsc::Receiver<Reading> {
    let (send, receive) = mpsc::channel(64);
    tokio::spawn(async move {
        let work = async {
            if ids.len() > MOST_STREAMS {
                poll(&connection, &ids, &send).await;
            } else {
                stream::iter(ids)
                    .for_each_concurrent(None, |id: String| watch(&connection, id, &send))
                    .await;
            }
        };
        while_read(&send, work).await;
    });
    receive
}

async fn watch(connection: &Connection, id: String, send: &mpsc::Sender<Reading>) {
    let mut answers = std::pin::pin!(connection.stats(&id));
    let mut last = None;
    while let Some(Ok(answer)) = answers.next().await {
        if let Some(stats) = next(&mut last, &answer) {
            let id = id.clone();
            if send.send(Reading { id, stats }).await.is_err() {
                return;
            }
        }
    }
}

async fn poll(connection: &Connection, ids: &[String], send: &mpsc::Sender<Reading>) {
    let mut last: HashMap<String, Usage> = HashMap::new();
    let mut pause = FIRST_POLL;
    loop {
        let answers: Vec<_> = stream::iter(ids.to_vec())
            .map(|id: String| async move {
                let answer = connection.stats_now(&id).await;
                (id, answer)
            })
            .buffer_unordered(PARALLEL)
            .collect()
            .await;
        for (id, answer) in answers {
            // Stopped or removed since. The next list tells.
            let Some(answer) = answer else { continue };
            let mut before = last.get(id.as_str()).copied();
            let stats = next(&mut before, &answer);
            if let Some(now) = before {
                last.insert(id.clone(), now);
            }
            if let Some(stats) = stats
                && send.send(Reading { id, stats }).await.is_err()
            {
                return;
            }
        }
        tokio::time::sleep(pause).await;
        pause = POLL;
    }
}

/// Docker's counters, which only grow while a container runs.
#[derive(Debug, Clone, Copy)]
struct Usage {
    container: u64,
    system: u64,
}

/// `None` for the first answer, and for a container that does not run.
fn next(last: &mut Option<Usage>, answer: &ContainerStatsResponse) -> Option<Stats> {
    let cpu = answer.cpu_stats.as_ref()?;
    let usage = cpu.cpu_usage.as_ref()?;
    let now = Usage {
        container: usage.total_usage?,
        system: cpu.system_cpu_usage?,
    };
    let before = last.replace(now)?;
    let system = now
        .system
        .checked_sub(before.system)
        .filter(|time| *time > 0)?;
    // Smaller than before after a restart.
    let used = now.container.checked_sub(before.container)?;
    let cores = match cpu.online_cpus {
        Some(cores) if cores > 0 => f64::from(cores),
        _ => usage
            .percpu_usage
            .as_ref()
            .map_or(1., |cores| float(cores.len() as u64)),
    };
    let memory = answer.memory_stats.as_ref()?;
    let limit = memory.limit.filter(|limit| *limit > 0)?;
    let total = memory.usage?;
    // The first name is from cgroups 1, and the second from 2.
    let cache = memory.stats.as_ref().and_then(|stats| {
        stats
            .get("total_inactive_file")
            .or_else(|| stats.get("inactive_file"))
    });
    Some(Stats {
        cpu_percent: float(used) / float(system) * cores * 100.,
        memory: cache
            .filter(|cache| **cache < total)
            .map_or(total, |cache| total - cache),
        memory_limit: limit,
    })
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a percentage does not need the last digits"
)]
fn float(number: u64) -> f64 {
    number as f64
}

#[cfg(test)]
mod tests {
    use bollard::models::{ContainerCpuStats, ContainerCpuUsage, ContainerMemoryStats};

    use super::*;

    fn answer(container: u64, system: u64) -> ContainerStatsResponse {
        ContainerStatsResponse {
            cpu_stats: Some(ContainerCpuStats {
                cpu_usage: Some(ContainerCpuUsage {
                    total_usage: Some(container),
                    ..Default::default()
                }),
                system_cpu_usage: Some(system),
                online_cpus: Some(4),
                ..Default::default()
            }),
            memory_stats: Some(ContainerMemoryStats {
                usage: Some(1000),
                limit: Some(8000),
                stats: Some([("inactive_file".to_owned(), 300)].into()),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn counts_as_docker_stats_does() {
        let mut last = None;
        assert_eq!(
            next(&mut last, &answer(100, 1000)),
            None,
            "nothing to compare with"
        );
        let stats = next(&mut last, &answer(150, 1200)).unwrap();
        assert!(
            (stats.cpu_percent - 100.).abs() < 1e-9,
            "a quarter of 4 cores"
        );
        assert_eq!((stats.memory, stats.memory_limit), (700, 8000));
        assert_eq!(next(&mut last, &answer(10, 1400)), None, "it restarted");
        assert!(next(&mut last, &answer(20, 1600)).is_some());
        assert_eq!(next(&mut last, &ContainerStatsResponse::default()), None);
    }

    #[tokio::test]
    async fn many_containers_are_polled() {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("docker.sock");
        let docker = testkit::FakeDocker::start(&socket);
        let connection = Connection::open(&socket).await.unwrap();
        let ids: Vec<String> = (0..=MOST_STREAMS).map(|n| n.to_string()).collect();
        let mut readings = stats(connection, ids);
        for _ in 0..=MOST_STREAMS {
            let next = tokio::time::timeout(Duration::from_secs(20), readings.recv());
            let stats = next.await.unwrap().unwrap().stats;
            assert!((stats.cpu_percent - 50.).abs() < 0.1, "{stats:?}");
        }
        assert_eq!(docker.stats_streams(), 0, "nothing stays open");
    }
}
