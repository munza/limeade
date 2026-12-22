# limeade: implementation plan

## Goal

A native macOS app and a command line tool for Colima that share one engine. They cover daily Docker work, and do three things general Docker tools do not:

1. Group worktree servers by ticket.
2. Flag containers stuck in a restart loop.
3. Clean up without losing data.

A terminal UI (TUI) and AI agent workflows come later, on the same engine.

**Not planned:** Windows, Linux, Kubernetes, Swarm, replacing the `docker` CLI.

## Decisions

| Topic                   | Choice                                          | Why                                                  |
| ----------------------- | ----------------------------------------------- | ---------------------------------------------------- |
| UI                      | GPUI 0.3.0 with GPUI Kit 1.1.0, pinned          | All Rust; has virtual lists, tables, charts, dialogs |
| Docker                  | `bollard` over the Unix socket                  | Typed, async, covers the Engine API                  |
| Compose, builds, Colima | Run `docker compose`, `docker buildx`, `colima` | Not part of the Engine API                           |
| State                   | Docker is the source of truth; no database      | Nothing to get out of sync                           |
| Sharing                 | A Rust library, `engine`; the CLI is a client   | See Why the app does not run the CLI                 |
| CLI                     | `clap`, `--json` on every command               | People, scripts and agents use the same commands     |
| Toolchain               | Rust 1.100.1 through the Nix shell              | GPUI 0.3.0 does not compile on 1.99.1                |

## Architecture

```text
crates/app (GPUI)     crates/cli (limeade)     later: crates/tui
        \                     |                     /
         Command and result, Snapshot, log batches
                              |
crates/engine   async library; the only code that reaches Docker or Colima
   ├── docker    bollard: lists, events, logs, stats, actions
   ├── compose   docker compose / buildx processes
   ├── colima    colima processes, profile discovery
   ├── store     config, remembered projects, locks between processes
   └── model     pure logic: grouping, status, restart loops, cleanup safety
```

- **Front ends only show and ask.** Anything two of them would need, such as grouping, safety checks or the text of an error, belongs in `engine`. Tabs, history, focus and widths belong to the app.
- **Runtime:** `engine` does not start one. The CLI calls it directly from Tokio. The app runs it on a Tokio runtime on its own thread, because GPUI has its own executor. Tokio's channels work from either, so bounded channels are the only link between them.
- **Refresh:** a Docker event triggers a fresh list, debounced by 200 ms. Events are never applied as edits to state, so a missed one cannot leave the UI wrong. A reconnect also triggers a fresh list.
- **Stats:** streamed only for running containers, and only while visible.
- **Logs:** sent in batches every 50 ms. The UI keeps the last 50,000 lines per container. A slow UI slows reading instead of growing memory.
- **Commands:** each returns a result to the view that sent it. The button stays busy until then.

### Why the app does not run the CLI

The app, the CLI and a later TUI all link `engine`. None of them runs another. Running the CLI from the app would mean:

- a new process and connection for every action, and one more process per log and stats stream
- typed results and errors turned into text and parsed again
- an app and a CLI of different versions that must understand each other

The CLI still comes **first after the engine**. It proves the engine without any UI, and every later feature can be tried from a terminal before its view exists. There is no background service: each program opens its own connection to Docker.

### Several programs at once

The app, the CLI and an agent can run together, so a check inside one process is not enough.

- **Locks:** one start, stop, settings change or delete per profile, and one Compose run per project, each through a lock file in `~/.config/limeade/locks/`. The system releases it if the process dies. A second caller gets "busy", with what is running, and does not wait.
- **Shared data:** `projects.toml` (remembered Compose projects) and `profiles.toml` (settings waiting for the next start) belong to `engine`. They are written under a lock, through a temporary file and a rename.
- **App data:** `state.toml` holds only the app's window, tabs and folds.
- Colima or Docker run by hand takes no lock. The fresh read before each delete covers that.

### Finding Colima

An app opened from Finder does not get the shell's environment. That matters twice:

- With Nix, `colima` and `docker` are in `/etc/profiles/per-user/<user>/bin`, outside Finder's `PATH`.
- `COLIMA_HOME` can be set, for example to `~/.config/colima`. Without it, Colima could look in `~/.colima` and miss the running VM.

So the engine looks in our config, then the environment, then known locations, and sets `PATH` and `COLIMA_HOME` for every process it starts. The socket path comes from `colima status --json`. The first run shows what it found.

### Config

All programs read the same file. Only the app writes it: from Settings, and when a folder with the tools is chosen. It keeps comments and keys that it does not know.

`~/.config/limeade/config.toml`, optional:

```toml
colima_home = "~/.config/colima"
rebuildable = ["-venv$", "node[-_]modules$"]

# Used by the app only
theme = "system"
ui_font = "system"
ui_size = 13
mono_font = "system"
mono_size = 12
terminal = "system"

[[group]]
name = "Worktrees"
project_pattern = "^shop-wt-(?<ticket>.+)_[0-9a-f]{8}$"
parent = "shop"
```

Compose projects group by their `com.docker.compose.project` label. A project named `<parent>-wt-<name>`, with or without `_` and 8 hex digits after it, nests under `<parent>` without any config. Patterns come first, and only nest a project under its `parent`, so no project's name is built into the code. The worktree folder comes from the container's bind mount. Worktrees get the same actions as any project, including Compose up and down. A worktree's own teardown script is not offered.

## CLI and agents

The program is `limeade`. The app is Limeade too, and `limeade-app` starts it from a terminal. The full contract is in `docs/features/13-cli.md`.

