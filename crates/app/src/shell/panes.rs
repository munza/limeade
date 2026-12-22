//! A container's tab: its log at the left, and its stats and details at the right.

use engine::Container;
use gpui_kit::{
    AnyElement, AppContext, Context, CursorStyle, DragMoveEvent, Empty, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled,
    Window, accesskit::Role, base::TestSupportExt, component::IconName, div,
    prelude::FluentBuilder, px,
};

use super::Shell;
use crate::{
    actions::{ShowPanes, labelled},
    layout::sized,
    theme::Tokens,
    widgets::{Control, button, drag_line, icon, icon_button},
};

const STATS_HEIGHT: f32 = 240.;
/// The part of the width that the log has.
const LOGS: f32 = 0.6;
const LOGS_MIN: f32 = 0.3;
const LOGS_MAX: f32 = 0.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pane {
    Logs,
    Stats,
    Details,
}

/// What a tab shows. Kept until it closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Panes {
    open: [bool; 3],
    /// This one fills the tab.
    full: Option<Pane>,
}

impl Default for Panes {
    fn default() -> Self {
        Self {
            open: [true; 3],
            full: None,
        }
    }
}

impl Panes {
    pub(super) fn shows(&self, pane: Pane) -> bool {
        match self.full {
            Some(full) => full == pane,
            None => self.open[pane as usize],
        }
    }

    pub(super) fn show(&mut self, pane: Pane) {
        self.open[pane as usize] = true;
        self.full = self.full.filter(|full| *full == pane);
    }

    pub(super) fn show_all(&mut self) {
        self.open = [true; 3];
        self.full = None;
    }

    fn close(&mut self, pane: Pane) {
        self.open[pane as usize] = false;
        self.full = None;
    }

    fn toggle_full(&mut self, pane: Pane) {
        self.full = if self.full.is_some() {
            None
        } else {
            Some(pane)
        };
    }
}

/// What is dragged when the line between the panes is.
struct Divider;

impl Render for Divider {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        Empty
    }
}

impl Shell {
    pub(super) fn panes(&self, id: &str) -> Panes {
        self.panes.get(id).copied().unwrap_or_default()
    }

    pub(super) fn change_panes(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Panes),
        cx: &mut Context<'_, Self>,
    ) {
        change(self.panes.entry(id.to_owned()).or_default());
        self.refresh(cx);
    }

    /// Whether the open tab has a log to scroll and filter.
    pub(super) fn log_in_view(&self) -> Option<&str> {
        let tab = self.nav.active_tab()?;
        self.panes(&tab.id)
            .shows(Pane::Logs)
            .then_some(tab.id.as_str())
    }

    pub(super) fn render_container(
        &self,
        container: &Container,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let id = container.id.clone();
        let panes = self.panes(&id);
        let logs = panes.shows(Pane::Logs).then(|| {
            self.frame(container, Pane::Logs, self.render_log_tools(&id, cx), cx)
                .child(self.render_log(&id, cx))
        });
        let stats = panes.shows(Pane::Stats).then(|| {
            self.frame(container, Pane::Stats, None, cx).child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_stats(container, &tokens)),
            )
        });
        let details = panes.shows(Pane::Details).then(|| {
            let shell = self.render_shell_link(container, cx);
            let shell = shell.map(|shell| shell.mr(px(8.)).into_any_element());
            self.frame(container, Pane::Details, shell, cx)
                .child(self.render_fields(container, cx))
        });
        if logs.is_none() && stats.is_none() && details.is_none() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(div().text_color(tokens.ink2).child("All panes are closed"))
                .child(
                    button("panes", labelled("Show panes", &ShowPanes), true, cx).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.change_panes(&id, Panes::show_all, cx);
                        }),
                    ),
                )
                .into_any_element();
        }
        let both = logs.is_some() && (stats.is_some() || details.is_some());
        let split = self.saved.log_part.filter(|part| part.is_finite());
        let split = split.unwrap_or(LOGS).clamp(LOGS_MIN, LOGS_MAX);
        let low = details.is_some();
        let right = (stats.is_some() || details.is_some()).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(stats.map(|stats| {
                    if low {
                        stats.flex_none().h(px(STATS_HEIGHT))
                    } else {
                        stats.flex_1()
                    }
                }))
                .children(details.map(Styled::flex_1))
        });
        div()
            .id("panes")
            .flex_1()
            .min_h_0()
            .pb(px(8.))
            .flex()
            .children(logs.map(|logs| {
                if both {
                    logs.flex_none().w(gpui_kit::relative(split))
                } else {
                    logs.flex_1()
                }
            }))
            .when(both, |row| {
                row.child(
                    div()
                        .id("divider")
                        .test_support()
                        .aria_label("Pane width")
                        .flex_none()
                        .w(px(8.))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .group("divider")
                        .child(drag_line("divider", &tokens))
                        .on_drag(Divider, |_, _, _, cx| cx.new(|_| Divider))
                        .on_click(cx.listener(|this, event: &gpui_kit::ClickEvent, _, cx| {
                            if event.click_count() == 2 {
                                this.saved.log_part = None;
                                this.moved(cx);
                            }
                        })),
                )
            })
            .children(right)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Divider>, _, cx| {
                let part = (event.event.position.x - event.bounds.left()) / event.bounds.size.width;
                this.saved.log_part = Some(part.clamp(LOGS_MIN, LOGS_MAX));
                this.moved(cx);
            }))
            .into_any_element()
    }

    /// A pane's border and header.
    fn frame(
        &self,
        container: &Container,
        pane: Pane,
        tools: Option<AnyElement>,
        cx: &mut Context<'_, Self>,
    ) -> Control {
        let tokens = Tokens::of(cx);
        let (name, mark) = match pane {
            Pane::Logs => ("Logs", IconName::SquareTerminal),
            Pane::Stats => ("Stats", IconName::ChartPie),
            Pane::Details => ("Details", IconName::Info),
        };
        let full = self.panes(&container.id).full.is_some();
        let (zoom, zoom_label) = if full {
            (IconName::Minimize, "Show all panes again".to_owned())
        } else {
            (IconName::Maximize, format!("Fill the tab with {name}"))
        };
        let on = self.cursor_in(pane);
        let (zoomed, closed) = (container.id.clone(), container.id.clone());
        div()
            .id(name)
            .test_support()
            .role(Role::Region)
            .aria_label(name)
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(9.))
            .border_1()
            .border_color(if on { tokens.focus } else { tokens.line })
            .bg(tokens.pane)
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .h(sized(34.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .pl(px(12.))
                    .pr(px(5.))
                    .border_b_1()
                    .border_color(tokens.line)
                    .child(div().text_color(tokens.ink3).child(icon(mark)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(div().flex_1())
                    .children(tools)
                    .child(
                        icon_button((name, 0_usize), zoom, zoom_label, true, cx).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.change_panes(&zoomed, |panes| panes.toggle_full(pane), cx);
                            }),
                        ),
                    )
                    .child(
                        icon_button(
                            (name, 1_usize),
                            IconName::Close,
                            format!("Close {name}"),
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_panes(&closed, |panes| panes.close(pane), cx);
                        })),
                    ),
            )
    }
}
