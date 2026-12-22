//! The menu of profiles, and going from one to another.

use engine::{ProfileOverview, ProfileState};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, Rgba,
    SharedString, StatefulInteractiveElement, Styled, Window, accesskit::Role, assets,
    base::TestSupportExt, component::IconName, div, prelude::FluentBuilder, px,
};

use super::{
    Shell,
    dialog::{Dialog, Ring, keep},
};
use crate::{
    layout,
    nav::Place,
    theme::Tokens,
    widgets::{Control, busy_mark, icon},
};

pub(super) const GB: u64 = 1 << 30;

pub(super) struct Menu {
    pub(super) ring: Ring,
}

/// A profile as a line says it.
struct Line {
    text: String,
    /// `None` turns.
    mark: Option<Rgba>,
}

impl Shell {
    pub(super) fn open_menu(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.is_asking() || self.overlay.is_some() {
            return;
        }
        let names = self.profile_names();
        let ring = Ring::new(names.len() + 2, cx);
        let here = names.iter().position(|name| name == self.nav.profile());
        ring.focus(here.unwrap_or_default(), window, cx);
        self.dialog = Some(Dialog::Menu(Menu { ring }));
        self.read_profiles(cx);
        cx.notify();
    }

    /// Colima takes about half a second, and each profile that runs is asked too. So this is read
    /// for the menu and after a change, not all the time.
    pub(super) fn read_profiles(&mut self, cx: &mut Context<'_, Self>) {
        let answer = self.source.backend.profiles();
        self.reading_profiles = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| {
                match answer {
                    Ok(profiles) => this.profiles = profiles,
                    Err(error) => tracing::warn!(%error, "profiles not read"),
                }
                let count = this.profile_names().len() + 2;
                if let Some(Dialog::Menu(menu)) = &mut this.dialog {
                    menu.ring.grow(count, cx);
                }
                cx.notify();
            });
            if shown.is_err() {
                tracing::debug!("the window closed before the profiles were read");
            }
        }));
    }

    /// Colima's, the one that is open, and those that did not get as far as existing.
    pub(super) fn profile_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .profiles
            .iter()
            .map(|known| known.profile.name.clone())
            .collect();
        let others =
            std::iter::once(self.nav.profile()).chain(self.work.keys().map(String::as_str));
        for other in others {
            if !names.iter().any(|name| name == other) {
                names.push(other.to_owned());
            }
        }
        names
    }

    pub(super) fn switch_profile(&mut self, profile: &str, cx: &mut Context<'_, Self>) {
        self.nav.switch_profile(profile);
        self.moved(cx);
    }

    /// Forgets all that belongs to the last profile, and follows the one the user is in now.
    /// Colima's Docker context is not touched.
    pub(super) fn connect(&mut self, cx: &mut Context<'_, Self>) {
        self.source.snapshots = self.source.backend.switch(self.nav.profile());
        self.following = Self::follow_snapshots(&self.source, cx);
        self.busy.clear();
        self.failed.clear();
        self.list_folds.clear();
        self.seen.clear();
        self.selected = None;
        self.loaded = None;
        self.notice = None;
        self.logs.clear();
        self.resources = super::Resources::default();
        self.colima = None;
        self.order = crate::tree::Order::default();
        self.cursor.leave_list();
        self.forget_streams();
        let snapshot = self.source.snapshots.borrow().clone();
        self.show(snapshot, cx);
    }

    fn line_of(&self, name: &str, tokens: &Tokens) -> Line {
        let line = |text: String, mark: Rgba| Line {
            text,
            mark: Some(mark),
        };
        if let Some(work) = self.work.get(name) {
            return match &work.error {
                Some(_) => line(work.job.failed().into(), tokens.bad),
                None => Line {
                    text: work.job.doing().into(),
                    mark: None,
                },
            };
        }
        let known = self
            .profiles
            .iter()
            .find(|known| known.profile.name == name);
        if name == self.snapshot.profile {
            let running = self.running_here();
            let memory = known.map(|known| known.profile.memory);
            let (text, mark) = self.state_line(tokens);
            return match self.snapshot.state {
                ProfileState::Connected => line(running_text(running, memory), mark),
                _ => line(text.into(), mark),
            };
        }
        match known {
            Some(ProfileOverview {
                profile,
                running: Some(running),
            }) => line(running_text(*running, Some(profile.memory)), tokens.run),
            Some(known) if known.profile.is_running() => line("Running".into(), tokens.run),
            Some(known) => line(known.profile.status.clone(), tokens.ink3),
            None => line("Not read yet".into(), tokens.ink3),
        }
    }

    /// As the sidebar counts them.
    pub(super) fn running_here(&self) -> usize {
        self.projects.iter().map(|project| project.running).sum()
    }

    /// The state of the profile in view, in a word or two.
    pub(super) fn state_line(&self, tokens: &Tokens) -> (&'static str, Rgba) {
        match &self.snapshot.state {
            ProfileState::Connected => ("Running", tokens.run),
            ProfileState::Connecting => ("Connecting", tokens.ink3),
            ProfileState::Lost { .. } => ("Not answering", tokens.warn),
            ProfileState::Failed(_) => ("Not connected", tokens.bad),
            ProfileState::Stopped => ("Stopped", tokens.ink3),
            ProfileState::Unsupported { .. } => ("Not supported", tokens.ink3),
            ProfileState::NoProfile => ("No profile", tokens.ink3),
            ProfileState::ToolMissing => ("Not installed", tokens.bad),
        }
    }

    /// The button at the bottom of the sidebar, which opens the menu.
    pub(super) fn render_profile(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let hover = tokens.hover;
        let profile = self.nav.profile();
        let (word, mark) = match self.work.get(profile) {
            Some(work) if work.error.is_some() => (work.job.failed(), Some(tokens.bad)),
            Some(work) => (work.job.doing(), None),
            None => {
                let (word, mark) = self.state_line(&tokens);
                (word, Some(mark))
            }
        };
        div()
            .flex_none()
            .border_t_1()
            .border_color(tokens.line)
            .p(px(8.))
            .child(
                div()
                    .id("profile")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(format!("Colima {profile}, {word}"))
                    .p(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded(px(7.))
                    .hover(move |style| style.bg(hover))
                    .child(dot(mark, &tokens))
                    .child(div().text_color(tokens.ink2).child("Colima"))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child(profile.to_owned()),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .text_size(tokens.label_size())
                            .text_color(tokens.ink3)
                            .child(word),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(tokens.ink3)
                            .child(icon(IconName::ChevronsUpDown)),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.open_menu(window, cx))),
            )
            .into_any_element()
    }

    pub(super) fn render_menu(
        &self,
        menu: &Menu,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        menu.ring.clear();
        let here = self.nav.profile();
        let names = self.profile_names();
        let count = names.len();
        let profiles = names.into_iter().enumerate().map(|(index, name)| {
            let line = self.line_of(&name, &tokens);
            let on = name == here;
            let row = row(
                ("menu-profile", index),
                format!("{name}, {}", line.text),
                &tokens,
            )
            .child(dot(line.mark, &tokens))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(name.clone()))
                    .child(
                        div()
                            .text_size(tokens.label_size())
                            .text_color(tokens.ink3)
                            .child(line.text),
                    ),
            )
            .when(on, |row| row.child(icon(IconName::Check)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_dialog(window, cx);
                this.switch_profile(&name, cx);
            }));
            menu.ring.place(index, row, window, &tokens)
        });
        let profiles: Vec<_> = profiles.collect();
        let new = row(("menu", 0), "New profile", &tokens)
            .child(icon(IconName::Plus))
            .child("New profile")
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                this.ask_new_profile(window, cx);
            }));
        let settings = format!("Settings for {here}");
        let page = row(("menu", 1), settings.clone(), &tokens)
            .child(icon(assets::IconName::Mountain))
            .child(div().min_w_0().truncate().child(settings))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                this.go(Place::Colima, cx);
            }));
        let width = if self.saved.sidebar_hidden {
            layout::SIDEBAR
        } else {
            self.sidebar_width(window)
        };
        div()
            .id("menu-back")
            .occlude()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
            )
            .child(
                keep(div().id("menu"))
                    .key_context("Question")
                    .test_support()
                    .role(Role::Menu)
                    .aria_label("Colima profiles")
                    .absolute()
                    .left(px(8.))
                    .bottom(px(58.))
                    .w(px(width - 16.))
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .p(px(5.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(tokens.line)
                    .bg(tokens.pane)
                    .shadow_lg()
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(tokens.label_size())
                            .text_color(tokens.ink3)
                            .child("Colima profiles"),
                    )
                    .children(profiles)
                    .child(div().h(px(1.)).my(px(5.)).bg(tokens.line))
                    .child(menu.ring.place(count, new, window, &tokens))
                    .child(menu.ring.place(count + 1, page, window, &tokens)),
            )
            .into_any_element()
    }
}

fn running_text(running: usize, memory: Option<u64>) -> String {
    match memory.map(|memory| memory / GB) {
        Some(memory) if memory > 0 => format!("{running} running, {memory} GB"),
        _ => format!("{running} running"),
    }
}

/// Thin and empty for a profile that does not run, as for a container.
fn dot(mark: Option<Rgba>, tokens: &Tokens) -> AnyElement {
    let ring = div().size(px(9.)).flex_none().rounded_full();
    match mark {
        Some(mark) if mark == tokens.ink3 => ring.border(px(1.5)).border_color(mark),
        Some(mark) => ring.bg(mark),
        None => return busy_mark(tokens),
    }
    .into_any_element()
}

fn row(id: (&'static str, usize), label: impl Into<SharedString>, tokens: &Tokens) -> Control {
    let hover = tokens.hover;
    div()
        .id(id)
        .test_support()
        .role(Role::MenuItem)
        .aria_label(label)
        .px(px(8.))
        .py(px(5.))
        .flex()
        .items_center()
        .gap(px(9.))
        .rounded(px(7.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .hover(move |style| style.bg(hover))
}
