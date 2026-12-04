#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Checks an Mpv.xcframework from package-mpv-framework.sh: it exports libmpv's
# API and nothing else, links only the system's libraries, and in the iOS
# Simulator has vo_avfoundation and plays the decoder probes' clips.
#
#   check-mpv-framework.sh [xcframework]

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
xcf=${1:-$root/dist/libmpv-ios/Mpv.xcframework}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

for slice in ios-arm64 ios-arm64_x86_64-simulator; do
  binary=$xcf/$slice/Mpv.framework/Mpv
  for arch in $(xcrun lipo -archs "$binary"); do
    stray=$(xcrun nm -gU -arch "$arch" "$binary" | awk '{print $3}' | grep -v '^_mpv_' || true)
    if [ -n "$stray" ]; then
      echo "FAIL $slice $arch exports more than mpv_*:" >&2
      echo "$stray" | head -20 >&2
      failed=1
    fi
    foreign=$(xcrun otool -L -arch "$arch" "$binary" | tail -n +2 | awk '{print $1}' |
      grep -v -E '^(/usr/lib/|/System/Library/|@rpath/Mpv\.framework/Mpv$)' || true)
    if [ -n "$foreign" ]; then
      echo "FAIL $slice $arch links outside the system: $foreign" >&2
      failed=1
    fi
  done
done

# The simulator plays the probes for real, and mpv-smoke.c checks the outputs
# and the licence from inside libmpv. Any available iPhone will do.
device=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
for runtime, entries in sorted(devices.items(), reverse=True):
    if "iOS" not in runtime:
        continue
    for d in entries:
        if d["name"].startswith("iPhone"):
            print(d["udid"]); sys.exit()
')
if [ -z "$device" ]; then
  echo "no iPhone simulator; install an iOS runtime with xcodebuild -downloadPlatform iOS" >&2
  exit 1
fi
xcrun simctl bootstatus "$device" -b >/dev/null

sim=$xcf/ios-arm64_x86_64-simulator
xcrun --sdk iphonesimulator clang -target "$(uname -m)-apple-ios15.0-simulator" \
  -F "$sim" -framework Mpv -Wl,-rpath,"$sim" \
  "$here/mpv-smoke.c" -o "$work/mpv-smoke"
xcrun simctl spawn "$device" "$work/mpv-smoke" "$root"/flutter/assets/decoder-probes/*.mkv || failed=1

exit "$failed"
