//! Volumes, images and networks: reading them, their lists, and what is ticked there.

use std::collections::{BTreeMap, BTreeSet};

use engine::{EngineError, Owner, Project, Resource, ResourceKind, ResourceStatus};
use futures_util::future;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Task,
    accesskit::{Role, Toggled},
    assets,
    base::TestSupportExt,
    component::IconName,
    div,
    prelude::FluentBuilder,
    px,
};

use super::{
    Shell,
    containers::{GAP, Slice, cell, columns, name_column, panel, titles},
    dialog::Dialog,
    keyboard::{Area, Spot},
    usage,
};
use crate::{
    columns::{Column, Widths},
    layout::sized,
    list::Item,
    nav::{Filter, Place},
    theme::Tokens,
    tree::{self, Row},
    widgets::{badge, button, icon, icon_button, link, ring, tick_box},
};

pub(super) const KINDS: [ResourceKind; 3] = [
    ResourceKind::Volume,
    ResourceKind::Image,
    ResourceKind::Network,
];

/// What was read of the current profile, and what the user did with it.
#[derive(Default)]
pub(super) struct Resources {
    lists: BTreeMap<ResourceKind, Vec<Resource>>,
    /// Why the last read failed.
    error: Option<EngineError>,
    reading: Option<Task<()>>,
    /// Something changed during a read, so one more has to follow.
    again: bool,
    /// Of volumes, by name. They come later than the list.
    sizes: BTreeMap<String, u64>,
    counting: Option<Task<()>>,
    ticked: BTreeSet<(ResourceKind, String)>,
    folds: BTreeSet<(ResourceKind, Owner)>,
    /// The row that was clicked, or that a link led to.
    chosen: Option<String>,
    /// Whether its details are open.
    detailed: bool,
}

impl Resources {
    pub(super) fn leave_list(&mut self) {
        self.chosen = None;
        self.detailed = false;
    }

    /// The one whose details are open.
    pub(super) fn detailed(&self) -> Option<&String> {
        self.chosen.as_ref().filter(|_| self.detailed)
    }

    pub(super) fn close_details(&mut self) {
        self.detailed = false;
    }
}

/// A section's name.
pub(super) fn section_name(section: Option<ResourceKind>) -> &'static str {
    match section {
        None => "Containers",
        Some(ResourceKind::Volume) => "Volumes",
        Some(ResourceKind::Image) => "Images",
        Some(ResourceKind::Network) => "Networks",
    }
}

pub(super) fn section_icon(section: Option<ResourceKind>) -> gpui_kit::component::Icon {
    match section {
        None => icon(IconName::LayoutDashboard),
        Some(ResourceKind::Volume) => icon(assets::IconName::HardDrive),
        Some(ResourceKind::Image) => icon(assets::IconName::Layers),
        Some(ResourceKind::Network) => icon(assets::IconName::Network),
    }
}

/// Such as "1 volume" and "3 volumes".
pub(super) fn count_of(count: usize, word: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {word}{plural}")
}

pub(super) fn status_word(status: ResourceStatus) -> &'static str {
    match status {
        ResourceStatus::InUse => "In use",
        ResourceStatus::Unused => "Unused",
        ResourceStatus::Rebuildable => "Rebuildable",
        ResourceStatus::LikelyData => "Likely data",
        ResourceStatus::Unknown => "Unknown",
    }
}

impl Shell {
    pub(super) fn section(&self) -> Option<ResourceKind> {
        self.nav.open().section
    }

    /// `None` until it was read.
    pub(super) fn resources_of(&self, kind: ResourceKind) -> Option<&[Resource]> {
        self.resources.lists.get(&kind).map(Vec::as_slice)
    }

    pub(super) fn resource(&self, kind: ResourceKind, id: &str) -> Option<&Resource> {
        let mut all = self.resources_of(kind)?.iter();
        all.find(|resource| resource.id == id)
    }

