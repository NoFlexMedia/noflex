#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Links build-libmpv.sh's static libraries into one dynamic Mpv.framework per
# slice and wraps them as Mpv.xcframework. media_kit opens 'Mpv.framework/Mpv'
# by name, and its video plugin imports the module Mpv, so a framework of that
# name replaces media_kit's frameworks without changing media_kit. Being
# dynamic, it is also what the LGPL's relinking asks for: anyone can swap it.
#
#   package-mpv-framework.sh [commit] [out]
#
# Writes <out>/Mpv.xcframework (default dist/libmpv-ios), its zip and the zip's
# sha256, which SwiftPM's binaryTarget checksum is.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
pin=${1:-$(sed -n 's/^commit=//p' "$here/mpv-build.pin")}
out=${2:-$root/dist/libmpv-ios}
built=$root/dist/mpv-build/$pin/dist
work=$out/work
# The app's own floor; mpv-build compiles for 14.0, below it.
min_os=15.0

if [ ! -d "$built/libmpv" ]; then
  echo "no build at $built; run build-libmpv.sh first" >&2
  exit 1
fi
mpv_version=$(sed -n 's/^Version: //p' "$built/libmpv/ios/thin/arm64/lib/pkgconfig/mpv.pc")

rm -rf "$out"
mkdir -p "$work"
printf '_mpv_*\n' >"$work/exports.txt"

# zlib and libxml2 are the SDK's own. mpv-build's driver finds them through
# Homebrew's macOS shims; these say the same without Homebrew.
mkdir -p "$work/pkgconfig"
printf 'Name: zlib\nDescription: the SDK'"'"'s\nVersion: 1.2.12\nLibs: -lz\n' \
  >"$work/pkgconfig/zlib.pc"
printf 'Name: libxml-2.0\nDescription: the SDK'"'"'s\nVersion: 2.9.13\nLibs: -lxml2\n' \
  >"$work/pkgconfig/libxml-2.0.pc"

swiftc=$(xcrun --find swiftc)
swift_toolchain=$(dirname "$(dirname "$(dirname "$swiftc")")")

# One dylib for one platform and architecture. Only libmpv is loaded whole;
# everything else comes in for the symbols it resolves, so two copies of the
# Rust runtime (libdovi's and the spatial audio core's) never meet.
link() {
  local platform=$1 arch=$2 sdk=$3 triple=$4 dylib=$5
  local pkgconfig=() dir
  for dir in "$built"/*/"$platform"/thin/"$arch"/lib/pkgconfig; do
    pkgconfig+=("$dir")
  done
  pkgconfig+=("$work/pkgconfig")
  local flags
  flags=$(
    IFS=:
    PKG_CONFIG_PATH="${pkgconfig[*]}" PKG_CONFIG_LIBDIR='' pkg-config \
      --define-variable="swift_toolchain=$swift_toolchain" --static --libs mpv
  )
  # shellcheck disable=SC2086 # pkg-config's flags are words.
  xcrun --sdk "$sdk" clang -target "$triple" -dynamiclib \
    -install_name @rpath/Mpv.framework/Mpv \
    -compatibility_version 2.0.0 -current_version 2.0.0 \
    -Wl,-exported_symbols_list,"$work/exports.txt" -Wl,-dead_strip \
    -Wl,-force_load,"$built/libmpv/$platform/thin/$arch/lib/libmpv.a" \
    $flags -o "$dylib"
}

# Mpv.framework for one slice from its architectures' dylibs.
framework() {
  local platform=$1 sdk=$2 supported=$3
  shift 3
  local dir=$work/$platform/Mpv.framework
  mkdir -p "$dir/Headers" "$dir/Modules"
  # mpv-build compiles without debug info, so there is no dSYM to keep.
  xcrun lipo -create "$@" -output "$dir/Mpv"
  xcrun strip -x "$dir/Mpv"

  cp "$built"/libmpv/"$platform"/thin/arm64/include/mpv/*.h "$dir/Headers/"
  {
    echo '#include "client.h"'
    echo '#include "render.h"'
    echo '#include "render_gl.h"'
    echo '#include "stream_cb.h"'
  } >"$dir/Headers/Mpv.h"
  cat >"$dir/Modules/module.modulemap" <<'EOF'
framework module Mpv {
  umbrella header "Mpv.h"
  export *
  module * { export * }
}
EOF
  cat >"$dir/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>Mpv</string>
  <key>CFBundleIdentifier</key>
  <string>dev.noflex.mpv</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Mpv</string>
  <key>CFBundlePackageType</key>
  <string>FMWK</string>
  <key>CFBundleShortVersionString</key>
  <string>$mpv_version</string>
  <key>CFBundleVersion</key>
  <string>$mpv_version</string>
  <key>CFBundleSupportedPlatforms</key>
  <array>
    <string>$supported</string>
  </array>
  <key>MinimumOSVersion</key>
  <string>$min_os</string>
</dict>
</plist>
EOF
  # The texts of everything linked in. mpv and FFmpeg are built LGPL, so their
  # GPL texts, which describe their default builds, stay out, and Lua is off,
  # so LuaJIT isn't linked.
  cp -R "$root/dist/mpv-build/$pin/Sources/_MPVKit/licenses" "$dir/licenses"
  rm -f "$dir/licenses/mpv/LICENSE.GPL" "$dir"/licenses/ffmpeg/COPYING.GPL*
  rm -rf "$dir/licenses/libluajit"
}

link ios arm64 iphoneos "arm64-apple-ios$min_os" "$work/ios-arm64.dylib"
framework ios iphoneos iPhoneOS "$work/ios-arm64.dylib"

link isimulator arm64 iphonesimulator "arm64-apple-ios$min_os-simulator" "$work/sim-arm64.dylib"
link isimulator x86_64 iphonesimulator "x86_64-apple-ios$min_os-simulator" "$work/sim-x86_64.dylib"
framework isimulator iphonesimulator iPhoneSimulator "$work/sim-arm64.dylib" "$work/sim-x86_64.dylib"

xcodebuild -create-xcframework \
  -framework "$work/ios/Mpv.framework" \
  -framework "$work/isimulator/Mpv.framework" \
  -output "$out/Mpv.xcframework" >/dev/null

# No timestamps or extended attributes in the zip. The build still isn't
# byte-reproducible: ld orders the simulator's Objective-C stubs and
# xcodebuild the slices differently from run to run. So the checksum belongs
# to one published zip, never to a rebuild.
find "$out/Mpv.xcframework" -exec touch -h -t 200001010000 {} +
(cd "$out" && find Mpv.xcframework | LC_ALL=C sort | zip -q -X -y -@ Mpv.xcframework.zip)
shasum -a 256 "$out/Mpv.xcframework.zip" | cut -d' ' -f1 >"$out/Mpv.xcframework.zip.sha256"
rm -rf "$work"
echo "$out/Mpv.xcframework.zip $(cat "$out/Mpv.xcframework.zip.sha256")"
