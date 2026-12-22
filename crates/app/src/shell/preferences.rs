//! The settings dialog, and the config file behind it.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use engine::{ConfigChange, EngineError, change_config};
use gpui_kit::{
    AnyElement, AppContext, Context, FontWeight, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, component::IconName, div, font, px,
};

use super::{
    Shell,
    dialog::{Dialog, Ring, choice, frame},
    work::reason,
};
use crate::{
    layout::sized,
    settings::{self, Key, MONO_SIZES, Settings, Stamp, ThemeChoice, UI_SIZES},
    theme::Tokens,
    widgets::{button, icon_button, link},
};

const SAVE_AFTER: Duration = Duration::from_millis(300);
/// Looks only at the date of the file, and only while the window can be seen.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// The places of the keys. The themes are the first three.
const UI_FONT: usize = 3;
const UI_SIZE: usize = 4;
const MONO_FONT: usize = 6;
const MONO_SIZE: usize = 7;
const TERMINAL: usize = 9;
const TOOLS: usize = 10;
const DEFAULTS: usize = 11;
const DONE: usize = 12;

pub(super) struct Preferences {
    path: Option<PathBuf>,
    /// The file as it was when last read or written.
    seen: Stamp,
    /// Changed in the window, and not in the file yet.
    unsaved: BTreeMap<Key, ConfigChange>,
    saving: Option<Task<()>>,
    /// Why the last change is not in the file.
    error: Option<EngineError>,
    fonts: Fonts,
    terminals: Vec<SharedString>,
    ring: Ring,
    _watching: Task<()>,
}

/// Empty until they were read.
#[derive(Debug, Clone, Default)]
struct Fonts {
    all: Vec<SharedString>,
    fixed_width: Vec<SharedString>,
}

impl Preferences {
    /// Reads the settings, and returns what the user has to know about them.
    pub(super) fn load(
        path: Option<PathBuf>,
        cx: &mut Context<'_, Shell>,
    ) -> (Self, Option<String>) {
        let mut said = None;
        let mut seen = None;
        if let Some(path) = &path {
            seen = settings::stamp(path);
            let settings = Settings::load(path).map(|(settings, wrong)| {
                said = wrong_values(&wrong);
                settings
            });
            let settings = settings.unwrap_or_else(|error| {
                said = Some(format!(
                    "The settings could not be read: {error}. Correct {}",
                    path.display()
                ));
                Settings::default()
            });
            cx.set_global(settings);
        }
        let watching = match path.clone() {
            Some(path) => watch(path, cx),
            None => Task::ready(()),
        };
        let preferences = Self {
            path,
            seen,
            unsaved: BTreeMap::new(),
            saving: None,
            error: None,
            fonts: Fonts::default(),
            terminals: vec![],
            ring: Ring::new(DONE + 1, cx),
            _watching: watching,
        };
        (preferences, said)
    }

    /// Without waiting: the app is closing.
    pub(super) fn save_now(&self) {
        let changes: Vec<_> = self.unsaved.values().cloned().collect();
        if let Some(path) = &self.path
            && !changes.is_empty()
            && let Err(error) = change_config(path, &changes)
        {
            tracing::warn!(%error, "settings not saved");
        }
    }
}

fn watch(path: PathBuf, cx: &Context<'_, Shell>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(LOOK_EVERY).await;
            let looks = this.update(cx, |this, _| {
                (!this.usage.unseen && this.preferences.unsaved.is_empty())
                    .then_some(this.preferences.seen)
            });
            let Ok(looks) = looks else { break };
            let Some(seen) = looks else { continue };
            let path = path.clone();
            let read = cx.background_spawn(async move {
                let now = settings::stamp(&path);
                (now != seen).then(|| (now, Settings::load(&path)))
            });
            if let Some((now, settings)) = read.await
                && this
                    .update(cx, |this, cx| this.config_changed(now, settings, cx))
                    .is_err()
            {
                break;
            }
        }
    })
}

