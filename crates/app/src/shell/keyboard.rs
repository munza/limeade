//! Moving through the window with the keys. The window keeps the focus itself and remembers a
//! place by what is there, so a new list does not lose it.

use engine::{Container, Owner, ResourceKind};
use gpui_kit::{Context, Window};

use super::{Shell, panes::Pane, resources::KINDS};
use crate::{
    layout,
    list::Item,
    nav::{Filter, Place},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Area {
    Sidebar,
    #[default]
    List,
    Details,
}

/// Something the keys can stop at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Spot {
    Section(Option<ResourceKind>),
    Projects(Filter),
    Header(Option<String>),
    Container(String),
    /// The line above a project's volumes, images or networks.
    Group(Owner),
    Resource(String),
    OpenTab,
    OpenShell,
    ForceStop,
    Port(u16),
    ToProject,
    /// From a container to what it uses.
    Uses(ResourceKind, String),
    /// And back, from what is used to a container.
    User(String),
    /// All of them at once.
    Variables,
    Variable(String),
}

#[derive(Debug, Default)]
pub(super) struct Cursor {
    area: Area,
    /// Per area, with its place there: when it goes, the next one takes over.
    spots: [Option<(usize, Spot)>; 3],
    /// Only after a key. With the mouse it would be in the way, and act on the wrong container.
    shown: bool,
}

impl Cursor {
    pub(super) fn is_at(&self, spot: &Spot) -> bool {
        self.shown && self.spot() == Some(spot)
    }

    /// Where the keys act, if they are in use.
    fn focused(&self) -> Option<&Spot> {
        self.spot().filter(|_| self.shown)
    }

    fn spot(&self) -> Option<&Spot> {
        self.spots[self.area as usize]
            .as_ref()
            .map(|(_, spot)| spot)
    }

    fn set(&mut self, area: Area, index: usize, spot: Spot) {
        self.area = area;
        self.spots[area as usize] = Some((index, spot));
    }

    /// Another list has nothing to do with the place in the last one.
    pub(super) fn leave_list(&mut self) {
        self.spots[Area::List as usize] = None;
    }
}

impl Shell {
    /// Where the keys act. The log has no spots: there they scroll.
    pub(super) fn focused(&self) -> Option<&Spot> {
        let in_log = self.nav.active_tab().is_some() && self.cursor.area == Area::List;
        let hidden = self.cursor.area != Area::Sidebar && !self.shows_list();
        self.cursor.focused().filter(|_| !in_log && !hidden)
    }

    pub(super) fn cursor_in(&self, pane: Pane) -> bool {
        let area = match pane {
            Pane::Logs => Area::List,
            Pane::Details => Area::Details,
            Pane::Stats => return false,
        };
        self.cursor.shown && self.cursor.area == area
    }

    fn spots(&self, area: Area) -> Vec<Spot> {
        match area {
            Area::Sidebar if self.saved.sidebar_hidden => vec![],
            Area::Sidebar => {
                let rows = self.sidebar_rows().into_iter().map(|(filter, _)| filter);
                let rows = std::iter::once(Filter::All).chain(rows).map(Spot::Projects);
                let rows = rows.filter(|_| self.is_readable());
                let sections = std::iter::once(None).chain(KINDS.map(Some));
                sections.map(Spot::Section).chain(rows).collect()
            }
            Area::List | Area::Details if !self.shows_list() => vec![],
            Area::List if self.nav.active_tab().is_some() || !self.is_readable() => vec![],
            Area::List => self.items.iter().filter_map(spot_of).collect(),
            Area::Details => match self.nav.active_tab() {
                Some(tab) if !self.panes(&tab.id).shows(Pane::Details) => vec![],
                _ => self.detail_spots(),
            },
        }
    }

    fn detail_spots(&self) -> Vec<Spot> {
        if let Some(resource) = self.detailed_resource() {
            return Self::resource_spots(resource);
        }
        let tab = self.nav.active_tab().map(|tab| &tab.id);
        let id = tab.or(self.selected.as_ref().map(|selected| &selected.id));
        let Some(container) = id.and_then(|id| self.container(id)) else {
            return vec![];
        };
        let ports = layout::open_ports(&container.ports);
        let mut spots = Vec::new();
        if tab.is_none() {
            spots.push(Spot::OpenTab);
        }
        if self.can_open_shell(container) {
            spots.push(Spot::OpenShell);
        }
        if self.can_force_stop(container) {
            spots.push(Spot::ForceStop);
        }
        let uses = |kind| {
            let used = used_by(container, kind).into_iter();
            used.map(move |key| Spot::Uses(kind, key))
        };
        spots.extend(uses(ResourceKind::Image));
        spots.extend(ports.into_iter().map(Spot::Port));
        spots.extend(container.project.is_some().then_some(Spot::ToProject));
        spots.extend(uses(ResourceKind::Volume));
        spots.extend(uses(ResourceKind::Network));
        let variables = self.variables(&container.id);
        spots.extend((!variables.is_empty()).then_some(Spot::Variables));
        spots.extend(variables.into_iter().map(Spot::Variable));
        spots
    }

