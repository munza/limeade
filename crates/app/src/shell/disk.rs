//! What fills the profile's disk, on the page about the profile. Nothing is removed from there.

use engine::{DiskPart, DiskRow, DiskUse, Engine, EngineError, ProfileInfo, ResourceKind};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Task, accesskit::Role, base::TestSupportExt, div,
    prelude::FluentBuilder, px, relative,
};

use super::{
    Shell,
    resources::{count_of, section_name},
    usage::size,
    work::reason,
};
use crate::{
    layout::sized,
    nav::{Filter, Place},
    theme::Tokens,
    widgets::{busy_mark, link},
};

#[derive(Default)]
pub(super) struct Disk {
    answer: Option<Result<DiskUse, EngineError>>,
    reading: Option<Task<()>>,
}

fn label(part: DiskPart) -> &'static str {
    match part {
        DiskPart::Images => "Images",
        DiskPart::Volumes => "Volumes",
        DiskPart::BuildCache => "Build cache",
        DiskPart::Containers => "Containers",
        DiskPart::Other => "Other",
    }
}

fn section(part: DiskPart) -> Option<ResourceKind> {
    match part {
        DiskPart::Images => Some(ResourceKind::Image),
        DiskPart::Volumes => Some(ResourceKind::Volume),
        DiskPart::BuildCache | DiskPart::Containers | DiskPart::Other => None,
    }
}

fn about(row: &DiskRow, disk: &DiskUse) -> String {
    match (row.part, row.removable) {
        // Other images may hold on to some of it.
        (DiskPart::Images, Some(removable)) if removable > 0 => {
            format!("At least {} can be removed", size(removable))
        }
        (_, Some(removable)) if removable > 0 => format!("{} can be removed", size(removable)),
        (DiskPart::Images | DiskPart::Volumes, _) if row.count == 0 => "None".into(),
        (DiskPart::Images, _) => "All in use".into(),
        (DiskPart::Volumes, _) => "All in use or may hold data".into(),
        (DiskPart::BuildCache, _) => "Speeds up image builds".into(),
        (DiskPart::Containers, _) => format!(
            "{}, {} stopped",
            count_of(row.count, "container"),
            disk.stopped_containers
        ),
        (DiskPart::Other, _) if disk.with_linux => {
            "Linux, container logs and Docker’s own files".into()
        }
        (DiskPart::Other, _) => "Container logs and Docker’s own files".into(),
    }
}

