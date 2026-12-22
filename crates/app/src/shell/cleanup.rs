//! Removes what is not used in one section, in all projects at once: only what was ticked, and
//! only after a plan.

use std::collections::{BTreeMap, BTreeSet};

use engine::{Action, Confirmed, EngineError, Outcome, Plan, ResourceKind, Target};
use futures_util::future;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, accesskit::Toggled, div, prelude::FluentBuilder,
    px,
};

use super::{
    Shell,
    asking::warning,
    containers::age,
    dialog::{Dialog, Ring, wide_frame},
    discarding::what_stayed,
    resources::{KINDS, count_of, section_name, status_word},
    usage,
    work::reason,
};
use crate::{
    layout::sized,
    source::Answer,
    theme::Tokens,
    tree,
    widgets::{button, tick_box},
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Resource(ResourceKind),
    Container,
    /// One without containers. It only leaves the list.
    Project,
}

pub(super) struct Cleanup {
    /// As they were on opening, so that nothing moves under the pointer.
    groups: Vec<Group>,
    section: Option<ResourceKind>,
    ticked: BTreeSet<(Kind, String)>,
    step: Step,
    error: Option<EngineError>,
    /// A plan was not true anymore, and these are new ones.
    changed: bool,
    pub(super) ring: Ring,
}

struct Group {
    kind: Kind,
    lines: Vec<Line>,
}

struct Line {
    id: String,
    name: String,
    note: String,
    size: Option<u64>,
    /// It looks like a database, so "select all" leaves it out.
    by_hand: bool,
}

enum Step {
    Choose,
    Checking,
    Confirm(Vec<(Kind, Plan)>),
    Removing,
}

impl Cleanup {
    fn count(&self) -> usize {
        self.groups.iter().map(|group| group.lines.len()).sum()
    }

    /// The places of the keys: the ticks of the groups and lines first, and then the buttons.
    fn buttons(&self) -> usize {
        self.count() + self.groups.len() + 3
    }

    fn ticked_in(&self, kind: Kind) -> Vec<String> {
        let ticked = self.ticked.iter().filter(|(other, _)| *other == kind);
        ticked.map(|(_, id)| id.clone()).collect()
    }

    /// Nothing is deleted with these, so there is nothing for the engine to look up.
    fn plan_projects(&self, names: &[String]) -> Answer<Plan> {
        let groups = self.groups.iter();
        let lines = groups.filter(|group| group.kind == Kind::Project);
        let lines = lines.flat_map(|group| &group.lines);
        let items = lines.filter(|line| names.contains(&line.id));
        let items = items.map(|line| Target {
            id: line.id.clone(),
            name: line.name.clone(),
        });
        Box::pin(future::ready(Ok(Plan {
            items: items.collect(),
            warnings: vec![],
            token: String::new(),
            data: vec![],
        })))
    }

    fn tick(&mut self, group: Option<Kind>, on: bool) {
        for one in &self.groups {
            if group.is_some_and(|kind| kind != one.kind) {
                continue;
            }
            for line in one.lines.iter().filter(|line| !on || !line.by_hand) {
                let key = (one.kind, line.id.clone());
                if on {
                    self.ticked.insert(key);
                } else {
                    self.ticked.remove(&key);
                }
            }
        }
    }
}

fn word(kind: Kind) -> &'static str {
    match kind {
        Kind::Resource(kind) => kind.word(),
        Kind::Container => "container",
        Kind::Project => "project",
    }
}

fn title(kind: Kind) -> &'static str {
    match kind {
        Kind::Resource(kind) => section_name(Some(kind)),
        Kind::Container => section_name(None),
        Kind::Project => "Empty projects",
    }
}

/// Such as "2 containers, 1 image".
fn counts(counts: impl IntoIterator<Item = (Kind, usize)>) -> String {
    let counts = counts.into_iter().filter(|(_, count)| *count > 0);
    let counts = counts.map(|(kind, count)| count_of(count, word(kind)));
    counts.collect::<Vec<_>>().join(", ")
}

