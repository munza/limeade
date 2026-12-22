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
