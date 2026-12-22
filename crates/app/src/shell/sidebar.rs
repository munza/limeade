use engine::ProfileState;
use gpui_kit::{
    AnyElement, AppContext, Context, CursorStyle, DragMoveEvent, Empty, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Render,
    StatefulInteractiveElement, Styled, Window, accesskit::Role, base::TestSupportExt,
    component::IconName, div, prelude::FluentBuilder, px,
};

use super::{
    Shell,
    keyboard::{Area, Spot},
};
use crate::{
    actions::{ToggleSidebar, labelled},
    layout,
    nav::{Filter, Place},
    theme::Tokens,
    tree::{self, Row},
    widgets::{Control, badge, focused, icon, icon_button, status_mark},
};

const INDENT: Pixels = px(8.);
const NESTED: Pixels = px(26.);

/// What is dragged when the sidebar's edge is.
struct Edge;

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        Empty
    }
}

impl Shell {
    pub(super) fn render_sidebar(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let width = self.sidebar_width(window);
        div()
            .id("sidebar")
            .test_support()
            .role(Role::Navigation)
            .aria_label("Sidebar")
            .relative()
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(tokens.line)
            .child(self.render_sidebar_top(cx))
            .child(self.render_projects(cx))
            .child(self.render_profile(cx))
            .child(Self::render_edge(cx))
            .into_any_element()
    }

