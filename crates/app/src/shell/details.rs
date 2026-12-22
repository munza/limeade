use std::collections::BTreeSet;

use engine::{Container, ContainerDetails, ContainerStatus, EngineError, Mount, ResourceKind};
use gpui_kit::{
    AnyElement, AppContext, Context, CursorStyle, Div, DragMoveEvent, Empty, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, accesskit::Role, base::TestSupportExt,
    component::IconName, div, prelude::FluentBuilder, px,
};

use super::{Shell, keyboard::Spot};
use crate::{
    actions::{Dismiss, labelled},
    layout,
    layout::sized,
    nav::{Filter, Place},
    theme::Tokens,
    when,
    widgets::{Control, drag_line, icon_button, link, status_word, tight_ring},
};

/// The container whose details are at the right of the list.
#[derive(Debug, Clone)]
pub(super) struct Selected {
    pub(super) id: String,
    pub(super) title: String,
}

/// What is dragged when the edge of the details is.
struct Edge;

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        Empty
    }
}

/// What was read for the container in view. Dropped as soon as another one is shown, because it
/// holds environment values.
pub(super) struct Loaded {
    id: String,
    answer: Option<Result<ContainerDetails, EngineError>>,
    /// The variables whose value is visible.
    revealed: BTreeSet<String>,
    _reading: Task<()>,
}

impl Shell {
    pub(super) fn select(&mut self, container: &Container, cx: &mut Context<'_, Self>) {
        self.selected = Some(Selected {
            id: container.id.clone(),
            title: self.title(container),
        });
        self.refresh(cx);
    }

    pub(super) fn close_details(&mut self, cx: &mut Context<'_, Self>) {
        self.selected = None;
        self.resources.close_details();
        self.refresh(cx);
    }

    /// Whether there are details beside the list, or over it.
    pub(super) fn has_details(&self) -> bool {
        self.selected.is_some() || self.detailed_resource().is_some()
    }

    /// The names of a container's variables, once they are read.
    pub(super) fn variables(&self, id: &str) -> Vec<String> {
        let loaded = self.loaded.as_ref().filter(|loaded| loaded.id == id);
        match loaded.and_then(|loaded| loaded.answer.as_ref()) {
            Some(Ok(details)) => {
                let names = details
                    .environment
                    .iter()
                    .map(|variable| variable.name.clone());
                names.collect()
            }
            _ => vec![],
        }
    }

    /// Shows one value and hides the one before, or hides it again.
    pub(super) fn reveal_variable(&mut self, name: &str, cx: &mut Context<'_, Self>) {
        if let Some(loaded) = &mut self.loaded {
            if !loaded.revealed.remove(name) {
                loaded.revealed.insert(name.to_owned());
            }
            cx.notify();
        }
    }

