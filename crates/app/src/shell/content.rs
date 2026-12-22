use engine::{Engine, ProfileState, Project, Sizes};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, accesskit::Role, base::TestSupportExt,
    component::IconName, div, prelude::FluentBuilder, px,
};

use super::{Shell, asking::Wanted};
use crate::{
    layout::sized,
    nav::{Filter, Place},
    theme::Tokens,
    when,
    widgets::{Control, button, icon_button},
};

impl Shell {
    pub(super) fn render_content(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement + use<> {
        let body = match self.why_nothing() {
            _ if let Some(work) = self.work_in_view() => self.render_work(work, cx),
            _ if self.nav.is_at_colima() => self.render_colima(cx),
            Some((title, text)) => message(title, text, self.ways_on(cx), &Tokens::of(cx)),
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
            .children(self.render_lost(cx).filter(|_| self.shows_list()))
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
                "Its containers and volumes are kept.".into(),
            ),
            ProfileState::NoProfile => (
                format!("Colima has no profile named {profile}"),
                match profile.as_str() {
                    "default" => "Starting it creates it, with 2 CPUs, 2 GB of memory and a disk of up to 100 GB.".into(),
                    _ => "Choose another one in the menu, or create a new one.".into(),
                },
            ),
            ProfileState::Unsupported { runtime } => (
                format!("{profile} runs {runtime}"),
                "Only profiles that run Docker can be shown.".into(),
            ),
            ProfileState::ToolMissing => ("Colima was not found".into(), "Looking for it…".into()),
            ProfileState::Failed(error) => {
                let more = [&error.cause, &error.fix].into_iter().flatten().cloned();
                (error.message.clone(), more.collect::<Vec<_>>().join(". "))
            }
        })
    }

    /// What can be done when there is nothing to show.
    fn ways_on(&self, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let settings = |cx: &mut Context<'_, Self>| {
            button("open-settings", "Settings", true, cx)
                .on_click(cx.listener(|this, _, _, cx| this.go(Place::Colima, cx)))
                .into_any_element()
        };
        match &self.snapshot.state {
            ProfileState::Stopped => vec![self.start_button(cx), settings(cx)],
            ProfileState::NoProfile if self.nav.profile() == "default" => {
                vec![self.start_button(cx)]
            }
            ProfileState::NoProfile => vec![
                button("new-profile", "New profile", true, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.ask_new_profile(window, cx)))
                    .into_any_element(),
            ],
            ProfileState::Failed(_) => vec![
                button("try-now", "Try now", true, cx)
                    .on_click(cx.listener(|this, _, _, _| this.source.backend.retry_now()))
                    .into_any_element(),
                settings(cx),
            ],
            ProfileState::Unsupported { .. } => vec![settings(cx)],
            _ => vec![],
        }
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
                    button("try-now", "Try now", true, cx)
                        .on_click(cx.listener(|this, _, _, _| this.source.backend.retry_now())),
                )
                .child(Self::ask_button(
                    "restart-lost",
                    format!("Restart {}", self.snapshot.profile),
                    true,
                    Wanted::Restart(Sizes::default()),
                    cx,
                ))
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

    fn render_empty(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        if let Some(kind) = self.section() {
            let (title, text) = self.why_no_resources(kind);
            return message(title, text, vec![], &tokens);
        }
        if self.nav.open().filter != Filter::All {
            let down = |project: &&Project| self.can_be_forgotten(project);
            let project = self.current_project().filter(down);
            if let Some(project) = project {
                return message(
                    format!("{} is down", crate::tree::label(project)),
                    if self.can_go_up(project) {
                        "Its volumes are kept. Compose up creates its containers again.".into()
                    } else {
                        "Its volumes are kept.".into()
                    },
                    vec![],
                    &tokens,
                );
            }
            return message(
                "No containers in this project".into(),
                String::new(),
                vec![],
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
                    .text_size(sized(16.))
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
                    .children(self.render_output(cx))
                    .children(self.render_review(cx))
                    .children(self.render_top_titles(window, cx))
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

fn message(title: String, text: String, buttons: Vec<AnyElement>, tokens: &Tokens) -> AnyElement {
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
                .text_size(sized(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .when(!text.is_empty(), |message| {
            message.child(div().max_w(px(460.)).text_color(tokens.ink2).child(text))
        })
        .when(!buttons.is_empty(), |message| {
            message.child(div().pt(px(8.)).flex().gap(px(8.)).children(buttons))
        })
        .into_any_element()
}