impl Shell {
    /// Such as "Clean up volumes": it is about the section that is open.
    pub(super) fn cleanup_name(&self) -> String {
        format!("Clean up {}", section_name(self.section()).to_lowercase())
    }

    fn cleanup_groups(&self) -> Vec<Group> {
        if let Some(kind) = self.section() {
            let all = self.resources_of(kind).unwrap_or_default().iter();
            // A stopped container still needs its network.
            let unused = all.filter(|one| one.status.is_unused() && one.used_by.is_empty());
            let lines = unused.map(|one| {
                let by_hand = !one.status.goes_with_all();
                let owner = self.owner_label(&one.owner);
                Line {
                    id: one.id.clone(),
                    name: one.name.clone(),
                    note: if by_hand {
                        format!("{}, {owner}", status_word(one.status))
                    } else {
                        owner
                    },
                    size: one.size,
                    by_hand,
                }
            });
            let group = Group {
                kind: Kind::Resource(kind),
                lines: lines.collect(),
            };
            return [group]
                .into_iter()
                .filter(|group| !group.lines.is_empty())
                .collect();
        }
        let stopped = self.snapshot.containers.iter().filter(|container| {
            Action::Start.applies_to(container) && !self.is_busy(&container.id)
        });
        let stopped = stopped.map(|container| Line {
            id: container.id.clone(),
            name: self.title(container),
            note: format!("stopped {}", age(container)),
            size: None,
            by_hand: false,
        });
        let containers = Group {
            kind: Kind::Container,
            lines: stopped.collect(),
        };
        let empty = self.projects.iter();
        let empty = empty.filter(|project| self.can_be_forgotten(project));
        let empty = empty.filter_map(|project| {
            Some(Line {
                id: project.name.clone()?,
                name: tree::label(project).to_owned(),
                note: "no containers".into(),
                size: None,
                by_hand: false,
            })
        });
        let empty = Group {
            kind: Kind::Project,
            lines: empty.collect(),
        };
        let groups = [containers, empty].into_iter();
        groups.filter(|group| !group.lines.is_empty()).collect()
    }

    pub(super) fn ask_cleanup(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.is_asking() || !self.is_connected() {
            return;
        }
        self.overlay = None;
        let mut cleanup = Cleanup {
            groups: self.cleanup_groups(),
            section: self.section(),
            ticked: BTreeSet::new(),
            step: Step::Choose,
            error: None,
            changed: false,
            ring: Ring::new(0, cx),
        };
        let cancel = cleanup.buttons();
        cleanup.ring.grow(cancel + 2, cx);
        // A stray key does no harm.
        cleanup.ring.focus(cancel, window, cx);
        self.dialog = Some(Dialog::Cleanup(cleanup));
        // Volumes show their size, and that comes later.
        self.count_sizes(cx);
        cx.notify();
    }

    fn cleanup(&mut self) -> Option<&mut Cleanup> {
        match &mut self.dialog {
            Some(Dialog::Cleanup(cleanup)) => Some(cleanup),
            _ => None,
        }
    }

    fn tick_cleanup(&mut self, group: Option<Kind>, on: bool, cx: &mut Context<'_, Self>) {
        if let Some(cleanup) = self.cleanup() {
            cleanup.tick(group, on);
            cx.notify();
        }
    }

