use engine::{Container, Engine, ProfileState};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, accesskit::Role, base::TestSupportExt,
    component::IconName, div, prelude::FluentBuilder, px,
};

use super::Shell;
use crate::{
    nav::Filter,
    theme::Tokens,
    when,
    widgets::{Control, icon_button, status_mark},
};

impl Shell {
    pub(super) fn render_content(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement + use<> {
        let body = match self.why_nothing() {
            Some((title, text)) => message(title, text, &Tokens::of(cx)),
            None => match self
                .nav
                .active_tab()
                .and_then(|tab| self.container(&tab.id))
            {
                Some(container) => self.render_container(container, cx),
                None => self.render_list_area(window, cx),
            },
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(8.))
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

    fn lost_text(&self) -> String {
        let read = self.snapshot.taken_at.map(when::since).unwrap_or_default();
        format!(
            "Docker in {} stopped answering. Trying again. This list was read {read} ago.",
            self.snapshot.profile
        )
    }

    fn render_lost(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement + use<>> {
        let tokens = Tokens::of(cx);
        matches!(self.snapshot.state, ProfileState::Lost { .. }).then(|| {
            bar("lost", &tokens)
                .aria_label("Docker stopped answering")
                .child(div().flex_1().min_w_0().child(self.lost_text()))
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

    /// A container's tab. Its logs and stats come here too.
    fn render_container(&self, container: &Container, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        div()
            .id("container")
            .flex_1()
            .min_h_0()
            .mb(px(8.))
            .flex()
            .flex_col()
            .rounded(px(9.))
            .border_1()
            .border_color(tokens.line)
            .bg(tokens.pane)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .p(px(12.))
                    .child(status_mark(container.status(), &tokens))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(container.name.clone()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .max_w(px(640.))
                    .child(self.render_fields(container, cx)),
            )
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        if self.nav.open().filter != Filter::All {
            return message(
                "No containers in this project".into(),
                String::new(),
                &tokens,
            );
        }
        let command = format!(
            "docker --context {} compose up -d",
            Engine::docker_context(&self.snapshot.profile)
        );
        let copied = command.clone();
        div()
            .id("empty")
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("No containers in {} yet", self.snapshot.profile)),
            )
            .child(
                div()
                    .text_color(tokens.ink2)
                    .child("Start a Compose project from its folder:"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(tokens.line)
                    .bg(tokens.pane)
                    .font_family(tokens.mono_font.clone())
                    .text_size(tokens.mono_size)
                    .child(command)
                    .child(
                        icon_button("copy-command", IconName::Copy, "Copy command", true, cx)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The list, with the details beside it, or over it in a narrow window.
    fn render_list_area(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(self.render_project_panel(cx))
                    .child(if self.items.is_empty() {
                        self.render_empty(cx)
                    } else {
                        self.render_list(cx)
                    }),
            )
            .children(self.render_details(window, cx))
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
