# 05 Search, actions and keyboard

**Goal:** everything works without a mouse.

**Design:** `DESIGN.md`, Shortcuts. That table is the full list.

## Behaviour

- **`⌘P` Search:** containers, projects and, later, volumes, images and networks. Matches in the name rank above others. `↩` goes to the item.
- **`⌘K` Actions:** the current container's, then its project's, then the app's, each with its shortcut. Leave out actions that cannot run now.
- **Current container:** the open tab, the focused row, or the one in the details sidebar, in that order.
- **Arrows** move inside a list and between sidebar, list and details. Fold and unfold with `←` `→`.
- **Focus** survives a refresh, and returns to where it was when a dialog closes. If its row is gone, it goes to the next one.
- In a text field, plain keys type. `⌘` shortcuts still work, except those for editing text.
- **`⌘/`** shows the list. Build that list, the tooltips and the bindings from one table, so they cannot differ.
- `⌘R`, `⌘.` and `⌘⌫` do nothing while Docker does not answer.

## Acceptance

- A test checks that no two bindings clash in one context, and that every action has a name.
- Each action in 02 to 04 can be reached by keyboard alone.
- Every button has an accessible name.

## As built

- The table is `SHORTCUTS` in `crates/app/src/actions.rs`. It has only what works today: 06, 09, 10 and 12 add their own lines, and `⌘P` finds volumes, images and networks once 10 lists them.
- The window keeps the focus and remembers a place per area, by what is there. After a click the ring is gone, and the keys go on from the clicked row.
- A project's line with the ring is not a container: container shortcuts do nothing there, and `⌘K` starts with the project.
- `↩` in the search shows a container in its project's list, with its details.
- While a dialog is open, only its own keys, `⌘P`, `⌘K`, `⌘/` and `⌘Q` work. The question before a removal also blocks the first three.
