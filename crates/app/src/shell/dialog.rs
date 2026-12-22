//! What opens over the window and takes the keys: the profile menu and the questions.

use gpui_kit::{
    AnyElement, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, accesskit::Role,
    base::TestSupportExt, div, prelude::FluentBuilder, px,
};

use super::{Shell, asking::Ask, menu::Menu, new_profile::New};
use crate::{
    theme::Tokens,
    widgets::{Control, focused},
};

pub(super) enum Dialog {
    Menu(Menu),
    Ask(Ask),
    New(New),
}

/// The places that the keys go round, in order.
pub(super) struct Ring(pub(super) Vec<FocusHandle>);

impl Ring {
    pub(super) fn new(count: usize, cx: &Context<'_, Shell>) -> Self {
        let mut ring = Self(vec![]);
        ring.grow(count, cx);
        ring
    }

    pub(super) fn grow(&mut self, count: usize, cx: &Context<'_, Shell>) {
        while self.0.len() < count {
            self.0.push(cx.focus_handle());
        }
    }

    pub(super) fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<'_, Shell>) {
        if let Some(focus) = self.0.get(index) {
            focus.focus(window, cx);
        }
    }

    fn step(&self, on: bool, window: &mut Window, cx: &mut Context<'_, Shell>) {
        let count = self.0.len();
        let now = self.0.iter().position(|focus| focus.is_focused(window));
        let next = match now {
            None => 0,
            Some(now) if on => (now + 1) % count.max(1),
            Some(now) => (now + count - 1) % count.max(1),
        };
        self.focus(next, window, cx);
    }

    /// Makes a control one of the places.
    pub(super) fn place(
        &self,
        index: usize,
        control: Control,
        window: &Window,
        tokens: &Tokens,
    ) -> Control {
        match self.0.get(index) {
            Some(focus) => focused(control.track_focus(focus), focus.is_focused(window), tokens),
            None => control,
        }
    }
}

impl Shell {
    /// While something waits for an answer, the window under it does nothing.
    pub(super) fn is_asking(&self) -> bool {
        self.removal.is_some() || self.dialog.is_some()
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.dialog = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn step_dialog(&self, on: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        let ring = match &self.dialog {
            Some(Dialog::Menu(menu)) => &menu.ring,
            Some(Dialog::Ask(ask)) => &ask.ring,
            Some(Dialog::New(new)) => &new.ring,
            None => return self.other_button(window, cx),
        };
        ring.step(on, window, cx);
        cx.notify();
    }

    pub(super) fn render_dialog(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        Some(match self.dialog.as_ref()? {
            Dialog::Menu(menu) => self.render_menu(menu, window, cx),
            Dialog::Ask(ask) => self.render_ask(ask, window, cx),
            Dialog::New(new) => self.render_new_profile(new, window, cx),
        })
    }
}

/// A question over everything else. The buttons go at its end.
pub(super) fn frame(
    title: impl Into<SharedString>,
    body: impl IntoIterator<Item = AnyElement>,
    buttons: impl IntoIterator<Item = AnyElement>,
    tokens: &Tokens,
) -> AnyElement {
    let title = title.into();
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
                        .children(buttons),
                ),
        )
        .into_any_element()
}

/// Two or more choices of which one is on.
pub(super) fn choice(
    id: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    tokens: &Tokens,
) -> Control {
    let label = label.into();
    let hover = tokens.hover;
    div()
        .id(id)
        .test_support()
        .role(Role::RadioButton)
        .aria_label(label.clone())
        .aria_selected(on)
        .px(px(11.))
        .h(px(28.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .map(|choice| {
            if on {
                choice.bg(tokens.raise).border_color(tokens.line)
            } else {
                choice
                    .text_color(tokens.ink2)
                    .hover(move |style| style.bg(hover))
            }
        })
        .child(label)
}

/// Keeps a press inside from closing what it is in.
pub(super) fn keep<E: InteractiveElement>(element: E) -> E {
    element.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
