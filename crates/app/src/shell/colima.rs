//! The page about the profile itself: its state, sizes and end.

use std::cell::Cell;

use engine::{EngineError, ProfileInfo, ProfileState, Sizes};
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled, component::IconName, div, prelude::FluentBuilder, px,
};

use super::{
    Shell,
    asking::Wanted,
    disk::Disk,
    menu::GB,
    work::{heading, page, reason},
};
use crate::{
    layout::sized,
    theme::Tokens,
    widgets::{Control, button, icon_button},
};

pub(super) struct ColimaPage {
    profile: String,
    info: Option<Result<ProfileInfo, EngineError>>,
    /// Only the sizes that differ from what the machine has.
    wanted: Sizes,
    /// The user changed something that is not saved.
    pub(super) touched: bool,
    /// Why the sizes were not saved.
    error: Option<EngineError>,
    pub(super) disk: Disk,
    scroll: ScrollHandle,
    /// The next time it is drawn, the disk comes into view.
    pub(super) to_disk: Cell<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Size {
    Cpus,
    Memory,
    Disk,
}

impl Size {
    pub(super) const ALL: [Self; 3] = [Self::Cpus, Self::Memory, Self::Disk];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Cpus => "CPUs",
            Self::Memory => "Memory",
            Self::Disk => "Disk, can only grow later",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Self::Cpus => "CPUs",
            Self::Memory => "memory",
            Self::Disk => "disk",
        }
    }

    pub(super) fn text(self, value: u32) -> String {
        match self {
            Self::Cpus => value.to_string(),
            Self::Memory | Self::Disk => format!("{value} GB"),
        }
    }

    /// The most that makes sense. Only the number of CPUs has an end that is known here.
    fn most(self) -> u32 {
        let cpus = || std::thread::available_parallelism().map_or(64, |cpus| cpus.get());
        match self {
            Self::Cpus => u32::try_from(cpus()).unwrap_or(64),
            Self::Memory => 1_024,
            Self::Disk => 16_384,
        }
    }

    /// One press more or less.
    pub(super) fn step(self, value: u32, by: i64, least: u32) -> u32 {
        let by = if self == Self::Disk { by * 10 } else { by };
        let new = (i64::from(value) + by).clamp(least.into(), self.most().max(least).into());
        u32::try_from(new).unwrap_or(value)
    }

    fn of(self, sizes: &mut Sizes) -> &mut Option<u32> {
        match self {
            Self::Cpus => &mut sizes.cpus,
            Self::Memory => &mut sizes.memory,
            Self::Disk => &mut sizes.disk,
        }
    }

    fn now(self, info: &ProfileInfo) -> u32 {
        let gb = |bytes: u64| u32::try_from(bytes / GB).unwrap_or(u32::MAX);
        match self {
            Self::Cpus => info.profile.cpus,
            Self::Memory => gb(info.profile.memory),
            Self::Disk => gb(info.profile.disk),
        }
    }
}