    /// Shows all values, or hides them when all are visible.
    pub(super) fn reveal_all(&mut self, cx: &mut Context<'_, Self>) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        if let Some(Ok(details)) = &loaded.answer {
            let names = details.environment.iter();
            let names: BTreeSet<_> = names.map(|variable| variable.name.clone()).collect();
            loaded.revealed = if loaded.revealed == names {
                BTreeSet::new()
            } else {
                names
            };
            cx.notify();
        }
    }

    /// Reads the details of the container in view, and forgets those of any other.
    pub(super) fn sync_details(&mut self, cx: &mut Context<'_, Self>) {
        let tab = self.nav.active_tab().map(|tab| tab.id.clone());
        let id = tab.or_else(|| self.selected.as_ref().map(|selected| selected.id.clone()));
        let Some(id) = id.filter(|id| self.container(id).is_some()) else {
            self.loaded = None;
            return;
        };
        if self.loaded.as_ref().is_some_and(|loaded| loaded.id == id) {
            return;
        }
        let answer = self.source.backend.details(&id);
        let reading = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let updated = this.update(cx, |this, cx| {
                if let Some(loaded) = &mut this.loaded {
                    loaded.answer = Some(answer);
                    cx.notify();
                }
            });
            if updated.is_err() {
                tracing::debug!("details came after the window closed");
            }
        });
        self.loaded = Some(Loaded {
            id,
            answer: None,
            revealed: BTreeSet::new(),
            _reading: reading,
        });
    }

    pub(super) fn render_details(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        if let Some(resource) = self.detailed_resource() {
            return Some(self.render_resource_details(resource, window, cx));
        }
        let tokens = Tokens::of(cx);
        let selected = self.selected.as_ref()?;
        let container = self.container(&selected.id)?;
        let id = container.id.clone();
        Some(
            self.side(
                (container.name.clone(), self.name(container)),
                self.mark(container, &tokens),
                None,
                window,
                cx,
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(px(12.))
                    .pr(px(6.))
                    .py(px(4.))
                    .gap(px(14.))
                    .child(
                        tight_ring(
                            link("open-tab", "Open logs", cx),
                            self.cursor.is_at(&Spot::OpenTab),
                            &tokens,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(container) = this.container(&id).cloned() {
                                this.open(&container, cx);
                            }
                        })),
                    )
                    .children(self.render_shell_link(container, cx))
                    .child(div().flex_1())
                    .child(self.row_tools(container, cx)),
            )
            .child(self.render_fields(container, cx))
            .into_any_element(),
        )
    }

    /// The panel at the right, with the title on top. `names` are the full one and the one to show.
    pub(super) fn side(
        &self,
        names: (String, String),
        mark: AnyElement,
        tools: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Control {
        let tokens = Tokens::of(cx);
        let over = !layout::details_fit(self.main_width(window));
        let (full, name) = names;
        div()
            .id("details")
            .test_support()
            .role(Role::Complementary)
            .aria_label(format!("Details of {full}"))
            .occlude()
            .w(px(self.details_width(window)))
            .flex_none()
            .flex()
            .flex_col()
            .rounded(px(9.))
            .border_1()
            .border_color(tokens.line)
            .bg(tokens.pane)
            .map(|pane| {
                if over {
                    pane.absolute().top_0().bottom(px(8.)).right_0().shadow_lg()
                } else {
                    pane.relative().mb(px(8.))
                }
            })
            .child(Self::render_details_edge(cx))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .pt(px(8.))
                    .child(mark)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .children(tools)
                    .child(
                        icon_button(
                            "close-details",
                            IconName::Close,
                            labelled("Close details", &Dismiss),
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.close_details(cx))),
                    ),
            )
    }

    /// Of the space between the panels, so that it is easy to grab.
    fn render_details_edge(cx: &mut Context<'_, Self>) -> AnyElement {
        div()
            .id("details-edge")
            .test_support()
            .aria_label("Details width")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-9.))
            .w(px(10.))
            .cursor(CursorStyle::ResizeLeftRight)
            .group("details-edge")
            .child(drag_line("details-edge", &Tokens::of(cx)))
            .on_drag(Edge, |_, _, _, cx| cx.new(|_| Edge))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<Edge>, window, cx| {
                    let right = window.viewport_size().width - px(layout::GAP);
                    let wanted = f32::from(right - event.event.position.x);
                    let width = layout::details_width(Some(wanted), this.main_width(window));
                    this.saved.details_width = Some(width);
                    this.moved(cx);
                }),
            )
            .on_click(cx.listener(|this, event: &gpui_kit::ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.saved.details_width = None;
                    this.moved(cx);
                }
            }))
            .into_any_element()
    }

    /// There is none for a container that does not run.
    pub(super) fn render_shell_link(
        &self,
        container: &Container,
        cx: &mut Context<'_, Self>,
    ) -> Option<Div> {
        let tokens = Tokens::of(cx);
        let (id, of) = (container.id.clone(), container.id.clone());
        self.can_open_shell(container).then(|| {
            let open = tight_ring(
                link("open-shell", "Open shell", cx),
                self.cursor.is_at(&Spot::OpenShell),
                &tokens,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_shell(&id, cx)));
            let choose = icon_button(
                "choose-terminal",
                IconName::ChevronDown,
                "Open shell in…",
                true,
                cx,
            )
            .size(px(20.))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose_terminal(&of, window, cx);
            }));
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .child(open)
                .child(choose)
        })
    }

    /// Everything about one container, in the details and in its tab.
    pub(super) fn render_fields(
        &self,
        container: &Container,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let mono = |text: String| {
            div()
                .font_family(tokens.mono_font.clone())
                .text_size(tokens.mono_size)
                .child(text)
        };
        let mut fields: Vec<Div> = self.render_failure(container, cx).into_iter().collect();
        fields.extend([
            field("Status", &tokens).child(value().child(state(container))),
            field("Image", &tokens).child(value().flex().child(self.render_use(
                ResourceKind::Image,
                &container.image_id,
                &container.image,
                cx,
            ))),
        ]);
        // A tab has a pane for these.
        if self.nav.active_tab().is_none()
            && let Some((cpu, memory)) = self.usage_of([container])
        {
            fields.push(field("CPU", &tokens).child(value().child(cpu)));
            fields.push(field("Memory", &tokens).child(value().child(memory)));
        }
        let ports = layout::open_ports(&container.ports);
        if !ports.is_empty() {
            fields.push(
                field("Ports", &tokens).child(value().flex().flex_col().children(
                    ports.into_iter().map(|port| {
                        div().flex().child(
                            tight_ring(
                                link(("port", usize::from(port)), format!("localhost:{port}"), cx),
                                self.cursor.is_at(&Spot::Port(port)),
                                &tokens,
                            )
                            .on_click(move |_, _, cx| cx.open_url(&layout::url(port))),
                        )
                    }),
                )),
            );
        }
        if let Some(name) = container.project.clone() {
            let to = Place::List(Filter::Project(name.clone()));
            fields.push(
                field("Project", &tokens).child(
                    value().flex().child(
                        tight_ring(
                            link("project", name, cx),
                            self.cursor.is_at(&Spot::ToProject),
                            &tokens,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.go(to.clone(), cx))),
                    ),
                ),
            );
        }
        let mounts = |keep: fn(&Mount) -> bool| {
            let from = |mount: &Mount| {
                mount
                    .name
                    .clone()
                    .unwrap_or_else(|| self.short_path(mount.source.as_ref()))
            };
            container
                .mounts
                .iter()
                .filter(|mount| keep(mount))
                .map(|mount| match &mount.name {
                    // On one line, unless the names are too long for that.
                    Some(name) => div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(8.))
                        .child(self.render_use(ResourceKind::Volume, name, &volume_name(name), cx))
                        .child(mono(format!("→ {}", mount.destination)).text_color(tokens.ink3)),
                    None => mono(format!("{} → {}", from(mount), mount.destination)),
                })
                .collect::<Vec<_>>()
        };
        for (label, lines) in [
            ("Volumes", mounts(|mount| mount.name.is_some())),
            ("Folders", mounts(|mount| mount.name.is_none())),
            (
                "Networks",
                container
                    .networks
                    .iter()
                    .map(|name| {
                        let to = self.render_use(ResourceKind::Network, name, name, cx);
                        div().flex().child(to)
                    })
                    .collect(),
            ),
        ] {
            if !lines.is_empty() {
                let lines = value().flex().flex_col().gap(px(4.)).children(lines);
                fields.push(field(label, &tokens).child(lines));
            }
        }
        let read = self
            .loaded
            .as_ref()
            .filter(|loaded| loaded.id == container.id);
        match read.and_then(|loaded| loaded.answer.as_ref()) {
            Some(Ok(details)) => {
                if let Some(policy) = &details.restart_policy {
                    fields.push(field("Restarts", &tokens).child(value().child(policy.clone())));
                }
                if !details.command.is_empty() {
                    let command = mono(details.command.join(" "));
                    fields.push(field("Command", &tokens).child(value().child(command)));
                }
                let names = self.variables(&container.id);
                let here = names
                    .iter()
                    .position(|name| self.cursor.is_at(&Spot::Variable(name.clone())));
                if let Some(index) = here
                    && self.reveal.take()
                {
                    // After the fields so far and the title.
                    self.fields_scroll.scroll_to_item(fields.len() + 1 + index);
                }
                fields.extend(self.render_environment(details, cx));
            }
            Some(Err(error)) => {
                fields.push(div().text_color(tokens.bad).child(match &error.cause {
                    Some(cause) => format!("{}. {cause}", error.message),
                    None => error.message.clone(),
                }))
            }
            None => fields.push(div().text_color(tokens.ink3).child("Reading…")),
        }
        div()
            .id("fields")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.fields_scroll)
            .px(px(12.))
            .pb(px(12.))
            .pt(px(4.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .children(fields)
            .into_any_element()
    }

    /// A link to something that the container uses.
    fn render_use(
        &self,
        kind: ResourceKind,
        key: &str,
        name: &str,
        cx: &Context<'_, Self>,
    ) -> Control {
        let tokens = Tokens::of(cx);
        let here = self.cursor.is_at(&Spot::Uses(kind, key.to_owned()));
        let key = key.to_owned();
        let id = gpui_kit::ElementId::Name(format!("uses-{}-{key}", kind.word()).into());
        tight_ring(link(id, name.to_owned(), cx), here, &tokens)
            .max_w_full()
            .font_family(tokens.mono_font.clone())
            .text_size(tokens.mono_size)
            .on_click(cx.listener(move |this, _, _, cx| this.show_resource(kind, &key, cx)))
    }

    fn render_environment(
        &self,
        details: &ContainerDetails,
        cx: &mut Context<'_, Self>,
    ) -> Vec<Div> {
        let tokens = Tokens::of(cx);
        if details.environment.is_empty() {
            return vec![];
        }
        let revealed = |name: &str| {
            let loaded = self.loaded.as_ref();
            loaded.is_some_and(|loaded| loaded.revealed.contains(name))
        };
        let mut all = details.environment.iter();
        let (eye, label) = if all.all(|variable| revealed(&variable.name)) {
            (IconName::EyeOff, "Hide all values")
        } else {
            (IconName::Eye, "Show all values")
        };
        let mut lines = vec![
            div()
                .pt(px(8.))
                .flex()
                .items_center()
                .justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Environment"))
                .child(
                    tight_ring(
                        icon_button("reveal-all", eye, label, true, cx),
                        self.cursor.is_at(&Spot::Variables),
                        &tokens,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.reveal_all(cx))),
                ),
        ];
        lines.extend(
            details
                .environment
                .iter()
                .enumerate()
                .map(|(index, variable)| {
                    let shown = revealed(&variable.name);
                    let name = variable.name.clone();
                    let (eye, verb) = if shown {
                        (IconName::EyeOff, "Hide")
                    } else {
                        (IconName::Eye, "Show")
                    };
                    let text: SharedString = if shown {
                        variable.value.reveal().to_owned().into()
                    } else {
                        "••••••••".into()
                    };
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .gap_x(px(12.))
                                .child(div().text_color(tokens.ink3).child(variable.name.clone()))
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w_full()
                                        .font_family(tokens.mono_font.clone())
                                        .text_size(tokens.mono_size)
                                        .child(text),
                                ),
                        )
                        .child(
                            tight_ring(
                                icon_button(("reveal", index), eye, verb, true, cx),
                                self.cursor.is_at(&Spot::Variable(variable.name.clone())),
                                &tokens,
                            )
                            .aria_label(format!("{verb} {}", variable.name))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.reveal_variable(&name, cx)),
                            ),
                        )
                }),
        );
        lines
    }
}

