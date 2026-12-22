//! What a key, a menu or a button can ask for. Bindings, tooltips and the list of shortcuts all
//! come from one table, so they cannot differ.

use std::rc::Rc;

use gpui_kit::{
    Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke, Menu, MenuItem,
    component::kbd::Kbd,
};

gpui_kit::actions!(
    limeade_app,
    [
        Quit,
        Search,
        ShowActions,
        ShowShortcuts,
        Dismiss,
        GoToContainers,
        GoToVolumes,
        GoToImages,
        GoToNetworks,
        Tick,
        GoBack,
        GoForward,
        NextTab,
        PreviousTab,
        CloseTab,
        ToggleSidebar,
        MoveUp,
        MoveDown,
        MoveLeft,
        MoveRight,
        Activate,
        Restart,
        StartOrStop,
        Remove,
        OpenPort,
        CopyId,
        NextButton,
        PreviousButton,
        OpenLogs,
        OpenShell,
        FilterLogs,
        FollowLogs,
        CopyLines,
        ShowPanes,
        ShowSettings,
    ]
);

/// Goes to a tab by its place in the bar, from 1. The list is the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = limeade_app, no_json)]
pub struct GoToTab(pub usize);

/// Where a shortcut works. Nothing in the window reacts while a dialog is over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Everywhere,
    Window,
    Dialog,
}

impl Reach {
    #[must_use]
    pub fn context(self) -> Option<&'static str> {
        match self {
            Self::Everywhere => None,
            Self::Window => Some("Main"),
            Self::Dialog => Some("Question"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    pub name: &'static str,
    pub reach: Reach,
    pub keys: &'static [&'static str],
    /// For keys that read better in another way than each on its own.
    shown: Option<&'static str>,
    /// Takes the place of the key in `keys`.
    action: fn(usize) -> Box<dyn Action>,
}

impl Shortcut {
    const fn new(
        name: &'static str,
        keys: &'static [&'static str],
        action: fn(usize) -> Box<dyn Action>,
    ) -> Self {
        Self {
            name,
            reach: Reach::Window,
            keys,
            shown: None,
            action,
        }
    }

    const fn in_reach(mut self, reach: Reach) -> Self {
        self.reach = reach;
        self
    }

    const fn shown(mut self, shown: &'static str) -> Self {
        self.shown = Some(shown);
        self
    }

    /// The keys as a Mac shows them.
    #[must_use]
    pub fn text(&self) -> String {
        self.shown.map_or_else(
            || {
                let first = self.keys.first().and_then(|key| Keystroke::parse(key).ok());
                first.map(|key| Kbd::format(&key)).unwrap_or_default()
            },
            str::to_owned,
        )
    }

    /// # Errors
    ///
    /// When a key or a context in the table is not one.
    pub fn bindings(&self, cx: &App) -> gpui_kit::Result<Vec<KeyBinding>> {
        let context = self.reach.context();
        let context = context.map(KeyBindingContextPredicate::parse).transpose()?;
        let context = context.map(Rc::new);
        let bind = |(index, key): (usize, &&str)| {
            let action = (self.action)(index);
            Ok(KeyBinding::load(
                key,
                action,
                context.clone(),
                false,
                None,
                cx,
            )?)
        };
        self.keys.iter().enumerate().map(bind).collect()
    }
}

pub const SHORTCUTS: &[Shortcut] = &[
    Shortcut::new("Search", &["cmd-p"], |_| Box::new(Search)).in_reach(Reach::Everywhere),
    Shortcut::new("All actions", &["cmd-k"], |_| Box::new(ShowActions)).in_reach(Reach::Everywhere),
    Shortcut::new("Containers", &["cmd-1"], |_| Box::new(GoToContainers)),
    Shortcut::new("Volumes", &["cmd-2"], |_| Box::new(GoToVolumes)),
    Shortcut::new("Images", &["cmd-3"], |_| Box::new(GoToImages)),
    Shortcut::new("Networks", &["cmd-4"], |_| Box::new(GoToNetworks)),
    Shortcut::new("Back", &["cmd-["], |_| Box::new(GoBack)),
    Shortcut::new("Forward", &["cmd-]"], |_| Box::new(GoForward)),
    Shortcut::new(
        "Go to tab",
        &[
            "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
            "ctrl-9",
        ],
        |index| Box::new(GoToTab(index + 1)),
    )
    .shown("⌃1 to ⌃9"),
    Shortcut::new("Previous tab", &["cmd-shift-[", "ctrl-shift-tab"], |_| {
        Box::new(PreviousTab)
    }),
    Shortcut::new("Next tab", &["cmd-shift-]", "ctrl-tab"], |_| {
        Box::new(NextTab)
    }),
    Shortcut::new("Close tab", &["cmd-w"], |_| Box::new(CloseTab)),
    Shortcut::new("Move or scroll up", &["up"], |_| Box::new(MoveUp)),
    Shortcut::new("Move or scroll down", &["down"], |_| Box::new(MoveDown)),
    Shortcut::new("Fold, or move left", &["left"], |_| Box::new(MoveLeft)),
    Shortcut::new("Unfold, or move right", &["right"], |_| Box::new(MoveRight)),
    Shortcut::new("Show details, then open logs", &["enter"], |_| {
        Box::new(Activate)
    })
    .shown("↩"),
    Shortcut::new("Close details or a dialog", &["escape"], |_| {
        Box::new(Dismiss)
    })
    .in_reach(Reach::Everywhere)
    .shown("Esc"),
    Shortcut::new(
        "Other button of a dialog",
        &["tab", "shift-tab", "right", "left", "down", "up"],
        |index| {
            if index % 2 == 0 {
                Box::new(NextButton)
            } else {
                Box::new(PreviousButton)
            }
        },
    )
    .in_reach(Reach::Dialog)
    .shown("⇥"),
    Shortcut::new("Open logs", &["cmd-l"], |_| Box::new(OpenLogs)),
    Shortcut::new("Open shell", &["cmd-t"], |_| Box::new(OpenShell)),
    Shortcut::new("Filter logs", &["cmd-f"], |_| Box::new(FilterLogs)),
    Shortcut::new("Follow new lines", &["end"], |_| Box::new(FollowLogs)),
    Shortcut::new("Copy the selected lines", &["cmd-c"], |_| {
        Box::new(CopyLines)
    }),
    Shortcut::new("Show all panes", &["cmd-0"], |_| Box::new(ShowPanes)),
    Shortcut::new("Restart", &["cmd-r"], |_| Box::new(Restart)),
    Shortcut::new("Start or stop", &["cmd-."], |_| Box::new(StartOrStop)),
    Shortcut::new("Remove what is not in use", &["cmd-backspace"], |_| {
        Box::new(Remove)
    }),
    Shortcut::new("Tick a volume, image or network", &["space"], |_| {
        Box::new(Tick)
    })
    .shown("Space"),
    Shortcut::new("Open port", &["cmd-o"], |_| Box::new(OpenPort)),
    Shortcut::new("Copy the container's ID", &["cmd-shift-c"], |_| {
        Box::new(CopyId)
    }),
    Shortcut::new("Show or hide the sidebar", &["cmd-b"], |_| {
        Box::new(ToggleSidebar)
    }),
    Shortcut::new("Settings", &["cmd-,"], |_| Box::new(ShowSettings)).in_reach(Reach::Everywhere),
    Shortcut::new("Shortcuts", &["cmd-/"], |_| Box::new(ShowShortcuts)).in_reach(Reach::Everywhere),
    Shortcut::new("Quit", &["cmd-q"], |_| Box::new(Quit)).in_reach(Reach::Everywhere),
];

