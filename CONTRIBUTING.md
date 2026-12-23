# Contributing to Limeade

Thanks for helping. Bug reports, fixes and ideas are all welcome. Check the open [issues](https://github.com/munza/limeade/issues) and [pull requests](https://github.com/munza/limeade/pulls) first, so two people don't build the same thing.

Read the [Code of Conduct](CODE_OF_CONDUCT.md) too. It's short, and it covers AI tools.

## What belongs here

Limeade shows what runs in Colima, points out what is wrong, and cleans up without losing data. It adds to the `docker` command and doesn't copy it. Windows, Linux, Kubernetes and Swarm are not planned; [the plan](docs/PLAN.md) has the rest.

For anything bigger than a fix, open a feature request first and settle whether it belongs before you build it.

## Rules that a change must keep

- **Data comes first.** Never call a Docker prune endpoint, and never remove a volume as a side effect of removing something else. The [safety rules](docs/PLAN.md#safety-rules) have the full list.
- **`engine` holds every rule and has no UI code.** The app and the CLI only show and ask. They never call Docker or run a process themselves.
- **An engine feature ships with its CLI command.** The CLI never waits for an answer without a terminal, and never prints environment values.
- **Tests never touch real containers or volumes.** They use the fakes in `crates/testkit`.
- **Errors say what failed and what to do.** No `unwrap`, `expect` or `panic!` outside tests.
- **Nothing slow on the UI thread.**

[CLAUDE.md](CLAUDE.md) has the complete list. It's written for AI agents, and holds for people too.

## Setup

You need a Mac with Apple silicon and [Nix](https://nixos.org/download/) with flakes turned on. The Nix shell brings Rust and every other tool.

```sh
git clone https://github.com/munza/limeade.git
cd limeade
nix develop      # or run `direnv allow` once
just run         # build and open the app
just cli ps      # run the command line tool
```

| Folder           | What it has                                              |
| ---------------- | -------------------------------------------------------- |
| `crates/engine`  | Docker and Colima access, and the safety rules           |
| `crates/app`     | The desktop app                                          |
| `crates/cli`     | The command line tool                                    |
| `crates/testkit` | A fake Docker API and a fake `colima` program, for tests |
| `docs`           | The plan, the design, and a spec for each feature        |
| `site`           | The website                                              |

## Test

```sh
just gate        # format, lint, tests and dependency checks
```

It must pass before a pull request can be merged, and it doesn't need Colima. GitHub runs it on every pull request too. If this is your first one, that run may wait for a maintainer to approve it.

Two more test sets need a running Colima. Run them when you change how `engine` talks to Docker, one after the other:

```sh
just live        # only reads
just live-write  # creates its own containers, labelled `limeade.test`, and removes only those
```

The gate also draws the app's screens into `target/pictures`. Look at them after a visual change.

## Pull requests

- **One change per PR.** A fix and a feature are two PRs.
- **Fill in the template.** Every section, or a line saying why it doesn't apply.
- **Show it working.** A visual change needs a before and after picture. Otherwise, the test that failed before and passes after.
- **Say what you didn't check.** "Not tried with a real Colima" is a fine answer; it tells the reviewer what's left.
- **Update the docs your change makes wrong.**
- **Leave the version alone.** The maintainer changes it for a release.
- **Read your own diff top to bottom** before you open the PR.

PRs are squash-merged, so the title becomes the commit on `main`. Write it as `type(scope): what it does`, such as `fix(engine): find Colima in a custom folder`. The types are `feat`, `fix`, `refactor`, `test`, `docs` and `chore`. The scope is the crate or area, and can be left out. A check on the PR tells you if the title doesn't fit.

GPUI and GPUI Kit are pinned to exact versions, and are upgraded together in a PR of their own.

## Security

Don't report a vulnerability in an issue. See [SECURITY.md](SECURITY.md).

## License

[Apache-2.0](LICENSE). By opening a pull request, you agree that your contribution is licensed under the same terms, as section 5 of the license sets out. If your change adapts code from elsewhere, say where from, and add it to [NOTICE](NOTICE).