fn wrong_values(wrong: &[String]) -> Option<String> {
    (!wrong.is_empty()).then(|| {
        format!(
            "In config.toml, {}. The default is used.",
            wrong.join(", and ")
        )
    })
}

impl Shell {
    /// Another program wrote the file.
    fn config_changed(
        &mut self,
        now: Stamp,
        settings: Result<(Settings, Vec<String>), String>,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.preferences.unsaved.is_empty() {
            // Changed here in the meantime. After that is saved, this is read again.
            return;
        }
        self.preferences.seen = now;
        match settings {
            Ok((settings, wrong)) => {
                if let Some(said) = wrong_values(&wrong) {
                    self.notice = Some(said);
                }
                cx.set_global(settings);
                self.apply_settings(cx);
                self.check_installed(cx);
            }
            Err(error) => {
                self.notice = Some(format!(
                    "config.toml could not be read, so the settings stay as they were: {error}"
                ));
                cx.notify();
            }
        }
    }

    fn apply_settings(&mut self, cx: &mut Context<'_, Self>) {
        Tokens::follow(cx.window_appearance(), cx);
        // Rows have another height now.
        self.list.remeasure();
        self.remeasure_logs();
        cx.notify();
    }

    fn change_settings(
        &mut self,
        keys: &[Key],
        change: impl FnOnce(&mut Settings),
        cx: &mut Context<'_, Self>,
    ) {
        let mut settings = Settings::of(cx);
        change(&mut settings);
        for key in keys {
            let new = settings.change(*key, true);
            self.preferences.unsaved.insert(*key, new);
        }
        cx.set_global(settings);
        self.apply_settings(cx);
        self.save_settings(cx);
    }

    fn restore_defaults(&mut self, cx: &mut Context<'_, Self>) {
        let settings = Settings::default();
        for key in Key::ALL {
            // What the file does not have is the default already.
            let new = settings.change(key, false);
            self.preferences.unsaved.insert(key, new);
        }
        cx.set_global(settings);
        self.apply_settings(cx);
        self.save_settings(cx);
    }