    /// Reads all lists. While that goes on, a new request waits for its end.
    pub(super) fn read_resources(&mut self, cx: &mut Context<'_, Self>) {
        if !self.is_connected() {
            return;
        }
        if self.resources.reading.is_some() {
            self.resources.again = true;
            return;
        }
        let answers = KINDS.map(|kind| self.source.backend.resources(kind));
        self.resources.reading = Some(cx.spawn(async move |this, cx| {
            let lists = future::try_join_all(answers).await;
            let shown = this.update(cx, |this, cx| {
                this.resources.reading = None;
                match lists {
                    Ok(lists) => {
                        this.resources.lists = KINDS.into_iter().zip(lists).collect();
                        this.resources.error = None;
                    }
                    Err(error) => this.resources.error = Some(error),
                }
                this.untick_missing();
                if std::mem::take(&mut this.resources.again) {
                    this.read_resources(cx);
                }
                this.count_sizes(cx);
                this.refresh(cx);
            });
            if shown.is_err() {
                tracing::debug!("lists came after the window closed");
            }
        }));
    }

    /// Only for what shows them. The engine keeps them, so asking again costs little.
    pub(super) fn count_sizes(&mut self, cx: &mut Context<'_, Self>) {
        let cleanup = matches!(self.dialog, Some(Dialog::Cleanup(_)));
        let wanted = cleanup || self.section() == Some(ResourceKind::Volume);
        if !wanted || self.resources.counting.is_some() || !self.is_connected() {
            return;
        }
        let answer = self.source.backend.volume_sizes();
        self.resources.counting = Some(cx.spawn(async move |this, cx| {
            let sizes = answer.await;
            let shown = this.update(cx, |this, cx| {
                this.resources.counting = None;
                match sizes {
                    Ok(sizes) => this.resources.sizes = sizes,
                    Err(error) => tracing::warn!(%error, "sizes of volumes not read"),
                }
                cx.notify();
            });
            if shown.is_err() {
                tracing::debug!("sizes came after the window closed");
            }
        }));
    }

    fn untick_missing(&mut self) {
        let lists = &self.resources.lists;
        self.resources.ticked.retain(|(kind, id)| {
            let mut all = lists.get(kind).into_iter().flatten();
            all.any(|one| one.id == *id && one.status.is_unused())
        });
    }

    /// The projects of a section, also those that only have something left behind there.
    pub(super) fn section_projects(&self, kind: ResourceKind) -> Vec<Project> {
        let all = self.resources_of(kind).unwrap_or_default();
        let count = |project: &Project| {
            let owner = project.name.clone().map_or(Owner::Nobody, Owner::Project);
            all.iter().filter(|one| one.owner == owner).count()
        };
        let names = all.iter().filter_map(|one| match &one.owner {
            Owner::Project(name) => Some(Some(name.as_str())),
            Owner::Nobody => Some(None),
            Owner::Shared => None,
        });
        let engine = &self.source.engine;
        let mut projects = engine.projects_with(&self.snapshot.containers, names);
        for project in &mut projects {
            project.total = count(project);
        }
        let parents: BTreeSet<_> = projects
            .iter()
            .filter(|project| project.total > 0)
            .filter_map(|project| project.parent.clone())
            .collect();
        projects.retain(|project| {
            let name = project.name.as_ref();
            project.total > 0 || name.is_some_and(|name| parents.contains(name))
        });
        projects
    }

    /// Whose items the section has, in the order to show them.
    fn owners(&self, kind: ResourceKind) -> Vec<Owner> {
        let projects = self.section_projects(kind);
        let arranged = self.order.arrange(&projects).into_iter();
        let mut owners: Vec<Owner> = arranged
            .filter(|project| project.total > 0)
            .filter_map(|project| project.name.clone().map(Owner::Project))
            .collect();
        let all = self.resources_of(kind).unwrap_or_default();
        for last in [Owner::Shared, Owner::Nobody] {
            if all.iter().any(|one| one.owner == last) {
                owners.push(last);
            }
        }
        owners
    }