    /// Asks the engine what would go, and what to know about that.
    fn check_cleanup(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Dialog::Cleanup(cleanup)) = &mut self.dialog else {
            return;
        };
        if cleanup.ticked.is_empty() || !matches!(cleanup.step, Step::Choose) {
            return;
        }
        cleanup.step = Step::Checking;
        cleanup.error = None;
        cleanup.changed = false;
        // Containers go last: a network says that its stopped containers need it, and without
        // those the plan would not be true anymore.
        let kinds = KINDS.map(Kind::Resource).into_iter();
        let kinds = kinds.chain([Kind::Container, Kind::Project]);
        let chosen = kinds.map(|kind| (kind, cleanup.ticked_in(kind)));
        let chosen: Vec<_> = chosen.filter(|(_, ids)| !ids.is_empty()).collect();
        let backend = &self.source.backend;
        let kinds: Vec<_> = chosen.iter().map(|(kind, _)| *kind).collect();
        let plans = chosen.into_iter().map(|(kind, ids)| match kind {
            Kind::Resource(kind) => backend.plan_resources(kind, ids),
            Kind::Container => backend.plan_removal(ids),
            Kind::Project => cleanup.plan_projects(&ids),
        });
        let plans = future::try_join_all(plans.collect::<Vec<_>>());
        cx.spawn_in(window, async move |this, cx| {
            let plans = plans.await;
            let shown = this.update_in(cx, |this, window, cx| {
                if let Some(cleanup) = this.cleanup() {
                    match plans {
                        Ok(plans) => {
                            cleanup.step = Step::Confirm(kinds.into_iter().zip(plans).collect());
                            // The next Enter must not agree to something unread.
                            let cancel = cleanup.buttons();
                            cleanup.ring.focus(cancel, window, cx);
                        }
                        Err(error) => {
                            cleanup.step = Step::Choose;
                            cleanup.error = Some(error);
                        }
                    }
                    cx.notify();
                }
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a cleanup");
            }
        })
        .detach();
        cx.notify();
    }

    /// One kind after the other. It goes on when the dialog closes, and says how it went.
    fn confirm_cleanup(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(cleanup) = self.cleanup() else {
            return;
        };
        if !matches!(cleanup.step, Step::Confirm(_)) {
            return;
        }
        let Step::Confirm(plans) = std::mem::replace(&mut cleanup.step, Step::Removing) else {
            return;
        };
        // Once the containers are gone, nothing says anymore whose they were.
        let containers = self.snapshot.containers.iter();
        let owners: BTreeMap<_, _> = containers
            .filter_map(|one| Some((one.id.clone(), one.project.clone()?)))
            .collect();
        let profile = self.snapshot.profile.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut done: Vec<(Kind, Vec<Outcome>)> = Vec::new();
            let mut changed = Vec::new();
            let mut failed = Vec::new();
            for (kind, plan) in plans {
                let ids = plan.items.iter().map(|item| item.id.clone()).collect();
                let answer = this.update(cx, |this, _| {
                    let backend = &this.source.backend;
                    match kind {
                        Kind::Resource(kind) => {
                            backend.remove_resources(kind, ids, plan.token, !plan.data.is_empty())
                        }
                        Kind::Container => backend.remove(ids, plan.token),
                        Kind::Project => this.forget_all(plan.items),
                    }
                });
                let Ok(answer) = answer else { return };
                match answer.await {
                    Ok(Confirmed::Done(outcomes)) => done.push((kind, outcomes)),
                    Ok(Confirmed::Changed(plan)) => changed.push((kind, plan)),
                    Err(error) => failed.push(error),
                }
            }
            let shown = this.update_in(cx, |this, window, cx| {
                for (kind, outcomes) in &done {
                    let gone = outcomes.iter().filter(|outcome| outcome.result.is_ok());
                    for id in gone.map(|outcome| &outcome.target.id) {
                        match (kind, owners.get(id)) {
                            (Kind::Project, _) => this.forgotten(&profile, id, cx),
                            (Kind::Container, Some(owner)) => this.leaves(&profile, owner, id),
                            _ => {}
                        }
                    }
                }
                this.forget_leaving(cx);
                this.cleaned(&done, changed, &failed, window, cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a cleanup");
            }
        })
        .detach();
        cx.notify();
    }

