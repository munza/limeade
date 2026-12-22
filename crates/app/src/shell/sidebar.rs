use engine::ResourceKind;
use gpui_kit::{
    AnyElement, AppContext, Context, CursorStyle, DragMoveEvent, Empty, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, Render, StatefulInteractiveElement, Styled,
    Window, accesskit::Role, base::TestSupportExt, component::IconName, div,
    prelude::FluentBuilder, px,
};

use super::{
    Shell,
    keyboard::{Area, Spot},
    resources::{KINDS, section_icon, section_name},
};
use crate::{
    actions::{ShowSettings, ToggleSidebar, labelled},
    layout::{self, sized},
    nav::{Filter, Place},
    theme::Tokens,
    tree::Row,
    widgets::{Control, badge, focused, icon_button, status_mark},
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
            .gap(px(2.))
            .child(
                icon_button(
                    "settings",
                    IconName::Settings,
                    labelled("Settings", &ShowSettings),
                    true,
                    cx,
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
            )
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
        let selected = self.selected_project();
        let here = self.section();
        let containers = &self.snapshot.containers;
        let running: usize = self.projects.iter().map(|project| project.running).sum();

        let at = |spot: Spot| self.cursor.is_at(&spot);
        let sections: Vec<_> = std::iter::once(None)
            .chain(KINDS.map(Some))
            .enumerate()
            .map(|(index, section)| {
                let name = section_name(section);
                let count = match section {
                    None => Some(containers.len()),
                    Some(kind) => self.resources_of(kind).map(<[_]>::len),
                };
                row(("section", index), here == section, INDENT, &tokens)
                    .aria_label(name)
                    .map(|row| focused(row, at(Spot::Section(section)), &tokens))
                    .child(section_icon(section))
                    .child(name)
                    .children(
                        count
                            .filter(|_| readable)
                            .map(|count| badge(count.to_string(), &tokens)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.clicked(Area::Sidebar, Spot::Section(section));
                        this.go_to_section(section, cx);
                    }))
            })
            .collect();
        let all_count = match here {
            None => format!("{running}/{}", containers.len()),
            Some(kind) => self.resources_of(kind).map_or(0, <[_]>::len).to_string(),
        };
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
        .child(badge(all_count, &tokens))
        .on_click(cx.listener(|this, _, _, cx| {
            this.clicked(Area::Sidebar, Spot::Projects(Filter::All));
            this.go(this.list_place(Filter::All), cx);
        }));
        let rows: Vec<_> = self
            .sidebar_rows()
            .into_iter()
            .enumerate()
            .map(|(index, (filter, project))| {
                let on = selected.as_ref() == Some(&filter);
                let focus = at(Spot::Projects(filter.clone()));
                if focus && self.reveal.take() {
                    // After the sections, the line and All projects.
                    self.sidebar_scroll.scroll_to_item(index + 6);
                }
                let count = match here {
                    None => format!("{}/{}", project.running, project.total),
                    Some(_) => project.total.to_string(),
                };
                Self::render_project(index + 1, project, count, on, filter, cx)
                    .map(|row| focused(row, focus, &tokens))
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
            .children(sections)
            .when(readable, |list| {
                list.child(div().h(px(1.)).my(px(10.)).bg(tokens.line))
                    .child(all)
                    .children(rows)
            })
    }

    fn render_project(
        index: usize,
        project: Row,
        count: String,
        on: bool,
        filter: Filter,
        cx: &mut Context<'_, Self>,
    ) -> Control {
        let tokens = &Tokens::of(cx);
        let shared = filter == Filter::Shared;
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
        .child(if shared {
            div().w(px(9.)).flex_none().into_any_element()
        } else {
            status_mark(project.status, tokens)
        })
        .child(div().min_w_0().truncate().child(project.label))
        .child(badge(count, tokens))
        .children(fold.map(|fold| div().ml_auto().child(fold)))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.clicked(Area::Sidebar, Spot::Projects(filter.clone()));
            this.go(this.list_place(filter.clone()), cx);
        }))
    }

    /// With a container's tab open, that container's project is the selected one.
    pub(super) fn selected_project(&self) -> Option<Filter> {
        match self.nav.active_tab() {
            _ if self.nav.is_at_colima() => None,
            Some(tab) => self
                .container(&tab.id)
                .map(|found| Filter::project(found.project.as_deref())),
            None => Some(self.nav.open().filter.clone()),
        }
    }

    /// A section opens where it was left, and from there its list, and from there All projects.
    pub(super) fn go_to_section(
        &mut self,
        section: Option<ResourceKind>,
        cx: &mut Context<'_, Self>,
    ) {
        let open = self.nav.open();
        let here = open.section == section && !open.colima;
        let filter = if here && self.nav.active_tab().is_none() {
            Filter::All
        } else if open.filter == Filter::Removable {
            // Asked for in one section only.
            Filter::All
        } else {
            open.filter.clone()
        };
        let waiting = open
            .tabs
            .iter()
            .find(|tab| Some(&tab.id) == open.active.as_ref());
        let place = match (section, waiting) {
            (Some(kind), _) => Place::Resources(kind, filter),
            (None, Some(tab)) if !here => Place::Container(tab.clone()),
            (None, _) => Place::List(filter.for_containers()),
        };
        self.go(place, cx);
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
        .h(sized(30.))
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
