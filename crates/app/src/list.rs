//! The lines of the container list, without drawing them.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use engine::{Container, Owner, Project, Resource};

use crate::nav::Filter;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// The column titles, above a single project's rows.
    Titles,
    Header {
        project: Option<String>,
        open: bool,
    },
    Container {
        id: String,
        /// The last line of its panel.
        last: bool,
    },
    /// The column titles of volumes, images or networks.
    GroupTitles(Owner),
    Group {
        owner: Owner,
        open: bool,
    },
    Resource {
        id: String,
        last: bool,
    },
}

/// `projects` in the order to show them. A single project has no header and does not fold.
#[must_use]
pub fn items(
    projects: &[&Project],
    containers: &[Container],
    filter: &Filter,
    folded: &BTreeSet<Option<String>>,
) -> Vec<Item> {
    let mut items = Vec::new();
    for project in projects {
        if project.total == 0 || !filter.shows(project.name.as_deref()) {
            continue;
        }
        let open = if *filter == Filter::All {
            let open = !folded.contains(&project.name);
            items.push(Item::Header {
                project: project.name.clone(),
                open,
            });
            open
        } else {
            items.push(Item::Titles);
            true
        };
        if open {
            let inside = containers.iter().filter(|c| c.project == project.name);
            items.extend(inside.map(|container| Item::Container {
                id: container.id.clone(),
                last: false,
            }));
            if let Some(Item::Container { last, .. }) = items.last_mut() {
                *last = true;
            }
        }
    }
    items
}

/// The same for volumes, images or networks. `owners` in the order to show them.
#[must_use]
pub fn resource_items(
    owners: &[Owner],
    resources: &[Resource],
    filter: &Filter,
    is_folded: impl Fn(&Owner) -> bool,
) -> Vec<Item> {
    let mut items = Vec::new();
    for owner in owners {
        let review = *filter == Filter::Removable;
        let all = review || *filter == Filter::All;
        let shown = |one: &&Resource| one.owner == *owner && (!review || one.status.in_bulk());
        if !all && *filter != Filter::of(owner)
            || review && !resources.iter().any(|one| shown(&one))
        {
            continue;
        }
        let open = !all || !is_folded(owner);
        let inside = resources.iter().filter(shown).filter(|_| open);
        let mut inside: Vec<_> = inside
            .map(|one| Item::Resource {
                id: one.id.clone(),
                last: false,
            })
            .collect();
        if let Some(Item::Resource { last, .. }) = inside.last_mut() {
            *last = true;
        }
        let owner = owner.clone();
        items.push(if all {
            Item::Group { owner, open }
        } else {
            Item::GroupTitles(owner)
        });
        items.extend(inside);
    }
    items
}

/// The lines that differ, and how many replace them. Only those are measured again, so the list
/// does not jump when a container comes or goes.
#[must_use]
pub fn change(old: &[Item], new: &[Item]) -> Option<(Range<usize>, usize)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if start == old.len() && start == new.len() {
        return None;
    }
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    Some((start..old.len() - end, new.len() - end - start))
}

/// What to call each container inside its project: its service, unless several share it.
#[must_use]
pub fn names(containers: &[Container]) -> BTreeMap<String, String> {
    let mut services: BTreeMap<(&Option<String>, &str), usize> = BTreeMap::new();
    for container in containers {
        if let Some(service) = &container.service {
            *services.entry((&container.project, service)).or_default() += 1;
        }
    }
    containers
        .iter()
        .map(|container| {
            let service = container
                .service
                .as_deref()
                .filter(|service| services.get(&(&container.project, *service)) == Some(&1));
            let without_project = || {
                let project = container.project.as_deref()?;
                let rest = container.name.strip_prefix(project)?;
                rest.strip_prefix(['-', '_']).filter(|r| !r.is_empty())
            };
            let name = service
                .or_else(without_project)
                .unwrap_or(&container.name)
                .to_owned();
            (container.id.clone(), name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> Item {
        Item::Container {
            id: id.into(),
            last: false,
        }
    }

    #[test]
    fn only_the_changed_lines_are_replaced() {
        let old = [row("a"), row("b"), row("c")];
        assert_eq!(change(&old, &old), None);
        assert_eq!(
            change(&old, &[row("a"), row("x"), row("b"), row("c")]),
            Some((1..1, 1))
        );
        assert_eq!(change(&old, &[row("a"), row("c")]), Some((1..2, 0)));
        assert_eq!(change(&old, &[]), Some((0..3, 0)));
        assert_eq!(change(&[], &old), Some((0..0, 3)));
        assert_eq!(change(&[row("a"), row("a")], &[row("a")]), Some((1..2, 0)));
    }
}