    fn render_sidebar_top(&self, cx: &mut Context<'_, Self>) -> impl IntoElement + use<> {
        div()
            .id("sidebar-top")
            .h(px(layout::BAR))
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .pr(px(10.))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                move_window(event, window)
            })
            .child(
                icon_button(
                    "hide-sidebar",
                    IconName::PanelLeft,
                    labelled("Hide sidebar", &ToggleSidebar),
                    true,
                    cx,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            )
    }

    fn render_projects(&self, cx: &mut Context<'_, Self>) -> impl IntoElement + use<> {
        let tokens = Tokens::of(cx);
        let readable = self.is_readable();
        let folds = self.folds_here();
        let selected = self.selected_project();
        let containers = &self.snapshot.containers;
        let running: usize = self.projects.iter().map(|project| project.running).sum();

        let at = |spot: Spot| self.cursor.is_at(&spot);
        let section = row(("section", 0_usize), true, INDENT, &tokens)
            .aria_label("Containers")
            .map(|row| focused(row, at(Spot::Section), &tokens))
            .child(icon(IconName::LayoutDashboard))
            .child("Containers")
            .when(readable, |row| {
                row.child(badge(containers.len().to_string(), &tokens))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.clicked(Area::Sidebar, Spot::Section);
                this.go_to_section(cx);
            }));
        let all = row(
            ("project", 0_usize),
            selected == Some(Filter::All),
            INDENT,
            &tokens,
        )
        .aria_label("All projects")
        .map(|row| focused(row, at(Spot::Projects(Filter::All)), &tokens))
        .child(status_mark(self.worst_status(), &tokens))
        .child("All projects")
        .child(badge(format!("{running}/{}", containers.len()), &tokens))
        .on_click(cx.listener(|this, _, _, cx| {
            this.clicked(Area::Sidebar, Spot::Projects(Filter::All));
            this.go(Place::List(Filter::All), cx);
        }));
        let rows: Vec<_> = tree::rows(&self.projects, &self.order, &folds)
            .into_iter()
            .enumerate()
            .map(|(index, project)| {
                let filter = Filter::project(project.name.as_deref());
                let on = selected.as_ref() == Some(&filter);
                let here = at(Spot::Projects(filter.clone()));
                if here && self.reveal.take() {
                    // After the section, the line and All projects.
                    self.sidebar_scroll.scroll_to_item(index + 3);
                }
                Self::render_project(index + 1, project, on, filter, &tokens, cx)
                    .map(|row| focused(row, here, &tokens))
            })
            .collect();

        div()
            .id("projects")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .px(px(8.))
            .pt(px(2.))
            .pb(px(12.))
            .child(section)
            .when(readable, |list| {
                list.child(div().h(px(1.)).my(px(10.)).bg(tokens.line))
                    .child(all)
                    .children(rows)
            })
    }

    fn render_project(
        index: usize,
        project: Row,
        on: bool,
        filter: Filter,
        tokens: &Tokens,
        cx: &mut Context<'_, Self>,
    ) -> Control {
        let fold = project
            .folded
            .zip(project.name.clone())
            .map(|(folded, name)| {
                let (arrow, label) = if folded {
                    (IconName::ChevronRight, "Show nested projects")
                } else {
                    (IconName::ChevronDown, "Hide nested projects")
                };
                icon_button(("fold", index), arrow, label, true, cx)
                    .size(px(18.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_fold(&name, cx);
                    }))
            });
        row(
            ("project", index),
            on,
            if project.nested { NESTED } else { INDENT },
            tokens,
        )
        .aria_label(project.label.clone())
        .child(status_mark(project.status, tokens))
        .child(div().min_w_0().truncate().child(project.label))
        .child(badge(
            format!("{}/{}", project.running, project.total),
            tokens,
        ))
        .children(fold.map(|fold| div().ml_auto().child(fold)))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.clicked(Area::Sidebar, Spot::Projects(filter.clone()));
            this.go(Place::List(filter.clone()), cx);
        }))
    }

    /// With a container's tab open, that container's project is the selected one.
    pub(super) fn selected_project(&self) -> Option<Filter> {
        match self.nav.active_tab() {
            Some(tab) => self
                .container(&tab.id)
                .map(|found| Filter::project(found.project.as_deref())),
            None => Some(self.nav.open().filter.clone()),
        }
    }

    /// The section's button opens its list, and from there All projects.
    pub(super) fn go_to_section(&mut self, cx: &mut Context<'_, Self>) {
        let filter = match self.nav.active_tab() {
            Some(_) => self.nav.open().filter.clone(),
            None => Filter::All,
        };
        self.go(Place::List(filter), cx);
    }

    fn render_profile(&self, cx: &mut Context<'_, Self>) -> impl IntoElement + use<> {
        let tokens = Tokens::of(cx);
        let (mark, word) = match &self.snapshot.state {
            ProfileState::Connected => (tokens.run, "Running"),
            ProfileState::Connecting => (tokens.ink3, "Connecting"),
            ProfileState::Lost { .. } => (tokens.warn, "Not answering"),
            ProfileState::Failed(_) => (tokens.bad, "Not connected"),
            ProfileState::Stopped => (tokens.ink3, "Stopped"),
            ProfileState::Unsupported { .. } => (tokens.ink3, "Not supported"),
            ProfileState::NoProfile => (tokens.ink3, "No profile"),
            ProfileState::ToolMissing => (tokens.bad, "Not installed"),
        };
        div()
            .flex_none()
            .border_t_1()
            .border_color(tokens.line)
            .p(px(8.))
            .child(
                div()
                    .id("profile")
                    .aria_label(format!("Colima {}, {word}", self.snapshot.profile))
                    .p(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(div().size(px(9.)).flex_none().rounded_full().bg(mark))
                    .child(div().text_color(tokens.ink2).child("Colima"))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.snapshot.profile.clone()),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .text_size(tokens.label_size())
                            .text_color(tokens.ink3)
                            .child(word),
                    ),
            )
    }

    fn render_edge(cx: &mut Context<'_, Self>) -> impl IntoElement + use<> {
        let tokens = Tokens::of(cx);
        div()
            .id("sidebar-edge")
            .test_support()
            .aria_label("Sidebar width")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-4.))
            .w(px(8.))
            .cursor(CursorStyle::ResizeLeftRight)
            .group("edge")
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .mx_auto()
                    .group_hover("edge", move |style| style.bg(tokens.focus)),
            )
            .on_drag(Edge, |_, _, _, cx| cx.new(|_| Edge))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<Edge>, window, cx| {
                    let wanted = event.event.position.x.into();
                    let width = layout::sidebar_width(wanted, window.viewport_size().width.into());
                    this.saved.sidebar_width = Some(width);
                    this.moved(cx);
                }),
            )
            .on_click(cx.listener(|this, event: &gpui_kit::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.saved.sidebar_width = None;
                    this.moved(cx);
                }
            }))
    }
}

/// Our own bar replaces the system's title bar, so it has to move the window itself.
pub(super) fn move_window(event: &gpui_kit::MouseDownEvent, window: &Window) {
    if event.click_count == 2 {
        window.titlebar_double_click();
    } else {
        window.start_window_move();
    }
}

fn row(id: (&'static str, usize), on: bool, indent: Pixels, tokens: &Tokens) -> Control {
    let hover = tokens.hover;
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_selected(on)
        .w_full()
        .h(px(30.))
        .flex()
        .items_center()
        .gap(px(9.))
        .pl(indent)
        .pr(px(8.))
        .rounded(px(7.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .text_color(tokens.ink2)
        .map(|row| {
            if on {
                row.bg(tokens.raise)
                    .border_color(tokens.line)
                    .text_color(tokens.ink)
            } else {
                row.hover(move |style| style.bg(hover))
            }
        })
}
