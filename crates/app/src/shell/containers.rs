use engine::{Container, ContainerState, Loop, Project, ResourceKind};
use gpui_kit::{
    AnyElement, AppContext, Context, CursorStyle, Div, DragMoveEvent, Empty, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window,
    accesskit::Role,
    base::TestSupportExt,
    component::{IconName, scroll::ScrollableElement},
    div, list,
    prelude::FluentBuilder,
    px,
};

use super::{
    Shell,
    acting::failure_word,
    keyboard::{Area, Spot},
    resources::section_name,
};
use crate::{
    columns::{Column, Widths},
    layout::{self, sized},
    list::Item,
    nav::Filter,
    theme::Tokens,
    tree, when,
    widgets::{badge, busy_mark, drag_line, icon, link, ring, status_mark, status_word},
};

/// Space between two panels. Part of a line, because the list ignores a line's margin.
pub(super) const GAP: f32 = 8.;
const ROW: f32 = 42.;
/// Between two columns.
const COLUMN_GAP: f32 = 14.;
/// The borders and the space at both ends of a row.
const AROUND: f32 = 30.;

const ALL: &[Column] = &[
    Column::Image,
    Column::Port,
    Column::Cpu,
    Column::Memory,
    Column::Since,
];
const OF_RESOURCES: &[Column] = &[Column::Status, Column::UsedBy, Column::Size];

/// What is dragged when the edge of a column is.
struct ColumnEdge;

impl Render for ColumnEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        Empty
    }
}

/// How it was when the drag began.
pub(super) struct Resizing {
    column: Column,
    x: f32,
    widths: Widths,
}

