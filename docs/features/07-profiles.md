# 07 Colima profiles

**Goal:** see, switch, start, stop, change, create and delete profiles, and know what went wrong when one does not start.

**Design:** `DESIGN.md`, First run and failures, and Profiles.

Facts below are from the source of Colima 0.10.3.

## Switch

- The menu at the bottom of the sidebar lists all profiles with state, running count and memory. Read these when it opens, not all the time.
- Each profile has its own tabs, filter and folds. The app connects only to the selected one.
- Switching never changes the user's Docker context.

## Start, stop, restart

- Run `colima start <name>`, with only the flags the user changed. The rest keep their saved values.
- **`colima start` also makes the profile the current Docker context, unless `--activate=false`.** Pass that for profiles the app creates, and say so in the dialog. For others, leave their own setting alone.
- Show 4 steps from the output on stderr. Match on these texts, and if none match, still show "Starting" and the log:

| Text                                  | Step                                                    |
| ------------------------------------- | ------------------------------------------------------- |
| `starting <name>`                     | Check settings (first start: Download Linux)            |
| `creating and starting` or `starting` with context `vm` | Start (first start: create) the virtual machine |
| `provisioning ...` with context `docker` | Start Docker                                         |
| `done`                                | Connect                                                 |

- **Check first:** the exact format of these lines when the output is not a terminal.
- **Stop** and **Restart** ask first and list the running containers. Restart is a stop and a start.
- One start or stop at a time per profile, across the app and the CLI, through the profile's lock. If another program holds it, say what is running. Closing the app does not cancel it. When opened again, the app reads the real state.

## Did not start

Keep the failed step, the cause, the fix, **Try again**, **Show log**, **Copy log** and **Settings**.

| Cause                                    | Main button                    |
| ---------------------------------------- | ------------------------------ |
| Disk in use by another instance          | **Force stop and try again**: `colima stop --force <name>`, then start |
| `docker` or `lima` not found             | **Open tools** (08)            |
| Disk set up for another runtime          | None; explain                  |
| No space, no network while downloading   | **Try again**                  |
| Anything else                            | **Try again**, with the last `fatal` or `error` line |

Force stop runs only when clicked. **Check first:** the exact text of the locked-disk error.

## Lost connection

A bar above the list: what happened, the time of the last read, **Try now** and **Restart**. The list stays, dimmed, with its actions off. The state comes from 01.

## Settings

CPUs, memory (GB) and disk. Changes wait until **Restart to apply**, or **Save** when stopped (kept in `profiles.toml`, and passed at the next start by whichever program does it). Disk can only grow. Processor cannot change after creation. Show the socket path from `colima status`.

## New profile

- Name, CPUs (2), memory (4 GB), disk (60 GB), processor (Apple silicon, or Intel, which is slower).
- Name: lowercase letters, digits and dashes, starting with a letter or digit, not in use.
- `colima start <name> --cpus N --memory N --disk N --arch aarch64|x86_64 --activate=false`.
- If the first start fails, the profile stays in the menu as "Did not start", and can be deleted.

## Delete profile

- `colima delete <name> --force`, plus `--data` when the user chose **Delete data too**. Without `--force` it waits for an answer that never comes.
- **Data survives only if the profile has a separate data disk.** Colima records this as `disk_formatted` in `$COLIMA_HOME/_store/<id>.json`, where the id is `colima` or `colima-<name>`. If that is not `true`, or the file cannot be read, **do not offer Keep data**: say that everything will be deleted, and require the typed name.
- With Keep data, a new profile of the same name uses the old disk. **Check first** on a throwaway profile.
- List the running containers it stops and the number and size of volumes. If the profile is stopped, say that its contents could not be read.
- Afterwards, select another profile. The last one cannot be deleted.

## CLI

`profile start`, `stop`, `restart`, `create` and `delete`. Steps go to stderr. `stop`, `restart` and `delete` are two steps (13), and list the running containers. Deleting data needs the name typed at a terminal. `create` always passes `--activate=false`.

## Acceptance

- With a fake `colima`: every row of both tables, a slow start, a start that fails and then works, and output with no known text.
- A test proves that `--data` is passed only after the name was typed, and that Keep data is not offered when `disk_formatted` is missing or false.
- Works when opened from Finder.
- Two programs that start one profile at the same time run `colima start` once.
- By hand, with the user's agreement: create, start, stop and delete a throwaway profile, both with and without its data. The user's Docker context is the same afterwards.

## As built

- **Steps:** Colima downloads Linux inside the step that creates the virtual machine, so that step is called "Download Linux and create the virtual machine". Restart has a step for the stop before the other four.
- **The menu** shows how many containers run and the memory the machine has, not what it uses: reading use would open a stream per container in every profile. It is read when the window opens, when the menu or the new profile form opens, and after a change.
- **Colima holds the lock itself** and writes to `~/.config/colima-gui/logs/profile-<name>.log`, so a start goes on when the app or terminal closes. **If the app closes between the stop and the start of a restart, the start does not follow.**
- After Colima is done, the page stays until the window's own connection says the same, for at most 10 seconds.
- A first start that fails is started again, not created again, if Colima already made the profile.
- **Open tools** shows when Colima misses a tool, not when it misses Lima: the tool list does not have Lima, and the message says how to install it.
- The app opens on the profile it was closed on.

**Not checked yet:** creating, starting, stopping and deleting a throwaway profile by hand, with and without its data, and the Docker context after it. This needs the user's agreement. Keep data is therefore only known from Colima's source.
