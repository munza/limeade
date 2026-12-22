use std::collections::BTreeMap;

use regex::Regex;
use serde::Deserialize;

use crate::{Container, ContainerState, ContainerStatus};

/// A `[[group]]` of the config: projects that belong under another one, such as worktrees.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Group {
    /// Matches the name of a Compose project. Its `ticket` part, if any, is the name to show.
    pub project_pattern: String,
    /// The project to nest under.
    #[serde(default)]
    pub parent: Option<String>,
}

/// Compiled groups. The first one that matches decides, and without one the name itself may say
/// that it is a worktree.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grouping(Vec<(Regex, Option<String>)>);

/// Between a project and the name of its worktree.
const WORKTREE: &str = "-wt-";

/// The containers of one Compose project, summed up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// `None` for containers without a project.
    pub name: Option<String>,
    /// The project it is nested under. That one is always in the same list.
    pub parent: Option<String>,
    /// The short name from the config's pattern, such as a ticket number.
    pub ticket: Option<String>,
    pub running: usize,
    pub total: usize,
    pub looping: usize,
    pub unhealthy: usize,
    /// The worst status inside it, without the projects nested in it.
    pub status: ContainerStatus,
}

impl Project {
    fn empty(name: Option<&str>) -> Self {
        Self {
            name: name.map(str::to_owned),
            parent: None,
            ticket: None,
            running: 0,
            total: 0,
            looping: 0,
            unhealthy: 0,
            status: ContainerStatus::Stopped,
        }
    }
}

/// `shop-wt-fix_1_0123abcd` is a worktree of `shop`, and `fix_1` is enough to tell it from others.
fn worktree(name: &str) -> (Option<String>, Option<String>) {
    let Some((parent, own)) = name.split_once(WORKTREE) else {
        return (None, None);
    };
    if parent.is_empty() || own.is_empty() {
        return (None, None);
    }
    let is_hash = |part: &str| part.len() == 8 && part.chars().all(|c| c.is_ascii_hexdigit());
    let ticket = match own.rsplit_once('_') {
        Some((ticket, hash)) if !ticket.is_empty() && is_hash(hash) => ticket,
        _ => own,
    };
    (Some(parent.to_owned()), Some(ticket.to_owned()))
}

