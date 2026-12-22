//! The questions before a profile is stopped, restarted or deleted.

use engine::{Data, EngineError, ProfileChange, ProfileConfirmed, ProfilePlan, Sizes};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, Focusable, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::input::{Input, InputEvent, InputState},
    div,
    prelude::FluentBuilder,
    px,
};

use super::{
    Shell,
    dialog::{Dialog, Ring, choice, frame},
    usage,
    work::{Job, reason},
};
use crate::{theme::Tokens, widgets::button};

/// Longer lists are cut, so that the buttons stay in the window.
const MOST_NAMES: usize = 8;

const CANCEL: usize = 0;
const CONFIRM: usize = 1;
const KEEP: usize = 2;
const DELETE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wanted {
    Stop,
    Restart(Sizes),
    Delete { data: bool },
}

impl Wanted {
    fn change(self, typed_name: String) -> ProfileChange {
        match self {
            Self::Stop => ProfileChange::Stop,
            Self::Restart(sizes) => ProfileChange::Restart(sizes),
            Self::Delete { data: false } => ProfileChange::Delete(Data::Keep),
            Self::Delete { data: true } => ProfileChange::Delete(Data::Delete { typed_name }),
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Stop => "Stop",
            Self::Restart(_) => "Restart",
            Self::Delete { .. } => "Delete",
        }
    }
}

pub(super) struct Ask {
    profile: String,
    wanted: Wanted,
    plan: Option<Result<ProfilePlan, EngineError>>,
    /// The plan was not true anymore, and this is a new one.
    changed: bool,
    sent: bool,
    typed: Entity<InputState>,
    pub(super) ring: Ring,
    _typing: Subscription,
}

impl Ask {
    fn deletes_data(&self) -> bool {
        self.wanted == Wanted::Delete { data: true }
    }

    fn is_ready(&self, cx: &gpui_kit::App) -> bool {
        matches!(self.plan, Some(Ok(_)))
            && !self.sent
            && (!self.deletes_data() || self.typed.read(cx).value() == self.profile.as_str())
    }
}

impl Shell {
    pub(super) fn ask_profile(
        &mut self,
        wanted: Wanted,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let profile = self.nav.profile().to_owned();
        if self.is_asking() || self.is_working(&profile) {
            return;
        }
        let typed = cx.new(|cx| InputState::new(window, cx));
        let typing = cx.subscribe(&typed, |_, _, _: &InputEvent, cx| cx.notify());
        // A stray key does no harm.
        let ring = Ring::new(
            if matches!(wanted, Wanted::Delete { .. }) {
                4
            } else {
                2
            },
            cx,
        );
        ring.focus(CANCEL, window, cx);
        self.dialog = Some(Dialog::Ask(Ask {
            profile,
            wanted,
            plan: None,
            changed: false,
            sent: false,
            typed,
            ring,
            _typing: typing,
        }));
        self.plan_profile(cx);
    }

    /// The open question, if it is still this one.
    fn ask_of(&mut self, profile: &str, wanted: Wanted) -> Option<&mut Ask> {
        match &mut self.dialog {
            Some(Dialog::Ask(ask)) if ask.profile == profile && ask.wanted == wanted => Some(ask),
            _ => None,
        }
    }

