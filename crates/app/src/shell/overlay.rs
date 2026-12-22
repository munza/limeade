//! Search, the list of all actions and the list of shortcuts, over the window.

use engine::ResourceKind;
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window,
    accesskit::Role,
    base::TestSupportExt,
    component::{
        IndexPath,
        command::{Command, CommandGroup, CommandItem, CommandState},
    },
    div, px,
};

use super::{Shell, commands::Group, resources::KINDS};
use crate::{
    actions::SHORTCUTS,
    layout::sized,
    nav::{Filter, Place},
    search::{self, Entry, Goal},
    settings::{Key, Settings},
    theme::Tokens,
    tree,
};

/// More than anyone reads. The next letter shortens the list.
const MOST: usize = 50;

pub(super) enum Overlay {
    Search(Entity<CommandState>),
    /// As they were on opening, so that nothing moves under the user's finger.
    Actions(Entity<CommandState>, Vec<Group>),
    Shortcuts(FocusHandle),
    /// Names for one of the settings.
    Pick(Entity<CommandState>, Key),
    /// The terminals, for a shell in this container.
    Terminals(Entity<CommandState>, String),
}

impl Shell {
    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if matches!(self.overlay, Some(Overlay::Search(_))) {
            return self.close_overlay(window, cx);
        }
        self.open_palette(Overlay::Search, window, cx);
    }

    pub(super) fn toggle_actions(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if matches!(self.overlay, Some(Overlay::Actions(..))) {
            return self.close_overlay(window, cx);
        }
        let groups = self.commands();
        self.open_palette(|state| Overlay::Actions(state, groups), window, cx);
    }

    pub(super) fn toggle_shortcuts(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if matches!(self.overlay, Some(Overlay::Shortcuts(_))) {
            return self.close_overlay(window, cx);
        }
        if !self.is_asking() && !self.is_covered() {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            self.overlay = Some(Overlay::Shortcuts(focus));
            cx.notify();
        }
    }

    fn open_palette(
        &mut self,
        overlay: impl FnOnce(Entity<CommandState>) -> Overlay,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // A question waits for its answer first.
        if self.is_asking() || self.is_covered() {
            return;
        }
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        self.overlay = Some(overlay(state));
        cx.notify();
    }

    pub(super) fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(Overlay::Pick(_, key)) = self.overlay.take() {
            return self.picked(key, None, window, cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn pick(&mut self, key: Key, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.open_palette(|state| Overlay::Pick(state, key), window, cx);
    }

    pub(super) fn choose_terminal(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = id.to_owned();
        self.open_palette(|state| Overlay::Terminals(state, id), window, cx);
    }

    fn searchable(&self) -> Vec<Entry> {
        let projects = self
            .order
            .arrange(&self.projects)
            .into_iter()
            .map(|project| Entry {
                name: tree::label(project).to_owned(),
                other: project.name.clone().unwrap_or_default(),
                goal: Goal::Project(project.name.clone()),
            });
        let containers = self.snapshot.containers.iter().map(|container| Entry {
            name: self.title(container),
            other: format!("{} {}", container.name, container.image),
            goal: Goal::Container(container.id.clone()),
        });
        let resources = KINDS.into_iter().flat_map(|kind| {
            let all = self.resources_of(kind).unwrap_or_default().iter();
            all.map(move |one| Entry {
                name: one.name.clone(),
                other: format!("{} {}", one.id, one.tags.join(" ")),
                goal: Goal::Resource(kind, one.id.clone()),
            })
        });
        projects.chain(containers).chain(resources).collect()
    }

    /// Shows a search result: a project's list, or a container with its details.
    fn reach(&mut self, goal: &Goal, cx: &mut Context<'_, Self>) {
        match goal {
            Goal::Project(name) => self.go(Place::List(Filter::project(name.as_deref())), cx),
            Goal::Container(id) => self.show_container(id, cx),
            Goal::Resource(kind, id) => self.show_resource(*kind, id, cx),
        }
    }

    pub(super) fn render_overlay(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let tokens = Tokens::of(cx);
        let (label, body) = match self.overlay.as_ref()? {
            Overlay::Search(state) => ("Search", self.render_search(state, cx)),
            Overlay::Actions(state, groups) => {
                ("All actions", Self::render_actions(state, groups, cx))
            }
            Overlay::Shortcuts(focus) => ("Shortcuts", render_shortcuts(focus, &tokens)),
            Overlay::Pick(state, key) => (
                key.label(),
                Self::render_names(state, *key, &self.names(*key), cx),
            ),
            Overlay::Terminals(state, id) => (
                "Open shell in",
                self.render_terminals(state, id.clone(), cx),
            ),
        };
        Some(
            div()
                .id("overlay-back")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(90.))
                .bg(gpui_kit::black().opacity(0.45))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
                )
                .child(
                    div()
                        .id("overlay")
                        .test_support()
                        .role(Role::Dialog)
                        .aria_label(label)
                        .w(sized(560.))
                        .max_h(px(480.))
                        .flex()
                        .flex_col()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(tokens.line)
                        .bg(tokens.pane)
                        .shadow_lg()
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn render_search(
        &self,
        state: &Entity<CommandState>,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let entries = self.searchable();
        let query = state.read(cx).query(cx);
        let found: Vec<Entry> = search::find(&entries, &query)
            .into_iter()
            .take(MOST)
            .cloned()
            .collect();
        let items = found.iter().map(|entry| {
            let kind = match entry.goal {
                Goal::Project(_) => "Project",
                Goal::Container(_) => "Container",
                Goal::Resource(ResourceKind::Volume, _) => "Volume",
                Goal::Resource(ResourceKind::Image, _) => "Image",
                Goal::Resource(ResourceKind::Network, _) => "Network",
            };
            line(&entry.name, Some(kind.into()), &tokens)
        });
        let typed = cx.weak_entity();
        let command = Command::new(state)
            .filterable(false)
            .bordered(false)
            .placeholder("Search containers, projects, volumes, images and networks")
            .items(items)
            .on_query(move |_, _, cx| {
                if typed.update(cx, |_, cx| cx.notify()).is_err() {
                    tracing::debug!("typed in a window that closed");
                }
            });
        finish(command, cx, move |this, index, window, cx| {
            this.close_overlay(window, cx);
            if let Some(entry) = found.get(index.row) {
                this.reach(&entry.goal, cx);
            }
        })
    }

    fn render_names(
        state: &Entity<CommandState>,
        key: Key,
        names: &[SharedString],
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let settings = Settings::of(cx);
        let now = settings.name(key);
        let system = names.iter().map(Some);
        let names: Vec<Option<SharedString>> = [None]
            .into_iter()
            .chain(system)
            .map(Option::<&_>::cloned)
            .collect();
        let items = names.iter().map(|name| {
            let mark = (name.as_ref() == now).then(|| "Now".to_owned());
            line(name.as_deref().unwrap_or("System"), mark, &tokens)
        });
        let command = Command::new(state)
            .bordered(false)
            .placeholder(if key == Key::Terminal {
                "Search terminals"
            } else {
                "Search fonts"
            })
            .items(items);
        finish(command, cx, move |this, index, window, cx| {
            this.overlay = None;
            this.picked(key, names.get(index.row).cloned(), window, cx);
        })
    }

    fn render_terminals(
        &self,
        state: &Entity<CommandState>,
        id: String,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let usual = Settings::of(cx).terminal;
        let names = self.names(Key::Terminal);
        let items = names.iter().map(|name| {
            let mark = (Some(name) == usual.as_ref()).then(|| "In Settings".to_owned());
            line(name, mark, &tokens)
        });
        let command = Command::new(state)
            .bordered(false)
            .placeholder("Open shell in")
            .items(items);
        finish(command, cx, move |this, index, window, cx| {
            this.close_overlay(window, cx);
            this.open_shell_in(&id, names.get(index.row).cloned(), cx);
        })
    }

    fn render_actions(
        state: &Entity<CommandState>,
        groups: &[Group],
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let command = Command::new(state)
            .bordered(false)
            .placeholder("Search actions");
        let command = groups.iter().fold(command, |command, group| {
            let lines = group.entries.iter().map(|entry| {
                line(&entry.name, entry.keys.clone(), &tokens).keywords([group.title.clone()])
            });
            command.group(CommandGroup::new().label(group.title.clone()).items(lines))
        });
        let groups = groups.to_vec();
        finish(command, cx, move |this, index, window, cx| {
            this.close_overlay(window, cx);
            let group = groups.get(index.section);
            if let Some(entry) = group.and_then(|group| group.entries.get(index.row)) {
                this.run(entry.clone(), window, cx);
            }
        })
    }
}

/// What all lists share: how a choice and Esc reach the window.
fn finish(
    command: Command,
    cx: &Context<'_, Shell>,
    chosen: impl Fn(&mut Shell, IndexPath, &mut Window, &mut Context<'_, Shell>) + 'static,
) -> AnyElement {
    let shell = cx.weak_entity();
    let left = shell.clone();
    command
        // Its own corners would show outside the frame's.
        .rounded(px(8.))
        .bg(Tokens::of(cx).pane)
        .empty(|_, _, _| div().p(px(14.)).child("Nothing matches"))
        .on_confirm(move |index, window, cx| {
            if shell
                .update(cx, |this, cx| chosen(this, index, window, cx))
                .is_err()
            {
                tracing::debug!("chosen in a window that closed");
            }
        })
        .on_cancel(move |window, cx| {
            if left
                .update(cx, |this, cx| this.close_overlay(window, cx))
                .is_err()
            {
                tracing::debug!("left a window that closed");
            }
        })
        .into_any_element()
}

fn line(name: &str, end: Option<String>, tokens: &Tokens) -> CommandItem {
    let name: SharedString = name.to_owned().into();
    let end: Option<SharedString> = end.map(Into::into);
    let ink = tokens.ink3;
    CommandItem::new().label(name.clone()).child(move |_, _| {
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
            .children(
                end.clone()
                    .map(|end| div().flex_none().text_color(ink).child(end)),
            )
    })
}

fn render_shortcuts(focus: &FocusHandle, tokens: &Tokens) -> AnyElement {
    let lines = SHORTCUTS.iter().map(|shortcut| {
        div()
            .flex()
            .justify_between()
            .py(px(3.))
            .child(shortcut.name)
            .child(div().text_color(tokens.ink3).child(shortcut.text()))
    });
    div()
        .id("shortcuts")
        .track_focus(focus)
        .min_h_0()
        .overflow_y_scroll()
        .p(px(18.))
        .child(
            div()
                .pb(px(8.))
                .text_size(sized(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Shortcuts"),
        )
        .children(lines)
        .into_any_element()
}
