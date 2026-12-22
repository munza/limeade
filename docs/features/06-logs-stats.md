# 06 Logs and stats

**Goal:** a container's tab, with live logs, stats and details in panes.

**Design:** `DESIGN.md`, Structure (Pane) and Rule 3; `PLAN.md`, Architecture.

## Behaviour

- **Panes:** Logs on one side, Stats and Details on the other. Each can fill the tab, be closed or be resized. `⌘0` shows all. Each tab remembers its layout until closed.
- **Logs:** start with the last 1,000 lines, then follow. Scrolling up stops following; the arrow button or `End` starts it again. ANSI colours are shown. Keep 50,000 lines and drop the oldest.
- **Filter:** `⌘F`. Plain text, not case-sensitive. Shows matching lines with the match marked, and the count.
- **Looping container:** a divider at each exit, with the exit code and how long it ran. After a restart, follow the new run on its own.
- **Long lines** wrap. Cut one over 16 KB, and say so.
- **TTY containers** send a raw stream without the 8-byte header. Check `Config.Tty` first.
- **Stats:** CPU as a percentage of one core, as `docker stats` does, memory against the limit, and 60 s of history. Memory leaves out the inactive file cache, also as `docker stats` does.
- Stream stats only for what is visible: the list's rows, the details sidebar, or the tab. With more than 30 rows visible, poll every 5 s instead.
- Never write logs to disk. **Copy** copies the selected lines.

## Empty

Stopped: the old logs stay, and stats say "Start it to see CPU and memory". Looping: "It exits too soon to measure".

## CLI

Adds `logs --follow` and `stats`. Reading and splitting log streams, including TTY ones, comes from 13; this feature adds batches, limits and colours for the app.

## Acceptance

- 10,000 lines a second for 1 minute: the UI responds within 100 ms, and memory is flat after 50,000 lines.
- Closing the tab ends its streams. A test counts open streams.
- CPU and memory match `docker stats` within 5%.