    fn plan_profile(&self, cx: &mut Context<'_, Self>) {
        let Some(Dialog::Ask(ask)) = &self.dialog else {
            return;
        };
        let (profile, wanted) = (ask.profile.clone(), ask.wanted);
        let change = wanted.change(String::new());
        let answer = self.source.backend.plan_profile(&profile, change);
        cx.spawn(async move |this, cx| {
            let plan = answer.await;
            let shown = this.update(cx, |this, cx| {
                let Some(ask) = this.ask_of(&profile, wanted) else {
                    return;
                };
                let all_goes = matches!(&plan, Ok(plan) if !plan.can_keep_data);
                if wanted == (Wanted::Delete { data: false }) && all_goes {
                    // There is no such choice for this one.
                    this.choose_data(true, cx);
                } else {
                    ask.plan = Some(plan);
                }
                cx.notify();
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a question");
            }
        })
        .detach();
        cx.notify();
    }

    /// Each choice has a plan of its own, so that a yes to one is no yes to the other.
    fn choose_data(&mut self, data: bool, cx: &mut Context<'_, Self>) {
        let Some(Dialog::Ask(ask)) = &mut self.dialog else {
            return;
        };
        if ask.sent || ask.wanted == (Wanted::Delete { data }) {
            return;
        }
        ask.wanted = Wanted::Delete { data };
        ask.plan = None;
        ask.changed = false;
        ask.ring.0.truncate(DELETE + 1);
        if data {
            ask.ring.0.push(ask.typed.read(cx).focus_handle(cx));
        }
        self.plan_profile(cx);
    }

    fn confirm_profile(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Dialog::Ask(ask)) = &mut self.dialog else {
            return;
        };
        if !ask.is_ready(cx) {
            return;
        }
        let Some(Ok(plan)) = &ask.plan else {
            return;
        };
        ask.sent = true;
        let (profile, wanted) = (ask.profile.clone(), ask.wanted);
        let change = wanted.change(ask.typed.read(cx).value().to_string());
        let answer = self
            .source
            .backend
            .change_profile(&profile, change, plan.token.clone());
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let shown = this.update_in(cx, |this, window, cx| {
                this.profile_confirmed(&profile, wanted, answer, window, cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed during a change");
            }
        })
        .detach();
        cx.notify();
    }