impl Grouping {
    pub(crate) fn new(groups: &[Group]) -> Result<Self, regex::Error> {
        groups
            .iter()
            .map(|group| Ok((Regex::new(&group.project_pattern)?, group.parent.clone())))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// The parent and the ticket of a project.
    fn place(&self, name: &str) -> (Option<String>, Option<String>) {
        let found = self.0.iter().find_map(|(pattern, parent)| {
            pattern.captures(name).map(|captures| (captures, parent))
        });
        found.map_or_else(
            || worktree(name),
            |(captures, parent)| {
                let ticket = captures.name("ticket").map(|part| part.as_str().to_owned());
                // A project cannot be inside itself.
                (
                    parent.clone().filter(|parent| parent != name),
                    ticket.filter(|t| !t.is_empty()),
                )
            },
        )
    }

    /// Sorted by name, with the containers that have no project last.
    pub(crate) fn projects<'a>(
        &self,
        containers: &[Container],
        more: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Vec<Project> {
        let mut found: BTreeMap<(bool, Option<String>), Project> = BTreeMap::new();
        for name in more {
            found
                .entry((name.is_none(), name.map(str::to_owned)))
                .or_insert_with(|| Project::empty(name));
        }
        for container in containers {
            let name = container.project.as_deref();
            let project = found
                .entry((name.is_none(), name.map(str::to_owned)))
                .or_insert_with(|| Project::empty(name));
            project.total += 1;
            project.running += usize::from(container.state == ContainerState::Running);
            let status = container.status();
            project.looping += usize::from(status == ContainerStatus::Looping);
            project.unhealthy += usize::from(status == ContainerStatus::Unhealthy);
            project.status = project.status.min(status);
        }
        let mut parents = Vec::new();
        for project in found.values_mut() {
            if let Some(name) = &project.name {
                (project.parent, project.ticket) = self.place(name);
                parents.extend(project.parent.clone());
            }
        }
        // A parent without containers is still shown, so that its worktrees have a place.
        for parent in parents {
            let project = found
                .entry((false, Some(parent.clone())))
                .or_insert_with(|| Project::empty(Some(&parent)));
            // One level only: a parent is never nested itself.
            project.parent = None;
        }
        found.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Health, Loop, query::tests::container};

    fn grouping() -> Grouping {
        Grouping::new(&[Group {
            project_pattern: "^shop-wt-(?<ticket>.+)_[0-9a-f]{8}$".into(),
            parent: Some("shop".into()),
        }])
        .unwrap()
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
        let found: Vec<_> = Grouping::default()
            .projects(&all, [])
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
    fn worktrees_are_nested_and_not_counted_in_the_parent() {
        let all = [
            container("a", Some("shop"), ContainerState::Running),
            container("b", Some("shop-wt-fix_1_0123abcd"), ContainerState::Running),
            container("c", Some("other"), ContainerState::Running),
        ];
        let projects = grouping().projects(&all, []);
        let nested = projects.iter().find(|p| p.parent.is_some()).unwrap();
        assert_eq!(
            (nested.parent.as_deref(), nested.ticket.as_deref()),
            (Some("shop"), Some("fix_1"))
        );
        assert_eq!(
            projects
                .iter()
                .find(|p| p.name.as_deref() == Some("shop"))
                .unwrap()
                .total,
            1
        );
        assert_eq!(projects.len(), 3);
    }

    #[test]
    fn worktrees_nest_without_a_config() {
        let placed = |name: &str| {
            let (parent, ticket) = Grouping::default().place(name);
            (parent.unwrap_or_default(), ticket.unwrap_or_default())
        };
        let two = |parent: &str, ticket: &str| (parent.to_owned(), ticket.to_owned());
        assert_eq!(placed("shop-wt-fix_1_0123abcd"), two("shop", "fix_1"));
        assert_eq!(placed("my-shop-wt-try"), two("my-shop", "try"));
        assert_eq!(placed("shop-wt-0123abcd"), two("shop", "0123abcd"));
        for not in ["shop", "-wt-x", "shop-wt-", "shop-wtx"] {
            assert_eq!(placed(not), two("", ""), "{not}");
        }
        // The config can say that it is a project of its own.
        let own = Grouping::new(&[Group {
            project_pattern: "^shop-wt-main$".into(),
            parent: None,
        }]);
        assert_eq!(own.unwrap().place("shop-wt-main"), (None, None));
    }

    #[test]
    fn a_parent_without_containers_is_shown() {
        let all = [container(
            "b",
            Some("shop-wt-fix_1_0123abcd"),
            ContainerState::Exited,
        )];
        let projects = grouping().projects(&all, []);
        assert_eq!(projects.len(), 2);
        assert_eq!(
            (projects[0].name.as_deref(), projects[0].total),
            (Some("shop"), 0)
        );
    }

    #[test]
    fn a_project_is_never_its_own_parent_and_nesting_has_one_level() {
        let all = [container("a", Some("shop"), ContainerState::Running)];
        let group = |pattern: &str, parent: &str| Group {
            project_pattern: pattern.into(),
            parent: Some(parent.into()),
        };
        let own = Grouping::new(&[group("shop", "shop")])
            .unwrap()
            .projects(&all, []);
        assert_eq!((own.len(), own[0].parent.as_deref()), (1, None));

        let all = [
            container("a", Some("a"), ContainerState::Running),
            container("b", Some("b"), ContainerState::Running),
        ];
        let circle = Grouping::new(&[group("^a$", "b"), group("^b$", "a")]).unwrap();
        assert!(
            circle
                .projects(&all, [])
                .iter()
                .all(|project| project.parent.is_none())
        );
    }
}