impl Shell {
    /// Reads it for the open page. What was read before stays until then.
    pub(super) fn read_disk(&mut self, cx: &mut Context<'_, Self>) {
        let connected = self.is_connected();
        let Some(page) = &mut self.colima else {
            return;
        };
        if !connected {
            page.disk = Disk::default();
            return;
        }
        if page.disk.reading.is_some() {
            return;
        }
        let answer = self.source.backend.disk_use();
        // It ends with the page, so it cannot reach that of another profile.
        page.disk.reading = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.colima {
                    page.disk = Disk {
                        answer: Some(answer),
                        reading: None,
                    };
                    cx.notify();
                }
            });
            if shown.is_err() {
                tracing::debug!("the disk use came after the window closed");
            }
        }));
        cx.notify();
    }

    /// Opens the page at this part.
    pub(super) fn show_disk(&mut self, cx: &mut Context<'_, Self>) {
        self.go(Place::Colima, cx);
        if let Some(page) = &self.colima {
            page.to_disk.set(true);
        }
        cx.notify();
    }

    /// Opens a section with only what can be removed there, of every project.
    pub(super) fn review(&mut self, kind: ResourceKind, cx: &mut Context<'_, Self>) {
        self.unfold_groups(kind);
        self.go(Place::Resources(kind, Filter::Removable), cx);
    }

    pub(super) fn render_disk(
        &self,
        disk: &Disk,
        info: &ProfileInfo,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let all = info.profile.disk >> 30;
        let used = match &disk.answer {
            Some(Ok(answer)) => format!("{} of {all} GB", size(answer.total())),
            _ => format!("{all} GB"),
        };
        let title = div()
            .pt(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Disk"))
            .child(
                div()
                    .id("disk-used")
                    .test_support()
                    .aria_label(format!("Disk, {used}"))
                    .text_color(tokens.ink2)
                    .child(used),
            )
            .child(div().flex_1())
            .when(disk.reading.is_some(), |title| {
                title.child(busy_mark(&tokens))
            })
            .when(disk.reading.is_none() && self.is_connected(), |title| {
                title.child(
                    link("refresh-disk", "Refresh", cx)
                        .on_click(cx.listener(|this, _, _, cx| this.read_disk(cx))),
                )
            });
        let note = |text: String| div().text_color(tokens.ink2).child(text).into_any_element();
        let body = match &disk.answer {
            Some(Ok(answer)) => vec![
                render_bar(answer, &tokens),
                div()
                    .children(
                        answer
                            .rows
                            .iter()
                            .map(|row| self.render_disk_row(row, answer, cx)),
                    )
                    .into_any_element(),
            ],
            Some(Err(error)) => vec![reason(error, &tokens)],
            None if disk.reading.is_some() => vec![note("Docker is counting…".into())],
            None if self.is_stopped() => {
                let name = &info.profile.name;
                vec![note(format!("Start {name} to see what uses it."))]
            }
            None => vec![],
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(title)
            .children(body)
            .into_any_element()
    }

    fn render_disk_row(
        &self,
        row: &DiskRow,
        disk: &DiskUse,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let name = label(row.part);
        let about = about(row, disk);
        let act = match (section(row.part), row.removable) {
            (Some(kind), Some(removable)) if removable > 0 => Some(
                link(("review", kind as usize), "Review", cx)
                    .aria_label(format!(
                        "Review {}",
                        section_name(Some(kind)).to_lowercase()
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| this.review(kind, cx))),
            ),
            _ if row.part == DiskPart::BuildCache && row.size > 0 => {
                let context = Engine::docker_context(&self.snapshot.profile);
                let command = format!("docker --context {context} builder prune");
                Some(
                    link("copy-prune", "Copy command", cx)
                        .aria_label("Copy the command that clears the build cache")
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                        }),
                )
            }
            _ => None,
        };
        div()
            .id(("disk-row", row.part as usize))
            .test_support()
            .aria_label(format!("{name}, {}, {about}", size(row.size)))
            .min_h(sized(42.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(tokens.line)
            .child(
                div()
                    .size(px(9.))
                    .flex_none()
                    .rounded(px(3.))
                    .bg(color(row.part, &tokens)),
            )
            .child(div().w(sized(88.)).flex_none().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(6.))
                    .text_color(tokens.ink3)
                    .child(about),
            )
            .child(
                div()
                    .w(sized(66.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_color(tokens.ink2)
                    .child(size(row.size)),
            )
            .child(
                div()
                    .w(sized(100.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .children(act),
            )
            .into_any_element()
    }
}

fn color(part: DiskPart, tokens: &Tokens) -> gpui_kit::Rgba {
    let strength = match part {
        DiskPart::Images => 1.,
        DiskPart::Volumes => 0.68,
        DiskPart::BuildCache => 0.42,
        DiskPart::Containers => 0.24,
        DiskPart::Other => return tokens.ink3,
    };
    gpui_kit::Rgba {
        a: strength,
        ..tokens.link
    }
}

fn render_bar(disk: &DiskUse, tokens: &Tokens) -> AnyElement {
    let all = disk.disk.max(disk.total()).max(1);
    let parts = disk.rows.iter().filter(|row| row.size > 0).map(|row| {
        div()
            .h_full()
            .flex_none()
            .w(relative(share(row.size, all)))
            .bg(color(row.part, tokens))
    });
    div()
        .id("disk-bar")
        .test_support()
        .role(Role::Image)
        .aria_label("How the disk is divided")
        .h(px(8.))
        .flex()
        .rounded(px(4.))
        .overflow_hidden()
        .bg(tokens.line)
        .children(parts)
        .into_any_element()
}

/// In steps of a thousandth, which is less than a pixel.
fn share(size: u64, all: u64) -> f32 {
    let thousandths = u128::from(size) * 1000 / u128::from(all.max(1));
    f32::from(u16::try_from(thousandths).unwrap_or(1000)) / 1000.
}
