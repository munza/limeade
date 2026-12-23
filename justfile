default:
    @just --list

# Recompile on save
watch:
    bacon clippy

# The command line tool, for example `just cli ps --problems`
cli *args:
    @cargo run --quiet -p limeade -- {{args}}

# The app from its bundle, because macOS takes the icon and the name from there
run: (bundle "debug" "dev")
    target/debug/Limeade.app/Contents/MacOS/limeade-app

# Build `target/release/Limeade.app`, to copy to Applications
app: (bundle "release" "release")

[private]
bundle folder profile:
    #!/usr/bin/env bash
    set -euo pipefail
    built=target
    if [ {{profile}} = release ]; then
        # Others get this one, and a program names the folders it was built in.
        built=/private/tmp/limeade-release
        export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
    fi
    CARGO_TARGET_DIR=$built cargo build -p limeade-app --locked --profile {{profile}}
    version=$(cargo pkgid -p limeade-app | sed 's/.*[#@]//')
    app=target/{{folder}}/Limeade.app
    contents=$app/Contents
    packaging/bundle.sh "$built/{{folder}}/limeade-app" "$version" "$app"
    packaging/unlink-nix.sh "$contents/MacOS/limeade-app"
    if [ {{profile}} = release ]; then
        packaging/licenses.sh "$contents/Resources/THIRD-PARTY-LICENSES.txt"
        if LC_ALL=C grep -rq "$HOME" "$contents"; then
            echo "The app names folders of this Mac" >&2
            exit 1
        fi
    fi
    # Without a certificate from Apple, so macOS asks before it opens a downloaded one.
    /usr/bin/codesign --force --sign - "$app"
    # Its files change inside the same folder, and macOS would go on showing the old icon.
    touch "$app"
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"

# Pack both programs for the release of the version in `Cargo.toml`, and point Homebrew and Nix to
# them. Tag it first, such as `git tag v0.1.0`
release: app
    #!/usr/bin/env bash
    set -euo pipefail
    version=$(cargo pkgid -p limeade-app | sed 's/.*[#@]//')
    revision=$(git rev-parse --verify "v$version^{commit}")
    # The programs are built from the files here, so they have to be those of the tag.
    if ! git diff --quiet "$revision" -- Cargo.toml Cargo.lock crates docs/design/logo packaging LICENSE NOTICE ':!packaging/release.json'; then
        echo "The files here are not those of v$version" >&2
        exit 1
    fi
    built=/private/tmp/limeade-release
    CARGO_TARGET_DIR=$built RUSTFLAGS="--remap-path-prefix=$HOME=/build" cargo build -p limeade --locked --release
    folder=target/release/limeade-$version
    rm -rf "$folder"
    mkdir -p "$folder"
    cp "$built/release/limeade" LICENSE NOTICE target/release/Limeade.app/Contents/Resources/THIRD-PARTY-LICENSES.txt "$folder/"
    packaging/unlink-nix.sh "$folder/limeade"
    /usr/bin/codesign --force --sign - "$folder/limeade"
    if LC_ALL=C grep -rq "$HOME" "$folder"; then
        echo "The command line tool names folders of this Mac" >&2
        exit 1
    fi
    cli=target/limeade-$version-aarch64-apple-darwin.tar.gz
    app=target/Limeade-$version.zip
    rm -f "$cli" "$app"
    # Without the name of the user who packs it, which tar would keep.
    COPYFILE_DISABLE=1 /usr/bin/tar --no-xattrs --uid 0 --gid 0 --uname root --gname wheel -czf "$cli" -C target/release "limeade-$version"
    /usr/bin/ditto -c -k --norsrc --noextattr --keepParent target/release/Limeade.app "$app"
    cli_sum=$(/usr/bin/shasum -a 256 "$cli" | cut -d ' ' -f 1)
    app_sum=$(/usr/bin/shasum -a 256 "$app" | cut -d ' ' -f 1)
    sed -i -e "s|download/v.*\.tar\.gz|download/v$version/$(basename "$cli")|" -e "s/^  sha256 \".*\"/  sha256 \"$cli_sum\"/" Formula/limeade.rb
    sed -i -e "s/^  version \".*\"/  version \"$version\"/" -e "s/^  sha256 \".*\"/  sha256 \"$app_sum\"/" Casks/limeade-app.rb
    printf '{\n  "version": "%s",\n  "app": "%s",\n  "cli": "%s"\n}\n' "$version" "$app_sum" "$cli_sum" > packaging/release.json
    echo "$app"
    echo "$cli"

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

# Tests that change only what they create themselves: containers labelled `limeade.test`
live-write:
    cargo nextest run -p engine --locked --run-ignored only -E 'binary(live_write)'

size:
    du -sh target
