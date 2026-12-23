#!/bin/sh
# Puts the built app in a bundle: bundle.sh <program> <version> <Limeade.app>
# Shared by just and Nix, so it needs nothing that only one of them has.
set -eu
program=$1
version=$2
contents=$3/Contents
root=$(cd "$(dirname "$0")/.." && pwd)

mkdir -p "$contents/MacOS" "$contents/Resources"
# A new file each time: macOS can refuse a signed program that was written over.
rm -f "$contents/MacOS/limeade-app"
cp "$program" "$contents/MacOS/limeade-app"
cp "$root/docs/design/logo/Limeade.icns" "$contents/Resources/"
cp "$root/LICENSE" "$root/NOTICE" "$contents/Resources/"
cp "$root/packaging/limeade-app.sh" "$contents/Resources/limeade-app"
sed "s/0\.0\.0/$version/" "$root/crates/app/Info.plist" > "$contents/Info.plist"
