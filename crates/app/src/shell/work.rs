//! A profile that starts, stops or goes away: its steps, its log, and why it did not work.

use std::{collections::VecDeque, future::ready, time::Duration};

use engine::{EngineError, ErrorCode, NewProfile, ProfileState, Progress, Sizes, Step};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Rgba, ScrollHandle, StatefulInteractiveElement, Styled, accesskit::Role, base::TestSupportExt,
    component::IconName, div, prelude::FluentBuilder, px,
};
use tokio::sync::mpsc;

use super::{Shell, asking::Wanted};
use crate::{
    layout::sized,
    nav::Place,
    source::Answer,
    theme::Tokens,
    widgets::{Control, busy_mark, button, icon},
};

/// Of the log. Colima writes far fewer.
const MOST_LINES: usize = 2_000;
/// Those that are drawn.
const SHOWN_LINES: usize = 300;
/// After Colima is done, the window waits this long for its own connection to say the same.
const SETTLE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub(super) enum Job {
    Start(Sizes),
    Create(NewProfile),
    Stop,
    Restart(Sizes),
    Delete,
}

impl Job {
    pub(super) fn doing(&self) -> &'static str {
        match self {
            Self::Start(_) => "Starting",
            Self::Create(_) => "Creating",
            Self::Stop => "Stopping",
            Self::Restart(_) => "Restarting",
            Self::Delete => "Deleting",
        }
    }

    fn done(&self) -> &'static str {
        match self {
            Self::Start(_) => "started",
            Self::Create(_) => "was created",
            Self::Stop => "stopped",
            Self::Restart(_) => "restarted",
            Self::Delete => "was deleted",
        }
    }

    pub(super) fn failed(&self) -> &'static str {
        match self {
            Self::Start(_) | Self::Create(_) | Self::Restart(_) => "Did not start",
            Self::Stop => "Did not stop",
            Self::Delete => "Not deleted",
        }
    }

    fn steps(&self) -> Vec<(Step, &'static str)> {
        let machine = match self {
            Self::Create(_) => "Download Linux and create the virtual machine",
            _ => "Start the virtual machine",
        };
        let start = [
            (Step::Settings, "Check the settings"),
            (Step::Machine, machine),
            (Step::Docker, "Start Docker"),
            (Step::Connect, "Connect"),
        ];
        let stop = (Step::Stop, "Stop the virtual machine");
        match self {
            Self::Start(_) | Self::Create(_) => start.to_vec(),
            Self::Restart(_) => [stop].into_iter().chain(start).collect(),
            Self::Stop => vec![stop],
            Self::Delete => vec![(Step::Delete, "Delete the virtual machine")],
        }
    }

    /// Whether the profile is where this wanted it.
    fn is_settled(&self, state: &ProfileState) -> bool {
        match self {
            Self::Start(_) | Self::Create(_) | Self::Restart(_) => {
                *state == ProfileState::Connected
            }
            Self::Stop => *state == ProfileState::Stopped,
            Self::Delete => false,
        }
    }
}

pub(super) struct Work {
    pub(super) job: Job,
    step: Option<Step>,
    log: VecDeque<String>,
    pub(super) error: Option<EngineError>,
    /// Colima is done, and the window's own connection is not there yet.
    ended: bool,
    /// What the user chose. Otherwise the log opens when it is all there is to see.
    log_open: Option<bool>,
    scroll: ScrollHandle,
}

impl Work {
    fn shows_log(&self) -> bool {
        self.log_open
            .unwrap_or(self.error.is_some() || self.step.is_none())
            && !self.log.is_empty()
    }
}

impl Shell {
    /// Whether something goes on with this profile, so that nothing else can start.
    pub(super) fn is_working(&self, profile: &str) -> bool {
        self.work
            .get(profile)
            .is_some_and(|work| work.error.is_none())
    }

    /// What covers the list. A failure lets the settings through, since those may be the way out.
    pub(super) fn work_in_view(&self) -> Option<&Work> {
        let work = self.work.get(self.nav.profile())?;
        (work.error.is_none() || !self.nav.is_at_colima()).then_some(work)
    }

    pub(super) fn start_profile(
        &mut self,
        profile: &str,
        sizes: Sizes,
        force_stop: bool,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_working(profile) {
            let answer = self
                .source
                .backend
                .start_profile(profile, sizes, force_stop);
            self.run_job(profile, Job::Start(sizes), answer, cx);
        }
    }

    pub(super) fn follow_job(
        &mut self,
        profile: &str,
        job: Job,
        progress: mpsc::Receiver<Progress>,
        cx: &mut Context<'_, Self>,
    ) {
        self.run_job(profile, job, Box::pin(ready(Ok(progress))), cx);
    }

