<div align="center">
  <img src="docs/design/logo/icon.svg" width="128" alt="Limeade logo">
  <h1>Limeade</h1>
  <p>See and manage what runs in <a href="https://github.com/abiosoft/colima">Colima</a>, from a Mac app or the terminal.</p>
</div>

- **Grouped by project.** Containers, volumes, images and networks are listed under their Compose project, and worktrees under the project they were made from.
- **Problems stand out.** Restart loops, unhealthy containers and failed exits each have their own mark.
- **Careful with data.** Removing a container never removes its volumes, and volumes that may hold data warn first.
- **Two programs.** `Limeade.app` for the desktop, and `limeade` for people, scripts and AI agents in a terminal.

## Install

You need a Mac with Apple silicon. If Colima or Docker's command line is missing, the app says so when it opens and can install them with Homebrew.

### With a Nix flake

Add Limeade to the inputs of your flake:

```nix
inputs.limeade.url = "github:munza/limeade";
```

Then add the package, in nix-darwin or in home-manager:

```nix
# nix-darwin
environment.systemPackages = [ inputs.limeade.packages.aarch64-darwin.default ];

# home-manager
home.packages = [ inputs.limeade.packages.aarch64-darwin.default ];
```

`inputs` has to reach your modules, through `specialArgs` in nix-darwin or `extraSpecialArgs` in home-manager. With `inputs.limeade.overlays.default` in your overlays, the package is `pkgs.limeade`.

Without a configuration of your own, install or try it directly:

```sh
nix profile install github:munza/limeade
nix run github:munza/limeade -- ps
```

This installs `limeade`, `limeade-app`, which opens the app from a terminal, and `Applications/Limeade.app`. Both programs are downloaded ready to use from the newest release. To build them from source instead, use the package `source`, such as `nix profile install github:munza/limeade#source`.

### With Homebrew

```sh
brew tap munza/limeade https://github.com/munza/limeade
brew install munza/limeade/limeade             # the command line tool
brew install --cask munza/limeade/limeade-app  # the app
```

Both are downloaded ready to use, and need macOS 14 or later. The app is not signed with an Apple certificate, so macOS blocks it the first time: open it once, then choose **Open Anyway** in System Settings, Privacy & Security.

### From a checkout

```sh
git clone https://github.com/munza/limeade.git
cd limeade
nix develop -c just app
open target/release/Limeade.app
```

To keep it, copy `Limeade.app` to Applications.

## Use the app

1. Open Limeade. If Colima is stopped, start it from there.
2. Pick **Containers**, **Volumes**, **Images** or **Networks** at the top left, and a project below them.
3. Click a container for its details, or double-click it to open its logs and stats in a tab.

**Clean up:** the broom at the top right lists what is unused in the open section. Nothing is ticked at first, and nothing goes before you confirm.

**Colima itself:** click the profile at the bottom left for a menu. From there you can switch profiles, or open this one to start, stop or resize it and see what fills its disk.

### Shortcuts

| Key                | Action                                            |
| ------------------ | ------------------------------------------------- |
| `⌘P`               | Search everything                                 |
| `⌘K`               | All actions for the current container and project  |
| `⌘1` to `⌘4`       | Containers, Volumes, Images, Networks             |
| `↑` `↓` `←` `→`    | Move around                                       |
| `↩`                | Show details; again to open the logs              |
| `⌘L`, `⌘T`, `⌘O`   | Logs, shell, open the port in a browser           |
| `⌘R`, `⌘.`         | Restart; start or stop                            |
| `⌘,`, `⌘/`         | Settings; all shortcuts                           |

## Use the command line

```sh
limeade ps                      # all containers
limeade ps --problems           # only those that loop, are unhealthy or failed
limeade logs shop/server -f     # follow a log, through restarts
limeade up shop                 # Compose up, from any folder
limeade volumes --removable     # volumes that can be made again
limeade disk                    # what fills the disk
```

`limeade --help` lists every command, and `limeade <command> --help` explains one.

**For scripts and AI agents:**

- `--json` prints one JSON object, also when a command fails.
- Without a terminal it never waits for an answer. A removal first returns what would go and a token, and only happens when it is run again with `--confirm <token>`.
- Volumes that may hold data can only be deleted by a person at a terminal, who types the name.

## Settings

`⌘,` has the theme, fonts and the terminal for shells. They are saved in `~/.config/limeade/config.toml`, which can also hold:

```toml
# Volumes that can be made again, by name
rebuildable = ["-venv$", "node[-_]modules$"]

# Show some projects under another one. `ticket` becomes the name.
[[group]]
project_pattern = "^shop-pr-(?<ticket>.+)$"
parent = "shop"
```

Projects named `<parent>-wt-<name>` are nested without any settings. Restart the app after changing these two.

The app opens the Colima profile you used last. The command line reads `default`, unless you add `--profile <name>` or set `LIMEADE_PROFILE`.

## Develop

Run `direnv allow` once, or `nix develop`, and then:

| Command            | What it does                                      |
| ------------------ | ------------------------------------------------- |
| `just run`         | Build and open the app                            |
| `just cli ps`      | Run the command line tool                         |
| `just gate`        | Format, lint and test. Must pass before a commit  |

The code is in `crates/`: `engine` talks to Docker and Colima and holds the safety rules, and `app` and `cli` are built on it. Start with [the plan](docs/PLAN.md), [the design](docs/DESIGN.md) and [the features](docs/features/README.md).

### Release

`Formula/limeade.rb` and `Casks/limeade-app.rb` make this repository a Homebrew tap.

1. Set the version in `Cargo.toml`, commit, and tag it, such as `git tag v0.1.0`.
2. Run `just release`. It packs the app and the command line tool in `target/`, and points Homebrew and Nix to the new version.
3. Push the tag, and make a GitHub release of it with both files.
4. Commit and push the formula, the cask and `packaging/release.json` last, so that they never point to something that is not there yet.

## Contributing

Bug reports, fixes and ideas are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first, and the [Code of Conduct](CODE_OF_CONDUCT.md). Report a vulnerability privately, as [SECURITY.md](SECURITY.md) says.

## License

[Apache-2.0](LICENSE). [NOTICE](NOTICE) lists what Limeade uses from others.