    /// After the list or the place changed: a spot that is gone gives way to the next one.
    pub(super) fn sync_cursor(&mut self) {
        let tab = self.nav.active_tab().map(|tab| self.panes(&tab.id));
        for area in [Area::Sidebar, Area::List, Area::Details] {
            if area == Area::List && tab.is_some() {
                // For when the list is back.
                continue;
            }
            let spots = self.spots(area);
            let now = &mut self.cursor.spots[area as usize];
            if let Some((index, spot)) = now.take() {
                let found = spots.iter().position(|other| *other == spot);
                let index = found.unwrap_or(index).min(spots.len().saturating_sub(1));
                *now = spots.into_iter().nth(index).map(|spot| (index, spot));
            }
        }
        self.cursor.area = match self.cursor.area {
            Area::List if tab.is_some_and(|tab| !tab.shows(Pane::Logs)) => Area::Details,
            Area::Details if tab.is_some_and(|tab| !tab.shows(Pane::Details)) => Area::List,
            Area::Details if tab.is_none() && !self.has_details() => Area::List,
            Area::Sidebar if self.saved.sidebar_hidden => Area::List,
            area => area,
        };
    }

    /// A click moves the place too, so that the keys go on from there.
    pub(super) fn clicked(&mut self, area: Area, spot: Spot) {
        self.cursor.shown = false;
        if let Some(index) = self.spots(area).iter().position(|other| *other == spot) {
            self.cursor.set(area, index, spot);
        }
    }

    pub(super) fn step(&mut self, by: isize, cx: &mut Context<'_, Self>) {
        let area = self.cursor.area;
        if area == Area::List && self.shows_containers() && self.log_in_view().is_some() {
            self.cursor.shown = true;
            return self.scroll_log(by, cx);
        }
        let spots = self.spots(area);
        let index = match &self.cursor.spots[area as usize] {
            Some((index, _)) => index
                .saturating_add_signed(by)
                .min(spots.len().saturating_sub(1)),
            None => 0,
        };
        self.stop_at(area, index, cx);
    }

    fn stop_at(&mut self, area: Area, index: usize, cx: &mut Context<'_, Self>) {
        let Some(spot) = self.spots(area).into_iter().nth(index) else {
            return;
        };
        self.cursor.set(area, index, spot.clone());
        self.cursor.shown = true;
        self.reveal.set(true);
        if area == Area::List {
            let line = self
                .items
                .iter()
                .position(|item| spot_of(item).as_ref() == Some(&spot));
            if let Some(line) = line {
                self.list.scroll_to_reveal_item(line);
            }
        }
        if let Spot::Resource(id) = &spot {
            self.choose(id, false, cx);
        }
        // Open details follow the list.
        if let Spot::Container(id) = &spot
            && self
                .selected
                .as_ref()
                .is_some_and(|selected| selected.id != *id)
            && let Some(container) = self.container(id).cloned()
        {
            self.select(&container, cx);
        }
        cx.notify();
    }

    /// Goes to an area, at the place it was left.
    fn enter(&mut self, area: Area, cx: &mut Context<'_, Self>) {
        if area == Area::List && self.log_in_view().is_some() {
            self.cursor.area = area;
            self.cursor.shown = true;
            return cx.notify();
        }
        let index = self.cursor.spots[area as usize]
            .as_ref()
            .map(|(index, _)| *index);
        let index = index.unwrap_or_else(|| {
            // The first time, at what is selected there.
            let selected = match area {
                Area::Sidebar => self.selected_project().map(Spot::Projects),
                Area::List if self.section().is_some() => self
                    .current_resource()
                    .map(|chosen| Spot::Resource(chosen.id.clone())),
                Area::List => self
                    .selected
                    .as_ref()
                    .map(|s| Spot::Container(s.id.clone())),
                Area::Details => None,
            };
            let spots = self.spots(area);
            spots
                .iter()
                .position(|spot| Some(spot) == selected.as_ref())
                .unwrap_or_default()
        });
        self.stop_at(area, index, cx);
    }