- **It adds to `docker`, it does not copy it.** It has commands only where the engine knows more: projects and worktrees, loops, safe removal, disk use, profiles.
- **Stable JSON:** `--json` gives a versioned result, errors have fixed codes, and the exit code tells failure from "needs confirmation".
- **Never waits for an answer** unless a person is at a terminal. An agent gets a clear refusal, not a hang.
- **Two steps for anything destructive:** the first call changes nothing and returns the exact items and a token. The second needs that token, and is refused if anything changed.
- **Data volumes and profile data are left to people.** Deleting them needs the name typed at a terminal. There is no flag for it, and the error tells an agent to ask the user. This prevents mistakes; it is not a security boundary, since an agent with a shell can also run `docker` itself.
- **Later, for agents:** a short skill file that teaches the commands, then an MCP server only if the CLI proves too limited. Both would use the same engine.

## Safety rules

They are enforced in `engine`, so no front end can skip them.

A database can keep its data in an **anonymous volume**, which a routine "prune volumes" can delete once its container is gone.

1. No code calls a prune endpoint. Cleanup lists exact items and removes only the ticked ones.
2. Removing a container never removes its volumes.
3. Removing a container that uses an anonymous volume warns first: a recreated container will not reattach it.
4. Each volume is **in use**, **likely data** (mounted at a known database path, or named like one), **rebuildable** (matches a user pattern such as `-venv$`) or **unknown**. Unknown is treated as data. "Select all" never takes likely data along.
5. Deleting a likely-data or unknown volume requires that a person saw the warning and agreed. In the app that is the **Remove** button of the question. The CLI still wants the name typed at a terminal, one volume at a time, because agents use it too.
6. State is read again just before a delete. If it changed, the delete stops.
7. Stopping or restarting Colima lists the running containers it will stop, and asks first.

## Phases

Phases 1 to 5 make version 1. The CLI starts right after phase 1, and each later phase adds its own commands in the same feature as its engine code. `docs/features/README.md` splits them into features with a spec each.

| #   | Phase                                                                                             | Done when                                                                                                              |
| --- | ------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| 1   | **Engine, read only:** discovery, connect, list, events, reconnect                                | A live test lists the same containers as `docker ps -a`; stopping the socket gives a "not running" state, not an error |
| 1b  | **CLI, read only:** list, projects, profiles, logs, wait, JSON                                    | Every command works with `--json` and without a terminal; no UI code is compiled                                       |
| 2   | **Container list:** sidebar groups, search, status, ports, health, restart-loop badge             | Changes from the CLI appear within 1 s; the mailer container shows as looping                                        |
| 3   | **Actions:** start, stop, restart, remove, open port, copy ID; whole project start and stop       | Tested on throwaway labelled containers; safety rules 2 and 3 have tests                                               |
| 4   | **Logs and stats:** follow, search, ANSI colours, CPU and memory charts                           | 10,000 lines a second for 1 minute keeps the UI responsive and memory flat                                             |
| 5   | **Colima:** status, start, stop, restart, settings, create and delete profiles, tool setup        | Works when opened from Finder; rule 7 holds                                                                            |
| 6   | **Images, volumes, networks, safe cleanup, disk use**                                             | Every volume class has a test; an unnamed Postgres volume is never offered while a container uses it                                      |
| 7   | **Compose and shell:** `up` and `down` with output; shell opens in the chosen terminal            | Uses the config files in the project's labels; reports missing ones                                                    |
| 8   | **Daily use:** `.app` bundle (built by `just app`; not signed for others yet), menu bar item, restart-loop notification                            | Runs for a day without memory growth                                                                                   |
| 9   | **TUI:** `crates/tui` on the same engine                                                          | Needs no change in `engine` beyond additions                                                                           |
| 10  | **Agent workflows:** skill file, then MCP if needed                                               | An agent can find a looping container, read its logs and restart it using only the skill file                          |
| 11  | **Later, if missed:** builds, registry login, volume file browser, `docker cp`, embedded terminal | Decided after using version 1                                                                                          |

**Restart loop** means `restarting` now, or at least 3 unplanned exits in 10 minutes. The total restart count alone does not count, since it never resets while the container lives. That rule needs a program that keeps watching; `docs/features/01-engine-connection.md` says what a single CLI call can tell.

## Testing

- **Logic:** plain unit tests for `model`, using recorded and trimmed API responses with no secrets.
- **Engine:** a fake Docker API on a temporary Unix socket covers disconnects, slow replies and errors.
- **Live:** ignored by default, run with `just live`. Read only, except for objects the test created and labelled.
- **CLI:** run the real program against the fake API and check output, exit codes and JSON.
- **UI:** GPUI's test support for command and state flow. Appearance is checked by eye.

## Risks

| Risk                                                        | Plan                                                                |
| ----------------------------------------------------------- | ------------------------------------------------------------------- |
| GPUI is pre-1.0 and changes                                 | Exact pins; UI kept apart from `engine`                             |
| GPUI has no menu bar item that I found                      | Check the `tray-icon` crate at the start of phase 8                 |
| The menu bar may need `unsafe`, which is forbidden          | Keep it in a dependency, or a small crate with its own lint setting |
| Dependencies are heavy (about 800 crates in the test build) | Optimise them once; keep `engine` separate so its tests stay quick  |
| A log or environment view shows secrets                     | Hide environment values until clicked; never write logs to disk     |
| An agent sends what it reads to its model provider          | The CLI prints names of environment variables, never values; logs are limited by default, and the skill file warns that they may hold secrets |
| The JSON output becomes a promise                           | Version number in every result; its own types, apart from the engine's |
