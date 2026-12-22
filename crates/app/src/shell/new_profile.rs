//! The form for a new profile.

use engine::{EngineError, NewProfile, Processor, Progress, Sizes};
use gpui_kit::{
    AnyElement, AppContext, Context, Div, Entity, Focusable, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::input::{Input, InputEvent, InputState},
    div, px,
};
use tokio::sync::mpsc;

use super::{
    Shell,
    colima::{Size, stepper},
    dialog::{Dialog, Ring, choice, frame},
    work::{Job, reason},
};
use crate::layout::sized;
use crate::{theme::Tokens, widgets::button};

const APPLE: usize = 7;
const INTEL: usize = 8;
const CANCEL: usize = 9;
const CREATE: usize = 10;

pub(super) struct New {
    name: Entity<InputState>,
    sizes: [u32; 3],
    processor: Processor,
    error: Option<EngineError>,
    sent: bool,
    /// The name, less and more of each size, the processors, and the buttons.
    pub(super) ring: Ring,
    _typing: Subscription,
}

impl Shell {
    pub(super) fn ask_new_profile(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.is_asking() {
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx));
        let typing = cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.create_profile(window, cx),
            InputEvent::Change => {
                if let Some(Dialog::New(new)) = &mut this.dialog {
                    new.error = None;
                }
                cx.notify();
            }
            _ => {}
        });
        let mut ring = Ring::new(CREATE + 1, cx);
        ring.set(0, name.read(cx).focus_handle(cx));
        ring.focus(0, window, cx);
        self.dialog = Some(Dialog::New(New {
            name,
            sizes: [2, 4, 60],
            processor: Processor::Apple,
            error: None,
            sent: false,
            ring,
            _typing: typing,
        }));
        // For the names that are taken.
        self.read_profiles(cx);
        cx.notify();
    }

    /// What is wrong with a name, if anything. Nothing is said about an empty one.
    fn wrong_name(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        if self.profile_names().iter().any(|other| other == name) {
            return Some("There is already a profile with this name.".into());
        }
        let error = NewProfile::check_name(name).err()?;
        Some(error.fix.unwrap_or(error.message))
    }

    fn create_profile(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Dialog::New(new)) = &self.dialog else {
            return;
        };
        let name = new.name.read(cx).value().to_string();
        if new.sent || name.is_empty() || self.wrong_name(&name).is_some() {
            return;
        }
        let [cpus, memory, disk] = new.sizes.map(Some);
        let wanted = NewProfile {
            name,
            sizes: Sizes { cpus, memory, disk },
            processor: new.processor,
        };
        let answer = self.source.backend.create_profile(wanted.clone());
        if let Some(Dialog::New(new)) = &mut self.dialog {
            new.sent = true;
        }
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let shown = this.update_in(cx, |this, window, cx| {
                this.creating(wanted, answer, window, cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed before a profile was created");
            }
        })
        .detach();
        cx.notify();
    }

    fn creating(
        &mut self,
        wanted: NewProfile,
        answer: Result<mpsc::Receiver<Progress>, EngineError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let open = matches!(self.dialog, Some(Dialog::New(_)));
        match answer {
            Ok(progress) => {
                let name = wanted.name.clone();
                self.follow_job(&name, Job::Create(wanted), progress, cx);
                // Someone who closed the form went on with something else.
                if open {
                    self.close_dialog(window, cx);
                    self.switch_profile(&name, cx);
                }
            }
            Err(error) => {
                if let Some(Dialog::New(new)) = &mut self.dialog {
                    new.error = Some(error);
                    new.sent = false;
                } else {
                    self.notice = Some(error.to_string());
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_new_profile(
        &self,
        new: &New,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        new.ring.clear();
        new.ring.is_drawn(0);
        let name = new.name.read(cx).value().to_string();
        let wrong = self.wrong_name(&name);
        let mut body = vec![
            line("Name")
                .child(
                    div()
                        .w(sized(220.))
                        .child(Input::new(&new.name).aria_label("Name")),
                )
                .into_any_element(),
        ];
        for (index, size) in Size::ALL.into_iter().enumerate() {
            let step = move |by: i64| {
                move |this: &mut Self, cx: &mut Context<'_, Self>| {
                    if let Some(Dialog::New(new)) = &mut this.dialog
                        && let Some(value) = new.sizes.get_mut(index)
                    {
                        *value = size.step(*value, by, 1);
                        cx.notify();
                    }
                }
            };
            let value = new.sizes.get(index).copied().unwrap_or_default();
            let [less, more] = stepper(size, value, 1, step(-1), step(1), cx);
            let first = 1 + index * 2;
            body.push(
                line(size.label())
                    .child(new.ring.place(first, less, window, &tokens))
                    .child(
                        div()
                            .w(sized(70.))
                            .flex()
                            .justify_center()
                            .child(size.text(value)),
                    )
                    .child(new.ring.place(first + 1, more, window, &tokens))
                    .into_any_element(),
            );
        }
        let processors = [
            (APPLE, "apple", "Apple silicon", Processor::Apple),
            (INTEL, "intel", "Intel", Processor::Intel),
        ];
        let processors = processors.map(|(index, id, label, processor)| {
            let one = choice(id, label, new.processor == processor, &tokens).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(Dialog::New(new)) = &mut this.dialog {
                        new.processor = processor;
                        cx.notify();
                    }
                },
            ));
            new.ring.place(index, one, window, &tokens)
        });
        body.push(line("Processor").children(processors).into_any_element());
        body.push(match (&new.error, &wrong) {
            (Some(error), _) => reason(error, &tokens),
            (None, Some(wrong)) => div()
                .text_color(tokens.bad)
                .child(wrong.clone())
                .into_any_element(),
            (None, None) => div()
                .text_color(tokens.ink2)
                .child(match new.processor {
                    Processor::Intel => "Intel is emulated on Apple silicon, so it is slower.",
                    Processor::Apple => {
                        "A virtual machine of its own, with its own containers. Your current \
                         Docker context stays as it is."
                    }
                })
                .into_any_element(),
        });
        let ready = !new.sent && !name.is_empty() && wrong.is_none();
        let cancel = button("cancel", "Cancel", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let create = button("confirm", "Create and start", ready, cx)
            .on_click(cx.listener(|this, _, window, cx| this.create_profile(window, cx)));
        let buttons = [(CANCEL, cancel), (CREATE, create)];
        let buttons = buttons.map(|(index, button)| {
            let button = new.ring.place(index, button, window, &tokens);
            button.into_any_element()
        });
        frame("New profile", body, buttons, &tokens)
    }
}

fn line(label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(div().flex_1().child(label))
}
