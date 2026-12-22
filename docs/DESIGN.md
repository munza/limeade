# Interface design

What to build, feature by feature, is in `docs/features/README.md`. This file covers how it looks and behaves as a whole.

The working mockup is `docs/design/mockup.html`. Open it in a browser. Its names and numbers are samples.

## Structure

| Level     | What it is                                            | Borrowed from          |
| --------- | ----------------------------------------------------- | ---------------------- |
| **Section** | One vertical tab: Containers, Volumes, Images, Networks; or Colima | An editor's views |
| **Tab**   | One container, or a list such as Volumes              | A browser's tabs |
| **Pane**  | Logs, Stats or Details inside a container's tab       | A terminal's panes            |

- Each section has one tab bar. The **Containers** bar holds the open containers of every project, and picking a project never changes it. Going to another section and back returns to the same tab.
- The first tab is always the list. Picking a project goes to it and filters it.
- While a container's tab is open, the sidebar highlights that container's project.
- A container's tab is always named `project / container`. When space is short, the project name is cut, not the container name.
- Opening a container that already has a tab goes to that tab.
- The top of the sidebar has 4 vertical tabs: **Containers**, **Volumes**, **Images** and **Networks**. The list below them belongs to the selected tab.
- Every tab groups by project, in the sidebar list and in the content. A project is a Compose project. A worktree is a full project with its own header and actions, nested under the project it was made from in the sidebar only. In the content it has its own panel. The list starts with **All projects**, which is selected by default. Clicking a project shows only its own items, never those of the projects nested in it. **All projects** shows every project, each worktree's panel right after its parent's. Volumes, images and networks are never grouped by status; each row shows its status instead.
- Items used by several projects go in **Shared**. Items with no Compose project label go in **No project**.
- Each Compose project has its own bordered panel. Containers without a project share a **No project** panel.
- When the app opens, projects with something running come first, then by name. The order does not shift while you work. Fully stopped projects start folded in **All projects**.
- With one project selected, its list does not fold. A dim row of column titles sits at the top. A **project panel** above the list has 3 rows: its name with start, restart and stop; its status, Compose file and parent project (50% of the width) beside CPU and memory (25% each); and links to its containers, volumes, images and networks. It is the same in all 4 sections. **Shared** has no panel.
- Clicking a container selects it and opens a **details sidebar** at the right, in a project and in **All projects**: status, stats, details, and buttons for Logs, Shell, Restart and Stop, or Start and Remove. `Esc` closes it. In a narrow window it lies over the list.
- **Logs**, or a double-click on the row, opens the container's tab. **Shell** opens the user's default terminal. The app has no terminal of its own.
- In **All projects**, projects fold. They also fold in the sidebar. Folded in the sidebar, a project's status mark also covers the ones nested in it. A header's actions leave nested projects alone, so starting a project does not start every old worktree. A folded header still shows how many run, and how many loop or are unhealthy.
- Actions are always visible: restart and stop on a running container, start and remove on a stopped one, and start, restart and stop on a header.
- A header's start acts on its stopped containers; restart and stop act on its running ones.
- Selecting volumes, images or networks puts **Remove** in that project's header, next to Clear, and removes only that project's selection. The header stays in view while scrolling.
- Rows keep their place when their state changes.
- The sidebar's right edge **drags to resize**, from 200 to 400 px, and always leaves 420 px for the content. Double-click resets it to 236. With the edge focused, `←` `→` resize it, `Home` and `End` go to the limits, `↩` resets. The width is saved.
- Counts in the sidebar are subtle badges right after the name. Running counts read `8/11`.
- The bottom of the sidebar shows the current **Colima profile**, its state and memory. Clicking it opens a menu with every profile and the current one's settings. Each profile is its own VM and Docker engine, so switching changes every list, and each profile keeps its own open tabs. The app connects only to the selected profile. The others' state comes from `colima list`, so their container count and memory use need one more read when the menu opens.
- Stop, restart and settings act on the selected profile only, and dialogs name it.
- A stopped profile shows no lists or counts, because its Docker engine cannot be read.
- **Settings** opens from the top of the sidebar or with `⌘,`: theme (System, Light, Dark), interface font and size, terminal font and size, and which terminal Shell opens (**System** unless changed). Changes apply at once and are saved in the app's config file. The terminal font is used for logs, paths and image names. The font lists show the fonts installed on the Mac. Colima's own settings stay in the profile menu.
- There is no separate list of problems. The status mark on each project in the sidebar shows the worst state inside it.
- **Back** and **Forward** sit left of the tabs. They step through the lists, projects, container tabs and profiles visited. Back reopens a closed tab, and skips places that no longer exist. Opening the details sidebar is not a step.
- When tabs do not fit, the bar scrolls and keeps the open tab in view. The actions always stay visible, as icons only in a narrow window.
- Actions for the open tab sit at the right of the tab bar. `⌘P` searches and `⌘K` lists every action.

