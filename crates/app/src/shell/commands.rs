//! What can be done now, for the shortcuts and for the list of all actions.

use engine::{
    Action as Act, Container, Owner, ProfileState, Project, ResourceKind, ResourceStatus, Sizes,
};
use gpui_kit::{Action, ClipboardItem, Context, SharedString, Window};

use super::{Shell, asking::Wanted, keyboard::Spot};
use crate::{
    actions::{
        self, CloseTab, CopyId, CopyLines, FilterLogs, FollowLogs, GoBack, GoForward,
        GoToContainers, GoToImages, GoToNetworks, GoToVolumes, NextTab, OpenLogs, OpenPort,
        OpenShell, PreviousTab, Quit, Remove, Restart, Search, ShowPanes, ShowSettings,
        ShowShortcuts, StartOrStop, Tick, ToggleSidebar,
    },
    layout,
    nav::{Filter, Place},
    settings::Key,
    tree,
};

/// Names what it works on, so that a list that changes meanwhile cannot redirect it.
#[derive(Clone)]
pub(super) enum Run {
    Act(Act, Vec<String>),
    Remove(String),
    Details(String),
    Tab(String),
    CopyId(String),
    Port(u16),
    Project(Option<String>),
    Shell(String),
    ShellIn(String, SharedString),
    Up(String),
    Down(String),
    Forget(String),
    Tick(ResourceKind, String),
    TickAll(ResourceKind, Owner, bool),
    Discard(ResourceKind, Vec<String>),
    Users(ResourceKind, String),
    ResourceDetails(String),
    Review(ResourceKind),
    AllResources(ResourceKind),
    Retry,
    StartProfile,
    AskProfile(Wanted),
    NewProfile,
    Switch(String),
    Tools,
    Colima,
    Disk,
    CloseNotice,
    CleanUp,
    Window(fn() -> Box<dyn Action>),
}

#[derive(Clone)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) keys: Option<String>,
    shortcut: Option<fn() -> Box<dyn Action>>,
    run: Run,
}

#[derive(Clone)]
pub(super) struct Group {
    pub(super) title: String,
    pub(super) entries: Vec<Entry>,
}

fn entry(name: impl Into<String>, run: Run) -> Entry {
    Entry {
        name: name.into(),
        keys: None,
        shortcut: None,
        run,
    }
}

impl Entry {
    fn key(mut self, action: fn() -> Box<dyn Action>) -> Self {
        self.keys = actions::keys_of(action().as_ref());
        self.shortcut = Some(action);
        self
    }
}

impl Shell {
    /// The container that a shortcut works on: the open tab, the focused row, or the one in the
    /// details.
    pub(super) fn current(&self) -> Option<&Container> {
        if !self.shows_containers() {
            return None;
        }
        let id = match (self.nav.active_tab(), self.focused(), &self.selected) {
            (Some(tab), ..) => &tab.id,
            (_, Some(Spot::Container(id)), _) => id,
            // A project's line has the focus, and that is not a container.
            (_, Some(Spot::Header(_)), _) => return None,
            (.., Some(selected)) => &selected.id,
            _ => return None,
        };
        self.container(id)
    }

    pub(super) fn current_project(&self) -> Option<&Project> {
        if !self.shows_containers() {
            return None;
        }
        let name = match (self.current(), self.focused(), &self.nav.open().filter) {
            (Some(container), ..) => container.project.clone(),
            (_, Some(Spot::Header(name)), _) => name.clone(),
            (.., Filter::Project(name)) => Some(name.clone()),
            (.., Filter::NoProject) => None,
            (.., Filter::All | Filter::Shared | Filter::Removable) => return None,
        };
        self.projects.iter().find(|project| project.name == name)
    }

    pub(super) fn commands(&self) -> Vec<Group> {
        let container = self.current().map(|container| Group {
            title: self.title(container),
            entries: self.container_commands(container),
        });
        let project = self.current_project().map(|project| Group {
            title: tree::label(project).to_owned(),
            entries: self.project_commands(project),
        });
        let colima = Group {
            title: "Colima".into(),
            entries: self.profile_commands(),
        };
        let app = Group {
            title: "App".into(),
            entries: self.app_commands(),
        };
        let resource = self
            .section()
            .filter(|_| self.shows_list())
            .map(|kind| Group {
                title: super::resources::section_name(Some(kind)).into(),
                entries: self.resource_commands(kind),
            });
        let first = container.into_iter().chain(project).chain(resource);
        let groups = first.chain([colima, app]);
        groups.filter(|group| !group.entries.is_empty()).collect()
    }

