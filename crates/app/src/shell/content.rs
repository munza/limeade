use engine::{Container, ProfileState};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, accesskit::Role, base::TestSupportExt, component::IconName,
    div, prelude::FluentBuilder, px,
};

use super::Shell;
use crate::{
    theme::Tokens,
    tree,
    widgets::{Control, badge, icon_button, status_mark, status_word},
};

impl Shell {
    pub(super) fn render_content(&self, cx: &mut Context<'_, Self>) -> impl IntoElement + use<> {
        let body = match self.why_nothing() {
            Some((title, text)) => message(title, text, &Tokens::of(cx)),
            None => match self
                .nav
                .active_tab()
                .and_then(|tab| self.container(&tab.id))
            {
                Some(container) => Self::render_container(container, cx),
                None => self.render_list(cx),
            },
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(8.))
            .pb(px(8.))
            .children(self.render_notice(cx))
            .children(self.render_lost(cx))
            .child(body)
    }

    /// Why there is no list to show, if there is none.
    fn why_nothing(&self) -> Option<(String, String)> {
        let profile = &self.snapshot.profile;
        Some(match &self.snapshot.state {
            ProfileState::Connected | ProfileState::Lost { .. } => return None,
            ProfileState::Connecting => (format!("Connecting to {profile}"), String::new()),
            ProfileState::Stopped => (
                format!("{profile} is stopped"),
                format!("Start it with: colima start {profile}"),
            ),
            ProfileState::NoProfile => (
                format!("Colima has no profile named {profile}"),
                format!("Create it with: colima start {profile}"),
            ),
            ProfileState::Unsupported { runtime } => (
                format!("{profile} runs {runtime}"),
                "Only profiles that run Docker can be shown.".into(),
            ),
            ProfileState::ToolMissing => (
                "Colima was not found".into(),
                "Install it, or set its path in ~/.config/colima-gui/config.toml.".into(),
            ),
            ProfileState::Failed(error) => {
                let more = [&error.cause, &error.fix].into_iter().flatten().cloned();
                (error.message.clone(), more.collect::<Vec<_>>().join(". "))
            }
        })
    }

    fn render_lost(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement + use<>> {
        let tokens = Tokens::of(cx);
        matches!(self.snapshot.state, ProfileState::Lost { .. }).then(|| {
            bar("lost", &tokens)
                .aria_label("Docker stopped answering")
                .child(div().flex_1().min_w_0().child(format!(
                    "Docker in {} stopped answering. Trying again. The list may be out of date.",
                    self.snapshot.profile
                )))
                .child(
                    div()
                        .id("try-now")
                        .test_support()
                        .role(Role::Button)
                        .aria_label("Try now")
                        .px(px(10.))
                        .py(px(3.))
                        .rounded(px(7.))
                        .bg(tokens.hover)
                        .child("Try now")
                        .on_click(cx.listener(|this, _, _, _| this.source.retry_now())),
                )
        })
    }

    fn render_notice(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement + use<>> {
        let tokens = Tokens::of(cx);
        self.notice.clone().map(|notice| {
            bar("notice", &tokens)
                .aria_label(notice.clone())
                .child(div().flex_1().min_w_0().child(notice))
                .child(
                    icon_button("close-notice", IconName::Close, "Close", true, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        }),
                    ),
                )
        })
    }

    fn render_list(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let filter = &self.nav.open().filter;
        let shown = self
            .order
            .arrange(&self.projects)
            .into_iter()
            .filter(|project| filter.shows(project.name.as_deref()))
            .collect::<Vec<_>>();
        if shown.is_empty() {
            return message("No containers".into(), String::new(), &tokens);
        }
        let panels: Vec<_> = shown
            .into_iter()
            .map(|project| {
                let rows: Vec<_> = self
                    .snapshot
                    .containers
                    .iter()
                    .filter(|container| container.project == project.name)
                    .map(|container| Self::render_row(container, cx))
                    .collect();
                div()
                    .p(px(4.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(tokens.line)
                    .bg(tokens.pane)
                    .child(
                        div()
                            .h(px(42.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tree::label(project).to_owned()),
                            )
                            .child(badge(
                                format!("{}/{}", project.running, project.total),
                                &tokens,
                            )),
                    )
                    .children(rows)
            })
            .collect();
        div()
            .id("list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(panels)
            .into_any_element()
    }

    fn render_row(container: &Container, cx: &mut Context<'_, Self>) -> impl IntoElement + use<> {
        let tokens = Tokens::of(cx);
        let id = container.id.clone();
        let hover = tokens.hover;
        div()
            .id(gpui_kit::ElementId::Name(
                format!("row-{}", container.id).into(),
            ))
            .test_support()
            .role(Role::Row)
            .aria_label(container.name.clone())
            .h(px(42.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(14.))
            .rounded(px(7.))
            .hover(move |style| style.bg(hover))
            .child(status_mark(container.status(), &tokens))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(container.name.clone()),
            )
            .child(
                div()
                    .text_color(tokens.ink3)
                    .child(status_word(container.status())),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(container) = this.container(&id).cloned() {
                    this.open(&container, cx);
                }
            }))
    }

    fn render_container(container: &Container, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        div()
            .id("container")
            .flex_1()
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
                    .child(status_mark(container.status(), &tokens))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(container.name.clone()),
                    ),
            )
            .child(
                div()
                    .text_color(tokens.ink2)
                    .child(status_word(container.status())),
            )
            .child(
                div()
                    .font_family(tokens.mono_font.clone())
                    .text_size(tokens.mono_size)
                    .text_color(tokens.ink3)
                    .child(container.image.clone()),
            )
            .into_any_element()
    }
}

fn bar(id: &'static str, tokens: &Tokens) -> Control {
    div()
        .id(id)
        .test_support()
        .role(Role::Status)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(7.))
        .rounded(px(9.))
        .bg(tokens.warn_bg)
}

fn message(title: String, text: String, tokens: &Tokens) -> AnyElement {
    div()
        .id("message")
        .test_support()
        .aria_label(title.clone())
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(px(20.))
        .child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .when(!text.is_empty(), |message| {
            message.child(div().max_w(px(460.)).text_color(tokens.ink2).child(text))
        })
        .into_any_element()
}
