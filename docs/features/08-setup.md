# 08 Tool check and setup

**Goal:** say which tools are missing, what each is for, and how to install it.

**Design:** `DESIGN.md`, First run and failures. In the mockup: `⌘K`, then "nothing installed", "no Homebrew" or "Compose missing".

## Tools

| Tool                | For                    | Check                             | Homebrew         | If missing              |
| ------------------- | ---------------------- | --------------------------------- | ---------------- | ----------------------- |
| Colima              | Runs Linux and Docker  | `colima version`                  | `colima`         | Setup screen            |
| Docker command line | Colima needs it to start | `docker --version`              | `docker`         | Setup screen            |
| Docker Compose      | Compose up and down    | `docker compose version`          | `docker-compose` | Only Compose is off     |
| Docker Buildx       | Building images        | `docker buildx version`           | `docker-buildx`  | Only builds are off     |

- **Run the check; do not just look for the file.** Compose and Buildx are Docker plugins, and are often not on `PATH`. Each check has 5 s.
- **Lima** is also needed, but do not check for `limactl`: with Nix, only Colima can see it. If `colima list` fails because of Lima, report "Lima is missing" and suggest `brew install lima`. Homebrew installs it with Colima.
- If the profile is already running, open the app as usual even when the Docker command line is missing.

## Behaviour

- **Setup screen:** covers the window when Colima or the Docker command line is missing. All 4 tools with purpose, and version or **Not installed**.
- **Tools dialog:** the same list later on, from Settings, `⌘K`, and Compose up or down when Compose is missing.
- **With Homebrew:** one button installs everything missing, with a step per tool and a log. The command is shown under **Or do it yourself**, with Copy.
- **Without Homebrew:** explain, link to `https://brew.sh`, and wait for **Check again**. Do not run its installer: it asks for a password.
- **Another way**, such as Nix: **Choose the folder it is in** saves the path in the config, after the check passes there.
- **Check again** also runs by itself when the window gets focus.
- After setup, start the `default` profile if there is none, after telling the user its size.

## Docker plugins

Homebrew's Compose and Buildx are not found by Docker until `~/.docker/config.json` has:

```json
"cliPluginsExtraDirs": ["/opt/homebrew/lib/docker/cli-plugins"]
```

- Take the folder from `brew --prefix`, since it is `/usr/local` on Intel Macs. Use `$DOCKER_CONFIG` if set.
- Only if the check still fails after the install, and as part of the step the user sees.
- Add to the list if it exists, keep everything else, back up the file first, and write through a temporary file. The file may hold logins: never log it.
- If it is not valid JSON, or is a link (as with Nix or dotfiles), do not touch it. Show the line to add.

## Acceptance

- Fake programs cover each tool missing on its own, all missing, no Homebrew, a check that hangs, and a failed install (show Homebrew's last lines and **Try again**).
- Tests for the config file: missing, empty, with other keys, with the list already there, broken, and a link.
- On a Mac with everything installed, the user never sees this screen.

## As built

- **CLI:** `colimactl tools` lists the four; `colimactl tools install` asks first, or takes `--yes`.
- **Tests never reach the real Homebrew.** The folders to search are a part of `HostEnv`, and tests replace them (`HostEnv::bare`, `testkit::FakeTools`). Do not write a test that installs through the CLI: it searches the real folders.
- A tool that is there and does not work, or gives no answer in 5 s, is **Does not work** and not **Not installed**. It is not installed again.
- Without Docker nobody can say whether its plugins are there, so all three count as missing.
- **Try again** checks first, so it goes on with the tool that failed. An install goes on when the app closes, and writes to `~/.config/colima-gui/logs/install.log`.
- The backup of Docker's config is next to it, as `config.json.backup-1`, or the first number that is free.
- The app checks when it opens, on **Check again**, and when the window gets focus while something is missing.
- After setup, the page for a missing profile offers **Start default** and says its size. It does not start by itself.

**Not checked yet:** a real install with Homebrew, on a Mac without the tools.
