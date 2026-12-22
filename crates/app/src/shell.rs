//! The window: sidebar, tab bar and content.

mod acting;
mod asking;
mod cleanup;
mod colima;
mod commands;
mod compose;
mod containers;
mod content;
mod details;
mod dialog;
mod discarding;
mod disk;
mod keyboard;
mod logs;
mod menu;
mod new_profile;
mod overlay;
mod panes;
mod preferences;
mod resource_details;
mod resources;
mod setup;
mod sidebar;
mod tabs;
mod usage;
mod work;

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

use engine::{
    Container, ContainerStatus, EngineError, ProfileOverview, ProfileState, Project, ResourceKind,
    Snapshot,
};
use gpui_kit::{
    AppContext, Context, FocusHandle, Focusable, InteractiveElement, IntoElement, ListAlignment,
    ListState, ParentElement, Pixels, Point, Render, ScrollHandle, Styled, Subscription, Task,
    Window, div, prelude::FluentBuilder, px,
};

use acting::{Busy, Removal};
use colima::ColimaPage;
use compose::Compose;
use containers::Resizing;
use details::{Loaded, Selected};
use dialog::Dialog;
use keyboard::Cursor;
use logs::LogPane;
use overlay::Overlay;
use panes::Panes;
use preferences::Preferences;
use resources::Resources;
use setup::Setup;
use usage::Usage;
use work::Work;

use crate::{
    actions::{
        Activate, CloseTab, CopyId, CopyLines, Dismiss, FilterLogs, FollowLogs, GoBack, GoForward,
        GoToContainers, GoToImages, GoToNetworks, GoToTab, GoToVolumes, MoveDown, MoveLeft,
        MoveRight, MoveUp, NextButton, NextTab, OpenLogs, OpenPort, OpenShell, PreviousButton,
        PreviousTab, Remove, Restart, Search, ShowActions, ShowPanes, ShowSettings, ShowShortcuts,
        StartOrStop, Tick, ToggleSidebar,
    },
    layout,
    list::{self, Item},
    nav::{Filter, Nav, Place, Stop, Tab},
    saved::{Saved, WindowSize},
    settings,
    source::Source,
    theme::Tokens,
    tree::Order,
};

const SAVE_AFTER: Duration = Duration::from_millis(500);
const CLOCK: Duration = Duration::from_secs(30);

