//! Which tools are missing, and getting them. Covers the window when nothing works without them,
//! and is a dialog otherwise.

use std::path::PathBuf;

use engine::{EngineError, InstallProgress, InstallStep, ProfileState, Tool, ToolState, Tools};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, PathPromptOptions, StatefulInteractiveElement, Styled, Window,
    accesskit::Role, base::TestSupportExt, component::IconName, div, prelude::FluentBuilder, px,
    svg,
};

use super::{
    Shell,
    dialog::{Dialog, Ring, frame},
    sidebar::move_window,
    work::{Mark, heading, log_box, reason, step_row},
};
use crate::{
    assets,
    layout::{self, sized},
    theme::Tokens,
    widgets::{Control, badge, button, icon, icon_button, link},
};

const HOMEBREW: &str = "https://brew.sh";
const MOST_LINES: usize = 2_000;

/// The places of the keys.
const MAIN: usize = 0;
const CHECK: usize = 1;
const COPY: usize = 2;
const COPY_LINE: usize = 3;
const FOLDER: usize = 4;
const LOG: usize = 5;
const CLOSE: usize = 6;
const PLACES: usize = 7;

pub(super) struct Setup {
    /// `None` until they were checked.
    tools: Option<Tools>,
    checking: bool,
    install: Option<Install>,
    /// Why a chosen folder was not taken.
    error: Option<EngineError>,
    ring: Ring,
    /// Whether it covers the window, so that the keys move there once.
    covers: bool,
}

struct Install {
    steps: Vec<InstallStep>,
    /// The place in `steps`.
    now: usize,
    log: Vec<String>,
    log_open: bool,
    error: Option<EngineError>,
}

impl Setup {
    pub(super) fn new(cx: &Context<'_, Shell>) -> Self {
        Self {
            tools: None,
            checking: false,
            install: None,
            error: None,
            ring: Ring::new(PLACES, cx),
            covers: false,
        }
    }

    fn is_installing(&self) -> bool {
        let install = self.install.as_ref();
        install.is_some_and(|install| install.error.is_none())
    }

    fn missing(&self) -> Vec<Tool> {
        self.tools.as_ref().map(Tools::missing).unwrap_or_default()
    }

    /// For the row in the settings.
    fn word(&self) -> &'static str {
        match self.missing().len() {
            _ if self.tools.is_none() => "Checking",
            0 => "All installed",
            1 => "1 missing",
            _ => "Some missing",
        }
    }

    fn title(&self) -> String {
        if self.is_installing() {
            return "Installing".into();
        }
        match self.missing()[..] {
            [] if self.tools.is_none() => "Checking the tools".into(),
            [] => "All tools are installed".into(),
            [tool] => format!("{} is not installed", tool.name()),
            _ => format!("{} tools are missing", self.missing().len()),
        }
    }
}

impl Shell {
    /// Nothing works without Colima, or without Docker unless the profile runs already.
    fn needs_setup(&self) -> bool {
        let works = matches!(
            self.snapshot.state,
            ProfileState::Connected | ProfileState::Connecting | ProfileState::Lost { .. }
        );
        !works && self.setup.missing().iter().any(|tool| tool.is_needed())
    }

