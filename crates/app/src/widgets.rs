//! Small parts used in several places.

use std::time::Duration;

use engine::ContainerStatus;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Div, ElementId, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Transformation,
    accesskit::{Role, Toggled},
    base::{ObservedElement, TestSupportExt},
    component::{Icon, IconName, tooltip::Tooltip},
    div, percentage,
    prelude::FluentBuilder,
    px, svg,
};

use crate::{layout::sized, theme::Tokens};

/// Something to click. Tests can find it by its ID.
pub(crate) type Control = ObservedElement<Stateful<Div>>;

#[must_use]
pub(crate) fn status_word(status: ContainerStatus) -> &'static str {
    match status {
        ContainerStatus::Unhealthy => "Unhealthy",
        ContainerStatus::Looping => "Restart loop",
        ContainerStatus::Running => "Running",
        ContainerStatus::Stopped => "Stopped",
    }
}

/// Shape and colour both carry the status. The arc of a loop stands still: turning it would redraw
/// the window all day for as long as anything loops.
pub(crate) fn status_mark(status: ContainerStatus, tokens: &Tokens) -> AnyElement {
    let ring = |size: f32| div().size(px(size)).flex_none().rounded_full();
    match status {
        ContainerStatus::Running => ring(9.).bg(tokens.run).into_any_element(),
        ContainerStatus::Stopped => ring(9.)
            .border(px(1.5))
            .border_color(tokens.ink3)
            .into_any_element(),
        ContainerStatus::Unhealthy => ring(9.)
            .border(px(3.))
            .border_color(tokens.bad)
            .into_any_element(),
        ContainerStatus::Looping => svg()
            .path("icons/loader-circle.svg")
            .size(px(13.))
            .mx(px(-2.))
            .flex_none()
            .text_color(tokens.warn)
            .into_any_element(),
    }
}

/// Where a width can be dragged: a line that shows under the pointer.
pub(crate) fn drag_line(group: &'static str, tokens: &Tokens) -> Div {
    let color = tokens.focus;
    div()
        .w(px(3.))
        .h_full()
        .mx_auto()
        .rounded_full()
        .group_hover(group, move |style| style.bg(color))
}

/// A box to tick. The click is for the caller.
pub(crate) fn tick_box(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: Toggled,
    tokens: &Tokens,
) -> Control {
    let mark = match on {
        Toggled::False => None,
        Toggled::True => Some(IconName::Check),
        Toggled::Mixed => Some(IconName::Minus),
    };
    div()
        .id(id)
        .test_support()
        .role(Role::CheckBox)
        .aria_label(label)
        .aria_toggled(on)
        .size(sized(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if mark.is_some() {
            tokens.ink
        } else {
            tokens.ink3
        })
        .when(mark.is_some(), |tick| {
            tick.bg(tokens.ink).text_color(tokens.pane)
        })
        .children(mark.map(|mark| icon(mark).size(sized(12.))))
}

/// A small count or word on a quiet background.
pub(crate) fn badge(text: impl Into<SharedString>, tokens: &Tokens) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(5.))
        .bg(tokens.hover)
        .text_color(tokens.ink2)
        .text_size(tokens.label_size())
        .line_height(sized(18.))
        .child(text.into())
}

pub(crate) fn icon(name: impl Into<Icon>) -> Icon {
    name.into().size(sized(15.))
}

/// A square button with only an icon. `label` is its tooltip and its accessible name.
pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    name: impl Into<Icon>,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &App,
) -> Control {
    let tokens = Tokens::of(cx);
    let label = label.into();
    div()
        .id(id)
        .test_support()
        .size(sized(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_color(tokens.ink3)
        .role(Role::Button)
        .aria_label(label.clone())
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .map(|button| {
            if enabled {
                button.hover(move |style| style.bg(tokens.hover).text_color(tokens.ink))
            } else {
                button.opacity(0.35)
            }
        })
        .child(icon(name))
}

pub(crate) fn link(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> Control {
    let text = text.into();
    div()
        .id(id)
        .test_support()
        .role(Role::Link)
        .aria_label(text.clone())
        .min_w_0()
        .truncate()
        .text_color(Tokens::of(cx).link)
        .cursor_pointer()
        .hover(gpui_kit::Styled::underline)
        .child(text)
}

/// Turns while an action runs. Those are short, unlike a loop.
pub(crate) fn busy_mark(tokens: &Tokens) -> AnyElement {
    svg()
        .path("icons/loader-circle.svg")
        .size(px(13.))
        .mx(px(-2.))
        .flex_none()
        .text_color(tokens.ink2)
        .with_animation(
            "busy",
            Animation::new(Duration::from_millis(1100)).repeat(),
            |mark, part| mark.with_transformation(Transformation::rotate(percentage(part))),
        )
        .into_any_element()
}

/// A button with a word on it.
pub(crate) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &App,
) -> Control {
    let tokens = Tokens::of(cx);
    let label = label.into();
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .px(px(11.))
        .h(sized(28.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.raise)
        .map(|button| {
            if enabled {
                button.hover(move |style| style.bg(tokens.hover))
            } else {
                button.opacity(0.45)
            }
        })
        .child(label)
}

/// Room for the ring of the place where the keys are, so that nothing moves when it shows.
pub(crate) fn ring<E: Styled>(element: E, on: bool, tokens: &Tokens) -> E {
    element.border_1().border_color(if on {
        tokens.focus
    } else {
        gpui_kit::transparent_black().into()
    })
}

/// The same without taking space, for a link between other text.
pub(crate) fn tight_ring<E: Styled>(element: E, on: bool, tokens: &Tokens) -> E {
    ring(element, on, tokens).m(px(-1.)).rounded(px(4.))
}

/// The same for something with a border of its own.
pub(crate) fn focused<E: Styled>(element: E, on: bool, tokens: &Tokens) -> E {
    if on {
        element.border_color(tokens.focus)
    } else {
        element
    }
}
