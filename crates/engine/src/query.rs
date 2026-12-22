use std::collections::BTreeMap;

use crate::{Container, ContainerState, EngineError, ErrorCode, Health, Loop};

/// The one word that sums a container up. Ordered from worst to best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContainerStatus {
    Unhealthy,
    Looping,
    Running,
    Stopped,
}

impl Container {
    #[must_use]
    pub fn status(&self) -> ContainerStatus {
        if self.looping == Loop::Yes {
            ContainerStatus::Looping
        } else if self.state != ContainerState::Running {
            ContainerStatus::Stopped
        } else if self.health == Some(Health::Unhealthy) {
            ContainerStatus::Unhealthy
        } else {
            ContainerStatus::Running
        }
    }

    /// Something a person should look at.
    #[must_use]
    pub fn has_problem(&self) -> bool {
        self.looping != Loop::No
            || self.status() == ContainerStatus::Unhealthy
            || self.exit_code.is_some_and(|code| code != 0)
    }
}

/// The containers of one Compose project, summed up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// `None` for containers without a project.
    pub name: Option<String>,
    pub running: usize,
    pub total: usize,
    /// The worst status inside it.
    pub status: ContainerStatus,
}

/// Sorted by name, with the containers that have no project last.
#[must_use]
pub fn projects(containers: &[Container]) -> Vec<Project> {
    let mut found: BTreeMap<(bool, Option<&str>), Project> = BTreeMap::new();
    for container in containers {
        let name = container.project.as_deref();
        let project = found
            .entry((name.is_none(), name))
            .or_insert_with(|| Project {
                name: name.map(str::to_owned),
                running: 0,
                total: 0,
                status: ContainerStatus::Stopped,
            });
        project.total += 1;
        project.running += usize::from(container.state == ContainerState::Running);
        project.status = project.status.min(container.status());
    }
    found.into_values().collect()
}

/// Finds a container by its name, by `project/service`, or by the start of its ID.
pub fn find_container<'a>(
    containers: &'a [Container],
    query: &str,
) -> Result<&'a Container, EngineError> {
    if let Some(found) = containers.iter().find(|c| c.name == query || c.id == query) {
        return Ok(found);
    }
    let service = query.split_once('/');
    let matches: Vec<&Container> = containers
        .iter()
        .filter(|c| match service {
            Some((project, service)) => {
                c.project.as_deref() == Some(project) && c.service.as_deref() == Some(service)
            }
            None => !query.is_empty() && c.id.starts_with(query),
        })
        .collect();
    match matches[..] {
        [found] => Ok(found),
        [] => Err(EngineError::new(
            ErrorCode::NoSuchContainer,
            format!("There is no container {query}"),
        )
        .fix("Use its name, project/service, or the start of its ID")),
        _ => {
            let names: Vec<_> = matches.iter().map(|c| c.name.as_str()).collect();
            Err(EngineError::new(
                ErrorCode::AmbiguousContainer,
                format!("Several containers match {query}"),
            )
            .cause(names.join(", "))
            .fix("Use one of these names"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(id: &str, project: Option<&str>, state: ContainerState) -> Container {
        Container {
            id: id.into(),
            name: format!("{id}-name"),
            service: Some("web".into()),
            project: project.map(Into::into),
            image: String::new(),
            image_id: String::new(),
            state,
            health: None,
            looping: Loop::No,
            exit_code: None,
            started_at: None,
            finished_at: None,
            ports: vec![],
            mounts: vec![],
            networks: vec![],
            compose: None,
        }
    }

    #[test]
    fn project_shows_its_worst_status() {
        use ContainerState::{Exited, Restarting, Running};
        let mut unhealthy = container("c", Some("b"), Running);
        unhealthy.health = Some(Health::Unhealthy);
        let mut looping = container("d", Some("b"), Restarting);
        looping.looping = Loop::Yes;
        let all = [
            container("a", None, Running),
            container("b", Some("a"), Exited),
            looping,
            unhealthy,
            container("e", Some("b"), Running),
        ];
        let found: Vec<_> = projects(&all)
            .into_iter()
            .map(|p| (p.name, p.running, p.total, p.status))
            .collect();
        assert_eq!(
            found,
            [
                (Some("a".into()), 0, 1, ContainerStatus::Stopped),
                (Some("b".into()), 2, 3, ContainerStatus::Unhealthy),
                (None, 1, 1, ContainerStatus::Running),
            ]
        );
    }

    #[test]
    fn finds_by_name_service_and_id() {
        let all = [
            container("abc1", Some("shop"), ContainerState::Running),
            container("abc2", Some("blog"), ContainerState::Running),
            container("abd3", Some("blog"), ContainerState::Running),
        ];
        let id = |query| {
            find_container(&all, query)
                .map(|c| c.id.as_str())
                .map_err(|e| e.code)
        };
        assert_eq!(id("abc1-name"), Ok("abc1"));
        assert_eq!(id("shop/web"), Ok("abc1"));
        assert_eq!(id("abd"), Ok("abd3"));
        assert_eq!(id("abc"), Err(ErrorCode::AmbiguousContainer));
        assert_eq!(id("blog/web"), Err(ErrorCode::AmbiguousContainer));
        assert_eq!(id(""), Err(ErrorCode::NoSuchContainer));
        assert_eq!(id("name"), Err(ErrorCode::NoSuchContainer));
    }
}