    /// Left and right fold and unfold first, and then move to the next area.
    pub(super) fn sideways(&mut self, right: bool, cx: &mut Context<'_, Self>) {
        match self.focused().cloned() {
            Some(Spot::Projects(Filter::Project(name))) => {
                let rows = self.sidebar_rows();
                let row = rows
                    .iter()
                    .find(|(_, row)| row.name.as_ref() == Some(&name));
                if row.and_then(|(_, row)| row.folded) == Some(right) {
                    return self.toggle_fold(&name, cx);
                }
            }
            Some(Spot::Header(name)) if self.list_folds.contains(&name) == right => {
                return self.toggle_list_fold(&name, cx);
            }
            Some(Spot::Group(owner)) if self.is_group_folded(&owner) == right => {
                return self.toggle_group(&owner, cx);
            }
            _ => {}
        }
        let tab = self.nav.active_tab().is_some() && self.log_in_view().is_none();
        let to = match (self.cursor.area, right) {
            (Area::Sidebar, true) if tab => Area::Details,
            (Area::Sidebar, true) => Area::List,
            (Area::List, true) => Area::Details,
            (Area::Details, false) if !tab => Area::List,
            (Area::List | Area::Details, false) => Area::Sidebar,
            (Area::Sidebar, false) | (Area::Details, true) => return,
        };
        self.enter(to, cx);
    }

    pub(super) fn activate(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(spot) = self.focused().cloned() else {
            return;
        };
        match spot {
            Spot::Section(section) => self.go_to_section(section, cx),
            Spot::Projects(filter) => self.go(self.list_place(filter), cx),
            Spot::Group(owner) => self.toggle_group(&owner, cx),
            Spot::Resource(id) => {
                // As for a container: first its details, and then what it leads to.
                if self.resources.detailed() != Some(&id) {
                    self.show_resource_details(&id, cx);
                } else if let Some(kind) = self.section() {
                    self.show_users(kind, &id, window, cx);
                }
            }
            Spot::Uses(kind, key) => self.show_resource(kind, &key, cx),
            Spot::User(id) => self.show_container(&id, cx),
            Spot::Header(name) => self.toggle_list_fold(&name, cx),
            Spot::Container(id) => {
                let Some(container) = self.container(&id).cloned() else {
                    return;
                };
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|selected| selected.id == id)
                {
                    self.open(&container, cx);
                } else {
                    self.select(&container, cx);
                }
            }
            Spot::Variables => self.reveal_all(cx),
            Spot::Variable(name) => self.reveal_variable(&name, cx),
            Spot::ToProject if self.section().is_some() => {
                if let Some(resource) = self.detailed_resource().cloned() {
                    self.go_to_owner(&resource, cx);
                }
            }
            Spot::OpenTab | Spot::OpenShell | Spot::ForceStop | Spot::Port(_) | Spot::ToProject => {
                let Some(container) = self.current().cloned() else {
                    return;
                };
                match spot {
                    Spot::OpenTab => self.open(&container, cx),
                    Spot::OpenShell => self.open_shell(&container.id, cx),
                    Spot::ForceStop => self.act(engine::Action::Kill, &[container.id], cx),
                    Spot::Port(port) => cx.open_url(&layout::url(port)),
                    _ => self.go(
                        Place::List(Filter::project(container.project.as_deref())),
                        cx,
                    ),
                }
            }
        }
        window.refresh();
    }
}

fn spot_of(item: &Item) -> Option<Spot> {
    match item {
        Item::Titles => None,
        Item::Header { project, .. } => Some(Spot::Header(project.clone())),
        Item::Container { id, .. } => Some(Spot::Container(id.clone())),
        Item::GroupTitles(_) => None,
        Item::Group { owner, .. } => Some(Spot::Group(owner.clone())),
        Item::Resource { id, .. } => Some(Spot::Resource(id.clone())),
    }
}

/// What a container uses, as links name it: an image by its ID, the others by name.
pub(super) fn used_by(container: &Container, kind: ResourceKind) -> Vec<String> {
    match kind {
        ResourceKind::Image => vec![container.image_id.clone()],
        ResourceKind::Volume => {
            let mounts = container.mounts.iter();
            mounts.filter_map(|mount| mount.name.clone()).collect()
        }
        ResourceKind::Network => container.networks.clone(),
    }
}
