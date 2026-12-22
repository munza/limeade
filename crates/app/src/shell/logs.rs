//! The log of an open tab.

use std::ops::Range;

use engine::{EngineError, LogUpdate};
use gpui_kit::{
    AnyElement, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, FollowMode,
    FontWeight, HighlightStyle, Hsla, InteractiveElement, IntoElement, ListAlignment, ListState,
    MouseButton, ParentElement, StatefulInteractiveElement, Styled, StyledText, Subscription, Task,
    Window,
    accesskit::Role,
    base::TestSupportExt,
    component::{
        IconName, Sizable,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement,
    },
    div, list,
    prelude::FluentBuilder,
    px, rgb,
};
use tokio::sync::mpsc;

use super::Shell;
use crate::{
    actions::{FilterLogs, FollowLogs, labelled},
    log::{Book, Entry, Ink, Line, Look},
    theme::Tokens,
    when,
    widgets::icon_button,
};

/// How far one press of an arrow key goes.
const STEP: f32 = 60.;

pub(super) struct LogPane {
    book: Book,
    list: ListState,
    filter: Entity<InputState>,
    /// The first and the last selected line, by number. The first stays while the mouse moves.
    selected: Option<(usize, usize)>,
    /// Docker was away, so this has to be read again.
    pub(super) stale: bool,
    failed: Option<EngineError>,
    _reading: Task<()>,
    _typing: Subscription,
}

impl LogPane {
    fn selected(&self) -> Option<Range<usize>> {
        let (from, to) = self.selected?;
        Some(from.min(to)..from.max(to) + 1)
    }

    fn is_typing(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.filter.read(cx).focus_handle(cx).is_focused(window)
    }

    fn focus(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.filter.read(cx).focus_handle(cx)
    }
}

impl Shell {
    /// After the font changed.
    pub(super) fn remeasure_logs(&self) {
        for pane in self.logs.values() {
            pane.list.remeasure();
        }
    }

    /// Opens the log of the tab in view, and closes those of tabs that are gone.
    pub(super) fn sync_logs(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let tabs = &self.nav.open().tabs;
        self.logs
            .retain(|id, _| tabs.iter().any(|tab| tab.id == *id));
        self.panes
            .retain(|id, _| tabs.iter().any(|tab| tab.id == *id));
        let Some(id) = self.log_in_view().map(str::to_owned) else {
            return;
        };
        if self.container(&id).is_none() || !self.is_connected() {
            return;
        }
        match self.logs.get_mut(&id) {
            Some(pane) if pane.stale => {
                pane.stale = false;
                pane.failed = None;
                pane.selected = None;
                let filter = pane.book.filter().to_owned();
                pane.book = Book::default();
                pane.book.set_filter(&filter);
                pane.list.reset(0);
                pane.list.set_follow_mode(FollowMode::Tail);
                let updates = self.source.backend.follow(&id);
                let reading = Self::read_log(id.clone(), updates, cx);
                if let Some(pane) = self.logs.get_mut(&id) {
                    pane._reading = reading;
                }
            }
            Some(_) => {}
            None => {
                let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
                let typing = {
                    let id = id.clone();
                    cx.subscribe_in(&filter, window, move |this, filter, event, window, cx| {
                        match event {
                            InputEvent::Change => {
                                let text = filter.read(cx).value();
                                this.filter_log(&id, &text, cx);
                            }
                            InputEvent::PressEnter { .. } => this.focus.focus(window, cx),
                            _ => {}
                        }
                    })
                };
                let list = ListState::new(0, ListAlignment::Top, px(300.));
                list.set_follow_mode(FollowMode::Tail);
                let updates = self.source.backend.follow(&id);
                let pane = LogPane {
                    book: Book::default(),
                    list,
                    filter,
                    selected: None,
                    stale: false,
                    failed: None,
                    _reading: Self::read_log(id.clone(), updates, cx),
                    _typing: typing,
                };
                self.logs.insert(id, pane);
            }
        }
    }

