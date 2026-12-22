# 13 Command line tool

**Goal:** `limeade` shows what the engine knows, for people, scripts and AI agents, and proves the engine before any UI exists.

**Design:** `PLAN.md`, Architecture, and CLI and agents.

This feature builds the program, the output contract and the commands that only read. Later features add their own commands and follow the same contract.

## Commands

| Command                         | Gives                                                         | Built in |
| ------------------------------- | ------------------------------------------------------------- | -------- |
| `status`                        | Selected profile, its state, socket, tools found and where    | 13       |
| `profiles`                      | All profiles with state, runtime and size                     | 13       |
| `ps [--project P] [--problems]` | Containers with project, state, health, loop, ports           | 13       |
| `projects`                      | Projects with running count and worst status                  | 13       |
| `inspect <container>`           | Details, with the **names** of environment variables only     | 13       |
| `logs <container>`              | The last 200 lines; `--tail N`, `--since 10m`                 | 13       |
| `wait <container>`              | Returns when it is `--for running`, `healthy` or `exited`     | 13       |
| `start`, `stop`, `restart`, `kill`, `rm` | One result per container                           | 04       |
| `logs --follow`                 | A stream, through restarts, until the container ends for good | 06       |
| `stats [containers]`            | One reading of each running container; `--follow` for a stream | 06       |
| `tools`, `tools install`        | Each tool with its version. Install asks first, or takes `--yes` | 08    |
| `profile start`, `stop`, ...    | Result, with the steps on stderr. `set` keeps sizes for later | 07       |
| `volumes`, `images`, `networks` | Items with status and what uses them; `rm` for each. `--removable`, `--project P`, and `volumes --sizes` | 10 |
| `disk`                          | Disk use by kind                                              | 11       |
| `up`, `down`, `forget`          | Result, with Compose's output on stderr                       | 12       |

- **Profile:** `--profile`, then `LIMEADE_PROFILE`, then `default`. It never follows or changes the Docker context. Every result names the profile it used.
- **Container:** an exact name, `project/service`, or the start of an ID. If several match, list them and do nothing.
- `--problems` keeps containers that loop, may loop, are unhealthy, or exited with an error.
- `status` answers a question, so a stopped profile or a missing tool is a result with exit code 0. Every other command needs a running profile, except `profiles`, and exits with 3 without one.
- `inspect` shows the container's command, which can hold a secret if someone passed one as an argument.
- `wait` needs no polling by the caller. `--timeout` is 60 s by default. It fails at once when the wanted state cannot come: no health check, or the container was removed.

## Output

- **stdout** has the result only. Progress, warnings and logs of our own go to stderr.
- Without `--json`: aligned text, with colour only at a terminal and without `NO_COLOR`. It may change at any time.
- With `--json`: one object, also when it fails.

```json
{ "version": 1, "profile": "default", "data": {} }
{ "version": 1, "profile": "default", "error": { "code": "not_running", "message": "...", "cause": "...", "fix": "..." } }
```

- `profile` is the one asked for, and `null` for `profiles`. Wrong arguments give plain text on stderr and exit code 2, also with `--json`. A partial failure has `data` with one result per item, and `error`.
- Streams give one such object per line. In a followed log that is a line, or `ended` with the exit code, how long it ran and whether Docker starts it again.
- Adding a field keeps the version. Removing or changing one raises it. The JSON types live in `cli`, apart from the engine's, so a change inside the engine cannot change the output unnoticed.
- `logs` cuts lines over 16 KB, removes ANSI codes unless at a terminal, and says when older lines were left out.
- `print_stdout` stays denied. All output goes through one writer, which ends quietly when the reader closes the pipe.

| Exit code | Meaning                                                    |
| --------- | ---------------------------------------------------------- |
| 0         | Done                                                       |
| 1         | Failed                                                     |
| 2         | Wrong arguments                                            |
| 3         | Colima is missing, stopped or not answering                |
| 4         | Needs confirmation, or a person at a terminal              |
| 5         | Some items failed                                          |
| 6         | Busy: another program is working on this profile or project |
| 7         | `wait` ran out of time                                     |

`error.code` is more exact than the exit code. Keep all codes in one list in the source, with a test that fails when one is renamed.

## Confirming

For `rm`, `down`, and profile `stop`, `restart` and `delete`. `rm` has it. The plan and the token are in `engine`, for the others to use.

- **At a terminal:** list the exact items and warnings, then ask. The default answer is no.
- **Without a terminal, or with `--json`:** change nothing, exit with 4, and return the items, the warnings and a `confirm` token.
- **Second call:** the same command with `--confirm <token>`. The token is a hash of the action, the profile, the item IDs and the state that matters. The engine reads everything again; if the hash differs, it refuses and returns the new plan. Nothing is stored.
- There is no `--yes` or `--force` that skips this.
- **Likely-data and unknown volumes, and a profile's data:** the name must be typed at a terminal. No token is given. The error says to ask the user to run the command, and shows it.

## Building it

- `crates/cli`, program `limeade`, with `clap`. It depends on `engine` and never on GPUI.
- `just cli <args>` runs it. `just gate` covers it, as it covers the whole workspace.
- The name `limeade` was free in Homebrew, npm and crates.io on 2026-12-23. Before that the program was `colimactl` and the project `colima-gui`.

## Not now

An MCP server, a background service, shell completion, and commands that only repeat `docker`.

## Acceptance

- `just live`: `limeade ps --json` lists the same IDs as `docker ps -a`.
- Tests run the real program against the fake API and cover each exit code that has a command so far, JSON for success and failure, a closed pipe, and a stopped profile.
- With no terminal, no command waits for input.
- An environment value never appears in any output, also not in an error. A test uses a marked value.
- `cargo tree -p limeade` has no GPUI crate.
