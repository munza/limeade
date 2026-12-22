# Features to build

One spec per feature, each small enough to plan and build in one session. `crates/testkit` has a fake Docker API and a fake `colima` program for tests.

## For the agent that picks one up

1. Take the first feature below that is **Ready** and whose dependencies are **Done**.
2. Read `CLAUDE.md`, `docs/PLAN.md`, the spec, and the parts of `docs/DESIGN.md` it names. Open `docs/design/mockup.html` in a browser and try the feature there. `⌘K`, then "show", opens the failure states.
3. Write a short plan: types, commands, files, tests. Get it approved before writing code.
4. Build the engine part with its tests first, then its CLI commands, then the UI. Logic that a TUI would also need goes in `engine`, not in `app`.
5. Finish when every acceptance point holds and `just gate` passes. Set the status here to **Done** in the same commit.

If documents disagree: `CLAUDE.md`, then the safety rules in `PLAN.md`, then the spec, then `DESIGN.md`, then the mockup. Fix the one that is wrong. The mockup's names, numbers, timings and log lines are samples.

A claim marked **Check first** was not tested. Test it before building on it.

## Order

| #   | Feature                                                  | Plan phase | Needs  | Status |
| --- | -------------------------------------------------------- | ---------- | ------ | ------ |
| 01  | [Engine and connection](01-engine-connection.md)         | 1          | none   | Done   |
| 13  | [Command line tool](13-cli.md)                           | 1b         | 01     | Done   |
| 02  | [App shell and navigation](02-app-shell.md)              | 2          | 01     | Done   |
| 03  | [Container lists and details](03-containers.md)          | 2          | 02     | Done   |
| 04  | [Container actions](04-container-actions.md)             | 3          | 03     | Done   |
| 05  | [Search, actions and keyboard](05-keyboard.md)           | 2, 3       | 04     | Done   |
| 06  | [Logs and stats](06-logs-stats.md)                       | 4          | 04     | Done   |
| 07  | [Colima profiles](07-profiles.md)                        | 5          | 04     | Built, not yet checked by hand |
| 08  | [Tool check and setup](08-setup.md)                      | 5          | 07     | Built, not yet checked by hand |
| 09  | [Settings](09-settings.md)                               | 5          | 02     | Ready  |
| 10  | [Volumes, images, networks](10-resources.md)             | 6          | 04     | Ready  |
| 11  | [Disk use](11-disk-use.md)                               | 6          | 07, 10 | Ready  |
| 12  | [Compose and shell](12-compose-shell.md)                 | 7          | 04, 08 | Ready  |

The table is in build order; the numbers are only names. Version 1 is 01 to 09 and 13. A TUI and agent workflows come later (`PLAN.md`, phases 9 and 10) and have no spec yet. Status is **Ready**, **In progress** or **Done**.

## Shared rules

- **Engine boundary:** a front end (the app, the CLI, later a TUI) sends a `Command` and gets a result, and draws from the latest `Snapshot`. It never calls Docker, runs a process or reads Colima's files.
- **Every command names its profile.** A result for a profile that is no longer selected updates that profile only, never the visible one.
- **Errors** carry what failed, why if known, and what to do. Keep the raw text for **Show log**. Never show a bare "error 500".
- **Processes** are started from an absolute path with an argument list, never through a shell. Set `PATH` and `COLIMA_HOME`, and remove `DOCKER_CONTEXT`. Set `DOCKER_HOST` to the selected profile's socket for `docker`, because an inherited value would send the command to another engine.
- **Before a delete,** read the state again. If it changed, stop and say so.
- **Dialogs** that destroy something list the exact items, name the profile and focus Cancel.
- **Tests that write** use objects labelled `colima-gui.test`, and delete only those. Tests of Colima itself use a fake `colima` program. A real profile is only used by hand, with a throwaway name, after asking the user.
