//! What opens over the window and takes the keys: the profile menu and the questions.

use std::{cell::RefCell, collections::BTreeSet};

use gpui_kit::{
    AnyElement, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, accesskit::Role,
    base::TestSupportExt, div, prelude::FluentBuilder, px,
};

use super::{
    Shell,
    asking::Ask,
    cleanup::Cleanup,
    compose::Down,
    discarding::{Discard, Users},
    menu::Menu,
    new_profile::New,
};
use crate::{
    layout::sized,
    theme::Tokens,
    widgets::{Control, focused},
};

pub(super) enum Dialog {
    Menu(Menu),
    Ask(Ask),
    New(New),
    Discard(Discard),
    Users(Users),
    Down(Down),
    Cleanup(Cleanup),
    /// What it shows is in [`super::setup::Setup`], like the screen that covers the window.
    Tools,
    /// As above, in [`super::preferences::Preferences`].
    Settings,
}

/// The places that the keys go round, in order. Only those that were drawn count.
pub(super) struct Ring {
    places: Vec<FocusHandle>,
    drawn: RefCell<BTreeSet<usize>>,
}

impl Ring {
    pub(super) fn new(count: usize, cx: &Context<'_, Shell>) -> Self {
        let mut ring = Self {
            places: vec![],
            drawn: RefCell::default(),
        };
        ring.grow(count, cx);
        ring
    }

    pub(super) fn grow(&mut self, count: usize, cx: &Context<'_, Shell>) {
        while self.places.len() < count {
            self.places.push(cx.focus_handle());
        }
    }

    /// Takes a text field in, which has a focus of its own.
    pub(super) fn set(&mut self, index: usize, focus: FocusHandle) {
        if let Some(place) = self.places.get_mut(index) {
            *place = focus;
        }
    }

    pub(super) fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<'_, Shell>) {
        if let Some(focus) = self.places.get(index) {
            focus.focus(window, cx);
        }
    }

    fn step(&self, on: bool, window: &mut Window, cx: &mut Context<'_, Shell>) {
        let focused = |index: &usize| {
            let place = self.places.get(*index);
            place.is_some_and(|focus| focus.is_focused(window))
        };
        let drawn: Vec<usize> = self.drawn.borrow().iter().copied().collect();
        let count = drawn.len().max(1);
        let next = match drawn.iter().position(focused) {
            None => 0,
            Some(now) if on => (now + 1) % count,
            Some(now) => (now + count - 1) % count,
        };
        if let Some(index) = drawn.get(next) {
            self.focus(*index, window, cx);
        }
    }

    /// Before each time it is drawn.
    pub(super) fn clear(&self) {
        self.drawn.borrow_mut().clear();
    }

    pub(super) fn is_drawn(&self, index: usize) {
        self.drawn.borrow_mut().insert(index);
    }

    /// Makes a control one of the places.
    pub(super) fn place(
        &self,
        index: usize,
        control: Control,
        window: &Window,
        tokens: &Tokens,
    ) -> Control {
        self.is_drawn(index);
        match self.places.get(index) {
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
            Some(Dialog::Discard(discard)) => &discard.ring,
            Some(Dialog::Users(users)) => &users.ring,
            Some(Dialog::Down(down)) => &down.ring,
            Some(Dialog::Cleanup(cleanup)) => &cleanup.ring,
            Some(Dialog::Tools) => self.setup_ring(),
            Some(Dialog::Settings) => self.settings_ring(),
            None if self.is_covered() => self.setup_ring(),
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
            Dialog::Discard(discard) => self.render_discard(discard, window, cx),
            Dialog::Users(users) => self.render_users_dialog(users, window, cx),
            Dialog::Down(down) => self.render_down(down, window, cx),
            Dialog::Cleanup(cleanup) => self.render_cleanup(cleanup, window, cx),
            Dialog::Tools => self.render_tools_dialog(window, cx),
            Dialog::Settings => self.render_preferences(window, cx),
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
    frame_of(440., title.into(), body, buttons, tokens)
}

/// The same for a list with more to read on each line.
pub(super) fn wide_frame(
    title: impl Into<SharedString>,
    body: impl IntoIterator<Item = AnyElement>,
    buttons: impl IntoIterator<Item = AnyElement>,
    tokens: &Tokens,
) -> AnyElement {
    frame_of(620., title.into(), body, buttons, tokens)
}

fn frame_of(
    width: f32,
    title: SharedString,
    body: impl IntoIterator<Item = AnyElement>,
    buttons: impl IntoIterator<Item = AnyElement>,
    tokens: &Tokens,
) -> AnyElement {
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
                .w(sized(width))
                .max_w_full()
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
                        .text_size(sized(15.))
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
        .h(sized(28.))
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