    fn cleaned(
        &mut self,
        done: &[(Kind, Vec<Outcome>)],
        changed: Vec<(Kind, Plan)>,
        failed: &[EngineError],
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let gone = done.iter().map(|(kind, outcomes)| {
            let gone = outcomes.iter().filter(|outcome| outcome.result.is_ok());
            (*kind, gone.count())
        });
        let gone = counts(gone);
        let mut said: Vec<String> = Vec::new();
        if !gone.is_empty() {
            said.push(format!("Removed {gone}"));
        }
        said.extend(
            done.iter()
                .filter_map(|(_, outcomes)| what_stayed(outcomes)),
        );
        said.extend(failed.iter().map(ToString::to_string));
        if !changed.is_empty() && self.cleanup().is_none() {
            said.push("Some things changed in the meantime, so they stay".into());
        }
        if !said.is_empty() {
            self.notice = Some(said.join(". "));
        }
        self.read_resources(cx);
        if let Some(cleanup) = self.cleanup() {
            if changed.is_empty() {
                self.close_dialog(window, cx);
            } else {
                cleanup.step = Step::Confirm(changed);
                cleanup.changed = true;
                // The next Enter must not agree to something unread.
                let cancel = cleanup.buttons();
                cleanup.ring.focus(cancel, window, cx);
            }
        }
        cx.notify();
    }

    fn choose_again(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(cleanup) = self.cleanup() {
            cleanup.step = Step::Choose;
            cx.notify();
        }
    }

    pub(super) fn render_cleanup(
        &self,
        cleanup: &Cleanup,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        cleanup.ring.clear();
        let cancel_at = cleanup.buttons();
        let count = cleanup.ticked.len();
        let place = |index: usize, control| {
            let control = cleanup.ring.place(index, control, window, &tokens);
            control.into_any_element()
        };
        let (title, body) = match &cleanup.step {
            Step::Choose | Step::Checking => (
                format!("Clean up {}", section_name(cleanup.section).to_lowercase()),
                self.render_choice(cleanup, window, cx),
            ),
            Step::Confirm(plans) => {
                let counted = plans.iter().map(|(kind, plan)| (*kind, plan.items.len()));
                (
                    format!("Remove {}?", counts(counted)),
                    render_plans(plans, cleanup.changed, &tokens),
                )
            }
            Step::Removing => {
                let busy = div()
                    .text_color(tokens.ink2)
                    .child("This can take a while.");
                ("Removing…".to_owned(), vec![busy.into_any_element()])
            }
        };
        let close = match cleanup.step {
            Step::Removing => "Close",
            _ => "Cancel",
        };
        let cancel = button("cancel", close, true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let mut buttons = Vec::new();
        match &cleanup.step {
            Step::Choose | Step::Checking => {
                buttons.push(place(cancel_at, cancel));
                if !cleanup.groups.is_empty() {
                    let label = match (&cleanup.step, count) {
                        (Step::Checking, _) => "Checking…".to_owned(),
                        (_, 0) => "Remove…".to_owned(),
                        (_, count) => format!("Remove {count}…"),
                    };
                    let on = count > 0 && matches!(cleanup.step, Step::Choose);
                    let check = button("confirm", label, on, cx).on_click(
                        cx.listener(|this, _, window, cx| this.check_cleanup(window, cx)),
                    );
                    buttons.push(place(cancel_at + 1, check));
                }
            }
            Step::Confirm(plans) => {
                let back = button("back-to-choice", "Choose again", true, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.choose_again(cx)));
                if !cleanup.changed {
                    buttons.push(place(cancel_at - 1, back));
                }
                buttons.push(place(cancel_at, cancel));
                let count: usize = plans.iter().map(|(_, plan)| plan.items.len()).sum();
                let confirm = button("confirm", format!("Remove {count}"), true, cx)
                    .text_color(tokens.bad)
                    .on_click(cx.listener(|this, _, window, cx| this.confirm_cleanup(window, cx)));
                buttons.push(place(cancel_at + 1, confirm));
            }
            Step::Removing => buttons.push(place(cancel_at, cancel)),
        }
        wide_frame(title, body, buttons, &tokens)
    }

