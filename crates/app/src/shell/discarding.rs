//! The question before volumes, images or networks are removed, and the list of what uses one.

use engine::{Confirmed, EngineError, ErrorCode, Outcome, Plan, ResourceKind, Target};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Window,
    component::input::{Input, InputEvent, InputState},
    div, px,
};

use super::{
    Shell,
    asking::warning,
    dialog::{Dialog, Ring, frame},
    resources::count_of,
    work::reason,
};
use crate::{
    layout::sized,
    theme::Tokens,
    widgets::{button, link},
};

const CANCEL: usize = 0;
const CONFIRM: usize = 1;
const TYPED: usize = 2;

pub(super) struct Discard {
    kind: ResourceKind,
    ids: Vec<String>,
    names: Vec<String>,
    plan: Option<Result<Plan, EngineError>>,
    /// The plan was not true anymore, and this is a new one.
    changed: bool,
    sent: bool,
    typed: Entity<InputState>,
    pub(super) ring: Ring,
    _typing: Subscription,
}

impl Discard {
    fn is_ready(&self, cx: &gpui_kit::App) -> bool {
        let Some(Ok(plan)) = &self.plan else {
            return false;
        };
        let typed = self.typed.read(cx).value();
        let named = plan.type_name.as_ref();
        !self.sent && named.is_none_or(|name| typed == name.as_str())
    }
}

/// The containers that use one thing.
pub(super) struct Users {
    name: String,
    users: Vec<Target>,
    pub(super) ring: Ring,
}