    fn run_job(
        &mut self,
        profile: &str,
        job: Job,
        answer: Answer<mpsc::Receiver<Progress>>,
        cx: &mut Context<'_, Self>,
    ) {
        let last = self.work.remove(profile);
        let work = Work {
            job,
            step: None,
            log: VecDeque::new(),
            error: None,
            ended: false,
            log_open: last.and_then(|last| last.log_open),
            scroll: ScrollHandle::new(),
        };
        let profile = profile.to_owned();
        self.work.insert(profile.clone(), work);
        self.notice = None;
        // Not kept in the shell: the end removes the work, and must not cut itself off.
        cx.spawn(async move |this, cx| {
            let mut result = Err(EngineError::stopped());
            match answer.await {
                Err(error) => result = Err(error),
                Ok(mut progress) => {
                    while let Some(first) = progress.recv().await {
                        let mut batch = vec![first];
                        while let Ok(next) = progress.try_recv() {
                            batch.push(next);
                        }
                        let ended = matches!(batch.last(), Some(Progress::Ended(_)));
                        if let Some(Progress::Ended(answer)) = batch.last() {
                            result = answer.clone();
                        }
                        let shown = this.update(cx, |this, cx| {
                            if let Some(work) = this.work.get_mut(&profile) {
                                work.add(batch);
                                cx.notify();
                            }
                        });
                        if shown.is_err() {
                            return;
                        }
                        if ended {
                            break;
                        }
                    }
                }
            }
            let shown = this.update(cx, |this, cx| this.job_ended(&profile, result, cx));
            if shown.is_err() {
                tracing::debug!("the window closed before a profile was ready");
            }
        })
        .detach();
        self.refresh(cx);
    }

    fn job_ended(
        &mut self,
        profile: &str,
        result: Result<(), EngineError>,
        cx: &mut Context<'_, Self>,
    ) {
        let here = self.nav.profile() == profile;
        let Some(work) = self.work.get_mut(profile) else {
            return;
        };
        let job = work.job.clone();
        match result {
            Err(error) => {
                work.error = Some(error);
                if let Job::Create(new) = job {
                    self.check_created(new, cx);
                }
                if !here {
                    self.notice = Some(format!("{profile}: did not work. Open it to see why"));
                }
            }
            Ok(()) if matches!(job, Job::Delete) => {
                self.work.remove(profile);
                self.leave_deleted(profile, cx);
            }
            Ok(()) => {
                if here && !job.is_settled(&self.snapshot.state) {
                    work.ended = true;
                    self.source.backend.retry_now();
                    self.stop_waiting(profile.to_owned(), cx);
                } else {
                    self.work.remove(profile);
                }
                if !here {
                    self.notice = Some(format!("{profile} {}", job.done()));
                }
            }
        }
        if let Some(page) = &mut self.colima {
            page.touched = false;
        }
        self.read_profiles(cx);
        self.read_colima(cx);
        self.refresh(cx);
    }

