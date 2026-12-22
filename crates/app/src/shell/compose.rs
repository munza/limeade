//! Brings a Compose project up and down, with its output, and opens shells.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::ready,
};

use engine::{
    Cancel, ComposeEnd, ComposeProgress, ComposeRun, Confirmed, Container, ContainerState,
    DownConfirmed, EngineError, ErrorCode, KnownProject, Outcome, Plan, Project, Target,
};
use futures_util::future;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Task, Window, accesskit::Role,
    base::TestSupportExt, component::IconName, div, prelude::FluentBuilder, px,
};

use super::{
    Shell,
    asking::{names, warning},
    dialog::{Dialog, Ring, frame},
    work::{log_box, reason},
};
use crate::{
    nav::{Filter, Place},
    settings::Settings,
    source::Answer,
    theme::Tokens,
    tree,
    widgets::{busy_mark, button, icon},
};

const MOST_LINES: usize = 2_000;

const CANCEL: usize = 0;
const CONFIRM: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Up,
    Down,
}

/// A profile and a project in it.
type Key = (String, String);

#[derive(Default)]
pub(super) struct Compose {
    /// Of one profile, as they were when last read.
    known: (String, Vec<KnownProject>),
    reading: Option<Task<()>>,
    /// Why they could not be read was told, so that it does not come back with every new list.
    told: bool,
    /// Those that go on, and those that ended and were not closed.
    runs: BTreeMap<Key, Run>,
    /// Projects whose containers were cleaned up, by ID. They leave the list with the last one.
    leaving: BTreeMap<Key, BTreeSet<String>>,
}

struct Run {
    kind: Kind,
    log: VecDeque<String>,
    end: Option<ComposeEnd>,
    /// There is none until Compose started.
    cancel: Option<Cancel>,
    cancelling: bool,
    /// What the user chose. Otherwise the output is there until all went well.
    log_open: Option<bool>,
    scroll: ScrollHandle,
}

impl Run {
    fn shows_log(&self) -> bool {
        let went_well = self.end.as_ref().is_some_and(|end| end.result.is_ok());
        self.log_open.unwrap_or(!went_well) && !self.log.is_empty()
    }

    fn add(&mut self, line: String) {
        self.log.push_back(line);
        if self.log.len() > MOST_LINES {
            self.log.pop_front();
        }
    }
}

/// The question before a project goes down.
pub(super) struct Down {
    project: String,
    plan: Option<Result<Plan, EngineError>>,
    /// The plan was not true anymore, and this is a new one.
    changed: bool,
    sent: bool,
    pub(super) ring: Ring,
}

