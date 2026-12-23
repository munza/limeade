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
    cargo build -p limeade-app --locked --profile {{profile}}
    version=$(cargo pkgid -p limeade-app | sed 's/.*[#@]//')
    app=target/{{folder}}/Limeade.app
    contents=$app/Contents
    packaging/bundle.sh target/{{folder}}/limeade-app "$version" "$app"
    # Nix links its own copy of what macOS has too, and that copy can be cleaned up.
    /usr/bin/otool -L "$contents/MacOS/limeade-app" | awk '/\/nix\/store\/.*libiconv/ {print $1}' | while read -r library; do
        /usr/bin/install_name_tool -change "$library" /usr/lib/libiconv.2.dylib "$contents/MacOS/limeade-app" 2>/dev/null
    done
    if /usr/bin/otool -L "$contents/MacOS/limeade-app" | grep /nix/store; then
        echo "The app still needs these files of Nix" >&2
        exit 1
    fi
    # For this Mac only. Giving it to others needs a certificate from Apple.
    /usr/bin/codesign --force --sign - "$app"
    # Its files change inside the same folder, and macOS would go on showing the old icon.
    touch "$app"
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"

# The Homebrew formula for a release, as `target/limeade.rb`: where the source is, and its archive
formula homepage url archive:
    #!/usr/bin/env bash
    set -euo pipefail
    version=$(cargo pkgid -p limeade-app | sed 's/.*[#@]//')
    sum=$(/usr/bin/shasum -a 256 "{{archive}}" | cut -d ' ' -f 1)
    mkdir -p target
    sed -e "s|@HOMEPAGE@|{{homepage}}|" -e "s|@URL@|{{url}}|" -e "s|@VERSION@|$version|" \
        -e "s|@SHA256@|$sum|" packaging/limeade.rb > target/limeade.rb
    echo target/limeade.rb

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
