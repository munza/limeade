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
    # Nix links its own copy of what macOS has too, and that copy can be cleaned up.
    /usr/bin/otool -L "$contents/MacOS/limeade-app" | awk '/\/nix\/store\/.*libiconv/ {print $1}' | while read -r library; do
        /usr/bin/install_name_tool -change "$library" /usr/lib/libiconv.2.dylib "$contents/MacOS/limeade-app" 2>/dev/null
    done
    if /usr/bin/otool -L "$contents/MacOS/limeade-app" | grep /nix/store; then
        echo "The app still needs these files of Nix" >&2
        exit 1
    fi
    if [ {{profile}} = release ] && LC_ALL=C grep -q "$HOME" "$contents/MacOS/limeade-app"; then
        echo "The app names folders of this Mac" >&2
        exit 1
    fi
    # For this Mac only. Giving it to others needs a certificate from Apple.
    /usr/bin/codesign --force --sign - "$app"
    # Its files change inside the same folder, and macOS would go on showing the old icon.
    touch "$app"
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"

# Pack the app for the release of the version in `Cargo.toml`, and point the Homebrew files to it.
# Tag it first, such as `git tag v0.1.0`
release: app
    #!/usr/bin/env bash
    set -euo pipefail
    version=$(cargo pkgid -p limeade-app | sed 's/.*[#@]//')
    revision=$(git rev-parse --verify "v$version^{commit}")
    # The app was built from the files here, so they have to be those of the tag.
    if ! git diff --quiet "$revision" -- Cargo.toml Cargo.lock crates docs/design/logo packaging LICENSE NOTICE; then
        echo "The files here are not those of v$version" >&2
        exit 1
    fi
    zip=target/Limeade-$version.zip
    rm -f "$zip"
    /usr/bin/ditto -c -k --norsrc --noextattr --keepParent target/release/Limeade.app "$zip"
    sum=$(/usr/bin/shasum -a 256 "$zip" | cut -d ' ' -f 1)
    sed -i -e "s/tag: .*\"v.*\"/tag:      \"v$version\"/" -e "s/revision: \".*\"/revision: \"$revision\"/" Formula/limeade.rb
    sed -i -e "s/^  version \".*\"/  version \"$version\"/" -e "s/^  sha256 \".*\"/  sha256 \"$sum\"/" Casks/limeade-app.rb
    echo "$zip"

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
