//! Changes to containers. Every safety rule about them is here, so no front end can skip one.

use std::{
    collections::{BTreeSet, HashSet},
    fmt::Write as _,
    time::Duration,
};

use futures_util::{Stream, StreamExt, stream};
use sha2::{Digest, Sha256};

use crate::{Client, Container, ContainerState, EngineError, ErrorCode, docker::DetailsCache};

/// More at once makes Docker slower, not faster.
const PARALLEL: usize = 4;
/// An exit this soon after a start means that the start did not really work.
const WATCH_AFTER_START: Duration = Duration::from_secs(2);

/// An action that runs without asking first, because it can be undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Restart,
    /// Ends the container without letting it finish. For one that ignored `Stop`.
    Kill,
}

impl Container {
    /// Whether it runs, or will again on its own.
    #[must_use]
    pub fn is_up(&self) -> bool {
        use ContainerState::{Paused, Restarting, Running, Stopping};
        matches!(self.state, Running | Restarting | Paused | Stopping)
    }
}

impl Action {
    /// The containers of a group that this action changes: start is for the stopped ones, the
    /// others are for the running ones.
    #[must_use]
    pub fn applies_to(self, container: &Container) -> bool {
        match self {
            Self::Start => !container.is_up() && container.state != ContainerState::Removing,
            Self::Stop | Self::Restart | Self::Kill => container.is_up(),
        }
    }
}

/// What to act on. The name is only for messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub name: String,
}

impl From<&Container> for Target {
    fn from(container: &Container) -> Self {
        Self {
            id: container.id.clone(),
            name: container.name.clone(),
        }
    }
}

/// How it went for one container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub target: Target,
    pub result: Result<(), EngineError>,
}

/// What a removal would do. Show it, and pass its token back to do it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub items: Vec<Target>,
    pub warnings: Vec<String>,
    /// Stands for the action, the profile, the items and the state that matters.
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmed {
    Done(Vec<Outcome>),
    /// Something changed since the plan was shown, so nothing was done. This is the new plan.
    Changed(Plan),
}

impl Client {
    /// Acts on each container, a few at a time, and goes on when one fails. Outcomes come in the
    /// order they finish.
    pub fn act(
        &self,
        action: Action,
        targets: Vec<Target>,
    ) -> impl Stream<Item = Outcome> + Send + use<> {
        let client = self.clone();
        stream::iter(targets)
            .map(move |target| {
                let client = client.clone();
                async move {
                    let result = client.act_on(action, &target).await;
                    Outcome { target, result }
                }
            })
            .buffer_unordered(PARALLEL)
    }

    async fn act_on(&self, action: Action, target: &Target) -> Result<(), EngineError> {
        let name = &target.name;
        match action {
            Action::Start => self.connection.start(target).await?,
            Action::Restart => self.connection.restart(target).await?,
            Action::Stop => return self.connection.stop(target).await,
            Action::Kill => return self.connection.kill(target).await,
        }
        match self.connection.exit_within(target, WATCH_AFTER_START).await {
            // Ending well at once is what a one-time job does.
            None | Some(0) => Ok(()),
            Some(code) => Err(EngineError::new(
                ErrorCode::ExitedAtOnce,
                format!("{name} stopped right after starting, exit code {code}"),
            )
            .fix("Read its log")),
        }
    }

    /// What removing these containers would do. Fails if one of them runs.
    pub async fn plan_removal(&self, ids: &[String]) -> Result<Plan, EngineError> {
        let mut cache = DetailsCache::default();
        let listed = self.connection.containers(&mut cache);
        let (listed, unnamed) = tokio::join!(listed, self.connection.unnamed_volumes());
        let containers: Vec<Container> = listed?.into_iter().map(|item| item.container).collect();
        plan(&self.profile, ids, &containers, &unnamed?)
    }

    /// Removes the containers of a plan, if the plan is still true. Their volumes always stay.
    pub async fn remove(&self, ids: &[String], token: &str) -> Result<Confirmed, EngineError> {
        let plan = self.plan_removal(ids).await?;
        if plan.token != token {
            return Ok(Confirmed::Changed(plan));
        }
        let outcomes = stream::iter(plan.items)
            .map(|target| async {
                let result = self.connection.remove(&target).await;
                Outcome { target, result }
            })
            .buffered(PARALLEL)
            .collect()
            .await;
        Ok(Confirmed::Done(outcomes))
    }
}