    /// One write at a time, of all that changed meanwhile.
    fn save_settings(&mut self, cx: &mut Context<'_, Self>) {
        let Some(path) = self.preferences.path.clone() else {
            return;
        };
        if self.preferences.saving.is_some() {
            return;
        }
        self.preferences.saving = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SAVE_AFTER).await;
                let Ok(changes) = this.update(cx, |this, _| this.preferences.unsaved.clone())
                else {
                    return;
                };
                let (path, list) = (path.clone(), changes.values().cloned().collect::<Vec<_>>());
                let written = cx.background_spawn(async move {
                    let written = change_config(&path, &list);
                    (written, settings::stamp(&path))
                });
                let (written, seen) = written.await;
                let more = this.update(cx, |this, cx| {
                    let preferences = &mut this.preferences;
                    preferences
                        .unsaved
                        .retain(|key, change| changes.get(key) != Some(change));
                    preferences.seen = seen;
                    preferences.error = written.err();
                    let more = !preferences.unsaved.is_empty();
                    if !more {
                        preferences.saving = None;
                    }
                    if let Some(error) = &preferences.error
                        && !matches!(this.dialog, Some(Dialog::Settings))
                    {
                        this.notice = Some(error.to_string());
                    }
                    cx.notify();
                    more
                });
                if !matches!(more, Ok(true)) {
                    return;
                }
            }
        }));
    }

    /// Fonts and terminals can be removed from the Mac. Fonts take longer to read, so only when one
    /// is chosen.
    pub(super) fn check_installed(&mut self, cx: &mut Context<'_, Self>) {
        let settings = Settings::of(cx);
        if settings.ui_font.is_some() || settings.mono_font.is_some() {
            self.read_fonts(cx);
        }
        // Also for the list of them next to a shell.
        self.read_terminals(cx);
    }

    fn read_fonts(&mut self, cx: &mut Context<'_, Self>) {
        let text = cx.text_system().clone();
        let read = cx.background_spawn(async move {
            let all: Vec<SharedString> =
                text.all_font_names().into_iter().map(Into::into).collect();
            let is_fixed = |name: &&SharedString| {
                let id = text.resolve_font(&font((*name).clone()));
                let width = |letter| text.advance(id, px(100.), letter).map(|size| size.width);
                matches!((width('i'), width('W')), (Ok(narrow), Ok(wide)) if narrow == wide)
            };
            let fixed_width = all.iter().filter(is_fixed).cloned().collect();
            Fonts { all, fixed_width }
        });
        cx.spawn(async move |this, cx| {
            let fonts = read.await;
            let shown = this.update(cx, |this, cx| {
                let keys = [Key::UiFont, Key::MonoFont];
                this.preferences.fonts = fonts;
                let all = this.preferences.fonts.all.clone();
                this.drop_missing(&keys, &all, cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed before the fonts were read");
            }
        })
        .detach();
    }

    fn read_terminals(&mut self, cx: &mut Context<'_, Self>) {
        let answer = self.source.backend.terminals();
        cx.spawn(async move |this, cx| {
            let Ok(terminals) = answer.await else { return };
            let shown = this.update(cx, |this, cx| {
                let all: Vec<SharedString> = terminals.into_iter().map(Into::into).collect();
                this.preferences.terminals.clone_from(&all);
                this.drop_missing(&[Key::Terminal], &all, cx);
            });
            if shown.is_err() {
                tracing::debug!("the window closed before the terminals were read");
            }
        })
        .detach();
    }

    /// The file keeps the name: it may be installed again.
    fn drop_missing(&mut self, keys: &[Key], all: &[SharedString], cx: &mut Context<'_, Self>) {
        let mut settings = Settings::of(cx);
        let gone = settings.drop_missing(keys, all);
        if !gone.is_empty() {
            self.notice = Some(format!(
                "{} is not on this Mac any more. The system's own is used.",
                gone.join(" and ")
            ));
            cx.set_global(settings);
            self.apply_settings(cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if matches!(self.dialog, Some(Dialog::Settings)) {
            return self.close_dialog(window, cx);
        }
        if self.is_asking() || self.is_covered() {
            return;
        }
        self.overlay = None;
        self.preferences.error = None;
        self.read_fonts(cx);
        self.read_terminals(cx);
        self.show_settings(DONE, window, cx);
    }

    fn show_settings(&mut self, place: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.dialog = Some(Dialog::Settings);
        self.preferences.ring.focus(place, window, cx);
        cx.notify();
    }

    /// Goes back to the settings from one of their lists.
    pub(super) fn picked(
        &mut self,
        key: Key,
        name: Option<Option<SharedString>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(name) = name {
            self.change_settings(&[key], |settings| settings.set_name(key, name), cx);
        }
        let place = match key {
            Key::UiFont => UI_FONT,
            Key::MonoFont => MONO_FONT,
            _ => TERMINAL,
        };
        self.show_settings(place, window, cx);
    }

    /// The names to choose from. More can come while the list is open.
    pub(super) fn names(&self, key: Key) -> Vec<SharedString> {
        match key {
            Key::UiFont => self.preferences.fonts.all.clone(),
            Key::MonoFont => self.preferences.fonts.fixed_width.clone(),
            _ => self.preferences.terminals.clone(),
        }
    }

    pub(super) fn settings_ring(&self) -> &Ring {
        &self.preferences.ring
    }

    pub(super) fn render_preferences(
        &self,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let settings = Settings::of(cx);
        let ring = &self.preferences.ring;
        ring.clear();
        let themes = ThemeChoice::ALL
            .into_iter()
            .enumerate()
            .map(|(place, theme)| {
                let one = choice(theme.key(), theme.label(), settings.theme == theme, &tokens)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_settings(&[Key::Theme], |settings| settings.theme = theme, cx);
                    }));
                ring.place(place, one, window, &tokens)
            });
        let themes: Vec<_> = themes.collect();
        let mut body = vec![
            row(Key::Theme.label(), &tokens)
                .children(themes)
                .into_any_element(),
            self.render_name(Key::UiFont, UI_FONT, &settings, window, cx),
            self.render_size(Key::UiSize, UI_SIZE, settings.ui_size, window, cx),
            self.render_name(Key::MonoFont, MONO_FONT, &settings, window, cx),
            self.render_size(Key::MonoSize, MONO_SIZE, settings.mono_size, window, cx),
            sample(&tokens),
            self.render_name(Key::Terminal, TERMINAL, &settings, window, cx),
        ];
        let tools = link("tools", self.tools_word(), cx)
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .on_click(cx.listener(|this, _, window, cx| {
                this.dialog = None;
                this.open_tools(window, cx);
            }));
        body.push(
            row("Colima and Docker tools", &tokens)
                .child(ring.place(TOOLS, tools, window, &tokens))
                .into_any_element(),
        );
        let error = self.preferences.error.as_ref();
        body.extend(error.map(|error| reason(error, &tokens)));
        let defaults = button("defaults", "Restore defaults", true, cx)
            .on_click(cx.listener(|this, _, _, cx| this.restore_defaults(cx)));
        let done = button("done", "Done", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
        let buttons = [
            ring.place(DEFAULTS, defaults, window, &tokens),
            ring.place(DONE, done, window, &tokens),
        ];
        let buttons = buttons.map(IntoElement::into_any_element);
        frame("Settings", body, buttons, &tokens)
    }

    fn render_name(
        &self,
        key: Key,
        place: usize,
        settings: &Settings,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let now = settings.name(key).cloned().unwrap_or("System".into());
        let label = format!("{}, {now}", key.label());
        let pick = button(key.name(), now, true, cx)
            .aria_label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.dialog = None;
                this.pick(key, window, cx);
            }));
        row(key.label(), &tokens)
            .child(self.preferences.ring.place(place, pick, window, &tokens))
            .into_any_element()
    }

    fn render_size(
        &self,
        key: Key,
        place: usize,
        size: u16,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let sizes = if key == Key::UiSize {
            UI_SIZES
        } else {
            MONO_SIZES
        };
        let step = |id: &'static str, icon, word: &str, new: u16, cx: &mut Context<'_, Self>| {
            let label = format!("{word} {}", key.label().to_lowercase());
            let on = sizes.contains(&new);
            icon_button((id, place), icon, label, on, cx)
                .border_1()
                .border_color(tokens.line)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if on {
                        let change = |settings: &mut Settings| match key {
                            Key::UiSize => settings.ui_size = new,
                            _ => settings.mono_size = new,
                        };
                        this.change_settings(&[key], change, cx);
                    }
                }))
        };
        let less = step("less", IconName::Minus, "Smaller", size - 1, cx);
        let more = step("more", IconName::Plus, "Larger", size + 1, cx);
        let ring = &self.preferences.ring;
        row(key.label(), &tokens)
            .child(ring.place(place, less, window, &tokens))
            .child(
                div()
                    .w(sized(48.))
                    .flex()
                    .justify_center()
                    .child(format!("{size} px")),
            )
            .child(ring.place(place + 1, more, window, &tokens))
            .into_any_element()
    }
}

fn row(label: &'static str, tokens: &Tokens) -> gpui_kit::Div {
    div()
        .min_h(sized(34.))
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            div()
                .flex_1()
                .flex_shrink_0()
                .text_color(tokens.ink2)
                .child(label),
        )
}

/// What the terminal font is for.
fn sample(tokens: &Tokens) -> AnyElement {
    div()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(7.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.chrome)
        .child(
            div()
                .flex()
                .gap(px(8.))
                .font_family(tokens.mono_font.clone())
                .text_size(tokens.mono_size)
                .child(div().text_color(tokens.ink3).child("22:41:03"))
                .child(
                    div()
                        .text_color(tokens.run)
                        .font_weight(FontWeight::MEDIUM)
                        .child("INFO"),
                )
                .child("cache refreshed, 214 keys"),
        )
        .child(
            div()
                .text_size(tokens.label_size())
                .text_color(tokens.ink3)
                .child("The terminal font is for logs, paths and image names."),
        )
        .into_any_element()
}