pub struct Shell {
    source: Source,
    snapshot: Snapshot,
    projects: Vec<Project>,
    order: Order,
    nav: Nav,
    folds: BTreeMap<String, BTreeSet<String>>,
    saved: Saved,
    saved_path: Option<PathBuf>,
    /// Something the user should know once, such as a config that could not be read.
    notice: Option<String>,
    items: Vec<Item>,
    /// The section and the filter that `items` was made with.
    listed: (Option<ResourceKind>, Filter),
    home: PathBuf,
    list: ListState,
    names: BTreeMap<String, String>,
    /// Projects folded in the list. Separate from the sidebar's folds, and not saved.
    list_folds: BTreeSet<Option<String>>,
    seen: BTreeSet<Option<String>>,
    selected: Option<Selected>,
    loaded: Option<Loaded>,
    busy: BTreeMap<String, Busy>,
    /// Why the last action on a container failed.
    failed: BTreeMap<String, EngineError>,
    removal: Option<Removal>,
    dialog: Option<Dialog>,
    /// As they were when last read.
    profiles: Vec<ProfileOverview>,
    reading_profiles: Option<Task<()>>,
    /// Starts, stops and deletes that go on or failed, by profile.
    work: BTreeMap<String, Work>,
    /// The data of the page about the profile, while that is open.
    colima: Option<ColimaPage>,
    setup: Setup,
    preferences: Preferences,
    overlay: Option<Overlay>,
    /// Of the open tabs that were looked at.
    logs: BTreeMap<String, LogPane>,
    panes: BTreeMap<String, Panes>,
    usage: Usage,
    resources: Resources,
    compose: Compose,
    /// The row that was clicked last, and where.
    pressed: Option<(String, Point<Pixels>)>,
    /// The edge of a column that is dragged.
    resizing: Option<Resizing>,
    cursor: Cursor,
    /// The place of the keys has to come into view with the next frame.
    reveal: Cell<bool>,
    sidebar_scroll: ScrollHandle,
    fields_scroll: ScrollHandle,
    focus: FocusHandle,
    saving: Option<Task<()>>,
    following: Task<()>,
    _clock: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(
        source: Source,
        saved: Saved,
        saved_path: Option<PathBuf>,
        notice: Option<String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let config = saved_path.as_deref().map(settings::beside);
        let (preferences, said) = Preferences::load(config, cx);
        let notice = notice.or(said);
        Tokens::follow(window.appearance(), cx);
        let subscriptions = vec![
            cx.observe_window_appearance(window, |_, window, cx| {
                Tokens::follow(window.appearance(), cx);
                cx.notify();
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                let bounds = window.window_bounds().get_bounds();
                this.saved.window = Some(WindowSize {
                    x: bounds.origin.x.into(),
                    y: bounds.origin.y.into(),
                    width: bounds.size.width.into(),
                    height: bounds.size.height.into(),
                });
                this.save_soon(cx);
                this.usage_soon(cx);
                cx.notify();
            }),
            {
                let this = cx.weak_entity();
                window.observe_window_visibility(move |visibility, _, cx| {
                    let told = this.update(cx, |this, cx| {
                        this.usage.unseen = !visibility.is_visible();
                        this.usage_soon(cx);
                    });
                    if told.is_err() {
                        tracing::debug!("a window without a view changed");
                    }
                })
            },
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.came_back(cx);
                }
            }),
            // Closing the window ends the view, and with it a save that is still waiting.
            cx.on_release(|this, _| this.save_now()),
            cx.on_app_quit(|this, _| {
                this.save_now();
                std::future::ready(())
            }),
        ];

        let following = Self::follow_snapshots(&source, cx);
        // Texts such as "3 min" go out of date on their own.
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CLOCK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let snapshot = source.snapshots.borrow().clone();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut shell = Self {
            nav: Nav::new(&snapshot.profile, saved.open()),
            folds: saved.folds(),
            source,
            snapshot: snapshot.clone(),
            projects: vec![],
            order: Order::default(),
            saved,
            saved_path,
            notice,
            items: vec![],
            listed: (None, Filter::All),
            home: std::env::home_dir().unwrap_or_default(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            names: BTreeMap::new(),
            list_folds: BTreeSet::new(),
            seen: BTreeSet::new(),
            selected: None,
            loaded: None,
            busy: BTreeMap::new(),
            failed: BTreeMap::new(),
            removal: None,
            dialog: None,
            profiles: vec![],
            reading_profiles: None,
            work: BTreeMap::new(),
            colima: None,
            setup: Setup::new(cx),
            preferences,
            overlay: None,
            logs: BTreeMap::new(),
            panes: BTreeMap::new(),
            usage: Usage::new(window.is_visible(), cx.background_executor().clone()),
            resources: Resources::default(),
            compose: Compose::default(),
            pressed: None,
            resizing: None,
            cursor: Cursor::default(),
            reveal: Cell::new(false),
            sidebar_scroll: ScrollHandle::new(),
            fields_scroll: ScrollHandle::new(),
            focus,
            saving: None,
            following,
            _clock: clock,
            _subscriptions: subscriptions,
        };
        shell.show(snapshot, cx);
        shell.read_profiles(cx);
        shell.check_tools(cx);
        shell.check_installed(cx);
        let scrolled = cx.weak_entity();
        shell.list.set_scroll_handler(move |_, _, cx| {
            if scrolled.update(cx, |this, cx| this.usage_soon(cx)).is_err() {
                tracing::debug!("scrolled a list without a window");
            }
        });
        shell
    }

    /// Replacing the task lets go of the last profile.
    fn follow_snapshots(source: &Source, cx: &mut Context<'_, Self>) -> Task<()> {
        let mut snapshots = source.snapshots.clone();
        cx.spawn(async move |this, cx| {
            while snapshots.changed().await.is_ok() {
                let snapshot = snapshots.borrow_and_update().clone();
                if this.update(cx, |this, cx| this.show(snapshot, cx)).is_err() {
                    break;
                }
            }
        })
    }

    /// Whether the last action on this container failed.
    #[must_use]
    pub fn has_failed(&self, id: &str) -> bool {
        self.failed.contains_key(id)
    }

    #[must_use]
    pub fn nav(&self) -> &Nav {
        &self.nav
    }

    fn show(&mut self, snapshot: Snapshot, cx: &mut Context<'_, Self>) {
        let was_connected = self.is_connected();
        let changed = self.snapshot.state != snapshot.state;
        let users = |snapshot: &Snapshot| -> Vec<_> {
            let containers = snapshot.containers.iter();
            containers.map(|c| (c.id.clone(), c.is_up())).collect()
        };
        let resources_changed = self.snapshot.resource_changes != snapshot.resource_changes
            || users(&self.snapshot) != users(&snapshot);
        self.snapshot = snapshot;
        if !was_connected || resources_changed || self.resources_of(ResourceKind::Volume).is_none()
        {
            self.read_resources(cx);
        }
        self.settle_work(changed);
        if changed && self.nav.is_at_colima() {
            self.read_colima(cx);
            self.read_disk(cx);
        }
        if self.is_connected() && !was_connected {
            // Their streams ended with the last connection.
            for pane in self.logs.values_mut() {
                pane.stale = true;
            }
            self.forget_streams();
        }
        self.sum_projects();
        if self.is_connected() {
            self.read_known(cx);
            self.forget_leaving(cx);
        }
        self.settle();
        self.names = list::names(&self.snapshot.containers);
        // In any other state an empty list says nothing about what exists.
        if self.is_connected() {
            for project in self.projects.iter().filter(|project| project.total > 0) {
                if self.seen.insert(project.name.clone())
                    && project.status == ContainerStatus::Stopped
                {
                    self.list_folds.insert(project.name.clone());
                }
            }
            let containers = self.snapshot.containers.clone();
            let exists = |id: &str| containers.iter().any(|c| c.id == id);
            let mut gone = self.nav.drop_missing(exists);
            if let Some(selected) = self.selected.take_if(|selected| !exists(&selected.id))
                && !gone.contains(&selected.title)
            {
                gone.push(selected.title);
            }
            let count = gone.len();
            gone.retain(|title| !self.was_taken_down(title));
            if count > 0 {
                self.save_soon(cx);
            }
            if !gone.is_empty() {
                self.notice = Some(format!("{} was removed", gone.join(", ")));
            }
        }
        self.refresh(cx);
    }

    /// Brings what is derived from the snapshot and the place up to date.
    fn refresh(&mut self, cx: &mut Context<'_, Self>) {
        self.sync_colima(cx);
        self.count_sizes(cx);
        let section = self.section();
        if self.nav.is_at_colima() || section.is_some() {
            // Its shortcuts must not reach what cannot be seen.
            self.selected = None;
        }
        let filter = self.nav.open().filter.clone();
        let hidden = |id: &str| {
            self.container(id)
                .is_none_or(|container| !filter.shows(container.project.as_deref()))
        };
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| hidden(&selected.id))
        {
            self.selected = None;
        }
        let items = match section {
            Some(kind) => self.section_items(kind, &filter),
            None => list::items(
                &self.order.arrange(&self.projects),
                &self.snapshot.containers,
                &filter,
                &self.list_folds,
            ),
        };
        let listed = (section, filter);
        if self.listed != listed {
            self.list.reset(items.len());
            self.cursor.leave_list();
            self.resources.leave_list();
            self.listed = listed;
        } else if let Some((old, new)) = list::change(&self.items, &items) {
            self.list.splice(old, new);
        }
        self.items = items;
        self.sync_cursor();
        self.sync_details(cx);
        self.usage_soon(cx);
        cx.notify();
    }

    fn name(&self, container: &Container) -> String {
        self.names
            .get(&container.id)
            .unwrap_or(&container.name)
            .clone()
    }

    fn is_lost(&self) -> bool {
        matches!(self.snapshot.state, ProfileState::Lost { .. })
    }

    /// With the user's home folder as `~`.
    fn short_path(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }

    /// The width of the list, without the details beside it.
    fn content_width(&self, window: &Window) -> f32 {
        let main = self.main_width(window);
        if self.has_details() && layout::details_fit(main) {
            main - self.details_width(window) - layout::GAP
        } else {
            main
        }
    }

    fn main_width(&self, window: &Window) -> f32 {
        let sidebar = if self.saved.sidebar_hidden {
            0.
        } else {
            self.sidebar_width(window)
        };
        f32::from(window.viewport_size().width) - sidebar
    }

    fn details_width(&self, window: &Window) -> f32 {
        layout::details_width(self.saved.details_width, self.main_width(window))
    }

    /// Whether a step of the history can still be shown.
    fn exists(&self) -> impl Fn(&Stop) -> bool + use<> {
        let profile = self.snapshot.profile.clone();
        let ids: BTreeSet<String> = self
            .snapshot
            .containers
            .iter()
            .map(|c| c.id.clone())
            .collect();
        let projects: BTreeSet<Option<String>> = self
            .projects
            .iter()
            .map(|project| project.name.clone())
            .collect();
        let owners: BTreeSet<Filter> = resources::KINDS
            .into_iter()
            .flat_map(|kind| self.resources_of(kind).unwrap_or_default())
            .map(|one| Filter::of(&one.owner))
            .collect();
        move |stop| {
            // Another profile is read only after going there.
            stop.profile != profile
                || match &stop.place {
                    Place::List(Filter::All)
                    | Place::Resources(_, Filter::All | Filter::Removable)
                    | Place::Colima => true,
                    Place::List(Filter::Shared | Filter::Removable) => false,
                    Place::Resources(_, filter) => owners.contains(filter),
                    Place::List(Filter::Project(name)) => projects.contains(&Some(name.clone())),
                    Place::List(Filter::NoProject) => projects.contains(&None),
                    Place::Container(tab) => ids.contains(&tab.id),
                }
        }
    }

    fn go(&mut self, place: Place, cx: &mut Context<'_, Self>) {
        self.nav.go(place);
        self.moved(cx);
    }

    /// Opens a container's tab, with its log.
    fn open(&mut self, container: &Container, cx: &mut Context<'_, Self>) {
        let name = self.title(container);
        self.panes
            .entry(container.id.clone())
            .or_default()
            .show(panes::Pane::Logs);
        self.go(
            Place::Container(Tab {
                id: container.id.clone(),
                name,
            }),
            cx,
        );
    }

    /// The project part of a tab is the short name, if it has one.
    fn title(&self, container: &Container) -> String {
        let project = self
            .projects
            .iter()
            .find(|project| project.name == container.project);
        let own = self.name(container);
        match project.filter(|project| project.name.is_some()) {
            Some(project) => format!("{} / {own}", crate::tree::label(project)),
            None => container.name.clone(),
        }
    }

    fn moved(&mut self, cx: &mut Context<'_, Self>) {
        self.save_soon(cx);
        // Back and Forward can lead to another profile too.
        if self.nav.profile() != self.snapshot.profile {
            return self.connect(cx);
        }
        self.refresh(cx);
    }

    fn toggle_list_fold(&mut self, project: &Option<String>, cx: &mut Context<'_, Self>) {
        if !self.list_folds.remove(project) {
            self.list_folds.insert(project.clone());
        }
        self.refresh(cx);
    }

    fn folds_here(&self) -> BTreeSet<String> {
        self.folds
            .get(self.nav.profile())
            .cloned()
            .unwrap_or_default()
    }

    /// Whether the containers or one of them can be seen.
    fn shows_containers(&self) -> bool {
        self.shows_list() && self.section().is_none()
    }

    /// Whether any list or a container can be seen, and not a page about the profile.
    fn shows_list(&self) -> bool {
        !self.nav.is_at_colima() && self.work_in_view().is_none()
    }

    fn is_connected(&self) -> bool {
        self.snapshot.state == ProfileState::Connected
    }

    /// Whether there is a list, even one that is out of date.
    fn is_readable(&self) -> bool {
        matches!(
            self.snapshot.state,
            ProfileState::Connected | ProfileState::Lost { .. }
        )
    }

    fn toggle_fold(&mut self, project: &str, cx: &mut Context<'_, Self>) {
        let folds = self.folds.entry(self.nav.profile().to_owned()).or_default();
        if !folds.remove(project) {
            folds.insert(project.to_owned());
        }
        self.moved(cx);
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<'_, Self>) {
        self.saved.sidebar_hidden = !self.saved.sidebar_hidden;
        self.moved(cx);
    }

    fn sidebar_width(&self, window: &Window) -> f32 {
        // Larger text needs more room, until the user chose a width.
        let larger = f32::from(window.rem_size()) / layout::KIT_TEXT;
        let wanted = self.saved.sidebar_width.unwrap_or(layout::SIDEBAR * larger);
        layout::sidebar_width(wanted, window.viewport_size().width.into())
    }

    fn container(&self, id: &str) -> Option<&Container> {
        self.snapshot
            .containers
            .iter()
            .find(|container| container.id == id)
    }

    fn worst_status(&self) -> ContainerStatus {
        self.projects
            .iter()
            .map(|p| p.status)
            .min()
            .unwrap_or(ContainerStatus::Stopped)
    }

    fn to_save(&self) -> Saved {
        let mut saved = self.saved.clone();
        saved.set_profiles(&self.nav, &self.folds);
        saved
    }

    /// Replacing the task cancels the one before, so a drag of the sidebar is written once.
    fn save_soon(&mut self, cx: &mut Context<'_, Self>) {
        let Some(path) = self.saved_path.clone() else {
            return;
        };
        let saved = self.to_save();
        self.saving = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            cx.background_spawn(async move { store(&saved, &path) })
                .await;
        }));
    }

    fn save_now(&self) {
        self.preferences.save_now();
        if let Some(path) = &self.saved_path {
            store(&self.to_save(), path);
        }
    }
}

