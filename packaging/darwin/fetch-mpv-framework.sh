#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Puts this tree's Mpv.xcframework next to the iOS plugin's Package.swift, where
# the app links it from. By default it's the libmpv-ios-<key> release, which the
# ios workflow builds and publishes from main whenever packaging/darwin changes
# what it builds (libmpv-key.sh). Given a zip instead (a local build's, or a CI
# artifact), it installs that.
#
#   fetch-mpv-framework.sh [Mpv.xcframework.zip]
#
# A download must match the release's checksum and, where `gh` can check it,
# the build provenance the workflow attested. In CI it must.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
dest=$root/flutter/packages/noflex_video_ios/ios/media_kit_libs_ios_video
stamp=$dest/Mpv.xcframework.key
repo=${GITHUB_REPOSITORY:-NoFlexMedia/noflex}
key=$("$here/libmpv-key.sh")
tag=libmpv-ios-$key
zip=${1:-}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [ -z "$zip" ]; then
  if [ -d "$dest/Mpv.xcframework" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$key" ]; then
    echo "Mpv.xcframework is already $tag"
    exit 0
  fi
  url=https://github.com/$repo/releases/download/$tag
  zip=$work/Mpv.xcframework.zip
  if ! curl -fsSL --retry 3 -o "$zip" "$url/Mpv.xcframework.zip"; then
    cat >&2 <<EOF
$tag isn't published. The ios workflow publishes it once a change to
packaging/darwin reaches main; until then, build it here with
\`just release libmpv-ios\` (a Mac with Xcode, about an hour).
EOF
    exit 1
  fi
  curl -fsSL --retry 3 -o "$work/sum" "$url/Mpv.xcframework.zip.sha256"
  if [ "$(shasum -a 256 "$zip" | cut -d' ' -f1)" != "$(cat "$work/sum")" ]; then
    echo "$tag: Mpv.xcframework.zip doesn't match its checksum" >&2
    exit 1
  fi
  if command -v gh >/dev/null && gh auth status >/dev/null 2>&1; then
    gh attestation verify "$zip" --repo "$repo" >/dev/null
    echo "$tag: provenance verified"
  elif [ -n "${CI:-}" ]; then
    echo "CI must verify $tag's provenance, and gh can't here" >&2
    exit 1
  else
    echo "warning: $tag's provenance not verified (no signed-in gh)" >&2
  fi
fi

rm -rf "$dest/Mpv.xcframework"
unzip -q "$zip" -d "$dest"
echo "$key" >"$stamp"
echo "Mpv.xcframework is now $tag"