    fn render_choice(
        &self,
        cleanup: &Cleanup,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let tokens = Tokens::of(cx);
        let quiet = |text: String| div().text_color(tokens.ink2).child(text);
        let mut body = Vec::new();
        let ring = &cleanup.ring;
        let last = cleanup.count() + cleanup.groups.len();
        if cleanup.groups.is_empty() {
            body.push(
                quiet(match cleanup.section {
                    None => "There are no stopped containers.".into(),
                    Some(kind) => format!("There are no unused {}s.", kind.word()),
                })
                .into_any_element(),
            );
        } else {
            let all = button("tick-all", "Select all", true, cx)
                .on_click(cx.listener(|this, _, _, cx| this.tick_cleanup(None, true, cx)));
            let none = button("tick-none", "Clear all", !cleanup.ticked.is_empty(), cx)
                .on_click(cx.listener(|this, _, _, cx| this.tick_cleanup(None, false, cx)));
            body.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        quiet(match cleanup.section {
                            None => "Not running, in all projects".into(),
                            Some(_) => "Not used by any container, in all projects".into(),
                        })
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(ring.place(last, all, window, &tokens))
                    .child(ring.place(last + 1, none, window, &tokens))
                    .into_any_element(),
            );
            let mut index = 0;
            let mut lines = Vec::new();
            for group in &cleanup.groups {
                lines.push(self.render_cleanup_group(cleanup, group, index, window, cx));
                index += 1;
                for line in &group.lines {
                    lines.push(self.render_cleanup_line(
                        cleanup,
                        (group.kind, line, index),
                        window,
                        cx,
                    ));
                    index += 1;
                }
            }
            body.push(
                div()
                    .id("cleanup-list")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .children(lines)
                    .into_any_element(),
            );
        }
        let mut lines = cleanup.groups.iter().flat_map(|group| &group.lines);
        if lines.any(|line| line.by_hand) {
            let left_out = "Select all leaves out what looks like a database.";
            body.push(quiet(left_out.into()).into_any_element());
        }
        body.extend(cleanup.error.as_ref().map(|error| reason(error, &tokens)));
        body
    }

    fn render_cleanup_group(
        &self,
        cleanup: &Cleanup,
        group: &Group,
        index: usize,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let kind = group.kind;
        let name = title(kind);
        let ticked = cleanup.ticked_in(kind).len();
        let mut others = group.lines.iter().filter(|line| !line.by_hand);
        let on = if ticked == 0 {
            Toggled::False
        } else if others.all(|line| cleanup.ticked.contains(&(kind, line.id.clone()))) {
            Toggled::True
        } else {
            Toggled::Mixed
        };
        let label = format!("Select all {}", name.to_lowercase());
        let tick = tick_box(("tick-group", index), label, on, &tokens).on_click(cx.listener(
            move |this, _, _, cx| this.tick_cleanup(Some(kind), on != Toggled::True, cx),
        ));
        let sizes = group
            .lines
            .iter()
            .filter_map(|line| self.cleanup_size(kind, line));
        let size: u64 = sizes.sum();
        row()
            .when(index > 0, |row| row.mt(px(8.)))
            .child(cleanup.ring.place(index, tick, window, &tokens))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
            .child(
                div()
                    .flex_1()
                    .text_color(tokens.ink3)
                    .child(format!("{ticked} of {} selected", group.lines.len())),
            )
            .when(size > 0, |row| {
                row.child(div().text_color(tokens.ink3).child(usage::size(size)))
            })
            .into_any_element()
    }

    fn cleanup_size(&self, kind: Kind, line: &Line) -> Option<u64> {
        let is_volume = kind == Kind::Resource(ResourceKind::Volume);
        let known = is_volume.then(|| self.volume_size(&line.id)).flatten();
        line.size.or(known)
    }

    fn render_cleanup_line(
        &self,
        cleanup: &Cleanup,
        (kind, line, index): (Kind, &Line, usize),
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let key = (kind, line.id.clone());
        let on = cleanup.ticked.contains(&key);
        let hover = tokens.hover;
        let toggle = move |this: &mut Self, cx: &mut Context<'_, Self>| {
            if let Some(cleanup) = this.cleanup() {
                if !cleanup.ticked.remove(&key) {
                    cleanup.ticked.insert(key.clone());
                }
                cx.notify();
            }
        };
        let label = format!("Clean up {} {}", word(kind), line.name);
        let state = if on { Toggled::True } else { Toggled::False };
        let tick = tick_box(("tick-line", index), label, state, &tokens);
        let clicked = toggle.clone();
        let tick = tick.on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            clicked(this, cx);
        }));
        let size = self.cleanup_size(kind, line).map(usage::size);
        row()
            .id(("cleanup-line", index))
            .pl(px(20.))
            .rounded(px(6.))
            .hover(move |style| style.bg(hover))
            .child(cleanup.ring.place(index, tick, window, &tokens))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(matches!(kind, Kind::Resource(_)), |name| {
                        name.font_family(tokens.mono_font.clone())
                            .text_size(tokens.mono_size)
                    })
                    .child(line.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(tokens.ink3)
                    .child(line.note.clone()),
            )
            .children(size.map(|size| {
                div()
                    .w(sized(64.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_color(tokens.ink2)
                    .child(size)
            }))
            .on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))
            .into_any_element()
    }
}

