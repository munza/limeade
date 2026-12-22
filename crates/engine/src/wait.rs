use std::time::Duration;

use crate::{
    Container, ContainerState, EngineError, ErrorCode, Health, ProfileState, Snapshot, Watch,
    find_container,
};

/// What to wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    Running,
    /// Running, and its health check passes.
    Healthy,
    /// Stopped for good. A container that is about to restart is not there yet.
    Exited,
}

pub(crate) async fn wait(
    watch: &Watch,
    query: &str,
    goal: Goal,
    timeout: Duration,
) -> Result<Container, EngineError> {
    let mut snapshots = watch.snapshots();
    let mut found: Option<Container> = None;
    let reached = async {
        loop {
            let snapshot = snapshots.borrow_and_update().clone();
            if let Some(error) = snapshot.state.error(&snapshot.profile) {
                return Err(error);
            }
            if snapshot.state == ProfileState::Connected {
                let container = current(&snapshot, query, found.as_ref())?;
                found = Some(container.clone());
                if is_reached(container, goal)? {
                    return Ok(container.clone());
                }
            }
            if snapshots.changed().await.is_err() {
                return Err(EngineError::new(
                    ErrorCode::DockerUnreachable,
                    "Watching Docker ended",
                ));
            }
        }
    };
    let result = tokio::time::timeout(timeout, reached).await;
    result.unwrap_or_else(|_elapsed| {
        let last = found.map_or_else(
            || "Docker did not answer".to_owned(),
            |container| {
                let health = match container.health {
                    Some(Health::Starting) => ", and its health check has not passed yet",
                    Some(Health::Unhealthy) => ", and its health check fails",
                    Some(Health::Healthy) | None => "",
                };
                format!("It is {}{health}", word(container.state))
            },
        );
        let goal = match goal {
            Goal::Running => "running",
            Goal::Healthy => "healthy",
            Goal::Exited => "stopped",
        };
        let message = format!("{query} was not {goal} within {} s", timeout.as_secs());
        Err(EngineError::new(ErrorCode::TimedOut, message).cause(last))
    })
}

fn word(state: ContainerState) -> &'static str {
    match state {
        ContainerState::Created => "created, but was never started",
        ContainerState::Running => "running",
        ContainerState::Paused => "paused",
        ContainerState::Restarting => "restarting",
        ContainerState::Stopping => "stopping",
        ContainerState::Exited | ContainerState::Dead => "stopped",
        ContainerState::Removing => "being removed",
        ContainerState::Unknown => "in an unknown state",
    }
}

/// After the first match, follow that container and not another one that takes its name.
fn current<'a>(
    snapshot: &'a Snapshot,
    query: &str,
    found: Option<&Container>,
) -> Result<&'a Container, EngineError> {
    let Some(found) = found else {
        return find_container(&snapshot.containers, query);
    };
    snapshot
        .containers
        .iter()
        .find(|container| container.id == found.id)
        .ok_or_else(|| {
            EngineError::new(
                ErrorCode::GoalImpossible,
                format!("{} was removed", found.name),
            )
        })
}

fn is_reached(container: &Container, goal: Goal) -> Result<bool, EngineError> {
    let running = container.state == ContainerState::Running;
    match goal {
        Goal::Running => Ok(running),
        Goal::Exited => Ok(matches!(
            container.state,
            ContainerState::Exited | ContainerState::Dead
        )),
        Goal::Healthy if running && container.health.is_none() => Err(EngineError::new(
            ErrorCode::GoalImpossible,
            format!("{} has no health check", container.name),
        )
        .fix("Wait for it to be running instead")),
        Goal::Healthy => Ok(container.health == Some(Health::Healthy)),
    }
}
