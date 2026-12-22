//! The projects in the sidebar: their order, nesting and folding.

use std::{cmp::Reverse, collections::BTreeSet};

use engine::{ContainerStatus, Project};

/// The order projects had when they were first seen, so that nothing moves while the user works.
#[derive(Debug, Clone, Default)]
pub struct Order(Vec<Option<String>>);

impl Order {
    /// Sorts the first time. After that, only adds new projects, after the others.
    pub fn update(&mut self, projects: &[Project]) {
        let mut new: Vec<&Project> = projects
            .iter()
            .filter(|project| !self.0.contains(&project.name))
            .collect();
        new.sort_by_key(|project| (Reverse(project.running > 0), &project.name));
        self.0
            .extend(new.into_iter().map(|project| project.name.clone()));
    }

    fn place(&self, project: &Project) -> (bool, usize) {
        let index = self.0.iter().position(|name| *name == project.name);
        // Containers without a project are always last.
        (project.name.is_none(), index.unwrap_or(usize::MAX))
    }

    /// Every project, each followed by the ones nested in it.
    #[must_use]
    pub fn arrange<'a>(&self, projects: &'a [Project]) -> Vec<&'a Project> {
        let children = |parent: Option<&str>| {
            let mut children: Vec<&Project> = projects
                .iter()
                .filter(|project| project.parent.as_deref() == parent)
                .collect();
            children.sort_by_key(|project| self.place(project));
            children
        };
        children(None)
            .into_iter()
            .flat_map(|top| {
                let nested = top.name.as_deref().map(|name| children(Some(name)));
                std::iter::once(top).chain(nested.unwrap_or_default())
            })
            .collect()
    }
}

/// One line of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: Option<String>,
    pub label: String,
    pub nested: bool,
    /// `None` when nothing is nested in it.
    pub folded: Option<bool>,
    /// Folded, it covers the nested projects too.
    pub status: ContainerStatus,
    pub running: usize,
    pub total: usize,
}

#[must_use]
pub fn label(project: &Project) -> &str {
    project
        .ticket
        .as_deref()
        .or(project.name.as_deref())
        .unwrap_or("No project")
}

#[must_use]
pub fn rows(projects: &[Project], order: &Order, folds: &BTreeSet<String>) -> Vec<Row> {
    let is_folded = |name: &str| folds.contains(name);
    order
        .arrange(projects)
        .into_iter()
        .filter(|project| !project.parent.as_deref().is_some_and(is_folded))
        .map(|project| {
            let nested = projects
                .iter()
                .filter(|other| other.parent.is_some() && other.parent == project.name);
            let folded = nested
                .clone()
                .next()
                .map(|_| project.name.as_deref().is_some_and(is_folded));
            let worst = nested
                .map(|other| other.status)
                .fold(project.status, Ord::min);
            Row {
                name: project.name.clone(),
                label: label(project).to_owned(),
                nested: project.parent.is_some(),
                folded,
                status: if folded == Some(true) {
                    worst
                } else {
                    project.status
                },
                running: project.running,
                total: project.total,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str, parent: Option<&str>, running: usize) -> Project {
        Project {
            name: (!name.is_empty()).then(|| name.to_owned()),
            parent: parent.map(Into::into),
            ticket: parent.map(|_| format!("ticket {name}")),
            running,
            total: 2,
            looping: 0,
            unhealthy: 0,
            status: if running > 0 {
                ContainerStatus::Running
            } else {
                ContainerStatus::Stopped
            },
        }
    }

    fn labels(projects: &[Project], order: &Order, folds: &[&str]) -> Vec<String> {
        let folds = folds.iter().map(|name| (*name).to_owned()).collect();
        rows(projects, order, &folds)
            .into_iter()
            .map(|row| row.label)
            .collect()
    }

    #[test]
    fn running_projects_first_and_no_project_last() {
        let mut order = Order::default();
        let projects = [
            project("", None, 2),
            project("a", None, 0),
            project("c", None, 1),
            project("b", None, 1),
        ];
        order.update(&projects);
        assert_eq!(
            labels(&projects, &order, &[]),
            ["b", "c", "a", "No project"]
        );
    }

    #[test]
    fn nothing_moves_when_states_change_and_new_ones_go_last() {
        let mut order = Order::default();
        order.update(&[
            project("a", None, 0),
            project("b", None, 1),
            project("", None, 1),
        ]);
        let later = [
            project("a", None, 1),
            project("aa", None, 1),
            project("b", None, 0),
            project("", None, 1),
        ];
        order.update(&later);
        assert_eq!(labels(&later, &order, &[]), ["b", "a", "aa", "No project"]);
        // Gone for a moment, as during Compose down and up.
        let without = [project("a", None, 1)];
        order.update(&without);
        order.update(&later);
        assert_eq!(labels(&later, &order, &[]), ["b", "a", "aa", "No project"]);
    }

    #[test]
    fn nested_projects_follow_their_parent_and_fold() {
        let mut bad = project("w2", Some("shop"), 1);
        bad.status = ContainerStatus::Unhealthy;
        let projects = [
            project("blog", None, 1),
            project("shop", None, 1),
            project("w1", Some("shop"), 0),
            bad,
        ];
        let mut order = Order::default();
        order.update(&projects);
        assert_eq!(
            labels(&projects, &order, &[]),
            ["blog", "shop", "ticket w2", "ticket w1"]
        );
        assert_eq!(labels(&projects, &order, &["shop"]), ["blog", "shop"]);

        let row = |folds: &BTreeSet<String>| rows(&projects, &order, folds).remove(1);
        let open = row(&BTreeSet::new());
        assert_eq!(
            (open.status, open.folded, open.total),
            (ContainerStatus::Running, Some(false), 2)
        );
        let folded = row(&BTreeSet::from(["shop".to_owned()]));
        assert_eq!(
            (folded.status, folded.total),
            (ContainerStatus::Unhealthy, 2)
        );
    }
}