    pub(super) fn section_items(&self, kind: ResourceKind, filter: &Filter) -> Vec<Item> {
        let all = self.resources_of(kind).unwrap_or_default();
        let folded = |owner: &Owner| self.resources.folds.contains(&(kind, owner.clone()));
        crate::list::resource_items(&self.owners(kind), all, filter, folded)
    }

    /// The lines of the sidebar under All projects.
    pub(super) fn sidebar_rows(&self) -> Vec<(Filter, Row)> {
        let folds = self.folds_here();
        let with_filter = |row: Row| (Filter::project(row.name.as_deref()), row);
        let Some(kind) = self.section() else {
            let rows = tree::rows(&self.projects, &self.order, &folds);
            return rows.into_iter().map(with_filter).collect();
        };
        let projects = self.section_projects(kind);
        let rows = tree::rows(&projects, &self.order, &folds);
        let mut rows: Vec<_> = rows.into_iter().map(with_filter).collect();
        let all = self.resources_of(kind).unwrap_or_default();
        let shared = all.iter().filter(|one| one.owner == Owner::Shared).count();
        if shared > 0 {
            let row = Row {
                name: None,
                label: "Shared".into(),
                nested: false,
                folded: None,
                status: engine::ContainerStatus::Running,
                running: 0,
                total: shared,
            };
            // Before what belongs to nobody.
            let last = rows
                .last()
                .is_some_and(|(filter, _)| *filter == Filter::NoProject);
            rows.insert(rows.len() - usize::from(last), (Filter::Shared, row));
        }
        rows
    }

    /// The list of the current section with this filter.
    pub(super) fn list_place(&self, filter: Filter) -> Place {
        match self.section() {
            Some(kind) => Place::Resources(kind, filter),
            None => Place::List(filter),
        }
    }

    pub(super) fn owner_label(&self, owner: &Owner) -> String {
        match owner {
            Owner::Shared => "Shared".into(),
            Owner::Nobody => "No project".into(),
            Owner::Project(name) => {
                // Also the short name of a project without containers.
                let projects = self.source.engine.projects_with(&[], [Some(name.as_str())]);
                let found = projects.iter().find(|one| one.name.as_ref() == Some(name));
                found.map_or_else(|| name.clone(), |project| tree::label(project).to_owned())
            }
        }
    }

    /// Follows a link to a volume, an image or a network, by its ID or one of its names.
    pub(super) fn show_resource(
        &mut self,
        kind: ResourceKind,
        key: &str,
        cx: &mut Context<'_, Self>,
    ) {
        let mut all = self.resources_of(kind).unwrap_or_default().iter();
        let is_it = |one: &&Resource| {
            one.id == key || one.name == key || one.tags.iter().any(|tag| tag == key)
        };
        let Some(found) = all.find(is_it) else {
            self.notice = Some(format!("The {} {key} is not in the list", kind.word()));
            return cx.notify();
        };
        let (id, owner) = (found.id.clone(), found.owner.clone());
        self.resources.folds.remove(&(kind, owner.clone()));
        self.go(Place::Resources(kind, Filter::of(&owner)), cx);
        self.resources.chosen = Some(id.clone());
        self.resources.detailed = true;
        self.clicked(Area::List, Spot::Resource(id.clone()));
        let line = |item: &Item| matches!(item, Item::Resource { id: other, .. } if *other == id);
        if let Some(index) = self.items.iter().position(line) {
            self.list.scroll_to_reveal_item(index);
        }
        cx.notify();
    }

    /// Goes to a container's project and opens its details there.
    pub(super) fn show_container(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        if let Some(container) = self.container(id).cloned() {
            let filter = Filter::project(container.project.as_deref());
            self.go(Place::List(filter), cx);
            self.select(&container, cx);
            self.show_line(id, cx);
        }
    }

    pub(super) fn toggle_group(&mut self, owner: &Owner, cx: &mut Context<'_, Self>) {
        let Some(kind) = self.section() else {
            return;
        };
        let key = (kind, owner.clone());
        if !self.resources.folds.remove(&key) {
            self.resources.folds.insert(key);
        }
        self.refresh(cx);
    }

