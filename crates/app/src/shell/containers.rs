use engine::{Container, ContainerState, Loop, Project};
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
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
    usage,
};
use crate::{
    layout::{self, sized},
    list::Item,
    nav::{Filter, Place},
    theme::Tokens,
    tree, when,
    widgets::{badge, busy_mark, icon, link, ring, status_mark, status_word},
};

/// Space between two panels. Part of a line, because the list ignores a line's margin.
const GAP: f32 = 8.;
const ROW: f32 = 42.;

impl Shell {
    pub(super) fn render_list(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        div()
            .id("list")
            .role(Role::List)
            .aria_label("Containers")
            .relative()
            .flex_1()
            .min_h_0()
            .when(self.is_lost(), |list| list.opacity(0.6))
            .child(list(self.list.clone(), cx.processor(Self::render_item)).size_full())
            .vertical_scrollbar(&self.list)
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
        let width = Width::of(
            self.content_width(window) * layout::TEXT / f32::from(Tokens::of(cx).ui_size),
        );
        match self.items.get(index) {
            Some(Item::Titles) => Self::render_titles(width, &Tokens::of(cx)),
            Some(Item::Header { project, open }) => {
                match self.projects.iter().find(|found| found.name == *project) {
                    Some(project) => self.render_header(index, project, *open, width, cx),
                    None => div().into_any_element(),
                }
            }
            Some(Item::Container { id, last }) => match self.container(id) {
                Some(container) => {
                    let slice = if *last { Slice::Last } else { Slice::Middle };
                    self.render_row(container, slice, width, cx)
                }
                None => div().into_any_element(),
            },
            None => div().into_any_element(),
        }
    }

    fn render_titles(width: Width, tokens: &Tokens) -> AnyElement {
        panel(Slice::First, tokens)
            .child(
                columns()
                    .text_size(tokens.label_size())
                    .text_color(tokens.ink3)
                    .child(div().w(px(9.)).flex_none())
                    .child(name_column().child("Name"))
                    .when(width == Width::Full, |row| {
                        row.child(image_column().child("Image"))
                    })
                    .child(port_column().child("Port"))
                    .when(width != Width::Narrow, |row| {
                        row.children(usage_columns(Some(("CPU".into(), "Memory".into()))))
                    })
                    .child(since_column().child("Since"))
                    .child(div().w(sized(84.)).flex_none()),
            )
            .into_any_element()
    }

    fn render_header(
        &self,
        index: usize,
        project: &Project,
        open: bool,
        width: Width,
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
            .when(width != Width::Narrow, |header| {
                // In line with the rows, which have more space between their columns.
                let usage = usage_columns(self.usage_of(self.inside(project)));
                header.child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(14.))
                        .pr(px(6.))
                        .text_color(tokens.ink2)
                        .children(usage)
                        .child(since_column()),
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
        width: Width,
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
                    row.bg(tokens.raise)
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
            .when(width == Width::Full, |row| {
                row.child(
                    image_column()
                        .truncate()
                        .font_family(tokens.mono_font.clone())
                        .text_size(tokens.mono_size)
                        .text_color(tokens.ink3)
                        .child(container.image.clone()),
                )
            })
            .child(render_port(container, cx))
            .when(width != Width::Narrow, |row| {
                let usage = usage_columns(self.usage_of([container]));
                row.children(usage.map(|column| column.text_color(tokens.ink2)))
            })
            .child(since_column().text_color(tokens.ink2).child(age(container)))
            .child(self.row_tools(container, cx))
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                    let Some(container) = this.container(&id).cloned() else {
                        return;
                    };
                    this.clicked(Area::List, Spot::Container(container.id.clone()));
                    if event.click_count() > 1 {
                        this.open(&container, cx);
                    } else {
                        this.select(&container, cx);
                    }
                }),
            );
        div()
            .when(slice == Slice::Last, |line| line.pb(px(GAP)))
            .child(panel(slice, &tokens).child(row))
            .into_any_element()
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
            Filter::All => return None,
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
        let mut state = vec![format!("{} of {} running", project.running, project.total)];
        if project.looping > 0 {
            state.push(format!("{} looping", project.looping));
        }
        if project.unhealthy > 0 {
            state.push(format!("{} unhealthy", project.unhealthy));
        }
        let file = containers
            .iter()
            .filter_map(|container| container.compose.as_ref()?.config_files.first())
            .next()
            .map(|file| self.short_path(file));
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
            let to = Place::List(Filter::Project(parent.clone()));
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
                        .child(self.project_tools(project, cx)),
                )
                .child(field("Status").child(state.join(", ")))
                .children(
                    self.usage_of(containers.iter().copied())
                        .map(|(cpu, memory)| field("Uses").child(format!("{cpu} CPU, {memory}"))),
                )
                .children(file.map(|file| {
                    field("Compose file").child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(tokens.mono_font.clone())
                            .text_size(tokens.mono_size)
                            .child(file),
                    )
                }))
                .children(parent)
                .child(div().text_color(tokens.ink3).child(uses(&containers))),
        )
    }
}