impl Shell {
    pub(super) fn render_list(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        div()
            .id("list")
            .role(Role::List)
            .aria_label(section_name(self.section()))
            .relative()
            .flex_1()
            .min_h_0()
            .when(self.is_lost(), |list| list.opacity(0.6))
            .child(list(self.list.clone(), cx.processor(Self::render_item)).size_full())
            .vertical_scrollbar(&self.list)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ColumnEdge>, _, cx| {
                    this.drag_column(event, cx);
                }),
            )
            .into_any_element()
    }

    /// Brings a container's line into view, for one found by searching.
    pub(super) fn show_line(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        let line = |item: &Item| matches!(item, Item::Container { id: other, .. } if other == id);
        if let Some(index) = self.items.iter().position(line) {
            self.clicked(Area::List, Spot::Container(id.to_owned()));
            self.list.scroll_to_reveal_item(index);
            cx.notify();
        }
    }

    fn render_item(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let widths = self.widths(window, cx);
        match self.items.get(index) {
            Some(Item::Titles) => Self::render_titles(index, widths, cx),
            Some(Item::Header { project, open }) => {
                match self.projects.iter().find(|found| found.name == *project) {
                    Some(project) => self.render_header(index, project, *open, widths, cx),
                    None => div().into_any_element(),
                }
            }
            Some(Item::Container { id, last }) => match self.container(id) {
                Some(container) => {
                    let slice = if *last { Slice::Last } else { Slice::Middle };
                    self.render_row(container, slice, widths, cx)
                }
                None => div().into_any_element(),
            },
            Some(Item::GroupTitles(owner)) => self.render_group_titles(index, owner, widths, cx),
            Some(Item::Group { owner, open }) => self.render_group(index, owner, *open, cx),
            Some(Item::Resource { id, last }) => {
                let slice = if *last { Slice::Last } else { Slice::Middle };
                self.render_resource(id, slice, widths, cx)
            }
            None => div().into_any_element(),
        }
    }

    /// The columns that the list has now, and how wide they are.
    fn widths(&self, window: &Window, cx: &Context<'_, Self>) -> Widths {
        // The text can be larger, and the space around it stays the same.
        let scale = layout::TEXT / f32::from(Tokens::of(cx).ui_size);
        let content = self.content_width(window);
        let wide = content * scale;
        let (shown, tools): (&'static [Column], f32) = match self.section() {
            None if wide >= layout::SHOW_IMAGE => (ALL, 84.),
            None if wide >= layout::SHOW_USAGE => (&ALL[1..], 84.),
            None => (&[Column::Port, Column::Since], 84.),
            Some(kind) => {
                let first = usize::from(wide < layout::SHOW_USAGE);
                let last = if kind == ResourceKind::Network { 2 } else { 3 };
                (&OF_RESOURCES[first..last], 16. + 26.)
            }
        };
        // The mark, the name and the buttons are there too.
        let gaps = COLUMN_GAP * f32::from(u8::try_from(shown.len() + 2).unwrap_or(u8::MAX));
        let mark = if self.section().is_none() { 9. } else { 0. };
        let room = (content - AROUND - gaps - mark) * scale - tools;
        Widths::fit(shown, &self.saved.columns, room)
    }

    /// Above a list of several projects, whose panels start with the project and not with titles.
    pub(super) fn render_top_titles(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Div> {
        let grouped = matches!(
            self.items.first(),
            Some(Item::Header { .. } | Item::Group { .. })
        );
        if !grouped {
            return None;
        }
        let tokens = Tokens::of(cx);
        let widths = self.widths(window, cx);
        let (mark, tools) = match self.section() {
            None => (div().w(px(9.)), sized(84.)),
            Some(_) => (div().w(sized(16.)), sized(26.)),
        };
        let row = columns()
            .h(sized(24.))
            .text_size(tokens.label_size())
            .text_color(tokens.ink3)
            .child(mark.flex_none())
            .child(name_column().child("Name"))
            .children(titles(0, widths, cx))
            .child(div().w(tools).flex_none());
        // The panels have a border and a space of their own.
        Some(div().flex_none().px(px(5.)).child(row))
    }

    fn drag_column(&mut self, event: &DragMoveEvent<ColumnEdge>, cx: &mut Context<'_, Self>) {
        let Some(from) = &self.resizing else {
            return;
        };
        let by = f32::from(event.event.position.x) - from.x;
        let by = by * layout::TEXT / f32::from(Tokens::of(cx).ui_size);
        from.widths.drag(from.column, by, &mut self.saved.columns);
        self.moved(cx);
    }

    fn render_titles(index: usize, widths: Widths, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = &Tokens::of(cx);
        panel(Slice::First, tokens)
            .child(
                columns()
                    .text_size(tokens.label_size())
                    .text_color(tokens.ink3)
                    .child(div().w(px(9.)).flex_none())
                    .child(name_column().child("Name"))
                    .children(titles(index, widths, cx))
                    .child(div().w(sized(84.)).flex_none()),
            )
            .into_any_element()
    }

    fn render_header(
        &self,
        index: usize,
        project: &Project,
        open: bool,
        widths: Widths,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let hover = tokens.hover;
        let name = project.name.clone();
        let label = tree::label(project).to_owned();
        let here = self.cursor.is_at(&Spot::Header(name.clone()));
        let header = columns()
            .id("header")
            .map(|row| ring(row, here, &tokens))
            .test_support()
            .role(Role::Button)
            .aria_label(format!("{} containers", label))
            .aria_expanded(open)
            .rounded(px(7.))
            .hover(move |style| style.bg(hover))
            .gap(px(8.))
            .child(div().text_color(tokens.ink3).child(icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
            )
            .child(badge(
                format!("{}/{}", project.running, project.total),
                &tokens,
            ))
            .when(project.looping > 0, |header| {
                header.child(
                    badge(format!("{} looping", project.looping), &tokens)
                        .bg(tokens.warn_bg)
                        .text_color(tokens.warn),
                )
            })
            .when(project.unhealthy > 0, |header| {
                header.child(
                    badge(format!("{} unhealthy", project.unhealthy), &tokens)
                        .bg(tokens.bad_bg)
                        .text_color(tokens.bad),
                )
            })
            .child(div().flex_1())
            .when(widths.shows(Column::Cpu), |header| {
                // In line with the rows, which have more space between their columns.
                let usage = usage_columns(widths, self.usage_of(self.inside(project)));
                header.child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(14.))
                        .pr(px(6.))
                        .text_color(tokens.ink2)
                        .children(usage)
                        .child(cell(Column::Since, widths)),
                )
            })
            .child(self.project_tools(project, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.clicked(Area::List, Spot::Header(name.clone()));
                this.toggle_list_fold(&name, cx);
            }));
        div()
            .id(("panel", index))
            .when(!open, |line| line.pb(px(GAP)))
            .child(panel(if open { Slice::First } else { Slice::Only }, &tokens).child(header))
            .into_any_element()
    }

    fn render_row(
        &self,
        container: &Container,
        slice: Slice,
        widths: Widths,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let on = self
            .selected
            .as_ref()
            .is_some_and(|selected| selected.id == container.id);
        let here = self.cursor.is_at(&Spot::Container(container.id.clone()));
        let id = container.id.clone();
        let hover = tokens.hover;
        let row = columns()
            .id(gpui_kit::ElementId::Name(
                format!("row-{}", container.id).into(),
            ))
            .test_support()
            .role(Role::ListItem)
            .aria_label(container.name.clone())
            .aria_selected(on)
            .map(|row| ring(row, here, &tokens))
            .rounded(px(7.))
            .map(|row| {
                if on {
                    row.bg(tokens.chosen)
                } else {
                    row.hover(move |s| s.bg(hover))
                }
            })
            .child(self.mark(container, &tokens))
            .child(
                name_column()
                    .flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .max_w_full()
                            .truncate()
                            .child(self.name(container)),
                    )
                    .child(self.explain(container, &tokens)),
            )
            .when(widths.shows(Column::Image), |row| {
                row.child(
                    cell(Column::Image, widths)
                        .truncate()
                        .font_family(tokens.mono_font.clone())
                        .text_size(tokens.mono_size)
                        .text_color(tokens.ink3)
                        .child(container.image.clone()),
                )
            })
            .child(render_port(container, widths, cx))
            .when(widths.shows(Column::Cpu), |row| {
                let usage = usage_columns(widths, self.usage_of([container]));
                row.children(usage.map(|column| column.text_color(tokens.ink2)))
            })
            .child(
                cell(Column::Since, widths)
                    .text_color(tokens.ink2)
                    .child(age(container)),
            )
            .child(self.row_tools(container, cx))
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                    let Some(container) = this.container(&id).cloned() else {
                        return;
                    };
                    this.clicked(Area::List, Spot::Container(container.id.clone()));
                    this.pressed = Some((container.id.clone(), event.position()));
                    this.select(&container, cx);
                }),
            );
        div()
            .when(slice == Slice::Last, |line| line.pb(px(GAP)))
            .child(panel(slice, &tokens).child(row))
            .into_any_element()
    }

    /// A double click on a row opens its tab. By the second click the details are open, and they or
    /// a link can be under the pointer, so this comes before them.
    pub(super) fn second_click(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((id, at)) = self.pressed.take() else {
            return;
        };
        let moved = event.position - at;
        let near = moved.x.abs() < px(4.) && moved.y.abs() < px(4.);
        if event.click_count == 2 && near && event.button == MouseButton::Left {
            cx.stop_propagation();
            if let Some(container) = self.container(&id).cloned() {
                self.open(&container, cx);
            }
        }
    }

    fn inside(&self, project: &Project) -> impl Iterator<Item = &Container> {
        let all = self.snapshot.containers.iter();
        all.filter(|container| container.project == project.name)
    }

    pub(super) fn mark(&self, container: &Container, tokens: &Tokens) -> AnyElement {
        if self.is_busy(&container.id) {
            busy_mark(tokens)
        } else {
            status_mark(container.status(), tokens)
        }
    }

    /// What the mark does not say: a failed action first.
    fn explain(&self, container: &Container, tokens: &Tokens) -> Div {
        // Gives way to the name when there is no space for both.
        let text = div().flex_1().min_w_0().truncate().text_color(tokens.ink3);
        match self.failed.get(&container.id) {
            Some(error) => text.text_color(tokens.bad).child(failure_word(error)),
            None => text.children(why(container)),
        }
    }

    /// Above the list of a single project: what it is, how it is and where it comes from.
    pub(super) fn render_project_panel(
        &self,
        cx: &mut Context<'_, Self>,
    ) -> Option<impl IntoElement + use<>> {
        let tokens = Tokens::of(cx);
        let filter = &self.nav.open().filter;
        let project = match filter {
            Filter::All | Filter::Shared | Filter::Removable => return None,
            _ => self
                .projects
                .iter()
                .find(|project| filter.shows(project.name.as_deref()))?,
        };
        let containers: Vec<_> = self
            .snapshot
            .containers
            .iter()
            .filter(|c| c.project == project.name)
            .collect();
        let mut state = vec![match project.total {
            0 => "No containers".to_owned(),
            total => format!("{} of {total} running", project.running),
        }];
        if project.looping > 0 {
            state.push(format!("{} looping", project.looping));
        }
        if project.unhealthy > 0 {
            state.push(format!("{} unhealthy", project.unhealthy));
        }
        let file = self.compose_file(project);
        let missing = file.as_ref().and_then(|(_, missing)| missing.clone());
        let field = |label: &'static str| {
            div().flex().gap(px(10.)).child(
                div()
                    .w(sized(96.))
                    .flex_none()
                    .text_color(tokens.ink3)
                    .child(label),
            )
        };
        let parent = project.parent.clone().map(|parent| {
            let to = self.list_place(Filter::Project(parent.clone()));
            field("Made from").child(
                link("parent", parent, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.go(to.clone(), cx))),
            )
        });
        Some(
            div()
                .id("project-panel")
                .flex_none()
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(9.))
                .border_1()
                .border_color(tokens.line)
                .bg(tokens.pane)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(status_mark(project.status, &tokens))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(sized(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tree::label(project).to_owned()),
                        )
                        .child(div().flex_1())
                        .children(self.compose_buttons(project, cx))
                        .child(self.project_tools(project, cx)),
                )
                .child(field("Status").child(state.join(", ")))
                .children(
                    self.usage_of(containers.iter().copied())
                        .map(|(cpu, memory)| field("Uses").child(format!("{cpu} CPU, {memory}"))),
                )
                .children(file.map(|(file, _)| {
                    field("Compose file").child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(tokens.mono_font.clone())
                            .text_size(tokens.mono_size)
                            .child(file),
                    )
                }))
                .children(missing.map(|missing| div().text_color(tokens.bad).child(missing)))
                .children(parent)
                .child(self.render_section_links(project, cx)),
        )
    }
}