## First run and failures

- **A tool is missing:** a full-window setup screen lists Colima, the Docker command line, Compose and Buildx, each with what it is for and its version or **Not installed**. One button installs what is missing with Homebrew, and the same steps are written out to do by hand. If Homebrew is missing too, it explains how to get it first.
- If only Compose or Buildx is missing, the app opens as usual. Compose up and down then open the same list in a dialog, which is also in Settings and `⌘K`.
- **Starting:** starting or restarting a profile shows its steps and, on request, the log. Other profiles stay usable.
- **Did not start:** the failed step stays marked, with the cause, the fix as the main button, the log, and the settings. Known errors get plain text; for others, show Colima's last error line. A force stop is offered only for a locked disk, and only runs when clicked.
- **Docker stops answering:** a bar above the list says so, with the time of the last good read, **Try now** and **Restart**. The list stays visible but dimmed, and its actions are off.
- **A container does not start:** the row says **Did not start** and the details sidebar gives the reason. After a group start, the message names those that failed.
- **No containers yet:** the list shows the command that starts a project in this profile.

`⌘K` lists these states in the mockup, under "States, in this mockup only". `sandbox` also fails its first start.

## Compose

- The project panel has **Compose up** and **Compose down**, apart from start, restart and stop. They are also in `⌘K`. **No project** and **Shared** have neither.
- Output appears in a panel between the project panel and the list, and stays until closed.
- **Up** needs the Compose file. If it is missing, the panel says so and Up is off. **Down** still works, by project name.
- **Down** asks first and lists the containers. It never removes volumes or images, and leaves nested worktrees alone. If a container uses an unnamed volume, the dialog warns that it will start empty next time.
- After Down, the project stays in the sidebar with Compose up.

## Links

- Container details link to the image, volume, network and project. The target row is highlighted in its list.
- Each volume, image and network says what uses it: a link for one container, a list for several.
- An image is in use if any container uses it, even a stopped one, because Docker refuses to remove it. A network is in use only while a container on it runs.

## Disk use

- The Colima page splits the profile's data disk into images, volumes, build cache, containers and other. Linux itself is on a separate disk and is not counted. A stopped profile shows only the disk's size.
- Images and volumes show how much can be removed. **Review** opens that list showing only those items. Nothing is removed from this page.
- Build cache has only **Copy command**, because the app never calls a prune endpoint.

## Profiles

- **New profile** is in the profile menu and `⌘K`: name, CPUs, memory, disk and processor. It then starts, with the same steps as any start.
- **Delete profile** is at the bottom of the Colima page. **Keep data** is the default, and a new profile with the same name gets the data back. It is not offered for a profile without a separate data disk, because Colima then deletes the data with the VM. **Delete data too** needs the name typed. The last profile cannot be deleted.

## Rules

1. **Status and links carry colour.** The frame, buttons and selection are neutral. Logs and charts are content and may use colour.
2. **Status has a shape too:** solid dot running, spinning arc looping, thick ring unhealthy, thin ring stopped.
3. A looping container's log is divided at each exit, with the exit code and how long it ran.
4. Only rebuildable volumes have checkboxes. Volumes that may hold data are removed one at a time, by typing the name.
5. Destructive dialogs list the exact items and focus Cancel.
6. Environment values stay hidden until clicked.

## Tokens

| Token      | Dark      | Light     | Use                        |
| ---------- | --------- | --------- | -------------------------- |
| `chrome`   | `#0f1111` | `#ecefed` | Sidebar, tab bar           |
| `pane`     | `#161818` | `#ffffff` | Panes, dialogs             |
| `raise`    | `#212424` | `#ffffff` | Selected row and tab       |
| `line`     | `#262929` | `#dadfdc` | Borders                    |
| `focus`    | `#5b6260` | `#8d9693` | Border of the focused pane |
| `ink`      | `#eceeed` | `#171a19` | Main text                  |
| `ink2`     | `#a0a6a4` | `#565e5b` | Secondary text             |
| `ink3`     | `#868e8b` | `#626a67` | Labels, times              |
| `run`      | `#5fc98b` | `#1c8a4c` | Running                    |
| `warn`     | `#eab054` | `#8f5c00` | Restart loop               |
| `bad`      | `#f0806f` | `#bb3a28` | Unhealthy, errors, delete  |
| `link`     | `#8ab8ea` | `#1f63a8` | Ports, links, charts       |

