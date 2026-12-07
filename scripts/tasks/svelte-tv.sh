#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# After `just svelte-tv build`, package with:
# nix develop .#flutter-android --command scripts/tasks/svelte-tv.sh package

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
tv=$root/sveltetv
host=$root/solidtv/hosts/android
out=$root/dist/tv
apk=$out/noflex-tv-svelte-android.apk

die() {
  echo "svelte-tv: $*" >&2
  exit 1
}

build() {
  local target=${1-android}
  case $target in
  android | webos) (cd "$tv" && npm run "build:$target") ;;
  *) die "unknown target '$target'; expected android or webos" ;;
  esac
  if [ "$target" = webos ]; then
    local icons=$root/solidtv/hosts/webos
    cp "$tv/hosts/webos/appinfo.json" "$icons/icon.png" "$icons/largeIcon.png" "$tv/dist/webos/"
  fi
}

package_android() {
  command -v gradle >/dev/null || die "gradle isn't on PATH; enter the flutter-android shell (nix develop .#flutter-android)"
  [ -f "$tv/dist/android/index.html" ] || die "Android assets are missing; run just svelte-tv build"
  (cd "$host" && gradle --no-daemon -PtvClient=svelte assembleRelease)
  mkdir -p "$out"
  cp "$host/build/svelte-app/outputs/apk/release/app-release.apk" "$apk"
}

package_webos() {
  [ -x "$tv/node_modules/.bin/ares-package" ] || die "ares-package is missing; run just svelte-tv setup"
  [ -f "$tv/dist/webos/index.html" ] && [ -f "$tv/dist/webos/appinfo.json" ] || die "webOS assets are missing; run just svelte-tv build webos"
  mkdir -p "$out"
  (cd "$tv" && node_modules/.bin/ares-package dist/webos --outdir "$out" --no-minify)
}

package() {
  case ${1-android} in
  android) package_android ;;
  webos) package_webos ;;
  *) die "unknown target '$1'; expected android or webos" ;;
  esac
}

install() {
  command -v adb >/dev/null || die "adb isn't on PATH; enter the flutter-android shell (nix develop .#flutter-android)"
  [ -f "$apk" ] || die "APK is missing; run just svelte-tv package"

  local adb_args=()
  while [ "$#" -gt 0 ]; do
    if [ "$1" = -- ]; then
      shift
      break
    fi
    adb_args+=("$1")
    shift
  done
  adb "${adb_args[@]}" install -r "$@" "$apk"
}

command=${1:-}
[ $# -gt 0 ] && shift
case $command in
build) build "$@" ;;
package) package "$@" ;;
install) install "$@" ;;
*) die "usage: svelte-tv.sh build|package [android|webos] | install [adb options] [-- install options]" ;;
esac
