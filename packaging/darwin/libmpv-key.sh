#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Prints the content key of the iOS libmpv: twelve hex digits of a hash over
# what decides the build: the pin, our patches, and the scripts that build and
# package it. The release that carries a build is libmpv-ios-<key>, so a changed
# input can't be mistaken for one already published, and checking or fetching it
# differently doesn't call for a rebuild.

set -euo pipefail

cd "$(dirname "$0")"
{
  echo mpv-build.pin build-libmpv.sh package-mpv-framework.sh
  find patches -type f -name '*.patch'
} | tr ' ' '\n' |
  LC_ALL=C sort |
  xargs shasum -a 256 |
  shasum -a 256 |
  cut -c1-12
