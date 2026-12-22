//! `projects.toml`: where each Compose project came from. After a `down`, no container is left to
//! tell, and the project can still be brought up again.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::{Client, Compose, Container, EngineError, ErrorCode, store::Store};

const STORE: Store = Store {
    name: "projects",
    what: "projects",
};

type Projects = BTreeMap<String, Compose>;

/// A Compose project with the files that make it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownProject {
    pub name: String,
    pub compose: Compose,
    /// What it needs and is not there. Without these it cannot be brought up.
    pub missing: Vec<PathBuf>,
}

impl KnownProject {
    fn new(name: String, compose: Compose) -> Self {
        let files = compose.config_files.iter();
        let needed = files
            .chain(&compose.working_dir)
            .chain(&compose.environment_files);
        Self {
            missing: needed.filter(|path| !path.exists()).cloned().collect(),
            name,
            compose,
        }
    }
}

/// Compose's own rule. The name also becomes a file name and an argument.
pub(crate) fn is_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.starts_with(plain) && name.chars().all(|c| plain(c) || "-_".contains(c))
}

/// What the containers say. Where they differ, the one that started last is right: it was made by
/// the latest `up`.
fn seen(containers: &[Container]) -> Projects {
    let mut containers: Vec<_> = containers.iter().collect();
    containers.sort_by_key(|container| container.started_at);
    let found = containers.into_iter().filter_map(|container| {
        let (name, compose) = (container.project.as_ref()?, container.compose.as_ref()?);
        // A project can also come from standard input or from a registry.
        let has_files = !compose.config_files.is_empty()
            && compose.config_files.iter().all(|file| file.is_absolute());
        (has_files && is_name(name)).then(|| (name.clone(), compose.clone()))
    });
    found.collect()
}

pub(crate) async fn projects(
    folder: &Path,
    client: &Client,
    containers: &[Container],
) -> Result<Vec<KnownProject>, EngineError> {
    let profile = &client.profile;
    let seen = seen(containers);
    let mut all: Projects = STORE.read(folder, profile)?;
    if seen
        .iter()
        .any(|(name, compose)| all.get(name) != Some(compose))
    {
        all = STORE.change(folder, profile, |all: &mut Projects| all.extend(seen))?;
    }
    let used: BTreeSet<_> = containers
        .iter()
        .filter_map(|container| container.project.as_deref())
        .collect();
    let mut gone: Vec<String> = all
        .iter()
        .filter(|(name, compose)| {
            !used.contains(name.as_str()) && !compose.config_files.iter().any(|file| file.exists())
        })
        .map(|(name, _)| name.clone())
        .collect();
    if !gone.is_empty() {
        let volumes = client.connection.list_volumes().await?;
        gone.retain(|name| {
            let own = |volume: &crate::resources::Raw| volume.project.as_ref() == Some(name);
            !volumes.iter().any(own)
        });
    }
    if !gone.is_empty() {
        all = STORE.change(folder, profile, |all: &mut Projects| {
            all.retain(|name, _| !gone.contains(name));
        })?;
    }
    Ok(all
        .into_iter()
        .map(|(name, compose)| KnownProject::new(name, compose))
        .collect())
}

/// One project, with what its containers say now, if it has any.
pub(crate) fn find(
    folder: &Path,
    profile: &str,
    containers: &[Container],
    name: &str,
) -> Result<KnownProject, EngineError> {
    let known = seen(containers).remove(name);
    let known = match known {
        Some(compose) => Some(compose),
        None => STORE.read::<Projects>(folder, profile)?.remove(name),
    };
    let known = known.ok_or_else(|| {
        let exists = |container: &Container| container.project.as_deref() == Some(name);
        if containers.iter().any(exists) {
            EngineError::new(
                ErrorCode::FileMissing,
                format!("Where the Compose file of {name} is, is not known"),
            )
            .fix("Bring it up in a terminal, in the folder of that file")
        } else {
            EngineError::no_such_project(name)
        }
    })?;
    Ok(KnownProject::new(name.to_owned(), known))
}

pub(crate) async fn forget(folder: &Path, client: &Client, name: &str) -> Result<(), EngineError> {
    let containers = client.containers().await?;
    if containers
        .iter()
        .any(|container| container.project.as_deref() == Some(name))
    {
        return Err(EngineError::new(
            ErrorCode::InUse,
            format!("{name} still has containers, so it stays on the list"),
        )
        .fix("Bring it down first"));
    }
    let mut found = false;
    STORE.change(folder, &client.profile, |all: &mut Projects| {
        found = all.remove(name).is_some();
    })?;
    if found {
        Ok(())
    } else {
        Err(EngineError::no_such_project(name))
    }
}

/// For a profile that was deleted with its data.
pub(crate) fn clear(folder: &Path, profile: &str) -> Result<(), EngineError> {
    STORE.change(folder, profile, Projects::clear).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContainerState, query::tests::container};

    #[test]
    fn names_are_those_that_compose_allows() {
        assert!(is_name("shop") && is_name("shop-wt_1") && is_name("1"));
        for name in ["", "-v", "_a", "Shop", "a.b", "a/b", "a b"] {
            assert!(!is_name(name), "{name}");
        }
    }

    #[test]
    fn the_latest_start_says_where_the_files_are() {
        let made = |name: &str, file: &str, at: i64| Container {
            compose: Some(Compose {
                config_files: vec![file.into()],
                working_dir: None,
                environment_files: vec![],
            }),
            started_at: Some(time::OffsetDateTime::from_unix_timestamp(at).unwrap()),
            ..container(name, Some("shop"), ContainerState::Running)
        };
        let all = [made("a", "/new.yaml", 2), made("b", "/old.yaml", 1)];
        let found = seen(&all);
        assert_eq!(found["shop"].config_files, [PathBuf::from("/new.yaml")]);
        assert!(seen(&[made("a", "-", 1)]).is_empty(), "standard input");
    }
}
