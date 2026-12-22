# colima-gui: implementation plan

## Goal

A native macOS app for Colima that covers daily Docker work, and does three things general Docker GUIs do not:

1. Group worktree servers by ticket.
2. Flag containers stuck in a restart loop.
3. Clean up without losing data.

**Not planned:** Windows, Linux, Kubernetes, Swarm, replacing the `docker` CLI.

## Decisions

| Topic                   | Choice                                          | Why                                                  |
| ----------------------- | ----------------------------------------------- | ---------------------------------------------------- |
| UI                      | GPUI 0.3.0 with GPUI Kit 1.1.0, pinned          | All Rust; has virtual lists, tables, charts, dialogs |
| Docker                  | `bollard` over the Unix socket                  | Typed, async, covers the Engine API                  |
| Compose, builds, Colima | Run `docker compose`, `docker buildx`, `colima` | Not part of the Engine API                           |
| State                   | Docker is the source of truth; no database      | Nothing to get out of sync                           |
| Toolchain               | Rust 1.100.1 through the Nix shell              | GPUI 0.3.0 does not compile on 1.99.1                |

## Architecture

```text
crates/app      GPUI windows and views
   │  Command (bounded)          ▲  Snapshot (watch), log batches (bounded)
   ▼                             │
crates/engine   one Tokio runtime on its own thread
   ├── docker    bollard: lists, events, logs, stats, actions
   ├── compose   docker compose / buildx processes
   ├── colima    colima processes, profile discovery
   └── model     pure logic: grouping, restart loops, cleanup safety
```

- **Bridge:** GPUI and Tokio have separate executors. Tokio's channels work from either, so channels are the only link between them.
- **Refresh:** a Docker event triggers a fresh list, debounced by 200 ms. Events are never applied as edits to state, so a missed one cannot leave the UI wrong. A reconnect also triggers a fresh list.
- **Stats:** streamed only for running containers, and only while visible.
- **Logs:** sent in batches every 50 ms. The UI keeps the last 50,000 lines per container. A slow UI slows reading instead of growing memory.
- **Commands:** each returns a result to the view that sent it. The button stays busy until then.

### Finding Colima

An app opened from Finder does not get the shell's environment. That matters twice:

- With Nix, `colima` and `docker` are in `/etc/profiles/per-user/<user>/bin`, outside Finder's `PATH`.
- `COLIMA_HOME` can be set, for example to `~/.config/colima`. Without it, Colima could look in `~/.colima` and miss the running VM.

So the app looks in its own config, then the environment, then known locations, and sets `PATH` and `COLIMA_HOME` for every process it starts. The socket path comes from `colima status --json`. The first run shows what it found.

### Config

`~/.config/colima-gui/config.toml`, optional:

```toml
colima_home = "~/.config/colima"
terminal = "Terminal"

[[group]]
name = "Worktrees"
project_pattern = "^shop-wt-(?<ticket>.+)_[0-9a-f]{8}$"
```

Compose projects group by their `com.docker.compose.project` label. Patterns only add a second level, so no project's name is built into the code. The worktree folder comes from the container's bind mount.

## Safety rules

A database can keep its data in an **anonymous volume**, which a routine "prune volumes" can delete once its container is gone.

1. The app never calls a prune endpoint. Cleanup lists exact items and removes only the ticked ones.
2. Removing a container never removes its volumes.
3. Removing a container that uses an anonymous volume warns first: a recreated container will not reattach it.
4. Each volume is **in use**, **likely data** (mounted at a known database path, or named like one), **rebuildable** (matches a user pattern such as `-venv$`) or **unknown**. Only rebuildable volumes can be ticked in bulk. Unknown is treated as data.
5. Deleting a likely-data or unknown volume requires typing its name.
6. State is read again just before a delete. If it changed, the delete stops.
7. Stopping or restarting Colima lists the running containers it will stop.

## Phases

Phases 1 to 5 make version 1. `docs/features/README.md` splits them into features with a spec each.

| #   | Phase                                                                                             | Done when                                                                                                              |
| --- | ------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| 1   | **Engine, read only:** discovery, connect, list, events, reconnect                                | A live test lists the same containers as `docker ps -a`; stopping the socket gives a "not running" state, not an error |
| 2   | **Container list:** sidebar groups, search, status, ports, health, restart-loop badge             | Changes from the CLI appear within 1 s; the mailer container shows as looping                                        |
| 3   | **Actions:** start, stop, restart, remove, open port, copy ID; whole project start and stop       | Tested on throwaway labelled containers; safety rules 2 and 3 have tests                                               |
| 4   | **Logs and stats:** follow, search, ANSI colours, CPU and memory charts                           | 10,000 lines a second for 1 minute keeps the UI responsive and memory flat                                             |
| 5   | **Colima:** status, start, stop, restart, CPU and memory settings                                 | Works when opened from Finder; rule 7 holds                                                                            |
| 6   | **Images, volumes, networks, safe cleanup**                                                       | Every volume class has a test; an unnamed Postgres volume is never offered in bulk                                      |
| 7   | **Compose and shell:** `up` and `down` with output; shell opens in the chosen terminal            | Uses the config files in the project's labels; reports missing ones                                                    |
| 8   | **Daily use:** `.app` bundle, menu bar item, restart-loop notification                            | Runs for a day without memory growth                                                                                   |
| 9   | **Later, if missed:** builds, registry login, volume file browser, `docker cp`, embedded terminal | Decided after using version 1                                                                                          |

**Restart loop** means `restarting` now, or at least 3 unplanned exits in 10 minutes. The total restart count alone does not count, since it never resets while the container lives.

## Testing

- **Logic:** plain unit tests for `model`, using recorded and trimmed API responses with no secrets.
- **Engine:** a fake Docker API on a temporary Unix socket covers disconnects, slow replies and errors.
- **Live:** ignored by default, run with `just live`. Read only, except for objects the test created and labelled.
- **UI:** GPUI's test support for command and state flow. Appearance is checked by eye.

## Risks

| Risk                                                        | Plan                                                                |
| ----------------------------------------------------------- | ------------------------------------------------------------------- |
| GPUI is pre-1.0 and changes                                 | Exact pins; UI kept apart from `engine`                             |
| GPUI has no menu bar item that I found                      | Check the `tray-icon` crate at the start of phase 8                 |
| The menu bar may need `unsafe`, which is forbidden          | Keep it in a dependency, or a small crate with its own lint setting |
| Dependencies are heavy (about 800 crates in the test build) | Optimise them once; keep `engine` separate so its tests stay quick  |
| A log or environment view shows secrets                     | Hide environment values until clicked; never write logs to disk     |

## Open questions

1. Which terminal should "Open shell" use by default? The plan assumes Terminal.
2. Should worktree groups offer a teardown script, or only plain stop and start? The plan assumes plain stop and start.
