#!/usr/bin/env bash
# Makes a program use what macOS has instead of Nix's own copy, which can be cleaned up and
# which other Macs do not have: unlink-nix.sh <program>
set -euo pipefail
/usr/bin/otool -L "$1" | awk '/\/nix\/store\/.*libiconv/ {print $1}' | while read -r library; do
    /usr/bin/install_name_tool -change "$library" /usr/lib/libiconv.2.dylib "$1" 2>/dev/null
done
if /usr/bin/otool -L "$1" | grep /nix/store; then
    echo "$1 still needs these files of Nix" >&2
    exit 1
fi