fn store(saved: &Saved, path: &Path) {
    if let Err(error) = saved.store(path) {
        tracing::warn!(%error, path = %path.display(), "layout not saved");
    }
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.sync_setup(window, cx);
        self.sync_logs(window, cx);
        let tokens = Tokens::of(cx);
        let hidden = self.saved.sidebar_hidden;
        div()
            .id("shell")
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if this.dialog.is_some() {
                    this.close_dialog(window, cx);
                } else if this.removal.is_some() {
                    this.close_removal(window, cx);
                } else if this.overlay.is_some() {
                    this.close_overlay(window, cx);
                } else if !this.leave_filter(window, cx) {
                    this.close_details(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| {
                this.nav.back(this.exists());
                this.moved(cx);
            }))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| {
                this.nav.forward(this.exists());
                this.moved(cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| {
                this.nav.cycle(1);
                this.moved(cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousTab, _, cx| {
                this.nav.cycle(-1);
                this.moved(cx);
            }))
            .on_action(cx.listener(|this, action: &GoToTab, _, cx| {
                this.nav.go_to_index(action.0.saturating_sub(1));
                this.moved(cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                if this.nav.is_at_colima() {
                    this.close_colima(cx);
                } else if let Some(id) = this.nav.active_tab().map(|tab| tab.id.clone()) {
                    this.nav.close(&id);
                    this.moved(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Search, window, cx| this.toggle_search(window, cx)))
            .on_action(cx.listener(|this, _: &ShowActions, window, cx| {
                this.toggle_actions(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowSettings, window, cx| {
                this.toggle_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowShortcuts, window, cx| {
                this.toggle_shortcuts(window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoToContainers, _, cx| {
                this.go_to_section(None, cx);
            }))
            .on_action(cx.listener(|this, _: &GoToVolumes, _, cx| {
                this.go_to_section(Some(ResourceKind::Volume), cx);
            }))
            .on_action(cx.listener(|this, _: &GoToImages, _, cx| {
                this.go_to_section(Some(ResourceKind::Image), cx);
            }))
            .on_action(cx.listener(|this, _: &GoToNetworks, _, cx| {
                this.go_to_section(Some(ResourceKind::Network), cx);
            }))
            .on_action(cx.listener(|this, action: &Tick, window, cx| {
                if this.current_resource().is_some() {
                    this.press(action, window, cx);
                } else {
                    // It is a letter for a text field.
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &MoveLeft, _, cx| this.sideways(false, cx)))
            .on_action(cx.listener(|this, _: &MoveRight, _, cx| this.sideways(true, cx)))
            .on_action(cx.listener(|this, _: &Activate, window, cx| this.activate(window, cx)))
            .on_action(cx.listener(|this, _: &FilterLogs, window, cx| {
                this.focus_filter(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FollowLogs, _, cx| this.follow_log(cx)))
            .on_action(cx.listener(|this, _: &CopyLines, _, cx| this.copy_lines(cx)))
            .on_action(cx.listener(|this, _: &ShowPanes, _, cx| {
                if let Some(id) = this.nav.active_tab().map(|tab| tab.id.clone()) {
                    this.change_panes(&id, Panes::show_all, cx);
                }
            }))
            .on_action(cx.listener(|this, action: &OpenLogs, window, cx| {
                this.press(action, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextButton, window, cx| {
                this.step_dialog(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousButton, window, cx| {
                this.step_dialog(false, window, cx);
            }))
            .on_action(cx.listener(|this, action: &Restart, window, cx| {
                this.press(action, window, cx);
            }))
            .on_action(cx.listener(|this, action: &StartOrStop, window, cx| {
                this.press(action, window, cx);
            }))
            .on_action(cx.listener(|this, action: &Remove, window, cx| {
                this.press(action, window, cx);
            }))
            .on_action(cx.listener(|this, action: &OpenShell, window, cx| {
                this.press(action, window, cx);
            }))
            .on_action(cx.listener(|this, action: &OpenPort, window, cx| {
                this.press(action, window, cx);
            }))
            .on_action(cx.listener(|this, action: &CopyId, window, cx| {
                this.press(action, window, cx);
            }))
            .relative()
            .size_full()
            .bg(tokens.chrome)
            .text_color(tokens.ink)
            .font_family(tokens.ui_font.clone())
            .text_size(tokens.ui_size)
            .when(self.is_covered(), |shell| {
                shell.child(self.render_setup(window, cx))
            })
            .when(!self.is_covered(), |shell| {
                shell.child(
                    div()
                        .id("main")
                        .key_context("Main")
                        .capture_any_mouse_down(cx.listener(Self::second_click))
                        .track_focus(&self.focus)
                        .size_full()
                        .flex()
                        .children((!hidden).then(|| self.render_sidebar(window, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(self.render_tabs(cx))
                                .child(self.render_content(window, cx)),
                        ),
                )
            })
            .children(self.render_overlay(cx))
            .children(self.render_removal(window, cx))
            .children(self.render_dialog(window, cx))
    }
}