/// What the mark alone does not say.
fn why(container: &Container) -> Option<String> {
    match (container.looping, container.state, container.exit_code) {
        (Loop::Yes, _, Some(code)) => Some(format!("Restart loop, exit {code}")),
        (Loop::Yes, ..) => Some(status_word(container.status()).to_owned()),
        (Loop::Possible, ..) => Some("May be looping".into()),
        (_, ContainerState::Exited, Some(code)) if code != 0 => Some(format!("Exit {code}")),
        (_, ContainerState::Paused, _) => Some("Paused".into()),
        (_, ContainerState::Created, _) => Some("Never started".into()),
        _ if container.status() == engine::ContainerStatus::Unhealthy => Some("Unhealthy".into()),
        _ => None,
    }
}

/// Since it last started or stopped.
pub(super) fn age(container: &Container) -> String {
    let at = if container.exit_code.is_some() {
        container.finished_at
    } else {
        container.started_at
    };
    at.map(when::since).unwrap_or_default()
}

fn render_port(container: &Container, widths: Widths, cx: &Context<'_, Shell>) -> Div {
    let tokens = Tokens::of(cx);
    let mut ports = layout::open_ports(&container.ports).into_iter();
    let first = ports.next();
    let more = ports.count();
    cell(Column::Port, widths)
        .flex()
        .gap(px(5.))
        .children(first.map(|port| {
            link("port", format!(":{port}"), cx)
                .aria_label(format!("Open localhost:{port}"))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.open_url(&layout::url(port));
                })
        }))
        .when(more > 0, |column| {
            column.child(div().text_color(tokens.ink3).child(format!("+{more}")))
        })
}