fn plan(
    profile: &str,
    ids: &[String],
    containers: &[Container],
    unnamed: &HashSet<String>,
) -> Result<Plan, EngineError> {
    let mut items: Vec<(Target, BTreeSet<&str>)> = Vec::new();
    // Each once, and in one order, so that the same request gives the same token.
    for id in ids.iter().collect::<BTreeSet<_>>() {
        let found = containers.iter().find(|container| container.id == *id);
        let container = found.ok_or_else(EngineError::no_longer_exists)?;
        if container.is_up() {
            return Err(EngineError::new(
                ErrorCode::StillRunning,
                format!("{} is running, so it cannot be removed", container.name),
            )
            .fix("Stop it first"));
        }
        let volumes = container
            .mounts
            .iter()
            .filter_map(|mount| mount.name.as_deref())
            .filter(|name| unnamed.contains(*name))
            .collect();
        items.push((container.into(), volumes));
    }
    let mut hash = Sha256::new();
    let mut add = |part: &str| {
        // With the length, so that no two lists of parts look the same.
        hash.update(part.len().to_le_bytes());
        hash.update(part);
    };
    add("remove containers");
    add(profile);
    for (target, volumes) in &items {
        add(&target.id);
        add(&volumes.len().to_string());
        volumes.iter().for_each(|volume| add(volume));
    }
    let token = hash
        .finalize()
        .iter()
        .take(8)
        .fold(String::new(), |mut text, byte| {
            // Writing to a string cannot fail.
            let _written = write!(text, "{byte:02x}");
            text
        });
    items.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));
    let warnings = items
        .iter()
        .filter(|(_, volumes)| !volumes.is_empty())
        .map(|(target, _)| {
            format!(
                "{} keeps data in an unnamed volume. The volume stays, but a new container will \
                 not use it.",
                target.name
            )
        })
        .collect();
    Ok(Plan {
        items: items.into_iter().map(|(target, _)| target).collect(),
        warnings,
        token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mount, MountKind, query::tests::container};

    fn stopped(name: &str, volume: Option<&str>) -> Container {
        Container {
            mounts: volume
                .map(|name| Mount {
                    kind: MountKind::Volume,
                    name: Some(name.into()),
                    source: "/var/lib".into(),
                    destination: "/data".into(),
                    writable: true,
                })
                .into_iter()
                .collect(),
            ..container(name, None, ContainerState::Exited)
        }
    }

    fn token(profile: &str, ids: &[&str], containers: &[Container], unnamed: &[&str]) -> String {
        let ids: Vec<_> = ids.iter().map(|id| (*id).to_owned()).collect();
        let unnamed = unnamed.iter().map(|name| (*name).to_owned()).collect();
        plan(profile, &ids, containers, &unnamed).unwrap().token
    }

    #[test]
    fn a_token_stands_for_what_was_shown() {
        let all = [stopped("a", Some("v")), stopped("b", None)];
        let (a, b) = (all[0].id.as_str(), all[1].id.as_str());
        let first = token("default", &[a, b], &all, &[]);
        assert_eq!(first, token("default", &[b, a, a], &all, &[]));
        assert_ne!(first, token("other", &[a, b], &all, &[]));
        assert_ne!(first, token("default", &[a], &all, &[]));
        assert_ne!(first, token("default", &[a, b], &all, &["v"]));
    }

    #[test]
    fn running_and_missing_containers_are_refused() {
        let ids = |container: &Container| [container.id.clone()];
        let mut up = stopped("a", None);
        for state in [
            ContainerState::Running,
            ContainerState::Restarting,
            ContainerState::Paused,
        ] {
            up.state = state;
            let error = plan("p", &ids(&up), &[up.clone()], &HashSet::new()).unwrap_err();
            assert_eq!(error.code, ErrorCode::StillRunning);
        }
        let error = plan("p", &["gone".into()], &[up], &HashSet::new()).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoSuchContainer);
    }

    #[test]
    fn a_group_action_picks_the_containers_it_can_change() {
        let mut one = stopped("a", None);
        assert!(Action::Start.applies_to(&one) && !Action::Stop.applies_to(&one));
        one.state = ContainerState::Restarting;
        assert!(!Action::Start.applies_to(&one) && Action::Stop.applies_to(&one));
    }
}
