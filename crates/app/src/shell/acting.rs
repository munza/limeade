//! Starting, stopping and removing from the window.

use std::time::Duration;

use engine::{
    Action, Confirmed, Container, EngineError, ErrorCode, Outcome, Plan, Project, Target,
};
use gpui_kit::{
    AnyElement, Context, Div, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, accesskit::Role,
    assets, base::TestSupportExt, component::IconName, div, prelude::FluentBuilder, px,
};

use super::{Shell, keyboard::Spot};
use crate::{
    theme::Tokens,
    tree,
    widgets::{button, focused, icon_button},
};

/// If Docker sends no new list after an action, the row is not kept waiting longer than this.
const SETTLE: Duration = Duration::from_secs(2);

/// A container that an action works on. Its buttons are off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Busy {
    Working,
    /// Docker answered. The next list shows the result.
    Settling,
}

/// The question before a removal.
pub(super) struct Removal {
    ids: Vec<String>,
    names: Vec<String>,
    plan: Option<Result<Plan, EngineError>>,
    /// The plan was not true anymore, and this is a new one.
    changed: bool,
    removing: bool,
    /// Of Cancel, so that a stray key does no harm.
    pub(super) focus: FocusHandle,
    confirm: FocusHandle,
}

impl Shell {
    pub(super) fn is_busy(&self, id: &str) -> bool {
        self.busy.contains_key(id)
    }

