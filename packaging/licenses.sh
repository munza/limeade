#!/usr/bin/env bash
# Writes the licenses of everything the released programs include: licenses.sh <file>
set -euo pipefail
cargo about generate --locked --workspace --config packaging/about.toml packaging/licenses.hbs > "$1"
# The icons have a license of their own, which their crate does not declare.
icons=$(cargo metadata --format-version 1 --locked | grep -o '[^"]*/gpui-kit-assets-[^/"]*/Cargo.toml' | head -1)
{
    echo "================================================================================"
    echo "Lucide icons (https://lucide.dev)"
    echo
    cat "$(dirname "$icons")/LICENSE-LUCIDE"
} >> "$1"
