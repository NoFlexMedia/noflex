# SPDX-License-Identifier: AGPL-3.0-only

set positional-arguments

script := justfile_directory() / "scripts/tasks/tv.sh"

# List TV app recipes and their descriptions.
default:
    @just --list tv

# Install the app's locked dependencies.
[working-directory('../sveltetv')]
setup:
    npm ci --strict-peer-deps

# Check the TV app.
[working-directory('../sveltetv')]
check:
    npm run check

# Serve the app on http://localhost:5174, pointed at SERVER (default: the demo server's address).
[working-directory('../sveltetv')]
dev server='http://127.0.0.1:28793':
    VITE_NOFLEX_SERVER="$1" npm run dev

# Build Android (default), webOS, Tizen, or browser assets into sveltetv/dist/.
build target='android':
    @"{{ script }}" build "$1"

# Build an Android APK (default), webOS preview IPK, or Tizen preview WGT (requires TIZEN_PROFILE) into dist/tv/.
package target='android': (build target)
    @"{{ script }}" package "$1"

# Install the preview APK. Pass adb options such as -s SERIAL first, then -- and optional install flags.
install *args:
    @"{{ script }}" install "$@"

# Regenerate the committed sprite sheet, launcher icons and font atlases.
[working-directory('../sveltetv')]
assets:
    npm run assets:icons
    npm run assets:fonts
