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