pub(super) fn field(label: &'static str, tokens: &Tokens) -> Div {
    div().flex().gap(px(10.)).child(
        div()
            .w(sized(76.))
            .flex_none()
            .text_color(tokens.ink3)
            .child(label),
    )
}

pub(super) fn value() -> Div {
    div().flex_1().min_w_0()
}

/// The start of the long number that Docker names an unnamed volume with.
fn volume_name(name: &str) -> String {
    let is_number = name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit());
    name.chars()
        .take(if is_number { 12 } else { usize::MAX })
        .collect()
}

/// The status in words, with how long it has been so.
fn state(container: &Container) -> String {
    let word = status_word(container.status());
    let ago = container.finished_at.map(when::since);
    match (container.status(), container.exit_code, ago) {
        (ContainerStatus::Stopped, Some(code), Some(ago)) => format!("Exited {code}, {ago} ago"),
        (ContainerStatus::Looping, Some(code), Some(ago)) => {
            format!("{word}, last exit {ago} ago with code {code}")
        }
        (ContainerStatus::Running | ContainerStatus::Unhealthy, ..) => {
            match container.started_at.map(when::since) {
                Some(length) => format!("{word}, up {length}"),
                None => word.to_owned(),
            }
        }
        _ => word.to_owned(),
    }
}
