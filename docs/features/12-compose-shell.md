# 12 Compose and shell

**Goal:** bring a project up or down with visible output, and open a shell in a container.

**Design:** `DESIGN.md`, Compose.

## Compose up

- `docker compose -p <project> --project-directory <dir> -f <file>… --progress plain up -d`. Files, folder and any `--env-file` come from the project's labels.
- Do not add `--remove-orphans`, `--force-recreate` or `--build`.
- If a file is missing, name it and turn Up off.
- Compose reads variables from the environment it runs in. The app does not have the ones from the user's shell. If Compose warns that a variable is not set, show that warning in the result, not only in the output.
- Up recreates a container whose settings changed. If that container has an unnamed volume, Compose carries it over; Down followed by Up does not.

## Compose down

- `docker compose -p <project> down`. It needs no file. **Never** add `-v`, `--volumes`, `--rmi` or `--remove-orphans`.
- Ask first: list the containers, say that volumes and images stay and that worktrees are not affected.
- If a container uses an unnamed volume, warn in the dialog that it will start empty next time, naming the container.
- **Check first** that Down without a file finds every container and network of the project.

## After Down

No container carries the project's labels any more, so the engine remembers them in `projects.toml`, per profile: project, folder, files and env files. Save them whenever a project is seen, by the app or the CLI, and only when they changed.

- The project stays in the sidebar with 0 containers, and **Compose up**. Its open tabs close.
- **Forget project** removes it from the list. It appears only for a project with no containers.
- Forget it by itself if all its files are gone and it has no volumes.
- Deleting the profile's data also clears its projects.

## Output

- A panel between the project panel and the list: spinner, then a check or an error, and a summary such as "admin did not start". It stays until closed, also after going elsewhere and back.
- One run at a time per project, across the app and the CLI, through the project's lock; both buttons are off meanwhile. Other projects can run.
- Keep the last 2,000 lines. Remove ANSI codes.
- **Cancel** sends an interrupt, waits 10 s, then ends the process. The list shows what is really there.
- Up and Down are not available for **No project** and **Shared**.

## Shell

- Opens the chosen terminal with `docker exec -it <id> sh -c 'command -v bash >/dev/null && exec bash || exec sh'`, with the full path of `docker` and the profile's `DOCKER_HOST`.
- **System:** write a small `.command` file with mode 700 in the app's temporary folder and open it. macOS then uses the default terminal. Delete it after it has started. Quote every value.
- Off for a stopped container. If the image has no shell, the terminal shows Docker's message.
- Needs only the Docker command line, not Compose.

## CLI

`up <project>`, `down <project>` (two steps, 13) and `forget <project>`. Compose's output goes to stderr. There is no `shell` command: `docker exec` does that.

## Acceptance

- Unit tests on the exact argument lists: several files, spaces in paths, an env file, and never a volume flag.
- Live test with a labelled throwaway project: up, down, up. Its named volume keeps its data.
- With `DOCKER_HOST` and `DOCKER_CONTEXT` set to something else in the environment, the command still reaches the selected profile.
- A port conflict ends with the container's name in the summary.

## As built

- Checked with Compose 5.8.1 on 2026-12-23: `down` without a file removes every container and network of the project, by its labels, and leaves its volumes.
- `engine/src/compose.rs` has `up` and `down`, `known.rs` has `projects.toml`, `terminal.rs` opens shells. `store.rs` writes both of our own TOML files. In `app`, all of it is in `shell/compose.rs`.
- Every `COMPOSE_…`, `DOCKER_HOST`, `DOCKER_CONTEXT` and `DOCKER_TLS_…` variable of the terminal is left out, so the CLI and the app do the same. `down` runs in `/`, because Compose would use a file that it finds in or above its own folder.
- **Limit:** labels do not say which Compose `profiles` were on. After Down, Up starts only the services without a profile.
- **Limit:** a project that came from standard input or a registry has no file to go back to, so Up is off.
- When containers name different files, those of the last one that started count.
- A project is remembered when the app shows it, and by `ps`, `projects`, `inspect`, `up`, `down`, `rm` and the commands that start and stop.
- Only "variable is not set" is shown as a warning. Others are in the output.
- Compose writes to a file in `logs/`, so that it survives the app. The file is removed when Compose ends.
- An up or down that starts from `⌘K` or a tab goes to the project, where its output is. If it fails while the user is elsewhere, a message says so. A successful one folds its output.
- Another program that works on the project is seen only when pressing a button: it says "Another up of shop is still going on".
- **Shell:** the script waits for Return if Docker could not start a shell, because some terminals close at once. iTerm and Terminal open the script; the others get it as an argument of a new instance, and only that form of their command line was tested, not each terminal.
- `colimactl up`: `⌃C` cancels, as **Cancel** does. If it fails, `data.done` is `null` and `data.warnings` is still there. `projects` also lists those that are down, and has `missing_files`.
- **Rex** is known too. It cannot open a file, so its own program runs the script, in a session named `containers`, and then shows that session.
- The arrow beside **Open shell** lists the installed terminals, for this one time. `⌘K` has them too.