- **Type:** by default the system font at 13 px, with labels 1 px smaller. Logs and IDs use the system monospaced font at 12 px. Settings allow 12 to 16 px for the interface and 10 to 18 px for the terminal font.
- **Sizes:** sidebar 236 (200 to 400), details sidebar 288, tab bar 46, tab 30, sidebar row 30, list row 42, pane header 34, gap between panes 8.
- **Corners:** window 12, pane 9, tab 8, buttons and rows 7, badges 5. Nothing is fully rounded except status marks.

## Building it in GPUI

Checked in the source of the pinned versions, GPUI 0.3.0 and GPUI Kit 1.1.0. Nothing has been built yet.

| Part                      | Use                                                                          |
| ------------------------- | ---------------------------------------------------------------------------- |
| Tabs in the window's top  | `TitlebarOptions` with `traffic_light_position`; our own 46 px row, because the kit's `TitleBar` is 34 px |
| Tabs                      | `TabBar` with `on_reorder`, `context_menu`, `track_scroll`; status in `Tab::prefix` |
| Sidebar                   | `SidebarMenuItem` with `icon`, `suffix`, `active`                            |
| Panes                     | `resizable`; the kit's `dock` only if panes must be dragged between places   |
| Search and actions        | `Command` with `CommandGroup`                                                |
| Lists and logs            | `uniform_list`, or the kit's `virtual_list` for wrapped log lines            |
| Charts                    | The kit's `area_chart`                                                       |
| Light and dark            | `Theme::sync_system_appearance`, with the tokens above                       |

## Needs a change in the plan

The `[[group]]` config in `PLAN.md` matches worktrees but does not say which project they belong to. It needs one more key, for example `parent = "shop"`.

`PLAN.md` also needs the settings in its config section: theme, both fonts and both sizes. `terminal` is already there.

The additions above also need:

- The app must remember each project's name and Compose file paths, because after Down no container carries the labels. This is the only state the app keeps that Docker does not have.
- Installing with Homebrew, creating and deleting profiles, and the disk breakdown are not in the plan's steps.
- Check on a throwaway profile that `colima delete` without `--data` keeps the data and that a new profile with the same name gets it back. This comes from the source of Colima 0.10.3 and was not tested.

## Shortcuts

Everything works without a mouse. `⌘/` shows this list in the app, tooltips and the action list show each shortcut.

| Key                    | Action                                                          |
| ---------------------- | --------------------------------------------------------------- |
| `⌘P`                   | Search containers, projects, volumes, images and networks       |
| `⌘K`                   | Actions: for the current container, then its project, then app  |
| `⌘1` to `⌘4`           | Containers, Volumes, Images, Networks                           |
| `⌘[` and `⌘]`          | Back and forward                                                |
| `⌃1` to `⌃9`           | Go to tab                                                       |
| `⇧⌘[` and `⇧⌘]`, `⌃⇥`  | Previous and next tab                                           |
| `⌘W`                   | Close tab                                                       |
| `↑` `↓`                | Move in the sidebar, list or details; scroll logs               |
| `←` `→`                | Move between sidebar, list and details; fold and unfold         |
| `↩`                    | Show a container's details; again to open its logs              |
| `Space`                | Tick a volume, image or network                                 |
| `Esc`                  | Close details, a menu or a dialog                               |
| `⌘L`, `⌘T`, `⌘O`       | Logs, shell, open port                                          |
| `⌘R`, `⌘.`             | Restart; start or stop                                          |
| `⌘⌫`                   | Remove a stopped container, after a confirmation                |
| `⇧⌘C`                  | Copy the container's ID                                         |
| `⌘F`, `⌘0`             | Filter logs; show all panes                                     |
| `⌘B`, `⌘,`, `⌘/`       | Sidebar; settings; shortcuts                                    |

- The current container is the open tab, the focused row, or the one in the details sidebar, in that order.
- `⌘1` to `⌘4` always open the section's list. Pressed again there, they go to All projects.
- With the details sidebar open, moving through the list updates it.
- Focus stays in place when the view updates, and returns to where it was when a dialog closes.

A browser keeps some of these for itself, so not all of them work in the mockup.