    /// When the connection does not say what Colima said, its own state is the one to show.
    fn stop_waiting(&self, profile: String, cx: &mut Context<'_, Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let shown = this.update(cx, |this, cx| {
                if this.work.get(&profile).is_some_and(|work| work.ended) {
                    this.work.remove(&profile);
                    this.refresh(cx);
                }
            });
            if shown.is_err() {
                tracing::debug!("the window closed before a profile settled");
            }
        })
        .detach();
    }

    /// A first start that fails can leave a profile behind. From then on it is started, not
    /// created.
    fn check_created(&self, new: NewProfile, cx: &mut Context<'_, Self>) {
        let answer = self.source.backend.profile(&new.name);
        cx.spawn(async move |this, cx| {
            if answer.await.is_err() {
                return;
            }
            let noted = this.update(cx, |this, cx| {
                if let Some(work) = this.work.get_mut(&new.name)
                    && work.error.is_some()
                {
                    work.job = Job::Start(new.sizes);
                    cx.notify();
                }
            });
            if noted.is_err() {
                tracing::debug!("the window closed after a profile was not created");
            }
        })
        .detach();
    }

    /// Goes to another profile, if the user is still in the one that is gone.
    fn leave_deleted(&mut self, gone: &str, cx: &mut Context<'_, Self>) {
        self.folds.remove(gone);
        self.profiles.retain(|known| known.profile.name != gone);
        self.notice = Some(format!("{gone} was deleted"));
        if self.nav.profile() == gone {
            let names = self.profile_names();
            let other = names
                .iter()
                .find(|name| *name == "default" && *name != gone);
            let other = other.or_else(|| names.iter().find(|name| *name != gone));
            let Some(other) = other.cloned() else {
                return;
            };
            let notice = self.notice.take();
            self.switch_profile(&other, cx);
            self.notice = notice;
        }
        self.nav.forget(gone);
        self.save_soon(cx);
    }

    /// After a new state: what the connection says takes the place of the work that led to it.
    pub(super) fn settle_work(&mut self, changed: bool) {
        let state = &self.snapshot.state;
        let over = |work: &Work| {
            // A failure stays until something else brought the profile there.
            (work.ended || (work.error.is_some() && changed)) && work.job.is_settled(state)
        };
        if self.work.get(&self.snapshot.profile).is_some_and(over) {
            self.work.remove(&self.snapshot.profile);
        }
    }

    fn try_again(
        &mut self,
        profile: &str,
        force_stop: bool,
        window: &mut gpui_kit::Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(work) = self.work.get(profile).filter(|work| work.error.is_some()) else {
            return;
        };
        let stopping = matches!(work.step, None | Some(Step::Stop));
        match work.job.clone() {
            // It still runs, so this stops containers again.
            Job::Restart(sizes) if stopping && !force_stop => {
                self.ask_profile(Wanted::Restart(sizes), window, cx);
            }
            Job::Start(sizes) | Job::Restart(sizes) => {
                self.start_profile(profile, sizes, force_stop, cx);
            }
            Job::Create(new) => {
                let answer = self.source.backend.create_profile(new.clone());
                self.run_job(profile, Job::Create(new), answer, cx);
            }
            Job::Stop => self.ask_profile(Wanted::Stop, window, cx),
            Job::Delete => self.ask_profile(Wanted::Delete { data: false }, window, cx),
        }
    }

    pub(super) fn render_work(&self, work: &Work, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let profile = self.nav.profile();
        let title = match &work.error {
            Some(_) => match work.job {
                Job::Stop => format!("{profile} did not stop"),
                Job::Delete => format!("{profile} was not deleted"),
                _ => format!("{profile} did not start"),
            },
            None => format!("{} {profile}", work.job.doing()),
        };
        let about = match (&work.error, &work.job) {
            (Some(_), Job::Delete) => "",
            (Some(_), _) => "Nothing was deleted. Containers and volumes are kept.",
            (None, Job::Create(_)) => {
                "The first start downloads Linux, so it can take a few minutes. It goes on when you \
                 close the app."
            }
            (None, Job::Start(_) | Job::Restart(_)) => {
                "This usually takes under a minute. It goes on when you close the app."
            }
            (None, Job::Stop | Job::Delete) => "",
        };
        page("work", title.clone(), &tokens)
            .child(heading(title))
            .when(!about.is_empty(), |page| {
                page.child(div().text_color(tokens.ink2).child(about))
            })
            .child(steps(work, &tokens))
            .children(work.error.as_ref().map(|error| reason(error, &tokens)))
            .child(Self::render_work_buttons(profile, work, cx))
            .when(work.shows_log(), |page| {
                page.child(log_box(
                    "work-log",
                    work.log.iter(),
                    Some(&work.scroll),
                    &tokens,
                ))
            })
            .into_any_element()
    }

    fn render_work_buttons(
        profile: &str,
        work: &Work,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement + use<> {
        let again = |id: &'static str, label, force_stop, cx: &mut Context<'_, Self>| {
            let profile = profile.to_owned();
            button(id, label, true, cx).on_click(cx.listener(move |this, _, window, cx| {
                this.try_again(&profile, force_stop, window, cx);
            }))
        };
        let code = work.error.as_ref().map(|error| error.code);
        let own = profile.to_owned();
        let label = if work.shows_log() {
            "Hide log"
        } else {
            "Show log"
        };
        let show = work.shows_log();
        let name = own.clone();
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .when(code == Some(ErrorCode::DiskLocked), |row| {
                row.child(again("force", "Force stop and try again", true, cx))
            })
            .when(code == Some(ErrorCode::ToolMissing), |row| {
                row.child(button("open-tools", "Open tools", true, cx).on_click(
                    cx.listener(|this, _, window, cx| this.open_tools(window, cx)),
                ))
            })
            // Another runtime's disk stays one, however often it is tried.
            .when(
                code.is_some_and(|code| code != ErrorCode::WrongRuntime),
                |row| row.child(again("again", "Try again", false, cx)),
            )
            .when(!work.log.is_empty(), |row| {
                row.child(
                    button("show-log", label, true, cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(work) = this.work.get_mut(&own) {
                                work.log_open = Some(!show);
                                work.scroll.scroll_to_bottom();
                                cx.notify();
                            }
                        },
                    )),
                )
            })
            .when(code.is_some() && !work.log.is_empty(), |row| {
                row.child(button("copy-log", "Copy log", true, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(work) = this.work.get(&name) {
                            let lines: Vec<&str> = work.log.iter().map(String::as_str).collect();
                            cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
                        }
                    },
                )))
            })
            .when(code.is_some(), |row| {
                row.child(button("work-settings", "Settings", true, cx).on_click(
                    cx.listener(|this, _, _, cx| this.go(Place::Colima, cx)),
                ))
                .child(button("work-close", "Close", true, cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        let profile = this.nav.profile().to_owned();
                        this.work.remove(&profile);
                        this.refresh(cx);
                    },
                )))
            })
    }
}

