# 02 App shell and navigation

**Goal:** the window with its sidebar, tabs, history and saved layout.

**Design:** `DESIGN.md`, Structure, Tokens, Building it in GPUI.

## Behaviour

- **Sidebar, top:** Containers, Volumes, Images, Networks, each with a count badge right after the name. Below: **All projects** and the projects of that section. At the bottom: the profile and its memory use.
- **Projects** are sorted once, when the app opens or the profile changes: running first, then by name. New ones go at the end of their group. The order never changes while the user works.
- **Worktrees** are nested under their parent in the sidebar only. The parent's lists and counts never include them. Folded, the parent's status mark covers them.
- **Status mark** of a project: the worst inside it, in the order unhealthy, looping, running, stopped.
- **Tabs:** one bar per section. The first tab is the list. Picking a project goes to the list and filters it. A container's tab is named `project / container`; the project name is cut first. Opening an open container goes to its tab.
- **Back and Forward** step through lists, projects, tabs and profiles. Back reopens a closed tab. Skip places that no longer exist. The details sidebar is not a step. Going somewhere new clears Forward.
- **Resize:** drag the sidebar's edge from 200 to 400 px, always leaving 420 px for the content. Double-click resets to 236.
- **Hide:** `⌘B`. The traffic lights stay clear of the tabs.
- Until volumes, images and networks exist (10), leave those sections out rather than showing empty ones.

## Shared with the CLI

Grouping, nesting, status and sort order are in `engine::model`. History, tabs, folds and widths are in `app`. This feature also adds the worktree's `parent` and `ticket` to `colimactl ps` and `colimactl projects`.

## Config

A worktree's parent is set in `config.toml`:

```toml
[[group]]
name = "Worktrees"
project_pattern = "^shop-wt-(?<ticket>.+)_[0-9a-f]{8}$"
parent = "shop"
```

The `ticket` part is the display name. Without one, use the project name. If the parent has no containers, still show it, so its worktrees have a place.

## Saved state

`~/.config/colima-gui/state.toml`, separate from the user's config: window size, sidebar width and visibility, and folds, open tabs and last project per profile. Write to a temporary file and rename it. A broken file is ignored, with a warning in the log.

## Acceptance

- Tests cover grouping, nesting, sort order, status, history (including closed tabs and deleted projects) and the width limits. These are plain functions, not views.
- Closing and opening the app restores the layout. Tabs of deleted containers are dropped.
- Light, dark and system themes use the tokens in `DESIGN.md`.
- The window works at 900 × 600 px, with the sidebar shown and hidden.

## As built

- The arc of a looping project stands still. Turning it would redraw the window for as long as anything loops.
- The profile shows its name and state. Its memory use comes with the stats (06).
- `theme` in `config.toml` (`system`, `light`, `dark`) is read at start. The settings dialog (09) writes it.
- `cargo nextest run -p colima-gui` draws the window into `target/pictures`, to look at after a change to the design.
- The Colima page has the tab bar for itself. The other tabs are back when it closes.