    pub(super) fn unfold_groups(&mut self, kind: ResourceKind) {
        self.resources.folds.retain(|(other, _)| *other != kind);
    }

    /// Says that the list is not whole, with the way out.
    pub(super) fn render_review(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let kind = self.section()?;
        if self.nav.open().filter != Filter::Removable {
            return None;
        }
        let tokens = Tokens::of(cx);
        let things = section_name(Some(kind)).to_lowercase();
        Some(
            div()
                .id("review")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(14.))
                .py(px(8.))
                .rounded(px(9.))
                .border_1()
                .border_color(tokens.line)
                .bg(tokens.pane)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("Only {things} that can be removed")),
                )
                .child(
                    button("show-all", "Show all", true, cx).on_click(cx.listener(
                        move |this, _, _, cx| this.go(Place::Resources(kind, Filter::All), cx),
                    )),
                )
                .into_any_element(),
        )
    }

    pub(super) fn is_group_folded(&self, owner: &Owner) -> bool {
        let kind = self.section();
        kind.is_some_and(|kind| self.resources.folds.contains(&(kind, owner.clone())))
    }

    /// Open details follow the row.
    pub(super) fn choose(&mut self, id: &str, open: bool, cx: &mut Context<'_, Self>) {
        self.resources.chosen = Some(id.to_owned());
        self.resources.detailed |= open;
        cx.notify();
    }

    pub(super) fn show_resource_details(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        self.choose(id, true, cx);
    }

    /// The one that a shortcut works on: the focused row, or the clicked one.
    pub(super) fn current_resource(&self) -> Option<&Resource> {
        let kind = self.section().filter(|_| self.shows_list())?;
        let id = match self.focused() {
            Some(Spot::Resource(id)) => id,
            Some(Spot::Group(_)) => return None,
            _ => self.resources.chosen.as_ref()?,
        };
        self.resource(kind, id)
    }

    /// The project whose items the shortcuts work on.
    pub(super) fn current_owner(&self) -> Option<Owner> {
        let filter = &self.nav.open().filter;
        self.section().filter(|_| self.shows_list())?;
        match (self.focused(), self.current_resource()) {
            (Some(Spot::Group(owner)), _) => Some(owner.clone()),
            (_, Some(resource)) => Some(resource.owner.clone()),
            _ => match filter {
                Filter::All | Filter::Removable => None,
                Filter::Project(name) => Some(Owner::Project(name.clone())),
                Filter::Shared => Some(Owner::Shared),
                Filter::NoProject => Some(Owner::Nobody),
            },
        }
    }

    pub(super) fn is_ticked(&self, kind: ResourceKind, id: &str) -> bool {
        self.resources.ticked.contains(&(kind, id.to_owned()))
    }

    /// Only what can be removed.
    pub(super) fn toggle_tick(&mut self, kind: ResourceKind, id: &str, cx: &mut Context<'_, Self>) {
        let key = (kind, id.to_owned());
        let allowed = self
            .resource(kind, id)
            .is_some_and(|one| one.status.is_unused());
        if !self.resources.ticked.remove(&key) && allowed {
            self.resources.ticked.insert(key);
        }
        cx.notify();
    }

    fn of_owner<'a>(
        &'a self,
        kind: ResourceKind,
        owner: &'a Owner,
    ) -> impl Iterator<Item = &'a Resource> {
        let all = self.resources_of(kind).unwrap_or_default().iter();
        all.filter(move |one| one.owner == *owner)
    }

    /// The IDs that are ticked in one project.
    pub(super) fn ticked_in(&self, kind: ResourceKind, owner: &Owner) -> Vec<String> {
        self.of_owner(kind, owner)
            .filter(|one| self.is_ticked(kind, &one.id))
            .map(|one| one.id.clone())
            .collect()
    }

    pub(super) fn removable_in(&self, kind: ResourceKind, owner: &Owner) -> usize {
        self.of_owner(kind, owner)
            .filter(|one| one.status.goes_with_all())
            .count()
    }

    pub(super) fn can_tick_more(&self, kind: ResourceKind, owner: &Owner) -> bool {
        let mut all = self.of_owner(kind, owner);
        all.any(|one| one.status.goes_with_all() && !self.is_ticked(kind, &one.id))
    }

    pub(super) fn tick_all(
        &mut self,
        kind: ResourceKind,
        owner: &Owner,
        on: bool,
        cx: &mut Context<'_, Self>,
    ) {
        let all: Vec<_> = self
            .of_owner(kind, owner)
            .filter(|one| !on || one.status.goes_with_all())
            .map(|one| (kind, one.id.clone()))
            .collect();
        for key in all {
            if on {
                self.resources.ticked.insert(key);
            } else {
                self.resources.ticked.remove(&key);
            }
        }
        cx.notify();
    }

    /// By its name, once it was counted.
    pub(super) fn volume_size(&self, id: &str) -> Option<u64> {
        self.resources.sizes.get(id).copied()
    }

    pub(super) fn size_text(&self, resource: &Resource) -> String {
        let known = self.volume_size(&resource.id);
        match resource.size.or(known) {
            Some(size) => usage::size(size),
            None if resource.kind != ResourceKind::Volume => String::new(),
            None if self.resources.counting.is_some() => "…".into(),
            None => "–".into(),
        }
    }

    /// Why the section shows no rows.
    pub(super) fn why_no_resources(&self, kind: ResourceKind) -> (String, String) {
        let things = section_name(Some(kind)).to_lowercase();
        if self.resources_of(kind).is_none() {
            return match &self.resources.error {
                Some(error) => (
                    error.message.clone(),
                    error.cause.clone().unwrap_or_default(),
                ),
                None => (format!("Reading {things}…"), String::new()),
            };
        }
        if self.nav.open().filter == Filter::Removable {
            let title = format!("No {things} can be removed");
            return (title, "All are in use.".into());
        }
        let place = match self.nav.open().filter {
            Filter::All => &self.snapshot.profile,
            _ => "this project",
        };
        (format!("No {things} in {place}"), String::new())
    }

    pub(super) fn render_group_titles(
        &self,
        index: usize,
        owner: &Owner,
        widths: Widths,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let Some(kind) = self.section() else {
            return div().into_any_element();
        };
        let tools = self.render_tick_tools(kind, owner, cx);
        let ticked = tools.is_some();
        let row = columns()
            .text_size(tokens.label_size())
            .text_color(tokens.ink3)
            .child(tick_column())
            .child(name_column().child("Name"));
        let row = match tools {
            // They take the place of the titles, so that they stay in reach.
            Some(tools) => row.child(tools.text_size(tokens.ui_size)),
            None => row.children(titles(index, widths, cx)),
        };
        panel(Slice::First, &tokens)
            .child(row.when(!ticked, |row| row.child(tool_column())))
            .into_any_element()
    }

    pub(super) fn render_group(
        &self,
        index: usize,
        owner: &Owner,
        open: bool,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let Some(kind) = self.section() else {
            return div().into_any_element();
        };
        let label = self.owner_label(owner);
        let hover = tokens.hover;
        let here = self.cursor.is_at(&Spot::Group(owner.clone()));
        let unused = self.of_owner(kind, owner);
        let removable = unused.filter(|one| one.status.is_unused()).count();
        let clicked = owner.clone();
        let header = columns()
            .id("group")
            .map(|row| ring(row, here, &tokens))
            .test_support()
            .role(Role::Button)
            .aria_label(format!("{label} {}s", kind.word()))
            .aria_expanded(open)
            .rounded(px(7.))
            .hover(move |style| style.bg(hover))
            .gap(px(8.))
            .child(div().text_color(tokens.ink3).child(icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
            )
            .child(badge(
                self.of_owner(kind, owner).count().to_string(),
                &tokens,
            ))
            .when(removable > 0, |header| {
                header.child(
                    div()
                        .flex_none()
                        .text_color(tokens.ink3)
                        .child(format!("{removable} removable")),
                )
            })
            .child(div().flex_1())
            .children(self.render_tick_tools(kind, owner, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.clicked(Area::List, Spot::Group(clicked.clone()));
                this.toggle_group(&clicked, cx);
            }));
        div()
            .id(("panel", index))
            .when(!open, |line| line.pb(px(GAP)))
            .child(panel(if open { Slice::First } else { Slice::Only }, &tokens).child(header))
            .into_any_element()
    }

    /// Clear and Remove, once something is ticked in this project.
    fn render_tick_tools(
        &self,
        kind: ResourceKind,
        owner: &Owner,
        cx: &mut Context<'_, Self>,
    ) -> Option<Div> {
        let tokens = Tokens::of(cx);
        let ids = self.ticked_in(kind, owner);
        if ids.is_empty() {
            return None;
        }
        let enabled = !self.is_lost();
        let of = self.owner_label(owner);
        let cleared = owner.clone();
        let clear = button(("clear", ids.len()), "Clear", true, cx)
            .aria_label(format!("Clear the selection in {of}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.tick_all(kind, &cleared, false, cx);
            }));
        let name = format!("Remove {}", ids.len());
        let remove = button(("remove", ids.len()), name.clone(), enabled, cx)
            .aria_label(format!("{name} in {of}"))
            .text_color(tokens.bad)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.ask_discard(kind, ids.clone(), window, cx);
            }));
        Some(
            div()
                .flex_none()
                .flex()
                .gap(px(6.))
                .child(clear)
                .child(remove),
        )
    }

    pub(super) fn render_resource(
        &self,
        id: &str,
        slice: Slice,
        widths: Widths,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let found = self.section().and_then(|kind| self.resource(kind, id));
        let Some(resource) = found else {
            return div().into_any_element();
        };
        let kind = resource.kind;
        let on = self.resources.chosen.as_deref() == Some(id);
        let here = self.cursor.is_at(&Spot::Resource(id.to_owned()));
        let hover = tokens.hover;
        let warn = resource.status.may_hold_data();
        // The link says that it is in use, so one column does for both.
        let narrow = !widths.shows(Column::Status);
        let more_names = resource.tags.len().saturating_sub(1);
        let unnamed = kind == ResourceKind::Volume && resource.id != resource.name;
        let note = match more_names {
            // The name needs the room.
            _ if narrow => None,
            0 if unnamed => Some("unnamed".to_owned()),
            0 => None,
            count => Some(format!("+{}", count_of(count, "name"))),
        };
        let status = || {
            badge(status_word(resource.status), &tokens).when(warn, |badge| {
                badge.bg(tokens.warn_bg).text_color(tokens.warn)
            })
        };
        let clicked = id.to_owned();
        let row = columns()
            .id(gpui_kit::ElementId::Name(format!("row-{id}").into()))
            .test_support()
            .role(Role::ListItem)
            .aria_label(resource.name.clone())
            .aria_selected(on)
            .map(|row| ring(row, here, &tokens))
            .rounded(px(7.))
            .map(|row| {
                if on {
                    row.bg(tokens.chosen)
                } else {
                    row.hover(move |style| style.bg(hover))
                }
            })
            .child(self.render_tick(resource, cx))
            .child(
                name_column()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(tokens.mono_font.clone())
                            .text_size(tokens.mono_size)
                            .child(resource.name.clone()),
                    )
                    .children(
                        note.map(|note| div().flex_none().text_color(tokens.ink3).child(note)),
                    ),
            )
            .when(!narrow, |row| {
                row.child(cell(Column::Status, widths).flex().child(status()))
            })
            .child(if narrow && resource.status != ResourceStatus::InUse {
                cell(Column::UsedBy, widths).flex().child(status())
            } else {
                self.render_users(resource, widths, cx)
            })
            .when(kind != ResourceKind::Network, |row| {
                let size = cell(Column::Size, widths).text_color(tokens.ink2);
                row.child(size.child(self.size_text(resource)))
            })
            .child(self.render_remove(resource, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.clicked(Area::List, Spot::Resource(clicked.clone()));
                this.choose(&clicked, true, cx);
            }));
        div()
            .when(slice == Slice::Last, |line| line.pb(px(GAP)))
            .child(panel(slice, &tokens).child(row))
            .into_any_element()
    }

    /// A box to tick, only on what can be removed.
    fn render_tick(&self, resource: &Resource, cx: &mut Context<'_, Self>) -> AnyElement {
        if !resource.status.is_unused() {
            return tick_column().into_any_element();
        }
        let tokens = Tokens::of(cx);
        let (kind, id) = (resource.kind, resource.id.clone());
        let on = self.is_ticked(kind, &id);
        let state = if on { Toggled::True } else { Toggled::False };
        let id_of = gpui_kit::ElementId::Name(format!("tick-{id}").into());
        let tick = tick_box(id_of, format!("Select {}", resource.name), state, &tokens).on_click(
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_tick(kind, &id, cx);
            }),
        );
        tick.into_any_element()
    }

    /// A link for one container, and a list for more.
    fn render_users(&self, resource: &Resource, widths: Widths, cx: &mut Context<'_, Self>) -> Div {
        let tokens = Tokens::of(cx);
        let column = cell(Column::UsedBy, widths).flex();
        let id = gpui_kit::ElementId::Name(format!("users-{}", resource.id).into());
        let text = match &resource.used_by[..] {
            [] => return column.text_color(tokens.ink3).child("–"),
            [one] => match self.container(&one.id) {
                Some(container) => self.title(container),
                None => one.name.clone(),
            },
            several => count_of(several.len(), "container"),
        };
        let (kind, of) = (resource.kind, resource.id.clone());
        column.child(
            link(id, text.clone(), cx)
                .aria_label(format!("{} is used by {text}", resource.name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.show_users(kind, &of, window, cx);
                })),
        )
    }

    pub(super) fn render_remove(&self, resource: &Resource, cx: &mut Context<'_, Self>) -> Div {
        let column = tool_column();
        if resource.status == ResourceStatus::InUse {
            return column;
        }
        let (kind, id) = (resource.kind, resource.id.clone());
        column.child(
            icon_button(
                gpui_kit::ElementId::Name(format!("discard-{id}").into()),
                assets::IconName::Trash,
                format!("Remove {}", resource.name),
                !self.is_lost(),
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.ask_discard(kind, vec![id.clone()], window, cx);
            })),
        )
    }

    /// What a project has in each section, with links to the others.
    pub(super) fn render_section_links(
        &self,
        project: &Project,
        cx: &mut Context<'_, Self>,
    ) -> Div {
        let tokens = Tokens::of(cx);
        let filter = Filter::project(project.name.as_deref());
        let owner = project.name.clone().map_or(Owner::Nobody, Owner::Project);
        let containers = self
            .projects
            .iter()
            .find(|other| other.name == project.name)
            .map_or(0, |project| project.total);
        let resources = KINDS.into_iter().filter_map(|kind| {
            self.resources_of(kind)?;
            let count = self.of_owner(kind, &owner).count();
            Some((Some(kind), count, kind.word()))
        });
        let all = std::iter::once((None, containers, "container")).chain(resources);
        let parts: Vec<AnyElement> = all
            .map(|(section, count, word)| {
                let text = count_of(count, word);
                if section == self.section() || count == 0 {
                    return div().child(text).into_any_element();
                }
                let to = match section {
                    Some(kind) => Place::Resources(kind, filter.clone()),
                    None => Place::List(filter.clone()),
                };
                link(
                    ("section-link", section.map_or(0, |kind| kind as usize + 1)),
                    text,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.go(to.clone(), cx)))
                .into_any_element()
            })
            .collect();
        div()
            .flex()
            .gap(px(14.))
            .text_color(tokens.ink3)
            .children(parts)
    }
}

fn tick_column() -> Div {
    div().w(sized(16.)).flex_none()
}

fn tool_column() -> Div {
    div().w(sized(26.)).flex_none()
}