fn row() -> gpui_kit::Div {
    div()
        .min_h(sized(28.))
        .px(px(4.))
        .flex()
        .items_center()
        .gap(px(9.))
}

/// All of them by name, so that nobody agrees to something unseen.
fn render_plans(plans: &[(Kind, Plan)], changed: bool, tokens: &Tokens) -> Vec<AnyElement> {
    let mut body = Vec::new();
    if changed {
        let changed = "These changed in the meantime. Check again.";
        body.push(warning(changed.into(), tokens));
    }
    let groups = plans.iter().map(|(kind, plan)| {
        let names = plan.items.iter();
        let names = names.map(|item| div().truncate().child(item.name.clone()));
        div()
            .pb(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title(*kind)))
            .child(
                div()
                    .pl(px(10.))
                    .text_color(tokens.ink2)
                    .font_family(tokens.mono_font.clone())
                    .text_size(tokens.mono_size)
                    .children(names),
            )
    });
    let warnings = plans.iter().flat_map(|(_, plan)| plan.warnings.iter());
    let warnings = warnings.map(|text| div().pb(px(6.)).child(warning(text.clone(), tokens)));
    body.push(
        div()
            .id("cleanup-plan")
            .max_h(px(360.))
            .overflow_y_scroll()
            .children(groups)
            .children(warnings)
            .into_any_element(),
    );
    let has = |wanted: Kind| plans.iter().any(|(kind, _)| *kind == wanted);
    let text = if has(Kind::Resource(ResourceKind::Volume)) {
        "What is in these volumes is deleted. It cannot be brought back."
    } else if has(Kind::Container) {
        "The volumes of these containers stay. Nothing here can be brought back as it was."
    } else if plans.iter().any(|(kind, _)| *kind != Kind::Project) {
        "Images have to be pulled or built again to use them."
    } else {
        ""
    };
    let projects = "The projects only leave this list. Their Compose files stay, and a project is \
                    back once it runs again.";
    let texts = [text, if has(Kind::Project) { projects } else { "" }];
    for text in texts.into_iter().filter(|text| !text.is_empty()) {
        body.push(div().text_color(tokens.ink2).child(text).into_any_element());
    }
    body
}
