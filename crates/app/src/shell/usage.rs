//! CPU and memory of the containers in view.

use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

use engine::{Container, ContainerState, Loop, Reading, Stats};
use gpui_kit::{
    AnyElement, BackgroundExecutor, Context, IntoElement, ParentElement, Styled, Task, canvas, div,
    point, px,
};
use time::OffsetDateTime;

use super::Shell;
use crate::{list::Item, nav::Filter, theme::Tokens};

/// What a chart shows.
const HISTORY: Duration = Duration::from_secs(60);
/// Older numbers say nothing about now. Longer than between two polls.
const FRESH: Duration = Duration::from_secs(15);
/// The window is drawn again once a second, not for every container's reading.
const DRAW_EVERY: Duration = Duration::from_secs(1);
/// Scrolling past a row does not open a stream for it.
const SETTLE: Duration = Duration::from_millis(200);

pub(super) struct Usage {
    clock: BackgroundExecutor,
    history: BTreeMap<String, VecDeque<(Instant, Stats)>>,
    /// The containers that are read, each with the start of its run: a new run needs a new stream.
    asked: Vec<(String, Option<OffsetDateTime>)>,
    reading: Option<Task<()>>,
    settling: Option<Task<()>>,
    /// The window is covered, minimized or on another space.
    pub(super) unseen: bool,
}

impl Usage {
    pub(super) fn new(visible: bool, clock: BackgroundExecutor) -> Self {
        Self {
            clock,
            history: BTreeMap::new(),
            asked: vec![],
            reading: None,
            settling: None,
            unseen: !visible,
        }
    }

    fn add(&mut self, readings: Vec<Reading>) {
        let now = self.clock.now();
        for Reading { id, stats } in readings {
            let history = self.history.entry(id).or_default();
            history.push_back((now, stats));
            while history.front().is_some_and(|(at, _)| now - *at > HISTORY) {
                history.pop_front();
            }
        }
    }

    pub(super) fn latest(&self, id: &str) -> Option<Stats> {
        let (at, stats) = self.history.get(id)?.back()?;
        (self.clock.now() - *at < FRESH).then_some(*stats)
    }
}

impl Shell {
    /// Reads the containers in view once they stay in view.
    pub(super) fn usage_soon(&mut self, cx: &mut Context<'_, Self>) {
        self.usage.settling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if this.update(cx, |this, cx| this.sync_usage(cx)).is_err() {
                tracing::debug!("the window closed before its first numbers");
            }
        }));
    }

    /// The streams ended with the connection, so the next look has to open new ones.
    pub(super) fn forget_streams(&mut self) {
        self.usage.asked.clear();
        self.usage.reading = None;
    }

    fn sync_usage(&mut self, cx: &mut Context<'_, Self>) {
        let running = |container: &&Container| container.state == ContainerState::Running;
        let mut wanted: Vec<_> = if self.is_connected() && !self.usage.unseen {
            let seen = self.in_view().into_iter().filter(running);
            seen.map(|container| (container.id.clone(), container.started_at))
                .collect()
        } else {
            vec![]
        };
        wanted.sort();
        wanted.dedup();
        if wanted == self.usage.asked {
            return;
        }
        let containers = &self.snapshot.containers;
        self.usage
            .history
            .retain(|id, _| containers.iter().any(|c| c.id == *id && running(&c)));
        self.usage.asked.clone_from(&wanted);
        // The old streams close here, before the new ones open.
        self.usage.reading = None;
        if wanted.is_empty() {
            return;
        }
        let ids = wanted.into_iter().map(|(id, _)| id).collect();
        let mut readings = self.source.backend.stats(ids);
        self.usage.reading = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = readings.recv().await {
                let mut batch = vec![first];
                while let Ok(next) = readings.try_recv() {
                    batch.push(next);
                }
                let shown = this.update(cx, |this, cx| {
                    this.usage.add(batch);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(DRAW_EVERY).await;
            }
        }));
    }

    /// The containers whose numbers can be seen: a project's line shows the sum of its own.
    fn in_view(&self) -> Vec<&Container> {
        if !self.shows_list() {
            return vec![];
        }
        if self.section().is_some() {
            // Only the panel of a single project shows them there.
            let filter = &self.nav.open().filter;
            let all = self.snapshot.containers.iter();
            return all
                .filter(|c| *filter != Filter::All && filter.shows(c.project.as_deref()))
                .collect();
        }
        if let Some(tab) = self.nav.active_tab() {
            let shown = self.panes(&tab.id).shows(super::panes::Pane::Stats);
            return self
                .container(&tab.id)
                .filter(|_| shown)
                .into_iter()
                .collect();
        }
        let selected = self
            .selected
            .as_ref()
            .and_then(|selected| self.container(&selected.id));
        let from = self.list.logical_scroll_top().item_ix;
        let lines = (from..self.items.len())
            .take_while(|index| self.list.item_is_below_viewport(*index) != Some(true));
        let lines = lines.filter_map(|index| self.items.get(index));
        let all = &self.snapshot.containers;
        let mut seen: Vec<&Container> = selected.into_iter().collect();
        for line in lines {
            match line {
                Item::Titles
                | Item::GroupTitles(_)
                | Item::Group { .. }
                | Item::Resource { .. } => {}
                Item::Header { project, .. } => {
                    seen.extend(all.iter().filter(|container| container.project == *project));
                }
                Item::Container { id, .. } => seen.extend(self.container(id)),
            }
        }
        // The panel above a single project shows its sum too.
        if self.nav.open().filter != Filter::All {
            let filter = &self.nav.open().filter;
            seen.extend(all.iter().filter(|c| filter.shows(c.project.as_deref())));
        }
        seen
    }

    /// CPU and memory as text, summed. `None` when no container was read.
    pub(super) fn usage_of<'a>(
        &self,
        containers: impl IntoIterator<Item = &'a Container>,
    ) -> Option<(String, String)> {
        let running = containers
            .into_iter()
            .filter(|container| container.state == ContainerState::Running);
        let read: Vec<_> = running.filter_map(|c| self.usage.latest(&c.id)).collect();
        (!read.is_empty()).then(|| {
            let cpu = read.iter().map(|stats| stats.cpu_percent).sum();
            (
                percent(cpu),
                size(read.iter().map(|stats| stats.memory).sum()),
            )
        })
    }

    pub(super) fn render_stats(&self, container: &Container, tokens: &Tokens) -> AnyElement {
        let note = |text: &'static str| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(12.))
                .text_color(tokens.ink3)
                .child(text)
                .into_any_element()
        };
        if container.looping == Loop::Yes || container.state == ContainerState::Restarting {
            return note("It exits too soon to measure");
        }
        if container.state != ContainerState::Running {
            return note("Start it to see CPU and memory");
        }
        let (Some(now), Some(history)) = (
            self.usage.latest(&container.id),
            self.usage.history.get(&container.id),
        ) else {
            return note("Measuring…");
        };
        let points = |value: fn(&Stats) -> f32| -> Vec<(f32, f32)> {
            let whole = HISTORY.as_secs_f32();
            let end = self.usage.clock.now();
            let points = history.iter();
            points
                .map(|(at, stats)| (1. - (end - *at).as_secs_f32() / whole, value(stats)))
                .collect()
        };
        let memory = format!("{} of {}", size(now.memory), size(now.memory_limit));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(12.))
            .child(chart(
                "CPU",
                percent(now.cpu_percent),
                points(cpu),
                1.,
                tokens,
            ))
            .child(chart("Memory", memory, points(megabytes), 1., tokens))
            .into_any_element()
    }
}