    fn read_log(
        id: String,
        mut updates: mpsc::Receiver<Result<LogUpdate, EngineError>>,
        cx: &mut Context<'_, Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                let shown = this.update(cx, |this, cx| {
                    if let Some(pane) = this.logs.get_mut(&id) {
                        pane.add(update);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
        })
    }

    fn filter_log(&mut self, id: &str, text: &str, cx: &mut Context<'_, Self>) {
        if let Some(pane) = self.logs.get_mut(id) {
            pane.book.set_filter(text);
            pane.list.reset(pane.book.len());
            pane.list.set_follow_mode(FollowMode::Tail);
            cx.notify();
        }
    }

    fn log(&self) -> Option<&LogPane> {
        self.logs.get(self.log_in_view()?)
    }

    pub(super) fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(focus) = self.log().map(|pane| pane.focus(cx)) {
            focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Empties the filter and gives the keys back to the window. False when nobody was typing.
    pub(super) fn leave_filter(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let Some(pane) = self.log().filter(|pane| pane.is_typing(window, cx)) else {
            return false;
        };
        let filter = pane.filter.clone();
        filter.update(cx, |filter, cx| filter.set_value("", window, cx));
        if let Some(id) = self.log_in_view().map(str::to_owned) {
            self.filter_log(&id, "", cx);
        }
        self.focus.focus(window, cx);
        true
    }

    pub(super) fn follow_log(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(pane) = self.log() {
            pane.list.set_follow_mode(FollowMode::Tail);
            cx.notify();
        }
    }

    pub(super) fn scroll_log(&mut self, by: isize, cx: &mut Context<'_, Self>) {
        if let Some(pane) = self.log() {
            pane.list.scroll_by(px(if by < 0 { -STEP } else { STEP }));
            cx.notify();
        }
    }

    pub(super) fn copy_lines(&mut self, cx: &mut Context<'_, Self>) {
        let text = self
            .log()
            .and_then(|pane| Some(pane.book.text(pane.selected()?)))
            .filter(|text| !text.is_empty());
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn has_selected_lines(&self) -> bool {
        self.log().is_some_and(|pane| pane.selected.is_some())
    }

    /// The filter and the arrow, in the header.
    pub(super) fn render_log_tools(
        &self,
        id: &str,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let tokens = Tokens::of(cx);
        let pane = self.logs.get(id)?;
        let filtered = !pane.book.filter().is_empty();
        let count = format!("{} of {}", pane.book.len(), pane.book.total());
        let following = pane.list.is_following_tail();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .when(filtered, |tools| {
                    tools.child(
                        div()
                            .id("count")
                            .test_support()
                            .aria_label(count.clone())
                            .flex_none()
                            .text_size(tokens.label_size())
                            .text_color(tokens.ink3)
                            .child(count),
                    )
                })
                .child(
                    div().w(px(140.)).child(
                        Input::new(&pane.filter)
                            .aria_label(labelled("Filter logs", &FilterLogs))
                            .xsmall(),
                    ),
                )
                .child(
                    icon_button(
                        "follow",
                        IconName::ArrowDown,
                        labelled("Follow new lines", &FollowLogs),
                        !following,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.follow_log(cx))),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_log(&self, id: &str, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let body = div().relative().flex_1().min_h_0();
        let note = |text: String| {
            div()
                .p(px(12.))
                .text_color(tokens.ink3)
                .child(text)
                .into_any_element()
        };
        let Some(pane) = self.logs.get(id) else {
            return body.into_any_element();
        };
        let failed = pane.failed.as_ref().map(|error| {
            div()
                .flex_none()
                .m(px(8.))
                .p(px(8.))
                .rounded(px(7.))
                .bg(tokens.bad_bg)
                .child(error.to_string())
        });
        let content = match (pane.book.is_empty(), pane.book.filter()) {
            (false, _) => {
                let id = id.to_owned();
                list(
                    pane.list.clone(),
                    cx.processor(move |this: &mut Self, index: usize, _, cx| {
                        this.render_line(&id, index, cx)
                    }),
                )
                .size_full()
                .into_any_element()
            }
            (true, "") if failed.is_some() => div().into_any_element(),
            (true, "") => note("No lines yet".into()),
            (true, filter) => note(format!("No lines match “{filter}”")),
        };
        div()
            .flex_1()
            .min_h_0()
            .pt(px(6.))
            .flex()
            .flex_col()
            .font_family(tokens.mono_font.clone())
            .text_size(tokens.mono_size)
            .children(failed)
            .child(body.child(content).vertical_scrollbar(&pane.list))
            .into_any_element()
    }

    fn render_line(&self, id: &str, index: usize, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let Some(pane) = self.logs.get(id) else {
            return div().into_any_element();
        };
        let Some((number, entry)) = pane.book.get(index) else {
            return div().into_any_element();
        };
        let line = match entry {
            Entry::Line(line) => line,
            Entry::Ended(ended) => {
                let code = ended
                    .exit_code
                    .map_or_else(String::new, |code| format!(" {code}"));
                let ran = ended
                    .ran_for
                    .and_then(|ran| time::Duration::try_from(ran).ok());
                let ran =
                    ran.map_or_else(String::new, |ran| format!(" after {}", when::length(ran)));
                let again = if ended.restarting { ", restarted" } else { "" };
                let text = format!("Exited{code}{ran}{again}");
                let rule = || div().flex_1().h(px(1.)).bg(tokens.line);
                return div()
                    .id(index)
                    .test_support()
                    .role(Role::Splitter)
                    .aria_label(text.clone())
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(5.))
                    .text_color(tokens.ink3)
                    .child(rule())
                    .child(text)
                    .child(rule())
                    .into_any_element();
            }
        };
        let on = pane
            .selected()
            .is_some_and(|selected| selected.contains(&number));
        let text = StyledText::new(line.text.clone()).with_highlights(styles(
            line,
            &pane.book.matches(line),
            &tokens,
        ));
        let (pressed, moved) = (id.to_owned(), id.to_owned());
        div()
            .id(index)
            .test_support()
            .role(Role::ListItem)
            .aria_label(line.text.clone())
            .aria_selected(on)
            .w_full()
            .flex()
            .gap(px(10.))
            .px(px(12.))
            .py(px(1.))
            .when(on, |row| row.bg(tokens.hover))
            .children(line.at.map(|at| {
                div()
                    .flex_none()
                    .text_color(tokens.ink3)
                    .child(when::clock(at))
            }))
            .child(div().flex_1().min_w_0().child(text).when(line.cut, |text| {
                let rest = "The rest of this line is left out";
                text.child(div().text_color(tokens.ink3).child(rest))
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, _, cx| {
                    if let Some(pane) = this.logs.get_mut(&pressed) {
                        // The lines must not move away from under the mouse.
                        pane.list.pause_following_tail();
                        pane.selected = match pane.selected {
                            Some((from, _)) if event.modifiers.shift => Some((from, number)),
                            Some(only) if only == (number, number) => None,
                            _ => Some((number, number)),
                        };
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && let Some(pane) = this.logs.get_mut(&moved)
                        && let Some((_, to)) = &mut pane.selected
                        && *to != number
                    {
                        *to = number;
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }
}

impl LogPane {
    fn add(&mut self, update: Result<LogUpdate, EngineError>) {
        let change = match update {
            Ok(LogUpdate::Lines(lines)) => self
                .book
                .push(lines.into_iter().map(|line| Entry::Line(line.into()))),
            Ok(LogUpdate::Ended(ended)) => self.book.push([Entry::Ended(ended)]),
            Err(error) => {
                self.failed = Some(error);
                return;
            }
        };
        let end = self.list.item_count();
        self.list.splice(end..end, change.added);
        self.list.splice(0..change.dropped, 0);
    }
}

/// Colours from the program, with the matches of the filter over them.
fn styles(
    line: &Line,
    matches: &[Range<usize>],
    tokens: &Tokens,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut edges: Vec<usize> = line
        .looks
        .iter()
        .map(|(range, _)| range)
        .chain(matches)
        .flat_map(|range| [range.start, range.end])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let parts = edges.windows(2).filter_map(|edge| {
        let part = edge[0]..edge[1];
        let inside = |range: &Range<usize>| range.start <= part.start && part.end <= range.end;
        let look = line.looks.iter().find(|(range, _)| inside(range));
        let found = matches.iter().any(inside);
        let mut style = look
            .map(|(_, look)| style(*look, tokens))
            .unwrap_or_default();
        if found {
            style.background_color = Some(tokens.warn_bg.into());
            style.color = Some(tokens.warn.into());
        }
        (found || look.is_some()).then_some((part, style))
    });
    parts.collect()
}

fn style(look: Look, tokens: &Tokens) -> HighlightStyle {
    let ink: Option<Hsla> = look.ink.map(|ink| {
        match ink {
            Ink::Gray => tokens.ink3,
            Ink::Red => tokens.bad,
            Ink::Green => tokens.run,
            Ink::Yellow => tokens.warn,
            Ink::Blue => tokens.link,
            Ink::Magenta => tokens.magenta,
            Ink::Cyan => tokens.cyan,
            Ink::Rgb(color) => rgb(color),
        }
        .into()
    });
    HighlightStyle {
        color: ink.or(look.dim.then(|| tokens.ink3.into())),
        font_weight: look.bold.then_some(FontWeight::BOLD),
        ..HighlightStyle::default()
    }
}