impl Shell {
    /// Asks which projects can be brought up. The engine remembers those it sees here.
    pub(super) fn read_known(&mut self, cx: &mut Context<'_, Self>) {
        let profile = self.snapshot.profile.clone();
        let containers = self.snapshot.containers.to_vec();
        let answer = self.source.backend.known_projects(containers);
        self.compose.reading = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| match answer {
                Ok(known) => {
                    this.compose.known = (profile, known);
                    this.sum_projects();
                    this.refresh(cx);
                }
                Err(error) if error.code == ErrorCode::ConfigInvalid && !this.compose.told => {
                    this.compose.told = true;
                    let fix = error.fix.clone().unwrap_or_default();
                    this.notice = Some(format!("{error}. {fix}"));
                    cx.notify();
                }
                Err(error) => tracing::warn!(%error, "the known projects were not read"),
            });
            if shown.is_err() {
                tracing::debug!("the window closed before the known projects were read");
            }
        }));
    }

    /// The projects of the containers, and those that are down.
    pub(super) fn sum_projects(&mut self) {
        let (profile, known) = &self.compose.known;
        let here = *profile == self.snapshot.profile && self.is_readable();
        let names = known.iter().filter(|_| here);
        let names = names.map(|project| Some(project.name.as_str()));
        let containers = &self.snapshot.containers;
        self.projects = self.source.engine.projects_with(containers, names);
        self.order.update(&self.projects);
    }

    fn known(&self, project: &str) -> Option<&KnownProject> {
        let (profile, known) = &self.compose.known;
        let mut known = known.iter().filter(|_| *profile == self.snapshot.profile);
        known.find(|known| known.name == project)
    }

    fn key(&self, project: &str) -> Key {
        (self.snapshot.profile.clone(), project.to_owned())
    }

    fn is_composing(&self, project: &str) -> bool {
        let run = self.compose.runs.get(&self.key(project));
        run.is_some_and(|run| run.end.is_none())
    }

    pub(super) fn can_go_up(&self, project: &Project) -> bool {
        let known = project.name.as_ref().and_then(|name| self.known(name));
        self.is_connected()
            && known
                .is_some_and(|known| known.missing.is_empty() && !self.is_composing(&known.name))
    }

    pub(super) fn can_go_down(&self, project: &Project) -> bool {
        let free = |name: &String| !self.is_composing(name);
        self.is_connected() && project.total > 0 && project.name.as_ref().is_some_and(free)
    }

    /// Only one that is down.
    pub(super) fn can_be_forgotten(&self, project: &Project) -> bool {
        let known = |name: &String| self.known(name).is_some() && !self.is_composing(name);
        self.is_connected() && project.total == 0 && project.name.as_ref().is_some_and(known)
    }

    /// Whether these containers went because the user took their project down.
    pub(super) fn was_taken_down(&self, tab: &str) -> bool {
        let runs = self.compose.runs.iter();
        let mut down = runs.filter(|((profile, _), run)| {
            *profile == self.snapshot.profile && run.kind == Kind::Down
        });
        down.any(|((_, name), _)| {
            let label = self.label_of(name);
            tab.strip_prefix(&label)
                .is_some_and(|rest| rest.starts_with(" / "))
        })
    }

    fn label_of(&self, project: &str) -> String {
        let found = self
            .projects
            .iter()
            .find(|one| one.name.as_deref() == Some(project));
        found.map_or(project, tree::label).to_owned()
    }

    pub(super) fn compose_up(&mut self, project: &str, cx: &mut Context<'_, Self>) {
        let found = self
            .projects
            .iter()
            .find(|one| one.name.as_deref() == Some(project));
        if !found.is_some_and(|project| self.can_go_up(project)) {
            return;
        }
        let answer = self.source.backend.compose_up(project);
        self.follow_compose(Kind::Up, project, answer, cx);
    }

    fn follow_compose(
        &mut self,
        kind: Kind,
        project: &str,
        answer: Answer<ComposeRun>,
        cx: &mut Context<'_, Self>,
    ) {
        let key = self.key(project);
        self.notice = None;
        self.compose.runs.insert(
            key.clone(),
            Run {
                kind,
                log: VecDeque::new(),
                end: None,
                cancel: None,
                cancelling: false,
                log_open: None,
                scroll: ScrollHandle::new(),
            },
        );
        // The output is above the project's own list.
        let filter = Filter::Project(project.to_owned());
        if self.nav.active_tab().is_some()
            || self.nav.is_at_colima()
            || self.nav.open().filter != filter
        {
            self.go(Place::List(filter), cx);
        }
        // Not kept in the shell: the end may start another, and must not cut itself off.
        cx.spawn(async move |this, cx| {
            let mut progress = match answer.await {
                Err(error) => {
                    let end = ComposeEnd {
                        result: Err(error),
                        warnings: vec![],
                    };
                    let shown = this.update(cx, |this, cx| this.compose_ended(&key, end, cx));
                    if shown.is_err() {
                        tracing::debug!("the window closed before Compose started");
                    }
                    return;
                }
                Ok(started) => {
                    let cancel = started.cancel;
                    let shown = this.update(cx, |this, _| {
                        if let Some(run) = this.compose.runs.get_mut(&key) {
                            if run.cancelling {
                                cancel.cancel();
                            }
                            run.cancel = Some(cancel);
                        }
                    });
                    if shown.is_err() {
                        return;
                    }
                    started.progress
                }
            };
            let mut end = None;
            while end.is_none() {
                let mut batch = Vec::new();
                match progress.recv().await {
                    Some(first) => batch.push(first),
                    None => {
                        end = Some(ComposeEnd {
                            result: Err(EngineError::stopped()),
                            warnings: vec![],
                        });
                    }
                }
                while let Ok(next) = progress.try_recv() {
                    batch.push(next);
                }
                let shown = this.update(cx, |this, cx| {
                    let run = this.compose.runs.get_mut(&key);
                    if let Some(run) = run {
                        let bottom = run.scroll.max_offset().y + run.scroll.offset().y;
                        for progress in batch {
                            match progress {
                                ComposeProgress::Line(line) => run.add(line),
                                ComposeProgress::Ended(ended) => end = Some(ended),
                            }
                        }
                        // Someone who scrolled up reads something there.
                        if bottom <= px(4.) {
                            run.scroll.scroll_to_bottom();
                        }
                    }
                    if let Some(end) = end.clone() {
                        this.compose_ended(&key, end, cx);
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn compose_ended(&mut self, key: &Key, end: ComposeEnd, cx: &mut Context<'_, Self>) {
        let (profile, project) = key;
        let shown = self.snapshot.profile == *profile
            && self.nav.active_tab().is_none()
            && !self.nav.is_at_colima()
            && self.nav.open().filter == Filter::Project(project.clone());
        let failed = end.result.is_err();
        if let Some(run) = self.compose.runs.get_mut(key) {
            run.end = Some(end);
            if failed && !shown {
                let what = match run.kind {
                    Kind::Up => "Compose up",
                    Kind::Down => "Compose down",
                };
                let name = self.label_of(project);
                self.notice = Some(format!(
                    "{name}: {what} did not work. Open the project to see why"
                ));
            }
        }
        if self.is_connected() && self.snapshot.profile == *profile {
            self.read_known(cx);
        }
        cx.notify();
    }

    fn cancel_compose(&mut self, key: &Key, cx: &mut Context<'_, Self>) {
        if let Some(run) = self.compose.runs.get_mut(key) {
            run.cancelling = true;
            if let Some(cancel) = &run.cancel {
                cancel.cancel();
            }
            cx.notify();
        }
    }

    pub(super) fn forget_project(&self, project: &str, cx: &mut Context<'_, Self>) {
        let (profile, name) = (self.snapshot.profile.clone(), project.to_owned());
        let answer = self.source.backend.forget_project(project);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| {
                match answer {
                    Ok(()) => this.forgotten(&profile, &name, cx),
                    Err(error) => this.notice = Some(error.to_string()),
                }
                cx.notify();
            });
            if shown.is_err() {
                tracing::debug!("the window closed before a project was forgotten");
            }
        })
        .detach();
    }

    /// The engine forgot it, and now the window does.
    pub(super) fn forgotten(&mut self, profile: &str, name: &str, cx: &mut Context<'_, Self>) {
        self.compose
            .runs
            .remove(&(profile.to_owned(), name.to_owned()));
        if self.compose.known.0 == profile {
            self.compose.known.1.retain(|known| known.name != name);
        }
        self.sum_projects();
        if self.snapshot.profile == profile {
            if self.nav.open().filter == Filter::Project(name.to_owned()) {
                self.go(self.list_place(Filter::All), cx);
            }
            // An answer that is still on its way can have it.
            self.read_known(cx);
        }
        self.refresh(cx);
    }

    pub(super) fn forget_all(&self, projects: Vec<Target>) -> Answer<Confirmed> {
        let backend = &self.source.backend;
        let answers = projects.into_iter().map(|target| {
            let answer = backend.forget_project(&target.id);
            async move {
                let result = answer.await;
                Outcome { target, result }
            }
        });
        let all = future::join_all(answers.collect::<Vec<_>>());
        Box::pin(async move { Ok(Confirmed::Done(all.await)) })
    }

    /// A cleaned up project is not one to bring up again, as one that is down would be.
    pub(super) fn leaves(&mut self, profile: &str, project: &str, container: &str) {
        let key = (profile.to_owned(), project.to_owned());
        let gone = self.compose.leaving.entry(key).or_default();
        gone.insert(container.to_owned());
    }

    /// Forgets those of which the last container is gone from the list. Before that, reading the
    /// list would only bring them back.
    pub(super) fn forget_leaving(&mut self, cx: &mut Context<'_, Self>) {
        let mut empty = Vec::new();
        let snapshot = &self.snapshot;
        self.compose.leaving.retain(|(profile, name), gone| {
            if *profile != snapshot.profile {
                return false;
            }
            let all = snapshot.containers.iter();
            let mut left = all
                .filter(|one| one.project.as_ref() == Some(name))
                .peekable();
            if left.peek().is_none() {
                empty.push(name.clone());
                return false;
            }
            // Others stay, or it runs again.
            left.all(|one| gone.contains(&one.id))
        });
        for name in empty {
            if self.known(&name).is_some() {
                self.forget_project(&name, cx);
            }
        }
    }

    pub(super) fn ask_down(
        &mut self,
        project: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.is_asking() || self.is_composing(project) || !self.is_connected() {
            return;
        }
        let ring = Ring::new(CONFIRM + 1, cx);
        // A stray key does no harm.
        ring.focus(CANCEL, window, cx);
        self.dialog = Some(Dialog::Down(Down {
            project: project.to_owned(),
            plan: None,
            changed: false,
            sent: false,
            ring,
        }));
        let answer = self.source.backend.plan_down(project);
        let project = project.to_owned();
        cx.spawn(async move |this, cx| {
            let plan = answer.await;
            let shown = this.update(cx, |this, cx| {
                if let Some(down) = this.down_of(&project) {
                    down.plan = Some(plan);
                    cx.notify();
                }
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a question");
            }
        })
        .detach();
        cx.notify();
    }

    /// The open question, if it is still the one about this project.
    fn down_of(&mut self, project: &str) -> Option<&mut Down> {
        match &mut self.dialog {
            Some(Dialog::Down(down)) if down.project == project => Some(down),
            _ => None,
        }
    }

    fn confirm_down(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Dialog::Down(down)) = &mut self.dialog else {
            return;
        };
        let Some(Ok(plan)) = &down.plan else {
            return;
        };
        if std::mem::replace(&mut down.sent, true) {
            return;
        }
        let project = down.project.clone();
        let token = plan.token.clone();
        let answer = self.source.backend.compose_down(&project, token);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let shown = this.update_in(cx, |this, window, cx| {
                this.down_confirmed(&project, answer, window, cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a question");
            }
        })
        .detach();
        cx.notify();
    }

    fn down_confirmed(
        &mut self,
        project: &str,
        answer: Result<DownConfirmed, EngineError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match answer {
            Ok(DownConfirmed::Started(run)) => {
                if self.down_of(project).is_some() {
                    self.close_dialog(window, cx);
                }
                self.follow_compose(Kind::Down, project, Box::pin(ready(Ok(run))), cx);
            }
            Ok(DownConfirmed::Changed(plan)) => {
                if let Some(down) = self.down_of(project) {
                    down.plan = Some(Ok(plan));
                    down.changed = true;
                    down.sent = false;
                    // The next Enter must not agree to something unread.
                    down.ring.focus(CANCEL, window, cx);
                }
            }
            Err(error) => {
                if let Some(down) = self.down_of(project) {
                    down.plan = Some(Err(error));
                    down.sent = false;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_down(
        &self,
        down: &Down,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        down.ring.clear();
        let text = |text: String| div().text_color(tokens.ink2).child(text).into_any_element();
        let label = self.label_of(&down.project);
        let mut body = Vec::new();
        match &down.plan {
            None => body.push(text("Checking…".into())),
            Some(Err(error)) => body.push(reason(error, &tokens)),
            Some(Ok(plan)) => {
                if down.changed {
                    let changed = "Something changed in the meantime. Check again.";
                    body.push(warning(changed.into(), &tokens));
                }
                let title = match plan.items.len() {
                    1 => "This stops and removes 1 container:".to_owned(),
                    count => format!("This stops and removes {count} containers:"),
                };
                body.push(div().child(title).into_any_element());
                body.push(names(&plan.items, &tokens));
                body.push(text("Its volumes and images stay.".into()));
                let nested = |project: &&Project| project.parent.as_ref() == Some(&down.project);
                if self.projects.iter().any(|project| nested(&project)) {
                    body.push(text("The worktrees under it are not affected.".into()));
                }
                let warnings = plan.warnings.iter().cloned();
                body.extend(warnings.map(|text| warning(text, &tokens)));
            }
        }
        let ready = matches!(down.plan, Some(Ok(_))) && !down.sent;
        let no_compose =
            matches!(&down.plan, Some(Err(error)) if error.code == ErrorCode::ToolMissing);
        let cancel = button("cancel", "Cancel", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let confirm = if no_compose {
            button("confirm", "Open tools", true, cx)
                .on_click(cx.listener(|this, _, window, cx| this.leave_for_tools(window, cx)))
        } else {
            button("confirm", format!("Take {label} down"), ready, cx)
                .text_color(tokens.bad)
                .on_click(cx.listener(|this, _, window, cx| this.confirm_down(window, cx)))
        };
        let buttons = [(CANCEL, cancel), (CONFIRM, confirm)];
        let buttons = buttons.map(|(index, button)| {
            let button = down.ring.place(index, button, window, &tokens);
            button.into_any_element()
        });
        frame(format!("Take {label} down?"), body, buttons, &tokens)
    }

    fn leave_for_tools(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.close_dialog(window, cx);
        self.open_tools(window, cx);
    }

    /// Up and down for a project's panel. There is nothing for one that only holds others.
    pub(super) fn compose_buttons(
        &self,
        project: &Project,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let Some(name) = project.name.clone() else {
            return vec![];
        };
        if project.total == 0 && self.known(&name).is_none() {
            return vec![];
        }
        let (up, down) = (name.clone(), name.clone());
        let mut buttons = Vec::new();
        if self.can_be_forgotten(project) {
            let forget = button("forget", "Forget project", true, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.forget_project(&name, cx)));
            buttons.push(forget.into_any_element());
        }
        let can_go_up = self.can_go_up(project);
        let up = button("compose-up", "Compose up", can_go_up, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.compose_up(&up, cx)));
        buttons.push(up.into_any_element());
        if project.total > 0 {
            let can_go_down = self.can_go_down(project);
            let down = button("compose-down", "Compose down", can_go_down, cx).when(
                can_go_down,
                |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_down(&down, window, cx);
                    }))
                },
            );
            buttons.push(down.into_any_element());
        }
        buttons
    }

    /// Where the project's file is, and why there is no way up if it is not.
    pub(super) fn compose_file(&self, project: &Project) -> Option<(String, Option<String>)> {
        let name = project.name.as_ref()?;
        let Some(known) = self.known(name) else {
            let inside = self.snapshot.containers.iter();
            let mut inside = inside.filter(|container| container.project.as_ref() == Some(name));
            let file =
                inside.find_map(|one| one.compose.as_ref()?.config_files.first().cloned())?;
            return Some((self.short_path(&file), None));
        };
        let file = self.short_path(known.compose.config_files.first()?);
        let more = known.compose.config_files.len() - 1;
        let file = match more {
            0 => file,
            more => format!("{file} +{more}"),
        };
        let missing = known.missing.first();
        let missing = missing
            .map(|path| format!("{} is missing, so Compose up is off", self.short_path(path)));
        Some((file, missing))
    }

    /// Between the project's panel and its list.
    pub(super) fn render_output(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let tokens = Tokens::of(cx);
        let Filter::Project(project) = &self.nav.open().filter else {
            return None;
        };
        let key = self.key(project);
        let run = self.compose.runs.get(&key)?;
        let label = self.label_of(project);
        let result = run.end.as_ref().map(|end| &end.result);
        let title = match (run.kind, result) {
            (Kind::Up, None) => format!("Bringing {label} up"),
            (Kind::Down, None) => format!("Taking {label} down"),
            (Kind::Up, Some(Ok(()))) => format!("{label} is up"),
            (Kind::Down, Some(Ok(()))) => format!("{label} is down"),
            (_, Some(Err(error))) => error.message.clone(),
        };
        let mark = match result {
            None => busy_mark(&tokens),
            Some(Ok(())) => div()
                .text_color(tokens.run)
                .child(icon(IconName::Check))
                .into_any_element(),
            Some(Err(_)) => div()
                .text_color(tokens.bad)
                .child(icon(IconName::Close))
                .into_any_element(),
        };
        let shows_log = run.shows_log();
        let error = result.and_then(|result| result.as_ref().err());
        let more = error
            .into_iter()
            .flat_map(|error| [&error.cause, &error.fix]);
        let more = more.flatten().cloned();
        let warnings = run.end.iter().flat_map(|end| end.warnings.iter().cloned());
        Some(
            div()
                .id("compose-output")
                .test_support()
                .role(Role::Status)
                .aria_label(title.clone())
                .flex_none()
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(9.))
                .border_1()
                .border_color(tokens.line)
                .bg(tokens.pane)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(mark)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .children(Self::output_buttons(&key, run, cx)),
                )
                .children(more.map(|part| div().text_color(tokens.ink2).child(part)))
                .children(warnings.map(|text| warning(text, &tokens)))
                .when(shows_log, |panel| {
                    let lines = run.log.iter();
                    panel.child(log_box("compose-log", lines, Some(&run.scroll), &tokens))
                })
                .into_any_element(),
        )
    }

    fn output_buttons(key: &Key, run: &Run, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let mut buttons = Vec::new();
        let no_tool = run.end.as_ref().and_then(|end| end.result.as_ref().err());
        if no_tool.is_some_and(|error| error.code == ErrorCode::ToolMissing) {
            let tools = button("open-tools", "Open tools", true, cx)
                .on_click(cx.listener(|this, _, window, cx| this.open_tools(window, cx)));
            buttons.push(tools.into_any_element());
        }
        if !run.log.is_empty() {
            let (shown, copied) = (key.clone(), key.clone());
            let show = run.shows_log();
            let label = if show { "Hide output" } else { "Show output" };
            let toggle = button("show-output", label, true, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(run) = this.compose.runs.get_mut(&shown) {
                        run.log_open = Some(!show);
                        run.scroll.scroll_to_bottom();
                        cx.notify();
                    }
                },
            ));
            let copy = button("copy-output", "Copy output", true, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(run) = this.compose.runs.get(&copied) {
                        let lines: Vec<&str> = run.log.iter().map(String::as_str).collect();
                        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
                    }
                },
            ));
            buttons.push(toggle.into_any_element());
            buttons.push(copy.into_any_element());
        }
        let key = key.clone();
        buttons.push(if run.end.is_some() {
            button("close-output", "Close output", true, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.compose.runs.remove(&key);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            let label = if run.cancelling {
                "Stopping…"
            } else {
                "Cancel"
            };
            button("cancel-compose", label, !run.cancelling, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.cancel_compose(&key, cx)))
                .into_any_element()
        });
        buttons
    }

    pub(super) fn can_open_shell(&self, container: &Container) -> bool {
        self.is_connected() && container.state == ContainerState::Running
    }

    /// In the terminal program that the user chose.
    pub(super) fn open_shell(&self, id: &str, cx: &mut Context<'_, Self>) {
        self.open_shell_in(id, Settings::of(cx).terminal, cx);
    }

    pub(super) fn open_shell_in(
        &self,
        id: &str,
        terminal: Option<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        let container = self.container(id);
        let Some(container) = container.filter(|one| self.can_open_shell(one)) else {
            return;
        };
        let answer = self.source.backend.open_shell(
            &self.snapshot.profile,
            Target::from(container),
            terminal.map(|name| name.to_string()),
        );
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let shown = this.update(cx, |this, cx| {
                let fix = error.fix.clone().unwrap_or_default();
                this.notice = Some(format!("{error}. {fix}"));
                cx.notify();
            });
            if shown.is_err() {
                tracing::debug!("the window closed before a shell opened");
            }
        })
        .detach();
    }
}
