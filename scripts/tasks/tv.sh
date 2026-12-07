#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# After `just tv build`, package with:
# nix develop .#flutter-android --command scripts/tasks/tv.sh package

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
tv=$root/sveltetv
host=$root/sveltetv/hosts/android
out=$root/dist/tv
apk=$out/noflex-tv-svelte-android.apk

die() {
  echo "tv: $*" >&2
  exit 1
}

build() {
  local target=${1-android}
  case $target in
  android | webos | tizen) (cd "$tv" && npm run "build:$target") ;;
  browser) (cd "$tv" && npm run build) ;;
  *) die "unknown target '$target'; expected android, webos, tizen or browser" ;;
  esac
  case $target in
  webos)
    local webos=$tv/hosts/webos
    cp "$webos/appinfo.json" "$webos/icon.png" "$webos/largeIcon.png" "$tv/dist/webos/"
    ;;
  tizen)
    local tizen=$tv/hosts/tizen
    cp "$tizen/config.xml" "$tizen/icon.png" "$tv/dist/tizen/"
    ;;
  esac
}

package_android() {
  command -v gradle >/dev/null || die "gradle isn't on PATH; enter the flutter-android shell (nix develop .#flutter-android)"
  [ -f "$tv/dist/android/index.html" ] || die "Android assets are missing; run just tv build"
  (cd "$host" && gradle --no-daemon assembleRelease)
  mkdir -p "$out"
  cp "$host/app/build/outputs/apk/release/app-release.apk" "$apk"
}

package_webos() {
  [ -x "$tv/node_modules/.bin/ares-package" ] || die "ares-package is missing; run just tv setup"
  [ -f "$tv/dist/webos/index.html" ] && [ -f "$tv/dist/webos/appinfo.json" ] || die "webOS assets are missing; run just tv build webos"
  mkdir -p "$out"
  (cd "$tv" && node_modules/.bin/ares-package dist/webos --outdir "$out" --no-minify)
}

package_tizen() (
  [ -n "${TIZEN_PROFILE:-}" ] || die "set TIZEN_PROFILE to your Samsung TV certificate profile"
  command -v tizen >/dev/null || die "tizen isn't on PATH; install Samsung's Tizen Studio CLI"
  local stage=$tv/dist/tizen asset
  for asset in index.html app.js styles.css config.xml icon.png; do
    [ -f "$stage/$asset" ] || die "Tizen asset '$asset' is missing; run just tv build tizen"
  done
  mkdir -p "$out"
  local temp
  temp=$(mktemp -d "$out/.tizen.XXXXXX")
  trap 'rm -rf -- "$temp"' EXIT
  tizen package -t wgt -s "$TIZEN_PROFILE" -o "$temp" -- "$stage"

  # Tizen Studio can exit 0 with an unsigned widget if the profile is missing.
  shopt -s nullglob
  local widgets=("$temp"/*.wgt)
  [ "${#widgets[@]}" -eq 1 ] || die "Tizen Studio did not produce one widget"
  local signature
  for signature in author-signature.xml signature1.xml; do
    unzip -p "${widgets[0]}" "$signature" >"$temp/$signature" && [ -s "$temp/$signature" ] ||
      die "the widget is unsigned; check your Samsung TV certificate profile"
  done
  mv -- "${widgets[0]}" "$out/"
)

package() {
  case ${1-android} in
  android) package_android ;;
  webos) package_webos ;;
  tizen) package_tizen ;;
  *) die "unknown target '$1'; expected android, webos or tizen" ;;
  esac
}

install() {
  command -v adb >/dev/null || die "adb isn't on PATH; enter the flutter-android shell (nix develop .#flutter-android)"
  [ -f "$apk" ] || die "APK is missing; run just tv package"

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
*) die "usage: tv.sh build [android|webos|tizen|browser] | package [android|webos|tizen] | install [adb options] [-- install options]" ;;
esac
