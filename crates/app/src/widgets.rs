//! Small parts used in several places.

use engine::ContainerStatus;
use gpui_kit::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled,
    base::{ObservedElement, TestSupportExt},
    component::{Icon, IconName, tooltip::Tooltip},
    div,
    prelude::FluentBuilder,
    px, svg,
};

use crate::theme::Tokens;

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

/// A small count or word on a quiet background.
pub(crate) fn badge(text: impl Into<SharedString>, tokens: &Tokens) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(5.))
        .bg(tokens.hover)
        .text_color(tokens.ink2)
        .text_size(tokens.label_size())
        .line_height(px(18.))
        .child(text.into())
}

pub(crate) fn icon(name: IconName) -> Icon {
    Icon::new(name).size(px(15.))
}

/// A square button with only an icon. `label` is its tooltip and its accessible name.
pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    label: &'static str,
    enabled: bool,
    cx: &App,
) -> Control {
    let tokens = Tokens::of(cx);
    div()
        .id(id)
        .test_support()
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_color(tokens.ink3)
        .role(gpui_kit::accesskit::Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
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
        .role(gpui_kit::accesskit::Role::Link)
        .aria_label(text.clone())
        .min_w_0()
        .truncate()
        .text_color(Tokens::of(cx).link)
        .cursor_pointer()
        .hover(gpui_kit::Styled::underline)
        .child(text)
}
