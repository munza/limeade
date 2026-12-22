# 01 Engine and connection

**Goal:** the engine finds Colima, connects to one profile, and keeps a correct snapshot of its containers.

**Design:** `PLAN.md`, Architecture, Several programs at once, and Finding Colima.

`engine` is an async library that starts no runtime. It offers one read (`snapshot`), for a CLI call, and a watched one (`watch`), for the app and a later TUI.

## Behaviour

- Find `colima` and `docker` in this order: the app's config, `PATH`, then known folders (`/etc/profiles/per-user/<user>/bin`, `/run/current-system/sw/bin`, `/opt/homebrew/bin`, `/usr/local/bin`). Find `COLIMA_HOME` from the config, the environment, `~/.config/colima`, then `~/.colima`.
- Read profiles with `colima list --json`. It prints **one JSON object per line**, not an array: `name`, `status`, `arch`, `cpus`, `memory` and `disk` in bytes, `runtime`. Status is `Running` when up.
- Read the socket with `colima status --profile <name> --json`, field `docker_socket`. The value may start with `unix://`.
- Connect with `bollard`, list all containers, then follow events. An event triggers a new list after 200 ms of quiet, or 1 s at most when events keep coming.
- Show only profiles whose runtime is `docker`. List others as not supported.

## States

| State             | When                                                       |
| ----------------- | ---------------------------------------------------------- |
| `ToolMissing`     | `colima` was not found                                     |
| `Stopped`         | The profile exists but is not running                      |
| `Connecting`      | Nothing is known yet                                       |
| `NoProfile`       | Colima has no profile with this name                       |
| `Unsupported`     | The profile's runtime is not `docker`                      |
| `Failed(error)`   | Never connected, so there is no list to keep               |
| `Starting(step)`  | This app is starting it (07 adds it)                       |
| `StartFailed`     | The last start failed (07 adds it)                         |
| `Connected`       | List read and event stream open                            |
| `Lost { since }`  | Was connected; no answer to a ping within 3 s, or the stream ended |

In `Lost`, keep the last snapshot with its time and retry after 1, 2, 4, 8 and then every 15 s. Check `colima list` as well: if the profile is stopped, the state is `Stopped`, not `Lost`.

## Data

- `Snapshot { profile, state, taken_at, containers }`, sent on a `watch` channel. Volumes, images and networks are added in 10.
- `Container { id, name, service, project, image, image_id, state, health, exit_code, started_at, finished_at, ports, mounts, networks, compose }`.
- `started_at`, `finished_at` and `exit_code` are not in Docker's list, so each container is inspected once, and again only after an event about it.
- `health` is empty unless the container runs: Docker keeps the last value of a stopped one.
- Events named `exec_*` are ignored. Every health check sends 3.
- `compose` comes from the labels `com.docker.compose.project`, `.service`, `.project.config_files` (comma-separated), `.project.working_dir` and, if set, `.project.environment_file`.
- Environment values are **not** in the snapshot. They are read only when shown (03).

## Restart loop

`restarting` now, or at least 3 unplanned exits in 10 minutes. Each container has `looping`: `yes`, `possible` or `no`.

**While watching:** count `die` events, leaving out those that follow a stop, kill or restart the app or the CLI asked for (a `kill` event comes just before). `possible` is not used after 10 minutes of watching.

**On connect, and for a single CLI call,** there is no history. Docker's own is too short: it keeps 256 events, and health checks can fill that in 2 minutes. So:

- `yes`: `restarting` now.
- `possible`: running, started less than 2 minutes ago, with a restart count of 3 or more. Docker waits at most 1 minute between restarts, so a looping container is always in one of these two. Inspect only containers this young to read the count.
- Show `possible` in words, never as the loop mark.

## Acceptance

- `just live` lists the same IDs as `docker ps -a`.
- With a fake socket: closing it gives `Lost`, keeps the old list, and reconnects without a restart.
- Works with an empty environment, as when opened from Finder.
- `engine` builds and tests without GPUI, and `snapshot` returns without leaving a stream or task behind.
- Tests cover `loop` with and without history, including a container caught in its short running moment.
- A stopped profile and a missing `colima` each give their own state, with no error dialog.
- The list is right after 1,000 events in 1 s, with at most 2 list calls a second.
