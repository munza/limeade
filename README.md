# Limeade

A desktop app and a command line tool for [Colima](https://github.com/abiosoft/colima) on Macs with Apple silicon.

- `Limeade.app` shows containers, volumes, images and networks by project. `limeade-app` starts it from a terminal.
- `limeade` does the same in a terminal, for people, scripts and AI agents.

## Install with Nix

From a checkout:

```sh
nix profile install .
```

This adds `limeade`, `limeade-app` and `Applications/Limeade.app`. In a flake for nix-darwin or home-manager, add this repository as an input and use `packages.aarch64-darwin.default`, or `overlays.default` for `pkgs.limeade`.

## Install with Homebrew

`packaging/limeade.rb` is the template of a formula that builds from source. A prebuilt app would need a certificate from Apple, or macOS blocks it.

For each release:

1. Tag the version of `Cargo.toml`, push the tag, and download its source archive.
2. Fill in the formula: `just formula <homepage> <url of the archive> <the downloaded archive>`.
3. Copy `target/limeade.rb` to `Formula/limeade.rb` in a repository named `homebrew-<tap>`.

Then `brew install <owner>/<tap>/limeade` installs both programs, and says how to put the app in Applications.

## Build

`direnv allow`, or `nix develop`, and then `just` lists the commands. `just app` builds `target/release/Limeade.app`.