    fn profile_confirmed(
        &mut self,
        profile: &str,
        wanted: Wanted,
        answer: Result<ProfileConfirmed, EngineError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match answer {
            Ok(ProfileConfirmed::Started(progress)) => {
                if self.ask_of(profile, wanted).is_some() {
                    self.close_dialog(window, cx);
                }
                let job = match wanted {
                    Wanted::Stop => Job::Stop,
                    Wanted::Restart(sizes) => Job::Restart(sizes),
                    Wanted::Delete { .. } => Job::Delete,
                };
                self.follow_job(profile, job, progress, cx);
            }
            Ok(ProfileConfirmed::Changed(plan)) => {
                if let Some(ask) = self.ask_of(profile, wanted) {
                    ask.plan = Some(Ok(plan));
                    ask.changed = true;
                    ask.sent = false;
                    // The next Enter must not agree to something unread.
                    ask.ring.focus(CANCEL, window, cx);
                }
            }
            Err(error) => {
                if let Some(ask) = self.ask_of(profile, wanted) {
                    ask.plan = Some(Err(error));
                    ask.sent = false;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_ask(
        &self,
        ask: &Ask,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let profile = &ask.profile;
        let text = |text: String| div().text_color(tokens.ink2).child(text).into_any_element();
        let mut body = Vec::new();
        if let Wanted::Delete { data } = ask.wanted {
            body.push(text(
                "This deletes the virtual machine and its settings. Other profiles stay as they \
                 are."
                    .into(),
            ));
            let can_keep = !matches!(&ask.plan, Some(Ok(plan)) if !plan.can_keep_data);
            if can_keep {
                body.push(self.render_data_choice(ask, data, window, cx));
            }
        }
        match &ask.plan {
            None => body.push(text("Checking…".into())),
            Some(Err(error)) => body.push(reason(error, &tokens)),
            Some(Ok(plan)) => {
                if ask.changed {
                    let changed = "Something changed in the meantime. Check again.";
                    body.push(warning(changed.into(), &tokens));
                }
                body.extend(stops(plan, &tokens));
                match ask.wanted {
                    Wanted::Stop => body.push(text("Containers and volumes are kept.".into())),
                    Wanted::Restart(sizes) => {
                        body.push(text(
                            "Containers and volumes are kept. Containers without a restart policy \
                             stay stopped."
                                .into(),
                        ));
                        body.extend(sizes_text(sizes).map(text));
                    }
                    Wanted::Delete { data: false } => body.push(text(format!(
                        "Containers, images and volumes stay on this Mac. A new profile named \
                         {profile} gets them back."
                    ))),
                    Wanted::Delete { data: true } => {
                        body.push(warning(what_goes(plan), &tokens));
                        body.push(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(format!("Type {profile} to confirm"))
                                .child(
                                    Input::new(&ask.typed)
                                        .aria_label(format!("Type {profile} to confirm")),
                                )
                                .into_any_element(),
                        );
                    }
                }
            }
        }
        let ready = ask.is_ready(cx);
        let cancel = button("cancel", "Cancel", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let verb = format!("{} {profile}", ask.wanted.verb());
        let confirm = button("confirm", verb.clone(), ready, cx)
            .when(matches!(ask.wanted, Wanted::Delete { .. }), |button| {
                button.text_color(tokens.bad)
            })
            .on_click(cx.listener(|this, _, window, cx| this.confirm_profile(window, cx)));
        let buttons = [(CANCEL, cancel), (CONFIRM, confirm)];
        let buttons = buttons.map(|(index, button)| {
            let button = ask.ring.place(index, button, window, &tokens);
            button.into_any_element()
        });
        frame(format!("{verb}?"), body, buttons, &tokens)
    }

    fn render_data_choice(
        &self,
        ask: &Ask,
        data: bool,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let choices = [
            (KEEP, "keep-data", "Keep data", false),
            (DELETE, "delete-data", "Delete data too", true),
        ];
        let choices = choices.map(|(index, id, label, value)| {
            let one = choice(id, label, data == value, &tokens)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_data(value, cx)));
            ask.ring.place(index, one, window, &tokens)
        });
        div()
            .flex()
            .gap(px(4.))
            .children(choices)
            .into_any_element()
    }
}

/// The containers that a change stops.
fn stops(plan: &ProfilePlan, tokens: &Tokens) -> Vec<AnyElement> {
    let Some(running) = &plan.running else {
        let unread = "Its containers could not be read. Those that run will stop.";
        return vec![warning(unread.into(), tokens)];
    };
    if running.is_empty() {
        return vec![];
    }
    let title = match running.len() {
        1 => "This stops 1 running container:".to_owned(),
        count => format!("This stops {count} running containers:"),
    };
    let names = running.iter().take(MOST_NAMES).map(|target| {
        div()
            .pl(px(10.))
            .truncate()
            .child(target.name.clone())
            .into_any_element()
    });
    let more = running.len().saturating_sub(MOST_NAMES);
    let more = (more > 0).then(|| div().pl(px(10.)).child(format!("and {more} more")));
    std::iter::once(div().child(title).into_any_element())
        .chain([div()
            .text_color(tokens.ink2)
            .children(names)
            .children(more)
            .into_any_element()])
        .collect()
}

fn what_goes(plan: &ProfilePlan) -> String {
    let volumes = match plan.volumes {
        None => "What is in it could not be read.".to_owned(),
        Some(volumes) => {
            let size = volumes.size.map(|size| format!(" ({})", usage::size(size)));
            let word = if volumes.count == 1 {
                "volume"
            } else {
                "volumes"
            };
            format!(
                "It has {} {word}{}.",
                volumes.count,
                size.unwrap_or_default()
            )
        }
    };
    let kept = if plan.can_keep_data {
        ""
    } else {
        " Its data is not on a disk of its own, so it cannot be kept."
    };
    format!(
        "All its containers, images and volumes are deleted. This cannot be undone. {volumes}{kept}"
    )
}

fn sizes_text(sizes: Sizes) -> Option<String> {
    let parts = [
        sizes.cpus.map(|cpus| format!("{cpus} CPUs")),
        sizes.memory.map(|memory| format!("{memory} GB of memory")),
        sizes.disk.map(|disk| format!("a {disk} GB disk")),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| format!("It starts again with {}.", parts.join(", ")))
}

fn warning(text: String, tokens: &Tokens) -> AnyElement {
    div()
        .p(px(10.))
        .rounded(px(7.))
        .bg(tokens.warn_bg)
        .child(text)
        .into_any_element()
}