/// The buttons for less and more.
pub(super) fn stepper(
    size: Size,
    value: u32,
    least: u32,
    less: impl Fn(&mut Shell, &mut Context<'_, Shell>) + 'static,
    more: impl Fn(&mut Shell, &mut Context<'_, Shell>) + 'static,
    cx: &mut Context<'_, Shell>,
) -> [Control; 2] {
    let one =
        |id: &'static str, icon: IconName, word: &str, on: bool, cx: &mut Context<'_, Shell>| {
            let label = format!("{word} {}", size.short());
            icon_button((id, size as usize), icon, label, on, cx)
                .border_1()
                .border_color(Tokens::of(cx).line)
        };
    [
        one("less", IconName::Minus, "Less", value > least, cx)
            .on_click(cx.listener(move |this, _, _, cx| less(this, cx))),
        one("more", IconName::Plus, "More", value < size.most(), cx)
            .on_click(cx.listener(move |this, _, _, cx| more(this, cx))),
    ]
}

impl ColimaPage {
    fn info(&self) -> Option<&ProfileInfo> {
        self.info.as_ref()?.as_ref().ok()
    }

    /// What a restart passes on. A size that was put back has to say so, or the one that waits
    /// would still be used.
    fn to_apply(&self) -> Sizes {
        let mut sizes = self.wanted;
        if let Some(info) = self.info() {
            let mut waiting = info.waiting;
            for size in Size::ALL {
                if size.of(&mut waiting).is_some() && size.of(&mut sizes).is_none() {
                    *size.of(&mut sizes) = Some(size.now(info));
                }
            }
        }
        sizes
    }
}

impl Shell {
    pub(super) fn is_stopped(&self) -> bool {
        matches!(
            self.snapshot.state,
            ProfileState::Stopped | ProfileState::NoProfile
        )
    }

    /// Reads what the page shows, if it is open.
    pub(super) fn read_colima(&mut self, cx: &mut Context<'_, Self>) {
        if !self.nav.is_at_colima() {
            self.colima = None;
            return;
        }
        let profile = self.nav.profile().to_owned();
        if self
            .colima
            .as_ref()
            .is_none_or(|page| page.profile != profile)
        {
            self.colima = Some(ColimaPage {
                profile: profile.clone(),
                info: None,
                wanted: Sizes::default(),
                touched: false,
                error: None,
                disk: Disk::default(),
                scroll: ScrollHandle::new(),
                to_disk: Cell::default(),
            });
            self.read_disk(cx);
        }
        let answer = self.source.backend.profile(&profile);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.colima
                    && page.profile == profile
                {
                    if let Ok(info) = &answer
                        && !page.touched
                    {
                        page.wanted = info.waiting;
                    }
                    page.info = Some(answer);
                    cx.notify();
                }
            });
            if shown.is_err() {
                tracing::debug!("the window closed before its settings were read");
            }
        })
        .detach();
    }

    /// Opens or closes the page's data with the page.
    pub(super) fn sync_colima(&mut self, cx: &mut Context<'_, Self>) {
        if self.nav.is_at_colima() != self.colima.is_some() {
            self.read_colima(cx);
        }
    }

    fn step_size(&mut self, size: Size, by: i64, cx: &mut Context<'_, Self>) {
        if let Some(page) = &mut self.colima
            && let Some(now) = page.info().map(|info| size.now(info))
        {
            let least = if size == Size::Disk { now } else { 1 };
            let wanted = size.of(&mut page.wanted);
            let new = size.step(wanted.unwrap_or(now), by, least);
            *wanted = (new != now).then_some(new);
            page.touched = true;
            page.error = None;
            cx.notify();
        }
    }

    fn save_sizes(&mut self, sizes: Sizes, cx: &mut Context<'_, Self>) {
        let Some(page) = &mut self.colima else {
            return;
        };
        page.wanted = sizes;
        let profile = page.profile.clone();
        let answer = self.source.backend.save_sizes(&profile, sizes);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.colima
                    && page.profile == profile
                {
                    page.touched = answer.is_err();
                    page.error = answer.err();
                    this.read_colima(cx);
                    cx.notify();
                }
            });
            if shown.is_err() {
                tracing::debug!("the window closed before the sizes were saved");
            }
        })
        .detach();
        cx.notify();
    }

    /// First what was changed here, then what waits for the next start.
    fn discard_sizes(&mut self, cx: &mut Context<'_, Self>) {
        let Some(page) = &mut self.colima else {
            return;
        };
        page.error = None;
        let waiting = page.info().map(|info| info.waiting).unwrap_or_default();
        if page.wanted == waiting {
            self.save_sizes(Sizes::default(), cx);
        } else {
            page.wanted = waiting;
            page.touched = false;
            cx.notify();
        }
    }

    pub(super) fn start_button(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let profile = self.nav.profile().to_owned();
        button("start-profile", format!("Start {profile}"), true, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.start_profile(&profile, Sizes::default(), false, cx);
            }))
            .into_any_element()
    }

    pub(super) fn ask_button(
        id: &'static str,
        label: impl Into<gpui_kit::SharedString>,
        enabled: bool,
        wanted: Wanted,
        cx: &mut Context<'_, Self>,
    ) -> Control {
        button(id, label, enabled, cx).when(enabled, |button| {
            button.on_click(cx.listener(move |this, _, window, cx| {
                this.ask_profile(wanted, window, cx);
            }))
        })
    }

    pub(super) fn render_colima(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let profile = self.nav.profile();
        let (word, _) = self.state_line(&tokens);
        let title = match self.snapshot.state {
            ProfileState::Connected => format!("{profile} is running"),
            ProfileState::Stopped => format!("{profile} is stopped"),
            _ => profile.to_owned(),
        };
        let up = self.running_here();
        let about = match self.snapshot.state {
            ProfileState::Connected if up == 1 => "Colima profile. 1 container running.".into(),
            ProfileState::Connected => format!("Colima profile. {up} containers running."),
            ProfileState::Stopped => "Colima profile. Containers and volumes are kept.".into(),
            _ => format!("Colima profile. {word}."),
        };
        let buttons: Vec<AnyElement> = if self.snapshot.state == ProfileState::ToolMissing {
            vec![]
        } else if self.is_stopped() {
            vec![self.start_button(cx)]
        } else {
            let restart = Wanted::Restart(Sizes::default());
            [
                ("restart", "Restart", restart),
                ("stop", "Stop", Wanted::Stop),
            ]
            .map(|(id, label, wanted)| {
                Self::ask_button(id, label, true, wanted, cx).into_any_element()
            })
            .into()
        };
        let rest: Vec<AnyElement> = match self.colima.as_ref().and_then(|page| page.info.as_ref()) {
            None => vec![note("Reading its settings…", &tokens).into_any_element()],
            Some(Err(error)) => vec![reason(error, &tokens)],
            Some(Ok(info)) => self.render_settings(info, cx),
        };
        page("colima", title.clone(), &tokens)
            .when_some(self.colima.as_ref(), |view, page| {
                view.track_scroll(&page.scroll)
            })
            .child(heading(title))
            .child(note(about, &tokens))
            .child(div().flex().gap(px(8.)).children(buttons))
            .children(rest)
            .into_any_element()
    }

    fn render_settings(&self, info: &ProfileInfo, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let tokens = Tokens::of(cx);
        let Some(page) = &self.colima else {
            return vec![];
        };
        let mut rows = Vec::new();
        for size in Size::ALL {
            let now = size.now(info);
            let mut wanted = page.wanted;
            let value = size.of(&mut wanted).unwrap_or(now);
            let least = if size == Size::Disk { now } else { 1 };
            let step = move |by: i64| {
                move |this: &mut Self, cx: &mut Context<'_, Self>| this.step_size(size, by, cx)
            };
            let [less, more] = stepper(size, value, least, step(-1), step(1), cx);
            rows.push(
                setting(
                    if size == Size::Disk {
                        "Disk, can only grow"
                    } else {
                        size.label()
                    },
                    &tokens,
                )
                .when(value != now, |row| {
                    row.child(note(format!("now {}", size.text(now)), &tokens))
                })
                .child(less)
                .child(
                    div()
                        .w(sized(70.))
                        .flex()
                        .justify_center()
                        .child(size.text(value)),
                )
                .child(more)
                .into_any_element(),
            );
        }
        let processor = match info.profile.arch.as_str() {
            "aarch64" => "Apple silicon",
            "x86_64" => "Intel, emulated",
            other => other,
        };
        rows.push(
            setting("Processor, cannot change", &tokens)
                .child(processor.to_owned())
                .into_any_element(),
        );
        if let Some(socket) = &info.socket {
            rows.push(
                setting("Socket", &tokens)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(tokens.mono_font.clone())
                            .text_size(tokens.mono_size)
                            .text_color(tokens.ink2)
                            .child(self.short_path(socket)),
                    )
                    .into_any_element(),
            );
        }
        let mut parts = vec![
            div()
                .border_t_1()
                .border_color(tokens.line)
                .children(rows)
                .into_any_element(),
        ];
        parts.extend(page.error.as_ref().map(|error| reason(error, &tokens)));
        parts.extend(self.render_size_buttons(page, info, cx));
        if page.to_disk.take() {
            // After the title, the text and the buttons.
            page.scroll.scroll_to_item(3 + parts.len());
        }
        parts.push(self.render_disk(&page.disk, info, cx));
        parts.push(
            div()
                .pt(px(8.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Delete profile")
                .into_any_element(),
        );
        let about = if info.is_only {
            "This is the only profile, so it cannot be deleted."
        } else {
            "Deletes this virtual machine. You choose whether its data goes too."
        };
        let delete = Wanted::Delete { data: false };
        let label = format!("Delete {}", info.profile.name);
        parts.push(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex_1().child(note(about, &tokens)))
                .child(Self::ask_button(
                    "delete-profile",
                    label,
                    !info.is_only,
                    delete,
                    cx,
                ))
                .into_any_element(),
        );
        parts
    }

    fn render_size_buttons(
        &self,
        page: &ColimaPage,
        info: &ProfileInfo,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let tokens = Tokens::of(cx);
        let changed = page.wanted != info.waiting;
        if !changed && info.waiting.is_empty() {
            return None;
        }
        let main = if !self.is_stopped() && !page.wanted.is_empty() {
            let restart = Wanted::Restart(page.to_apply());
            Some(Self::ask_button(
                "apply",
                "Restart to apply",
                true,
                restart,
                cx,
            ))
        } else {
            let wanted = page.wanted;
            changed.then(|| {
                button("save", "Save", true, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.save_sizes(wanted, cx)))
            })
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .children(main)
                .child(
                    button("discard", "Discard", true, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.discard_sizes(cx))),
                )
                .when(!changed, |row| {
                    row.child(note("Saved for the next start.", &tokens))
                })
                .into_any_element(),
        )
    }
}

fn setting(label: &'static str, tokens: &Tokens) -> Div {
    div()
        .min_h(sized(42.))
        .flex()
        .items_center()
        .gap(px(6.))
        .border_b_1()
        .border_color(tokens.line)
        .child(div().flex_1().flex_shrink_0().child(label))
}

fn note(text: impl Into<gpui_kit::SharedString>, tokens: &Tokens) -> Div {
    div().text_color(tokens.ink2).child(text.into())
}