/// How many of each kind the containers use, each counted once.
fn uses(containers: &[&Container]) -> String {
    let count = |names: Vec<&str>, one: &str| {
        let names: std::collections::BTreeSet<_> = names.into_iter().collect();
        let plural = if names.len() == 1 { "" } else { "s" };
        format!("{} {one}{plural}", names.len())
    };
    [
        count(
            containers.iter().map(|c| c.id.as_str()).collect(),
            "container",
        ),
        count(
            containers
                .iter()
                .flat_map(|c| &c.mounts)
                .filter_map(|m| m.name.as_deref())
                .collect(),
            "volume",
        ),
        count(
            containers.iter().map(|c| c.image.as_str()).collect(),
            "image",
        ),
        count(
            containers
                .iter()
                .flat_map(|c| &c.networks)
                .map(String::as_str)
                .collect(),
            "network",
        ),
    ]
    .join("  ·  ")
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
fn age(container: &Container) -> String {
    let at = if container.exit_code.is_some() {
        container.finished_at
    } else {
        container.started_at
    };
    at.map(when::since).unwrap_or_default()
}

fn render_port(container: &Container, cx: &Context<'_, Shell>) -> Div {
    let tokens = Tokens::of(cx);
    let mut ports = layout::open_ports(&container.ports).into_iter();
    let first = ports.next();
    let more = ports.count();
    port_column()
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
enum Slice {
    Only,
    First,
    Middle,
    Last,
}

fn panel(slice: Slice, tokens: &Tokens) -> Div {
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

fn columns() -> Div {
    div()
        .h(sized(ROW))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(14.))
}

fn name_column() -> Div {
    div().flex_1().min_w_0()
}

fn image_column() -> Div {
    div().w(sized(220.)).flex_none()
}

fn usage_columns(usage: Option<(String, String)>) -> [Div; 2] {
    let (cpu, memory) = usage.unwrap_or_default();
    let column = |width, text: String| div().w(width).flex_none().flex().justify_end().child(text);
    [
        column(sized(usage::CPU), cpu),
        column(sized(usage::MEMORY), memory),
    ]
}

/// How many columns fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Width {
    Narrow,
    /// With CPU and memory.
    Middle,
    /// With the image too.
    Full,
}

impl Width {
    fn of(width: f32) -> Self {
        if width >= layout::SHOW_IMAGE {
            Self::Full
        } else if width >= layout::SHOW_USAGE {
            Self::Middle
        } else {
            Self::Narrow
        }
    }
}

fn port_column() -> Div {
    div().w(sized(84.)).flex_none()
}

fn since_column() -> Div {
    // After numbers that end at the right.
    div().w(sized(68.)).pl(px(8.)).flex_none()
}
