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
pub(crate) mod tests {
    use super::*;

    pub(crate) fn container(id: &str, project: Option<&str>, state: ContainerState) -> Container {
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
