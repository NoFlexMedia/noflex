#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Builds static libmpv and FFmpeg for iOS from edde746/mpv-build at a pinned
# commit, with its whole Apple patch series and ours: GPL off in its driver
# (patches/0001-build-lgpl.patch), and mpv patches/mpv/*.patch after its
# Apple series. Everything mpv-build compiles itself
# (libmpv, FFmpeg, libass) is compiled here; never `use-prebuilt`, which would
# restore mpv-build's published GPL libraries. The rest arrive as the prebuilt
# zips versions.json pins, all LGPL or permissive.
#
#   build-libmpv.sh [commit] [platforms]
#
# The commit defaults to mpv-build.pin, the platforms to ios,isimulator. The
# tree lands in dist/mpv-build/<commit>, with the build under its dist/.
# package-mpv-framework.sh turns that into Mpv.xcframework.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
pin=${1:-$(sed -n 's/^commit=//p' "$here/mpv-build.pin")}
platforms=${2:-ios,isimulator}
repo=$(sed -n 's/^repository=//p' "$here/mpv-build.pin")
tree=$root/dist/mpv-build/$pin

if [ "$(uname -s)" != Darwin ]; then
  echo "needs a Mac; this is $(uname -s)" >&2
  exit 1
fi
if ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1; then
  echo "needs Xcode with the iOS SDK, selected with xcode-select" >&2
  exit 1
fi
missing=()
for tool in brew rustup python3 git; do
  command -v "$tool" >/dev/null || missing+=("$tool")
done
if [ "${#missing[@]}" -gt 0 ]; then
  echo "install first: ${missing[*]} (brew install rustup)" >&2
  exit 1
fi

# The driver installs what it misses with brew as it goes; asking once up front
# keeps a half-built tree from waiting on it.
brew install --quiet meson ninja pkg-config nasm cmake wget

# Nothing from a Nix dev shell may reach the compiler or linker.
unset RUSTC_WRAPPER NIX_CFLAGS_COMPILE NIX_LDFLAGS SDKROOT CC CXX AR LD \
  DEVELOPER_DIR MACOSX_DEPLOYMENT_TARGET

if [ ! -d "$tree/.git" ]; then
  mkdir -p "$tree"
  git -C "$tree" init -q
  git -C "$tree" remote add origin "$repo"
fi
if [ "$(git -C "$tree" rev-parse -q --verify HEAD || true)" != "$pin" ]; then
  git -C "$tree" fetch -q --depth 1 origin "$pin"
  git -C "$tree" checkout -q --force FETCH_HEAD
fi
# Reapply ours onto a clean tree, so an edited patch takes effect: the driver's
# directly, mpv's at the end of the Apple series the driver applies.
git -C "$tree" checkout -q -- Sources patches
git -C "$tree" clean -q -f -- patches
for patch in "$here"/patches/*.patch; do
  git -C "$tree" apply "$patch"
done
for patch in "$here"/patches/mpv/*.patch; do
  cp "$patch" "$tree/patches/mpv/pool/"
  basename "$patch" >>"$tree/patches/mpv/series.apple"
done

# SpatialAudioBridge's Rust core builds with the version mpv-build pins.
rust=$(sed -n 's/^rust=//p' "$tree/toolchain/apple.txt")
targets=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios)
rustup toolchain install "$rust" --profile minimal --no-self-update \
  --component rustc,cargo,rust-std "${targets[@]/#/--target=}"

cd "$tree"
make build "platform=$platforms" 2>&1 | tee "$tree/build.log"
