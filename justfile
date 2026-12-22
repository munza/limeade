default:
    @just --list

# Recompile on save
watch:
    bacon clippy

# The command line tool, for example `just cli ps --problems`
cli *args:
    @cargo run --quiet -p colimactl -- {{args}}

run:
    cargo run -p colima-gui

fix:
    cargo fmt --all
    cargo clippy --workspace --all-targets --fix --allow-dirty --allow-staged

# Everything that must pass before a commit; a missing tool is a failure
gate:
    cargo fmt --all --check
    cargo lint
    cargo nextest run --workspace --locked --no-tests=pass
    cargo test --workspace --doc --locked
    cargo deny check
    cargo machete

# Tests that read the running Colima engine. Not together with `live-write`: they compare lists
live:
    cargo nextest run --workspace --locked --run-ignored only --no-tests=pass -E 'not binary(live_write)'

# Tests that change only what they create themselves: containers labelled `colima-gui.test`
live-write:
    cargo nextest run -p engine --locked --run-ignored only -E 'binary(live_write)'

size:
    du -sh target
