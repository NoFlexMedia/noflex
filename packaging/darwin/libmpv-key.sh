#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Prints the content key of the iOS libmpv: twelve hex digits of a hash over
# everything in packaging/darwin that decides what the build produces. The
# release that carries a build is libmpv-ios-<key>, so a changed pin, patch or
# script can't be mistaken for one already published.

set -euo pipefail

cd "$(dirname "$0")"
find . -type f \( -name '*.sh' -o -name '*.patch' -o -name '*.pin' -o -name '*.c' \) |
  LC_ALL=C sort |
  xargs shasum -a 256 |
  shasum -a 256 |
  cut -c1-12