#[expect(clippy::cast_possible_truncation, reason = "a chart has fewer steps")]
fn cpu(stats: &Stats) -> f32 {
    stats.cpu_percent as f32
}

#[expect(clippy::cast_precision_loss, reason = "a chart has fewer steps")]
fn megabytes(stats: &Stats) -> f32 {
    (stats.memory >> 10) as f32 / 1024.
}

/// `points` run from 0 at the left to 1 at the right. The top is a quarter over the highest one.
fn chart(
    name: &'static str,
    now: String,
    points: Vec<(f32, f32)>,
    least: f32,
    tokens: &Tokens,
) -> impl IntoElement + use<> {
    let line = tokens.link;
    let top = points.iter().map(|(_, value)| *value).fold(least, f32::max) * 1.25;
    let draw = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |(x, value): (f32, f32)| {
                point(
                    bounds.left() + bounds.size.width * x.max(0.),
                    bounds.bottom() - bounds.size.height * (value / top),
                )
            };
            let (Some(first), Some(last)) = (points.first(), points.last()) else {
                return;
            };
            let mut area = gpui_kit::PathBuilder::fill();
            let mut edge = gpui_kit::PathBuilder::stroke(px(1.5));
            area.move_to(point(at(*first).x, bounds.bottom()));
            edge.move_to(at(*first));
            for next in &points {
                area.line_to(at(*next));
                edge.line_to(at(*next));
            }
            area.line_to(point(at(*last).x, bounds.bottom()));
            area.close();
            // One point makes no line, and that is not worth a word.
            if let (Ok(area), Ok(edge)) = (area.build(), edge.build()) {
                window.paint_path(area, line.opacity(0.13));
                window.paint_path(edge, line);
            }
        },
    );
    div()
        .flex_1()
        .min_h(px(40.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .justify_between()
                .child(div().text_color(tokens.ink2).child(name))
                .child(now),
        )
        .child(draw.flex_1().w_full())
}

fn percent(cpu: f64) -> String {
    format!("{cpu:.1}%")
}

pub(super) fn size(bytes: u64) -> String {
    let megabytes = bytes >> 20;
    if megabytes < 1000 {
        return format!("{megabytes} MB");
    }
    let tenths = (bytes * 10) >> 30;
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// Columns of the list.
pub(super) const CPU: f32 = 52.;
pub(super) const MEMORY: f32 = 60.;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_sizes_in_few_letters() {
        assert_eq!(size(210 << 20), "210 MB");
        assert_eq!(size(8 << 30), "8.0 GB");
        assert_eq!(size(1_100 << 20), "1.0 GB");
        assert_eq!(percent(12.345), "12.3%");
    }
}
