//! What a key, a menu or a button can ask for.

use gpui_kit::{App, KeyBinding, Menu, MenuItem};

gpui_kit::actions!(
    colima_gui,
    [
        Quit,
        CloseTab,
        NextTab,
        PreviousTab,
        GoBack,
        GoForward,
        ToggleSidebar,
        CloseDetails
    ]
);

/// Goes to a tab by its place in the bar, from 1. The list is the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = colima_gui, no_json)]
pub struct GoToTab(pub usize);

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-]", NextTab, None),
        KeyBinding::new("cmd-shift-[", PreviousTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("cmd-[", GoBack, None),
        KeyBinding::new("cmd-]", GoForward, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("escape", CloseDetails, None),
    ]);
    let numbers = [
        "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9",
    ];
    cx.bind_keys(
        numbers
            .into_iter()
            .zip(1..)
            .map(|(key, n)| KeyBinding::new(key, GoToTab(n), None)),
    );
    cx.set_menus([
        Menu::new("Colima").items([MenuItem::action("Quit", Quit)]),
        Menu::new("View").items([
            MenuItem::action("Show or Hide Sidebar", ToggleSidebar),
            MenuItem::separator(),
            MenuItem::action("Back", GoBack),
            MenuItem::action("Forward", GoForward),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Next Tab", NextTab),
            MenuItem::action("Previous Tab", PreviousTab),
            MenuItem::action("Close Tab", CloseTab),
        ]),
    ]);
}