impl Work {
    fn add(&mut self, batch: Vec<Progress>) {
        let bottom = self.scroll.max_offset().y + self.scroll.offset().y;
        for progress in batch {
            match progress {
                Progress::Step(step) => self.step = Some(step),
                Progress::Line(line) => {
                    self.log.push_back(line);
                    if self.log.len() > MOST_LINES {
                        self.log.pop_front();
                    }
                }
                Progress::Ended(_) => {}
            }
        }
        // Someone who scrolled up reads something there.
        if bottom <= px(4.) {
            self.scroll.scroll_to_bottom();
        }
    }
}

fn steps(work: &Work, tokens: &Tokens) -> impl IntoElement + use<> {
    let steps = work.job.steps();
    let now = steps
        .iter()
        .position(|(step, _)| Some(*step) == work.step)
        .unwrap_or_default();
    let failed = work.error.is_some();
    let rows = steps.into_iter().enumerate().map(|(index, (_, label))| {
        let mark = if work.ended || index < now {
            Mark::Done
        } else if index > now {
            Mark::Waiting
        } else if failed {
            Mark::Failed
        } else {
            Mark::Now
        };
        step_row(index, label.to_owned(), mark, tokens)
    });
    div().flex().flex_col().gap(px(7.)).children(rows)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Done,
    Now,
    Failed,
    Waiting,
}

pub(super) fn step_row(index: usize, label: String, mark: Mark, tokens: &Tokens) -> Control {
    let ring = |width: f32, ink: Rgba| {
        div()
            .size(px(9.))
            .rounded_full()
            .border(px(width))
            .border_color(ink)
            .into_any_element()
    };
    let (mark, word, ink) = match mark {
        Mark::Done => {
            let check = div().text_color(tokens.run).child(icon(IconName::Check));
            (check.into_any_element(), "done", tokens.ink2)
        }
        Mark::Now => (busy_mark(tokens), "now", tokens.ink),
        Mark::Failed => (ring(3., tokens.bad), "failed", tokens.ink),
        Mark::Waiting => (ring(1.5, tokens.ink3), "waiting", tokens.ink3),
    };
    div()
        .id(("step", index))
        .test_support()
        .role(Role::ListItem)
        .aria_label(format!("{label}, {word}"))
        .flex()
        .items_center()
        .gap(px(9.))
        .text_color(ink)
        .child(
            div()
                .w(px(15.))
                .flex_none()
                .flex()
                .justify_center()
                .child(mark),
        )
        .child(label)
}

/// The last lines of a program's output.
pub(super) fn log_box<'a>(
    id: &'static str,
    lines: impl ExactSizeIterator<Item = &'a String>,
    scroll: Option<&ScrollHandle>,
    tokens: &Tokens,
) -> AnyElement {
    let skip = lines.len().saturating_sub(SHOWN_LINES);
    div()
        .id(id)
        .test_support()
        .role(Role::Log)
        .aria_label("Log")
        .when_some(scroll, |log, scroll| log.track_scroll(scroll))
        .max_h(px(260.))
        .overflow_y_scroll()
        .p(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.chrome)
        .font_family(tokens.mono_font.clone())
        .text_size(tokens.mono_size)
        .children(lines.skip(skip).cloned().map(|line| div().child(line)))
        .into_any_element()
}

/// What went wrong, why, and what to do.
pub(super) fn reason(error: &EngineError, tokens: &Tokens) -> AnyElement {
    let more = [&error.cause, &error.fix].into_iter().flatten().cloned();
    div()
        .id("reason")
        .test_support()
        .aria_label(error.message.clone())
        .p(px(11.))
        .rounded(px(7.))
        .bg(tokens.bad_bg)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(error.message.clone()),
        )
        .children(more.map(|part| div().child(part)))
        .into_any_element()
}

pub(super) fn heading(title: String) -> impl IntoElement {
    div()
        .text_size(sized(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

/// A page about the profile itself, in place of the list.
pub(super) fn page(id: &'static str, label: String, tokens: &Tokens) -> Control {
    div()
        .id(id)
        .test_support()
        .role(Role::Region)
        .aria_label(label)
        .flex_1()
        .min_h_0()
        .mb(px(8.))
        .overflow_y_scroll()
        .px(px(28.))
        .py(px(24.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .rounded(px(9.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.pane)
}
