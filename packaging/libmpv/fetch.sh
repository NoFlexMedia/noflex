#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Puts the libmpv-builds framework prebuilt.lock pins where an Apple app links it
# from: next to the plugin's Package.swift, which takes whatever framework sits
# there. Swift Package Manager can't download it itself, so a build runs this
# first (packaging/flutter/build.sh does). Given a zip, a local build or a
# libmpv-builds CI artifact, it installs that instead.
#
#   fetch.sh macos|ios [libmpv-<platform>.zip]
#
# A download must match the lock's checksum and, where `gh` can check it, the
# provenance libmpv-builds attested. In CI it must. Android, Windows and Linux
# fetch theirs in their own builds; see packaging/libmpv/AGENTS.md.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
lock=$here/prebuilt.lock
repo=GodTamIt/libmpv-builds

platform=${1:?usage: fetch.sh macos|ios [zip]}
zip=${2:-}
case $platform in
  macos) dest=$root/flutter/packages/noflex_libmpv_macos/macos/media_kit_libs_macos_video ;;
  ios) dest=$root/flutter/packages/noflex_video_ios/ios/media_kit_libs_ios_video ;;
  *)
    echo "fetch.sh: no framework for $platform" >&2
    exit 2
    ;;
esac
asset=libmpv-$platform.zip

# The release's own tag is the first; its components have tags of their own.
tag=$(sed -n 's/^tag = "\(.*\)"$/\1/p' "$lock" | head -1)
sha=$(awk -v asset="[assets.\"$asset\"]" '$0 == asset { found = 1; next } found && /^sha256 = / { gsub(/"/, "", $3); print $3; exit }' "$lock")
if [ -z "$tag" ] || [ -z "$sha" ]; then
  echo "fetch.sh: $lock pins no $asset" >&2
  exit 1
fi
stamp=$dest/Mpv.xcframework.sha256

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [ -z "$zip" ]; then
  if [ -d "$dest/Mpv.xcframework" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$sha" ]; then
    echo "Mpv.xcframework is already libmpv-builds $tag"
    exit 0
  fi
  zip=$work/$asset
  curl -fsSL --retry 3 -o "$zip" "https://github.com/$repo/releases/download/$tag/$asset"
  if [ "$(shasum -a 256 "$zip" | cut -d' ' -f1)" != "$sha" ]; then
    echo "libmpv-builds $tag: $asset doesn't match prebuilt.lock" >&2
    exit 1
  fi
  if command -v gh >/dev/null && gh auth status >/dev/null 2>&1; then
    gh attestation verify "$zip" --repo "$repo" >/dev/null
    echo "libmpv-builds $tag: provenance verified"
  elif [ -n "${CI:-}" ]; then
    echo "CI must verify libmpv-builds $tag's provenance, and gh can't here" >&2
    exit 1
  else
    echo "warning: libmpv-builds $tag's provenance not verified (no signed-in gh)" >&2
  fi
else
  sha=$(shasum -a 256 "$zip" | cut -d' ' -f1)
fi

# The zip also holds notices and a README; only the framework goes next to the plugin.
unzip -q "$zip" 'Mpv.xcframework/*' -d "$work/unpacked"
rm -rf "$dest/Mpv.xcframework"
mv "$work/unpacked/Mpv.xcframework" "$dest/"
echo "$sha" >"$stamp"
echo "Mpv.xcframework is now $(basename "$zip")"