    fn container_commands(&self, container: &Container) -> Vec<Entry> {
        let id = || container.id.clone();
        let act = |action| Run::Act(action, vec![id()]);
        let mut entries = Vec::new();
        if !self.is_lost() && !self.is_busy(&container.id) {
            if container.is_up() {
                entries.push(entry("Stop", act(Act::Stop)).key(|| Box::new(StartOrStop)));
                entries.push(entry("Restart", act(Act::Restart)).key(|| Box::new(Restart)));
            } else {
                entries.push(entry("Start", act(Act::Start)).key(|| Box::new(StartOrStop)));
                entries.push(entry("Remove…", Run::Remove(id())).key(|| Box::new(Remove)));
            }
            if self.can_force_stop(container) {
                entries.push(entry("Force stop", act(Act::Kill)));
            }
        }
        if self.nav.active_tab().is_none()
            && self
                .selected
                .as_ref()
                .is_none_or(|selected| selected.id != container.id)
        {
            entries.push(entry("Show details", Run::Details(id())));
        }
        if self.log_in_view() != Some(&container.id) {
            entries.push(entry("Open logs", Run::Tab(id())).key(|| Box::new(OpenLogs)));
        }
        if self.can_open_shell(container) {
            entries.push(entry("Open shell", Run::Shell(id())).key(|| Box::new(OpenShell)));
            let terminals = self.names(Key::Terminal).into_iter();
            entries.extend(
                terminals
                    .map(|name| entry(format!("Open shell in {name}"), Run::ShellIn(id(), name))),
            );
        }
        for (index, port) in layout::open_ports(&container.ports).into_iter().enumerate() {
            let open = entry(format!("Open localhost:{port}"), Run::Port(port));
            entries.push(if index == 0 {
                open.key(|| Box::new(OpenPort))
            } else {
                open
            });
        }
        entries.push(entry("Copy ID", Run::CopyId(id())).key(|| Box::new(CopyId)));
        entries
    }

    fn resource_commands(&self, kind: ResourceKind) -> Vec<Entry> {
        let mut entries = Vec::new();
        let owner = self.current_owner();
        let ticked = owner.as_ref().map(|owner| self.ticked_in(kind, owner));
        let ticked = ticked.unwrap_or_default();
        if !ticked.is_empty() && !self.is_lost() {
            let name = format!("Remove the {} selected…", ticked.len());
            let remove = entry(name, Run::Discard(kind, ticked.clone()));
            entries.push(remove.key(|| Box::new(Remove)));
        }
        if let Some(one) = self.current_resource() {
            let id = || one.id.clone();
            if one.status.is_unused() {
                let verb = if self.is_ticked(kind, &one.id) {
                    "Unselect"
                } else {
                    "Select"
                };
                let tick = entry(format!("{verb} {}", one.name), Run::Tick(kind, id()));
                entries.push(tick.key(|| Box::new(Tick)));
            }
            if one.status != ResourceStatus::InUse && !self.is_lost() {
                let name = format!("Remove {}…", one.name);
                let remove = entry(name, Run::Discard(kind, vec![id()]));
                entries.push(if ticked.is_empty() {
                    remove.key(|| Box::new(Remove))
                } else {
                    remove
                });
            }
            if self.resources.detailed() != Some(&one.id) {
                entries.push(entry("Show details", Run::ResourceDetails(id())));
            }
            if !one.used_by.is_empty() {
                entries.push(entry("Show what uses it", Run::Users(kind, id())));
            }
        }
        if let Some(owner) = owner {
            let removable = self.removable_in(kind, &owner);
            if self.can_tick_more(kind, &owner) {
                let name = format!("Select all {removable} removable");
                entries.push(entry(name, Run::TickAll(kind, owner.clone(), true)));
            }
            if !ticked.is_empty() {
                entries.push(entry(
                    "Clear the selection",
                    Run::TickAll(kind, owner, false),
                ));
            }
        }
        let things = super::resources::section_name(Some(kind)).to_lowercase();
        entries.push(if self.nav.open().filter == Filter::Removable {
            entry(format!("Show all {things}"), Run::AllResources(kind))
        } else {
            entry(format!("Show only removable {things}"), Run::Review(kind))
        });
        entries
    }