    pub(super) fn tools_word(&self) -> &'static str {
        self.setup.word()
    }

    pub(super) fn is_covered(&self) -> bool {
        self.setup.covers
    }

    /// Moves the keys to the setup screen when it opens, and back when it closes.
    pub(super) fn sync_setup(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let needed = self.needs_setup();
        if needed == self.setup.covers {
            return;
        }
        self.setup.covers = needed;
        self.overlay = None;
        self.dialog = None;
        if needed {
            self.setup.ring.focus(MAIN, window, cx);
        } else {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn open_tools(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.is_asking() || self.is_covered() {
            return;
        }
        self.setup.error = None;
        self.setup.ring.focus(CLOSE, window, cx);
        self.dialog = Some(Dialog::Tools);
        self.check_tools(cx);
    }

    /// Someone may have installed one in the meantime.
    pub(super) fn came_back(&mut self, cx: &mut Context<'_, Self>) {
        if !self.setup.missing().is_empty() {
            self.check_tools(cx);
        }
    }

    pub(super) fn check_tools(&mut self, cx: &mut Context<'_, Self>) {
        if self.setup.checking || self.setup.is_installing() {
            return;
        }
        self.setup.checking = true;
        let answer = self.source.backend.tools();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| {
                this.setup.checking = false;
                match answer {
                    Ok(tools) => this.tools_read(tools, cx),
                    Err(error) => this.setup.error = Some(error),
                }
                cx.notify();
            });
            if shown.is_err() {
                tracing::debug!("the window closed before the tools were checked");
            }
        })
        .detach();
        cx.notify();
    }

    fn tools_read(&mut self, tools: Tools, cx: &mut Context<'_, Self>) {
        let found = tools.has(Tool::Colima);
        if tools.missing().is_empty() {
            self.setup.install = None;
            self.setup.error = None;
        }
        self.setup.tools = Some(tools);
        if found && self.snapshot.state == ProfileState::ToolMissing {
            // The connection still looks where Colima was not.
            self.connect(cx);
            self.read_profiles(cx);
        }
    }

    fn install_tools(&mut self, cx: &mut Context<'_, Self>) {
        if self.setup.is_installing() {
            return;
        }
        let log_open = self
            .setup
            .install
            .as_ref()
            .is_some_and(|last| last.log_open);
        self.setup.error = None;
        self.setup.install = Some(Install {
            steps: self
                .setup
                .missing()
                .into_iter()
                .map(InstallStep::Tool)
                .collect(),
            now: 0,
            log: vec![],
            log_open,
            error: None,
        });
        let answer = self.source.backend.install_tools();
        cx.spawn(async move |this, cx| {
            let mut result = Err(EngineError::stopped());
            match answer.await {
                Err(error) => result = Err(error),
                Ok(mut progress) => {
                    while let Some(one) = progress.recv().await {
                        if let InstallProgress::Ended(ended) = one {
                            result = ended;
                            break;
                        }
                        let shown = this.update(cx, |this, cx| {
                            if let Some(install) = &mut this.setup.install {
                                install.add(one);
                                cx.notify();
                            }
                        });
                        if shown.is_err() {
                            return;
                        }
                    }
                }
            }
            let shown = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.setup.install = None,
                    Err(error) => {
                        if let Some(install) = &mut this.setup.install {
                            install.error = Some(error);
                            install.log_open = true;
                        }
                    }
                }
                this.check_tools(cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed during an install");
            }
        })
        .detach();
        cx.notify();
    }

    fn choose_folder(&self, cx: &mut Context<'_, Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            // Cancelled, or there is no such dialog.
            let Ok(Ok(Some(folders))) = chosen.await else {
                return;
            };
            let Some(folder) = folders.into_iter().next() else {
                return;
            };
            if this
                .update(cx, |this, cx| this.use_folder(folder, cx))
                .is_err()
            {
                tracing::debug!("the window closed before a folder was chosen");
            }
        })
        .detach();
    }

    fn use_folder(&self, folder: PathBuf, cx: &mut Context<'_, Self>) {
        let answer = self.source.backend.use_folder(folder);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let shown = this.update(cx, |this, cx| {
                match answer {
                    Ok(tools) => {
                        this.setup.error = None;
                        this.tools_read(tools, cx);
                    }
                    Err(error) => this.setup.error = Some(error),
                }
                cx.notify();
            });
            if shown.is_err() {
                tracing::debug!("the window closed before a folder was checked");
            }
        })
        .detach();
    }

    /// The whole window.
    pub(super) fn render_setup(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        self.setup.ring.clear();
        let about = if self.setup.is_installing() {
            "Homebrew is working. This can take a few minutes, and goes on when you close the app."
        } else {
            "Your containers show up here once these are installed."
        };
        let title = if self.setup.is_installing() {
            "Installing"
        } else {
            "Set up this Mac"
        };
        div()
            .id("setup")
            .key_context("Question")
            .test_support()
            .role(Role::Main)
            .aria_label(title)
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("setup-top")
                    .h(px(layout::BAR))
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        move_window(event, window)
                    }),
            )
            .child(
                div()
                    .id("setup-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w(px(560.))
                            .py(px(24.))
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .child(
                                svg()
                                    .path(assets::MARK)
                                    .size(sized(64.))
                                    // The drawing has a margin of its own.
                                    .ml(sized(-8.))
                                    .text_color(tokens.brand),
                            )
                            .child(heading(title.into()))
                            .child(div().text_color(tokens.ink2).child(about))
                            .children(self.render_tools(window, cx)),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_tools_dialog(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        self.setup.ring.clear();
        let close = button("cancel", "Close", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let body = self.render_tools(window, cx);
        let close = self.setup.ring.place(CLOSE, close, window, &tokens);
        frame(
            self.setup.title(),
            body,
            [close.into_any_element()],
            &tokens,
        )
    }

    fn render_tools(&self, window: &Window, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let setup = &self.setup;
        let tokens = Tokens::of(cx);
        if let Some(install) = &setup.install {
            return self.render_install(install, window, cx);
        }
        let Some(tools) = &setup.tools else {
            return vec![];
        };
        let mut parts = vec![
            div()
                .border_t_1()
                .border_color(tokens.line)
                .children(
                    tools
                        .states
                        .iter()
                        .map(|(tool, state)| tool_row(*tool, state, &tokens)),
                )
                .into_any_element(),
        ];
        let missing = tools.missing();
        let check = button("check", "Check again", !setup.checking, cx)
            .on_click(cx.listener(|this, _, _, cx| this.check_tools(cx)));
        let check = setup.ring.place(CHECK, check, window, &tokens);
        let row = |main: Option<Control>| {
            div()
                .flex()
                .gap(px(8.))
                .children(main)
                .child(check)
                .into_any_element()
        };
        if let Some(command) = tools.install_command() {
            if tools.has_homebrew {
                let label = match missing[..] {
                    [tool] => format!("Install {} with Homebrew", tool.name()),
                    _ => format!("Install all {} with Homebrew", missing.len()),
                };
                let main = button("install", label, true, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.install_tools(cx)));
                parts.push(row(Some(setup.ring.place(MAIN, main, window, &tokens))));
                parts.push(title("Or do it yourself"));
                parts.push(self.command_box(COPY, "copy-install", command, window, cx));
                if missing.iter().any(|tool| !tool.is_needed()) {
                    parts.push(note(
                        "Then tell Docker where Homebrew puts its plugins. Add this to \
                         ~/.docker/config.json:",
                        &tokens,
                    ));
                    let prefix = if cfg!(target_arch = "aarch64") {
                        "/opt/homebrew"
                    } else {
                        "/usr/local"
                    };
                    let line =
                        format!("\"cliPluginsExtraDirs\": [\"{prefix}/lib/docker/cli-plugins\"]");
                    parts.push(self.command_box(COPY_LINE, "copy-line", line, window, cx));
                }
            } else {
                parts.push(title("Install Homebrew first"));
                parts.push(note(
                    "Homebrew installs these tools, and it is not on this Mac either. Follow the \
                     steps on its website. Its installer asks for your password, so it runs in a \
                     terminal and not in this app. Then come back here.",
                    &tokens,
                ));
                let main = button("homebrew", "Open brew.sh", true, cx)
                    .on_click(|_, _, cx| cx.open_url(HOMEBREW));
                parts.push(row(Some(setup.ring.place(MAIN, main, window, &tokens))));
            }
        } else {
            parts.push(row(None));
        }
        if missing.iter().any(|tool| tool.is_needed()) {
            let choose = link("folder", "Choose the folder it is in", cx)
                .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)));
            parts.push(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(5.))
                    .text_color(tokens.ink2)
                    .child("Installed another way, such as with Nix?")
                    .child(
                        setup.ring.place(
                            FOLDER,
                            choose
                                .border_1()
                                .border_color(gpui_kit::transparent_black()),
                            window,
                            &tokens,
                        ),
                    )
                    .into_any_element(),
            );
        }
        parts.extend(setup.error.as_ref().map(|error| reason(error, &tokens)));
        parts
    }

    fn render_install(
        &self,
        install: &Install,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let tokens = Tokens::of(cx);
        let ring = &self.setup.ring;
        let steps = install.steps.iter().enumerate().map(|(index, step)| {
            let mark = match index.cmp(&install.now) {
                std::cmp::Ordering::Less => Mark::Done,
                std::cmp::Ordering::Greater => Mark::Waiting,
                std::cmp::Ordering::Equal if install.error.is_some() => Mark::Failed,
                std::cmp::Ordering::Equal => Mark::Now,
            };
            let label = match step {
                InstallStep::Tool(tool) => format!("Install {}", tool.name()),
                InstallStep::TellDocker => "Tell Docker where its plugins are".into(),
            };
            step_row(index, label, mark, &tokens)
        });
        let mut parts = vec![
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .children(steps)
                .into_any_element(),
        ];
        parts.extend(install.error.as_ref().map(|error| reason(error, &tokens)));
        let again = install.error.is_some().then(|| {
            let again = button("again", "Try again", !self.setup.checking, cx)
                .on_click(cx.listener(|this, _, _, cx| this.install_tools(cx)));
            ring.place(MAIN, again, window, &tokens)
        });
        let back = install.error.is_some().then(|| {
            let back = button("back", "Back", true, cx).on_click(cx.listener(|this, _, _, cx| {
                this.setup.install = None;
                cx.notify();
            }));
            ring.place(CHECK, back, window, &tokens)
        });
        let label = if install.log_open {
            "Hide log"
        } else {
            "Show log"
        };
        let log = button("show-log", label, true, cx).on_click(cx.listener(|this, _, _, cx| {
            if let Some(install) = &mut this.setup.install {
                install.log_open = !install.log_open;
                cx.notify();
            }
        }));
        parts.push(
            div()
                .flex()
                .gap(px(8.))
                .children(again)
                .children(back)
                .child(ring.place(LOG, log, window, &tokens))
                .into_any_element(),
        );
        if install.log_open && !install.log.is_empty() {
            parts.push(log_box("install-log", install.log.iter(), None, &tokens));
        }
        parts
    }

    /// A line for a terminal or a file, with a button to copy it.
    fn command_box(
        &self,
        place: usize,
        id: &'static str,
        text: String,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let copied = text.clone();
        // Two of them can show, so each says what it copies.
        let label = if place == COPY {
            "Copy the command"
        } else {
            "Copy the line for Docker"
        };
        let copy = icon_button(id, IconName::Copy, label, true, cx)
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            });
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
            .bg(tokens.chrome)
            .font_family(tokens.mono_font.clone())
            .text_size(tokens.mono_size)
            .child(div().flex_1().min_w_0().child(text))
            .child(self.setup.ring.place(place, copy, window, &tokens))
            .into_any_element()
    }

    pub(super) fn setup_ring(&self) -> &Ring {
        &self.setup.ring
    }
}