impl Shell {
    pub(super) fn ask_discard(
        &mut self,
        kind: ResourceKind,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.is_asking() || self.is_lost() || ids.is_empty() {
            return;
        }
        let typed = cx.new(|cx| InputState::new(window, cx));
        let typing = cx.subscribe(&typed, |_, _, _: &InputEvent, cx| cx.notify());
        let mut ring = Ring::new(TYPED + 1, cx);
        ring.set(TYPED, typed.read(cx).focus_handle(cx));
        // A stray key does no harm.
        ring.focus(CANCEL, window, cx);
        let name = |id: &String| {
            let found = self.resource(kind, id);
            found.map_or_else(|| id.clone(), |one| one.name.clone())
        };
        self.dialog = Some(Dialog::Discard(Discard {
            kind,
            names: ids.iter().map(name).collect(),
            ids: ids.clone(),
            plan: None,
            changed: false,
            sent: false,
            typed,
            ring,
            _typing: typing,
        }));
        let answer = self.source.backend.plan_resources(kind, ids.clone());
        cx.spawn(async move |this, cx| {
            let plan = answer.await;
            let shown = this.update(cx, |this, cx| {
                if let Some(discard) = this.discard_of(&ids) {
                    discard.plan = Some(plan);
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

    /// The open question, if it is still the one about these.
    fn discard_of(&mut self, ids: &[String]) -> Option<&mut Discard> {
        match &mut self.dialog {
            Some(Dialog::Discard(discard)) if discard.ids == ids => Some(discard),
            _ => None,
        }
    }

    fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Dialog::Discard(discard)) = &mut self.dialog else {
            return;
        };
        if !discard.is_ready(cx) {
            return;
        }
        let Some(Ok(plan)) = &discard.plan else {
            return;
        };
        let typed = plan
            .type_name
            .is_some()
            .then(|| discard.typed.read(cx).value().to_string());
        let (kind, ids, token) = (discard.kind, discard.ids.clone(), plan.token.clone());
        discard.sent = true;
        let backend = &self.source.backend;
        let answer = backend.remove_resources(kind, ids.clone(), token, typed);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let shown = this.update_in(cx, |this, window, cx| {
                this.discarded(&ids, answer, window, cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a removal");
            }
        })
        .detach();
        cx.notify();
    }

    fn discarded(
        &mut self,
        ids: &[String],
        answer: Result<Confirmed, EngineError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match answer {
            Ok(Confirmed::Done(outcomes)) => {
                self.notice = what_stayed(&outcomes).or(self.notice.take());
                if self.discard_of(ids).is_some() {
                    self.close_dialog(window, cx);
                }
                self.read_resources(cx);
            }
            Ok(Confirmed::Changed(plan)) => {
                if let Some(discard) = self.discard_of(ids) {
                    discard.plan = Some(Ok(plan));
                    discard.changed = true;
                    discard.sent = false;
                    // The next Enter must not agree to something unread.
                    discard.ring.focus(CANCEL, window, cx);
                }
            }
            Err(error) => {
                if let Some(discard) = self.discard_of(ids) {
                    discard.plan = Some(Err(error));
                    discard.sent = false;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_discard(
        &self,
        discard: &Discard,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        discard.ring.clear();
        let word = discard.kind.word();
        let text = |text: String| div().text_color(tokens.ink2).child(text).into_any_element();
        let mut body = Vec::new();
        let title = match &discard.names[..] {
            [name] => format!("Remove {name}?"),
            names => {
                // All of them, so that nobody agrees to something unseen.
                let lines = names
                    .iter()
                    .map(|name| div().truncate().child(name.clone()));
                body.push(
                    div()
                        .id("discard-names")
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .px(px(10.))
                        .font_family(tokens.mono_font.clone())
                        .text_size(tokens.mono_size)
                        .children(lines)
                        .into_any_element(),
                );
                format!("Remove {}?", count_of(names.len(), word))
            }
        };
        match &discard.plan {
            None => body.push(text("Checking…".into())),
            Some(Err(error)) => body.push(reason(error, &tokens)),
            Some(Ok(plan)) => {
                if discard.changed {
                    let changed = "Something changed in the meantime. Check again.";
                    body.push(warning(changed.into(), &tokens));
                }
                let what = match (discard.kind, &plan.type_name) {
                    (_, Some(_)) => None,
                    (ResourceKind::Volume, None) => Some(
                        "No container uses this. What is in it is deleted, and has to be made again.",
                    ),
                    (ResourceKind::Image, None) => Some(
                        "No container uses this. It has to be pulled or built to use it again.",
                    ),
                    (ResourceKind::Network, None) => Some("Compose makes it again when needed."),
                };
                body.extend(what.map(|what| text(what.into())));
                body.extend(
                    plan.warnings
                        .iter()
                        .map(|one| warning(one.clone(), &tokens)),
                );
                if let Some(name) = &plan.type_name {
                    discard.ring.is_drawn(TYPED);
                    let label = format!("Type {name} to confirm");
                    body.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(label.clone())
                            .child(Input::new(&discard.typed).aria_label(label))
                            .into_any_element(),
                    );
                }
            }
        }
        let ready = discard.is_ready(cx);
        let cancel = button("cancel", "Cancel", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let confirm = button("confirm", "Remove", ready, cx)
            .text_color(tokens.bad)
            .on_click(cx.listener(|this, _, window, cx| this.confirm_discard(window, cx)));
        let buttons = [(CANCEL, cancel), (CONFIRM, confirm)].map(|(index, button)| {
            let button = discard.ring.place(index, button, window, &tokens);
            button.into_any_element()
        });
        frame(title, body, buttons, &tokens)
    }

    /// Goes to the one container, or lists them.
    pub(super) fn show_users(
        &mut self,
        kind: ResourceKind,
        id: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(resource) = self.resource(kind, id) else {
            return;
        };
        match &resource.used_by[..] {
            [] => {}
            [one] => {
                let id = one.id.clone();
                self.show_container(&id, cx);
            }
            several => {
                let users = Users {
                    name: resource.name.clone(),
                    users: several.to_vec(),
                    ring: Ring::new(several.len() + 1, cx),
                };
                if !self.is_asking() {
                    users.ring.focus(CANCEL, window, cx);
                    self.dialog = Some(Dialog::Users(users));
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn render_users_dialog(
        &self,
        users: &Users,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        users.ring.clear();
        let lines: Vec<_> = users
            .users
            .iter()
            .enumerate()
            .map(|(index, user)| {
                let found = self.container(&user.id);
                let title = found.map_or_else(|| user.name.clone(), |one| self.title(one));
                let id = user.id.clone();
                let to = link(("user", index), title, cx)
                    .rounded(px(4.))
                    .px(px(4.))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_dialog(window, cx);
                        this.show_container(&id, cx);
                    }));
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(sized(26.))
                    .flex_none()
                    .children(found.map(|one| self.mark(one, &tokens)))
                    .child(users.ring.place(index + 1, to, window, &tokens))
            })
            .collect();
        let body = [
            div()
                .truncate()
                .font_family(tokens.mono_font.clone())
                .text_size(tokens.mono_size)
                .text_color(tokens.ink2)
                .child(users.name.clone())
                .into_any_element(),
            div()
                .id("users")
                .max_h(px(320.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(lines)
                .into_any_element(),
        ];
        let close = button("cancel", "Close", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let close = users.ring.place(CANCEL, close, window, &tokens);
        frame(
            format!("Used by {}", count_of(users.users.len(), "container")),
            body,
            [close.into_any_element()],
            &tokens,
        )
    }
}

/// `None` when all went: the list shows that.
pub(super) fn what_stayed(outcomes: &[Outcome]) -> Option<String> {
    let failed: Vec<_> = outcomes
        .iter()
        .filter_map(|outcome| Some((&outcome.target.name, outcome.result.as_ref().err()?)))
        // Somebody else was faster.
        .filter(|(_, error)| error.code != ErrorCode::NoSuchResource)
        .collect();
    match failed[..] {
        [] => None,
        [(_, error)] => Some(
            [
                Some(&error.message),
                error.cause.as_ref(),
                error.fix.as_ref(),
            ]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(". "),
        ),
        _ => {
            let names: Vec<_> = failed.iter().map(|(name, _)| name.as_str()).collect();
            Some(format!(
                "{} removed. These stayed: {}",
                outcomes.len() - failed.len(),
                names.join(", ")
            ))
        }
    }
}
