# limeade

macOS desktop app (GPUI, `limeade-app`) and command line tool (`limeade`) for Colima, in Rust, on one shared `engine` library. The plan is in `docs/PLAN.md`. **To build a feature, start at `docs/features/README.md`**: it lists the features in order, each with a spec, and says how to pick one up.

## Commands

Run everything inside the Nix shell (`direnv allow` once, or prefix with `nix develop -c`).

- `just gate`: format, lint, tests, dependency checks. Must pass before work is called done.
- `just live`: tests that read the running Colima engine. Never let them change it.
- `just live-write`: tests that create, change and remove their own containers, labelled `limeade.test`.
- `just cli <args>`: the command line tool, for example `just cli ps --problems`.
- `just app`: builds `target/release/Limeade.app`, with the icon from `docs/design/logo`.
- `just run`, `just watch`, `just fix`

## Rules

- **Never touch real containers or volumes from a test.** Tests that write create their own objects, labelled `limeade.test`, and delete only those.
- **Never call a Docker prune endpoint, and never remove a volume as a side effect** of removing a container or project.
- `engine` has no UI code and holds every safety rule. `app` and `cli` never call Docker or run a process themselves, and the app never runs the CLI.
- Each engine feature ships with its CLI commands. The CLI never waits for an answer without a terminal, and never prints environment values.
- No blocking work on the UI thread. Channels are bounded.
- Errors reach the user with what failed and what to do. No `unwrap`, `expect` or `panic!` outside tests.
- To silence a lint, use `#[expect(lint, reason = "...")]` on the smallest item. Do not loosen the workspace lints to get a build through.
- Report a check that did not run as not run, never as passed.
- Comments say why, not what.
- Pin GPUI and GPUI Kit exactly, and upgrade them together in their own commit.

## Commits

Commit each finished piece of work once `just gate` passes, as `type(scope): summary`, for example `feat(engine): list containers`. Types: `feat`, `fix`, `refactor`, `test`, `docs`, `chore`. Scope is the crate or area.