impl Install {
    fn add(&mut self, progress: InstallProgress) {
        match progress {
            InstallProgress::Step(step) => {
                let known = self.steps.iter().position(|other| *other == step);
                self.now = known.unwrap_or_else(|| {
                    self.steps.push(step);
                    self.steps.len() - 1
                });
            }
            InstallProgress::Line(line) => {
                if self.log.len() == MOST_LINES {
                    self.log.remove(0);
                }
                self.log.push(line);
            }
            InstallProgress::Ended(_) => {}
        }
    }
}

fn tool_row(tool: Tool, state: &ToolState, tokens: &Tokens) -> Control {
    let (word, found) = match state {
        ToolState::Found { version } => (version.clone(), true),
        ToolState::Missing => ("Not installed".to_owned(), false),
        ToolState::Failed(_) => ("Does not work".to_owned(), false),
    };
    let why = match state {
        ToolState::Failed(error) => error.cause.clone(),
        _ => None,
    };
    let mark = if found {
        div().text_color(tokens.run).child(icon(IconName::Check))
    } else {
        div()
            .size(px(9.))
            .rounded_full()
            .border(px(1.5))
            .border_color(tokens.ink3)
    };
    div()
        .id(("tool", tool as usize))
        .test_support()
        .role(Role::ListItem)
        .aria_label(format!("{}, {word}", tool.name()))
        .min_h(sized(48.))
        .flex()
        .items_center()
        .gap(px(10.))
        .border_b_1()
        .border_color(tokens.line)
        .child(
            div()
                .w(px(15.))
                .flex_none()
                .flex()
                .justify_center()
                .child(mark),
        )
        .child(
            div().flex_1().min_w_0().child(tool.name()).child(
                div()
                    .text_size(tokens.label_size())
                    .text_color(tokens.ink3)
                    .child(why.unwrap_or_else(|| tool.purpose().to_owned())),
            ),
        )
        .map(|row| {
            if found {
                row.child(div().text_color(tokens.ink2).child(word))
            } else {
                row.child(badge(word, tokens))
            }
        })
}

fn title(text: &'static str) -> AnyElement {
    div()
        .pt(px(4.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
        .into_any_element()
}

fn note(text: &'static str, tokens: &Tokens) -> AnyElement {
    let note: Div = div().text_color(tokens.ink2).child(text);
    note.into_any_element()
}