    fn project_commands(&self, project: &Project) -> Vec<Entry> {
        let all = &self.snapshot.containers;
        let inside: Vec<_> = all.iter().filter(|c| c.project == project.name).collect();
        let mut entries = Vec::new();
        if !self.is_lost() && !inside.iter().any(|container| self.is_busy(&container.id)) {
            for (action, verb, of) in [
                (Act::Start, "Start", "stopped"),
                (Act::Restart, "Restart", "running"),
                (Act::Stop, "Stop", "running"),
            ] {
                let fits = inside
                    .iter()
                    .filter(|container| action.applies_to(container));
                let ids: Vec<_> = fits.map(|container| container.id.clone()).collect();
                if !ids.is_empty() {
                    let name = format!("{verb} {} {of}", ids.len());
                    entries.push(entry(name, Run::Act(action, ids)));
                }
            }
        }
        if let Some(name) = &project.name {
            if self.can_go_up(project) {
                entries.push(entry("Compose up", Run::Up(name.clone())));
            }
            if self.can_go_down(project) {
                entries.push(entry("Compose down…", Run::Down(name.clone())));
            }
            if self.can_be_forgotten(project) {
                entries.push(entry("Forget project", Run::Forget(name.clone())));
            }
        }
        let filter = Filter::project(project.name.as_deref());
        if self.nav.here().place != Place::List(filter) {
            entries.push(entry("Show project", Run::Project(project.name.clone())));
        }
        entries
    }

    fn profile_commands(&self) -> Vec<Entry> {
        let here = self.nav.profile();
        let mut entries = Vec::new();
        if self.is_working(here) || self.snapshot.state == ProfileState::ToolMissing {
            // Nothing can be done with it now.
        } else if self.is_stopped() {
            entries.push(entry(format!("Start {here}"), Run::StartProfile));
        } else {
            let restart = Wanted::Restart(Sizes::default());
            entries.push(entry(format!("Restart {here}…"), Run::AskProfile(restart)));
            entries.push(entry(
                format!("Stop {here}…"),
                Run::AskProfile(Wanted::Stop),
            ));
        }
        if !self.nav.is_at_colima() {
            entries.push(entry(format!("Settings for {here}"), Run::Colima));
        }
        if self.is_connected() || self.is_stopped() {
            entries.push(entry(format!("Disk use of {here}"), Run::Disk));
        }
        if self.is_connected() {
            entries.push(entry(format!("{}…", self.cleanup_name()), Run::CleanUp));
        }
        let others = self.profile_names().into_iter().filter(|name| name != here);
        entries.extend(others.map(|name| entry(format!("Switch to {name}"), Run::Switch(name))));
        entries.push(entry("New profile…", Run::NewProfile));
        entries.push(entry("Tools", Run::Tools));
        entries
    }

    fn app_commands(&self) -> Vec<Entry> {
        let window = |name: &str, action| entry(name, Run::Window(action)).key(action);
        let several = !self.nav.open().tabs.is_empty();
        let sidebar = if self.saved.sidebar_hidden {
            "Show sidebar"
        } else {
            "Hide sidebar"
        };
        let entries = [
            self.is_lost()
                .then(|| entry("Try Docker again now", Run::Retry)),
            self.notice
                .is_some()
                .then(|| entry("Close the message", Run::CloseNotice)),
            Some(window("Search", || Box::new(Search))),
            Some(window("Containers", || Box::new(GoToContainers))),
            Some(window("Volumes", || Box::new(GoToVolumes))),
            Some(window("Images", || Box::new(GoToImages))),
            Some(window("Networks", || Box::new(GoToNetworks))),
            self.nav
                .can_go_back(self.exists())
                .then(|| window("Back", || Box::new(GoBack))),
            self.nav
                .can_go_forward(self.exists())
                .then(|| window("Forward", || Box::new(GoForward))),
            several.then(|| window("Next tab", || Box::new(NextTab))),
            several.then(|| window("Previous tab", || Box::new(PreviousTab))),
            self.log_in_view()
                .map(|_| window("Filter logs", || Box::new(FilterLogs))),
            self.log_in_view()
                .map(|_| window("Follow new lines", || Box::new(FollowLogs))),
            self.has_selected_lines()
                .then(|| window("Copy the selected lines", || Box::new(CopyLines))),
            self.nav
                .active_tab()
                .map(|_| window("Show all panes", || Box::new(ShowPanes))),
            self.nav
                .active_tab()
                .map(|_| window("Close tab", || Box::new(CloseTab))),
            Some(window(sidebar, || Box::new(ToggleSidebar))),
            Some(window("Settings", || Box::new(ShowSettings))),
            Some(window("Shortcuts", || Box::new(ShowShortcuts))),
            Some(window("Quit", || Box::new(Quit))),
        ];
        entries.into_iter().flatten().collect()
    }