/// The keys of an action, if it has any.
#[must_use]
pub fn keys_of(action: &dyn Action) -> Option<String> {
    SHORTCUTS
        .iter()
        .find(|shortcut| (shortcut.action)(0).partial_eq(action))
        .map(Shortcut::text)
}

/// A button's label with its keys, such as "Back (⌘[)".
#[must_use]
pub fn labelled(label: &str, action: &dyn Action) -> String {
    match keys_of(action) {
        Some(keys) => format!("{label} ({keys})"),
        None => label.to_owned(),
    }
}

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    for shortcut in SHORTCUTS {
        match shortcut.bindings(cx) {
            Ok(bindings) => cx.bind_keys(bindings),
            Err(error) => tracing::error!(%error, name = shortcut.name, "shortcut not bound"),
        }
    }
    cx.set_menus([
        Menu::new("Limeade").items([
            MenuItem::action("Settings…", ShowSettings),
            MenuItem::separator(),
            MenuItem::action("Quit", Quit),
        ]),
        Menu::new("Container").items([
            MenuItem::action("Start or Stop", StartOrStop),
            MenuItem::action("Restart", Restart),
            MenuItem::action("Open Logs", OpenLogs),
            MenuItem::action("Open Shell", OpenShell),
            MenuItem::action("Open Port", OpenPort),
            MenuItem::action("Copy ID", CopyId),
            MenuItem::separator(),
            MenuItem::action("Remove…", Remove),
        ]),
        Menu::new("View").items([
            MenuItem::action("Search…", Search),
            MenuItem::action("All Actions…", ShowActions),
            MenuItem::separator(),
            MenuItem::action("Containers", GoToContainers),
            MenuItem::action("Volumes", GoToVolumes),
            MenuItem::action("Images", GoToImages),
            MenuItem::action("Networks", GoToNetworks),
            MenuItem::separator(),
            MenuItem::action("Show or Hide Sidebar", ToggleSidebar),
            MenuItem::action("Show All Panes", ShowPanes),
            MenuItem::action("Filter Logs", FilterLogs),
            MenuItem::separator(),
            MenuItem::action("Back", GoBack),
            MenuItem::action("Forward", GoForward),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Next Tab", NextTab),
            MenuItem::action("Previous Tab", PreviousTab),
            MenuItem::action("Close Tab", CloseTab),
        ]),
        Menu::new("Help").items([MenuItem::action("Shortcuts", ShowShortcuts)]),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_shortcuts_clash() {
        let mut taken: Vec<(&str, Reach)> = Vec::new();
        for shortcut in SHORTCUTS {
            assert!(!shortcut.name.is_empty() && !shortcut.text().is_empty());
            for key in shortcut.keys {
                assert!(Keystroke::parse(key).is_ok(), "{key}");
                let clash = taken.iter().any(|(other, reach)| {
                    // A dialog is never inside the window's own context.
                    let apart = *reach != shortcut.reach
                        && *reach != Reach::Everywhere
                        && shortcut.reach != Reach::Everywhere;
                    other == key && !apart
                });
                assert!(!clash, "{key} is taken twice");
                taken.push((key, shortcut.reach));
            }
        }
    }

    #[test]
    fn shows_keys_as_a_mac_does() {
        assert_eq!(labelled("Back", &GoBack), "Back (⌘[)");
        assert_eq!(keys_of(&PreviousTab).as_deref(), Some("⇧⌘["));
        assert_eq!(keys_of(&Remove).as_deref(), Some("⌘⌫"));
    }
}
