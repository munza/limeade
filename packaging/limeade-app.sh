#!/bin/sh
# Starts the app that this file is in, also through a link.
# Not a link to the program itself: macOS finds the icon and the name from its real path.
contents=$(cd "$(dirname "$(realpath "$0")")/.." && pwd)
exec "$contents/MacOS/limeade-app" "$@"