/// Which part of a panel's border a line draws. The panel is drawn in slices, so that only the
/// lines in view exist.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Slice {
    Only,
    First,
    Middle,
    Last,
}

pub(super) fn panel(slice: Slice, tokens: &Tokens) -> Div {
    div()
        .px(px(4.))
        .border_x_1()
        .border_color(tokens.line)
        .bg(tokens.pane)
        .when(matches!(slice, Slice::Only | Slice::First), |panel| {
            panel.pt(px(4.)).border_t_1().rounded_t(px(9.))
        })
        .when(matches!(slice, Slice::Only | Slice::Last), |panel| {
            panel.pb(px(4.)).border_b_1().rounded_b(px(9.))
        })
}

pub(super) fn columns() -> Div {
    div()
        .h(sized(ROW))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(COLUMN_GAP))
}

pub(super) fn name_column() -> Div {
    div().flex_1().min_w_0()
}

/// The place of a column in any line of a list.
pub(super) fn cell(column: Column, widths: Widths) -> Div {
    let cell = div().w(sized(widths.of(column))).flex_none().min_w_0();
    match column {
        // Numbers are compared by their ends.
        Column::Cpu | Column::Memory | Column::Size => cell.flex().justify_end(),
        // After numbers that end at the right.
        Column::Since => cell.pl(px(8.)),
        _ => cell,
    }
}

fn usage_columns(widths: Widths, usage: Option<(String, String)>) -> [Div; 2] {
    let (cpu, memory) = usage.unwrap_or_default();
    [
        cell(Column::Cpu, widths).child(cpu),
        cell(Column::Memory, widths).child(memory),
    ]
}

/// The titles of the columns after the name, each with an edge to drag. `index` is of the line.
pub(super) fn titles(index: usize, widths: Widths, cx: &mut Context<'_, Shell>) -> Vec<Div> {
    let tokens = Tokens::of(cx);
    let titles = widths.shown().iter().map(|column| {
        let column = *column;
        let edge = div()
            .id(gpui_kit::ElementId::Name(
                format!("edge-{index}-{}", column.key()).into(),
            ))
            .test_support()
            .aria_label(format!("{} width", column.title()))
            .absolute()
            .top(px(-8.))
            .bottom(px(-8.))
            .left(px(-12.))
            .w(px(10.))
            .cursor(CursorStyle::ResizeLeftRight)
            .group("column-edge")
            .child(drag_line("column-edge", &tokens))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.resizing = Some(Resizing {
                        column,
                        x: f32::from(event.position.x),
                        widths,
                    });
                }),
            )
            .on_drag(ColumnEdge, |_, _, _, cx| cx.new(|_| ColumnEdge))
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                    if event.click_count() == 2 {
                        widths.reset(&mut this.saved.columns);
                        this.moved(cx);
                    }
                }),
            );
        cell(column, widths)
            .relative()
            .child(edge)
            .child(div().min_w_0().truncate().child(column.title()))
    });
    titles.collect()
}
