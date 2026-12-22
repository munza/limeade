# 09 Settings

**Goal:** theme, fonts, terminal and tools in one dialog.

**Design:** `DESIGN.md`, Structure (Settings).

## Behaviour

- Opens with `⌘,` or the button at the top of the sidebar.

| Setting        | Values                          | Default | Key in `config.toml` |
| -------------- | ------------------------------- | ------- | -------------------- |
| Theme          | System, Light, Dark             | System  | `theme`              |
| Interface font | Installed fonts                 | System  | `ui_font`            |
| Interface size | 12 to 16 px                     | 13      | `ui_size`            |
| Terminal font  | Installed fixed-width fonts     | System  | `mono_font`          |
| Terminal size  | 10 to 18 px                     | 12      | `mono_size`          |
| Open shell in  | System, and installed terminals | System  | `terminal`           |

- **Colima and Docker tools:** "All installed" or "1 missing"; opens the tools dialog (08). Leave the row out until 08 exists.
- Changes apply at once and are saved. **Restore defaults** resets these 6 only.
- Keep the user's comments and unknown keys when writing the file (`toml_edit`). Reload when it changes on disk.
- A wrong value uses the default and is named in a message. A broken file is never overwritten.
- If a chosen font or terminal is gone, use System and say so.

## Acceptance

- Tests: write keeps comments and other keys; wrong, missing and broken files behave as above.
- Row heights follow the interface size, with no cut text at 16 px.

## As built

- **Sizes:** `layout::sized` gives a size that grows with the interface's text. Use it for the height of anything with text in it, not `px`.
- **Fonts** are read in the background when the dialog opens, and at the start only when one is chosen: it takes about half a second for 700 fonts. A font is fixed-width when its `i` is as wide as its `W`.
- **Terminals** that are known: Terminal, iTerm, Ghostty, Alacritty, kitty and WezTerm. Finding them is in `engine`, because 12 opens them there.
- **The file** is looked at every 2 s while the window can be seen, by its date and length. A change shows at once; `colima`, `docker`, `colima_home` and `[[group]]` still need a new start.
- **Restore defaults** changes only the keys that the file has.
- A name that is not on the Mac any more stays in the file, since it can come back.