    /// Does what a shortcut asks of a container or another item, or nothing when that is not possible now.
    pub(super) fn press(
        &mut self,
        action: &dyn Action,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.is_asking() || self.overlay.is_some() {
            return;
        }
        let entries = match self.section().filter(|_| self.shows_list()) {
            Some(kind) => Some(self.resource_commands(kind)),
            None => self
                .current()
                .map(|container| self.container_commands(container)),
        };
        let found = entries.into_iter().flatten().find(|entry| {
            entry
                .shortcut
                .is_some_and(|shortcut| shortcut().partial_eq(action))
        });
        if let Some(entry) = found {
            self.run(entry, window, cx);
        }
    }

    pub(super) fn run(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<'_, Self>) {
        match entry.run {
            Run::Act(action, ids) => self.act(action, &ids, cx),
            Run::Remove(id) => {
                if let Some(container) = self.container(&id).cloned() {
                    self.ask_removal(&container, window, cx);
                }
            }
            Run::Details(id) => {
                if let Some(container) = self.container(&id).cloned() {
                    self.select(&container, cx);
                }
            }
            Run::Tab(id) => {
                if let Some(container) = self.container(&id).cloned() {
                    self.open(&container, cx);
                }
            }
            Run::CopyId(id) => cx.write_to_clipboard(ClipboardItem::new_string(id)),
            Run::Port(port) => cx.open_url(&layout::url(port)),
            Run::Project(name) => self.go(Place::List(Filter::project(name.as_deref())), cx),
            Run::Shell(id) => self.open_shell(&id, cx),
            Run::ShellIn(id, terminal) => self.open_shell_in(&id, Some(terminal), cx),
            Run::CleanUp => self.ask_cleanup(window, cx),
            Run::Up(project) => self.compose_up(&project, cx),
            Run::Down(project) => self.ask_down(&project, window, cx),
            Run::Forget(project) => self.forget_project(&project, cx),
            Run::Tick(kind, id) => self.toggle_tick(kind, &id, cx),
            Run::TickAll(kind, owner, on) => self.tick_all(kind, &owner, on, cx),
            Run::Review(kind) => self.review(kind, cx),
            Run::AllResources(kind) => self.go(Place::Resources(kind, Filter::All), cx),
            Run::Disk => self.show_disk(cx),
            Run::Discard(kind, ids) => self.ask_discard(kind, ids, window, cx),
            Run::ResourceDetails(id) => self.show_resource_details(&id, cx),
            Run::Users(kind, id) => self.show_users(kind, &id, window, cx),
            Run::StartProfile => {
                let profile = self.nav.profile().to_owned();
                self.start_profile(&profile, Sizes::default(), false, cx);
            }
            Run::AskProfile(wanted) => self.ask_profile(wanted, window, cx),
            Run::NewProfile => self.ask_new_profile(window, cx),
            Run::Switch(name) => self.switch_profile(&name, cx),
            Run::Tools => self.open_tools(window, cx),
            Run::Colima => self.go(Place::Colima, cx),
            Run::Retry => self.source.backend.retry_now(),
            Run::CloseNotice => {
                self.notice = None;
                cx.notify();
            }
            Run::Window(action) => window.dispatch_action(action(), cx),
        }
    }
}
