#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Builds the Windows installer for a server bundle into OUT, as the release
# workflow does. Runs in Git Bash on Windows, with Inno Setup 6's iscc on PATH or
# where its installer puts it. Usage: installer.sh BUNDLE VERSION OUT

set -euo pipefail

# Absolute, since iscc reads relative paths from the script's directory.
bundle=$(cygpath -w "$(cd "$1" && pwd)")
version=$2
mkdir -p "$3"
out=$(cygpath -w "$(cd "$3" && pwd)")
script=$(cygpath -w "$(dirname "$0")/noflex.iss")
# A per-user install first: it's where release.yml puts the version it pins, and
# GitHub's runners also have an older one on PATH.
iscc=
for candidate in "$(cygpath -u "$LOCALAPPDATA")/Programs/Inno Setup 6/ISCC.exe" \
  "$(command -v iscc || true)" "/c/Program Files (x86)/Inno Setup 6/ISCC.exe"; do
  if [ -z "$iscc" ] && [ -n "$candidate" ] && [ -f "$candidate" ]; then
    iscc=$candidate
  fi
done
if [ -z "$iscc" ]; then
  echo "Inno Setup 6 is not installed" >&2
  exit 1
fi

# MSYS would read /DVersion=… as a path and rewrite it.
MSYS2_ARG_CONV_EXCL='*' "$iscc" "/DVersion=$version" "/DBundle=$bundle" "/O$out" "$script"