    /// Runs an action on the containers that are not busy already, so a second press does nothing.
    pub(super) fn act(&mut self, action: Action, ids: &[String], cx: &mut Context<'_, Self>) {
        let targets: Vec<Target> = ids
            .iter()
            .filter(|id| !self.is_busy(id))
            .filter_map(|id| self.container(id))
            .map(Target::from)
            .collect();
        if targets.is_empty() || self.is_lost() {
            return;
        }
        self.notice = None;
        for target in &targets {
            self.failed.remove(&target.id);
            self.busy.insert(target.id.clone(), Busy::Working);
        }
        let mut answers = self.source.backend.act(action, targets.clone());
        cx.spawn(async move |this, cx| {
            let mut outcomes = Vec::new();
            while let Some(outcome) = answers.recv().await {
                outcomes.push(outcome.clone());
                if this
                    .update(cx, |this, cx| this.finish(outcome, cx))
                    .is_err()
                {
                    return;
                }
            }
            let ended = this.update(cx, |this, cx| {
                for target in &targets {
                    // One without an answer would wait forever.
                    if !outcomes
                        .iter()
                        .any(|outcome| outcome.target.id == target.id)
                    {
                        this.busy.insert(target.id.clone(), Busy::Settling);
                    }
                }
                this.notice = this.summary(action, &outcomes).or(this.notice.take());
                cx.notify();
            });
            if ended.is_err() {
                return;
            }
            cx.background_executor().timer(SETTLE).await;
            let settled = this.update(cx, |this, cx| {
                for target in &targets {
                    // A newer action on the same container goes on.
                    if this.busy.get(&target.id) == Some(&Busy::Settling) {
                        this.busy.remove(&target.id);
                    }
                }
                cx.notify();
            });
            if settled.is_err() {
                tracing::debug!("the window closed during an action");
            }
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, outcome: Outcome, cx: &mut Context<'_, Self>) {
        let id = outcome.target.id;
        self.busy.insert(id.clone(), Busy::Settling);
        if let Err(error) = outcome.result {
            self.failed.insert(id, error);
        }
        cx.notify();
    }

    /// One message for the whole action, and none when all went well: the list shows that.
    fn summary(&self, action: Action, outcomes: &[Outcome]) -> Option<String> {
        let failed: Vec<_> = outcomes
            .iter()
            .filter_map(|outcome| Some((outcome, outcome.result.as_ref().err()?)))
            .collect();
        let name = |outcome: &Outcome| {
            self.container(&outcome.target.id).map_or_else(
                || outcome.target.name.clone(),
                |container| self.title(container),
            )
        };
        match failed[..] {
            [] => None,
            [(outcome, error)] if outcomes.len() == 1 => {
                let parts = [&error.cause, &error.fix].into_iter().flatten().cloned();
                let what = match error.code {
                    ErrorCode::NoSuchContainer => format!("{} no longer exists", name(outcome)),
                    _ => error.message.replace(&outcome.target.name, &name(outcome)),
                };
                Some(
                    [what]
                        .into_iter()
                        .chain(parts)
                        .collect::<Vec<_>>()
                        .join(". "),
                )
            }
            _ => {
                let done = match action {
                    Action::Start => "started",
                    Action::Restart => "restarted",
                    Action::Stop | Action::Kill => "stopped",
                };
                let names: Vec<_> = failed.iter().map(|(outcome, _)| name(outcome)).collect();
                let worked = outcomes.len() - failed.len();
                Some(format!("{worked} {done}, {} did not", names.join(", ")))
            }
        }
    }

    /// After a new list: what it shows takes the place of what the actions said.
    pub(super) fn settle(&mut self) {
        self.busy.retain(|_, busy| *busy == Busy::Working);
        let containers = &self.snapshot.containers;
        self.failed.retain(|id, error| {
            containers
                .iter()
                .find(|container| container.id == *id)
                .is_some_and(|container| {
                    // A failed stop is over when it stopped, and a failed start when it runs.
                    (error.code == ErrorCode::TimedOut) == container.is_up()
                })
        });
    }

    pub(super) fn ask_removal(
        &mut self,
        container: &Container,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let ids = vec![container.id.clone()];
        self.removal = Some(Removal {
            ids: ids.clone(),
            names: vec![self.title(container)],
            plan: None,
            changed: false,
            removing: false,
            focus,
            confirm: cx.focus_handle(),
        });
        let answer = self.source.backend.plan_removal(ids.clone());
        cx.spawn(async move |this, cx| {
            let plan = answer.await;
            let shown = this.update(cx, |this, cx| {
                if let Some(removal) = this.removal_of(&ids) {
                    removal.plan = Some(plan);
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

    fn remove(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(removal) = &mut self.removal else {
            return;
        };
        let Some(Ok(plan)) = &removal.plan else {
            return;
        };
        if std::mem::replace(&mut removal.removing, true) {
            return;
        }
        let ids = removal.ids.clone();
        let answer = self.source.backend.remove(ids.clone(), plan.token.clone());
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let shown = this.update_in(cx, |this, window, cx| {
                this.removed(&ids, answer, window, cx)
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a removal");
            }
        })
        .detach();
        cx.notify();
    }

    fn removed(
        &mut self,
        ids: &[String],
        answer: Result<Confirmed, EngineError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match answer {
            Ok(Confirmed::Done(outcomes)) => {
                let error = outcomes
                    .into_iter()
                    .find_map(|outcome| outcome.result.err());
                self.notice = error.map(|error| error.to_string()).or(self.notice.take());
                if self.removal_of(ids).is_some() {
                    self.close_removal(window, cx);
                }
            }
            Ok(Confirmed::Changed(plan)) => {
                if let Some(removal) = self.removal_of(ids) {
                    removal.plan = Some(Ok(plan));
                    removal.changed = true;
                    removal.removing = false;
                    // The next Enter must not agree to something unread.
                    removal.focus.focus(window, cx);
                }
            }
            Err(error) => {
                if let Some(removal) = self.removal_of(ids) {
                    removal.plan = Some(Err(error));
                    removal.removing = false;
                }
            }
        }
        cx.notify();
    }

    /// The open question, if it is still the one about these containers.
    fn removal_of(&mut self, ids: &[String]) -> Option<&mut Removal> {
        self.removal.as_mut().filter(|removal| removal.ids == ids)
    }

    pub(super) fn close_removal(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.removal = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn next_button(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(removal) = &self.removal {
            let on_cancel = removal.focus.is_focused(window);
            let next = if on_cancel {
                &removal.confirm
            } else {
                &removal.focus
            };
            next.focus(window, cx);
            cx.notify();
        }
    }

    /// Only after a stop ran out of time.
    pub(super) fn can_force_stop(&self, container: &Container) -> bool {
        let failed = self.failed.get(&container.id);
        failed.is_some_and(|error| error.code == ErrorCode::TimedOut) && container.is_up()
    }

    /// The question, over everything else.
    pub(super) fn render_removal(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let tokens = Tokens::of(cx);
        let removal = self.removal.as_ref()?;
        let ready = matches!(removal.plan, Some(Ok(_))) && !removal.removing;
        let text = |text: String| div().text_color(tokens.ink2).child(text);
        let body: Vec<Div> = match &removal.plan {
            None => vec![text("Checking…".into())],
            Some(Err(error)) => {
                let parts = [
                    Some(&error.message),
                    error.cause.as_ref(),
                    error.fix.as_ref(),
                ];
                parts
                    .into_iter()
                    .flatten()
                    .map(|part| text(part.clone()))
                    .collect()
            }
            Some(Ok(plan)) => {
                let changed = removal
                    .changed
                    .then(|| text("Something changed in the meantime. Check again.".into()));
                let volumes = "Its volumes stay. The container's own files are deleted.";
                changed
                    .into_iter()
                    .chain([text(volumes.into())])
                    .chain(plan.warnings.iter().map(|warning| {
                        div()
                            .p(px(10.))
                            .rounded(px(7.))
                            .bg(tokens.warn_bg)
                            .child(warning.clone())
                    }))
                    .collect()
            }
        };
        let title = format!("Remove {}?", removal.names.join(", "));
        Some(
            div()
                .id("dialog-back")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.45))
                .child(
                    div()
                        .id("dialog")
                        .key_context("Question")
                        .test_support()
                        .role(Role::AlertDialog)
                        .aria_label(title.clone())
                        .w(px(440.))
                        .p(px(18.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(tokens.line)
                        .bg(tokens.pane)
                        .shadow_lg()
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .children(body)
                        .child(
                            div()
                                .pt(px(6.))
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    button("cancel", "Cancel", true, cx)
                                        .track_focus(&removal.focus)
                                        .map(|button| {
                                            focused(
                                                button,
                                                removal.focus.is_focused(window),
                                                &tokens,
                                            )
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_removal(window, cx);
                                        })),
                                )
                                .child(
                                    button("confirm", "Remove", ready, cx)
                                        .track_focus(&removal.confirm)
                                        .map(|button| {
                                            focused(
                                                button,
                                                removal.confirm.is_focused(window),
                                                &tokens,
                                            )
                                        })
                                        .text_color(tokens.bad)
                                        .when(ready, |button| {
                                            button.on_click(cx.listener(|this, _, window, cx| {
                                                this.remove(window, cx);
                                            }))
                                        }),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The two buttons at the end of a container's row.
    pub(super) fn row_tools(&self, container: &Container, cx: &mut Context<'_, Self>) -> Div {
        let enabled = !self.is_busy(&container.id) && !self.is_lost();
        let name = &container.name;
        let act = |action: Action, icon: IconName, verb: &str, cx: &mut Context<'_, Self>| {
            let ids = vec![container.id.clone()];
            icon_button(
                tool_id(verb, &container.id),
                icon,
                format!("{verb} {name}"),
                enabled,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.act(action, &ids, cx);
            }))
        };
        if container.is_up() {
            let restart = act(Action::Restart, IconName::RotateCw, "Restart", cx);
            tools()
                .child(restart)
                .child(act(Action::Stop, IconName::Square, "Stop", cx))
        } else {
            let id = container.id.clone();
            let remove = icon_button(
                tool_id("Remove", &id),
                assets::IconName::Trash,
                format!("Remove {name}"),
                enabled,
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if let Some(container) = this.container(&id).cloned()
                    && !this.is_busy(&id)
                    && !this.is_lost()
                {
                    this.ask_removal(&container, window, cx);
                }
            }));
            tools()
                .child(remove)
                .child(act(Action::Start, IconName::Play, "Start", cx))
        }
    }

    /// Start, restart and stop for a whole project, without the ones nested in it.
    pub(super) fn project_tools(&self, project: &Project, cx: &mut Context<'_, Self>) -> Div {
        let inside: Vec<_> = self
            .snapshot
            .containers
            .iter()
            .filter(|c| c.project == project.name)
            .collect();
        let label = tree::label(project);
        let busy = inside.iter().any(|container| self.is_busy(&container.id));
        let tool =
            |action: Action, icon: IconName, verb: &str, of: &str, cx: &mut Context<'_, Self>| {
                let ids: Vec<String> = inside
                    .iter()
                    .filter(|container| action.applies_to(container))
                    .map(|container| container.id.clone())
                    .collect();
                // A button that is off says why.
                let (enabled, text) = match ids.len() {
                    _ if self.is_lost() => (false, "Docker does not answer".to_owned()),
                    _ if busy => (false, format!("{label} is busy")),
                    0 => (false, format!("Nothing is {of} in {label}")),
                    count => (true, format!("{verb} {count} {of} in {label}")),
                };
                let key = project.name.as_deref().unwrap_or_default();
                icon_button(tool_id(verb, key), icon, text, enabled, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        if enabled {
                            this.act(action, &ids, cx);
                        }
                    },
                ))
            };
        tools()
            .child(tool(Action::Start, IconName::Play, "Start", "stopped", cx))
            .child(tool(
                Action::Restart,
                IconName::RotateCw,
                "Restart",
                "running",
                cx,
            ))
            .child(tool(Action::Stop, IconName::Square, "Stop", "running", cx))
    }

    /// Why the last action on a container failed, and the way out if there is one.
    pub(super) fn render_failure(
        &self,
        container: &Container,
        cx: &mut Context<'_, Self>,
    ) -> Option<Div> {
        let tokens = Tokens::of(cx);
        let error = self.failed.get(&container.id)?;
        let ids = vec![container.id.clone()];
        let force = self.can_force_stop(container).then(|| {
            div().flex().pt(px(4.)).child(
                button("force-stop", "Force stop", !self.is_busy(&container.id), cx)
                    .map(|button| focused(button, self.cursor.is_at(&Spot::ForceStop), &tokens))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Kill, &ids, cx))),
            )
        });
        Some(
            div()
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .rounded(px(7.))
                .bg(tokens.bad_bg)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(failure_word(error)),
                )
                .children([&error.cause, &error.fix].into_iter().flatten().cloned())
                .children(force),
        )
    }
}

/// The failure in a few words, for a row.
pub(super) fn failure_word(error: &EngineError) -> SharedString {
    match error.code {
        ErrorCode::TimedOut => "Did not stop".into(),
        ErrorCode::ExitedAtOnce => "Stopped right after starting".into(),
        _ => "Did not start".into(),
    }
}

fn tool_id(verb: &str, key: &str) -> gpui_kit::ElementId {
    gpui_kit::ElementId::Name(format!("{verb}-{key}").into())
}

fn tools() -> Div {
    div()
        .w(px(84.))
        .flex_none()
        .flex()
        .justify_end()
        .gap(px(2.))
}
