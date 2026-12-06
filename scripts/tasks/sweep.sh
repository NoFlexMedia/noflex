#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Deletes Rust build units that no build has written in the given number of days,
# from every worktree's Cargo target directories. Each unit under build/<crate>/
# holds its own fingerprint and outputs, so Cargo rebuilds one that is still
# needed. Without access times, an unchanged unit still in use counts as old too.

set -euo pipefail

days=${1:-30}
[[ $days =~ ^[0-9]+$ ]] || {
  echo "sweep: days must be a whole number" >&2
  exit 1
}

command -v flock >/dev/null || {
  echo "sweep: needs flock, from util-linux" >&2
  exit 1
}

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)

stale() { [ -z "$(find "$1" -mtime "-$days" -print -quit)" ]; }

sweep_profile() { # profile directory, such as backend/target/debug
  local profile=$1 unit removed=0
  for unit in "$profile"/build/*/*/ "$profile"/incremental/*/; do
    [ -d "$unit" ] || continue
    # Only self-contained units; a build-script output alone is never one.
    [[ $unit == */incremental/* ]] || [ -d "$unit/fingerprint" ] || continue
    if stale "$unit"; then
      rm -rf "$unit"
      removed=$((removed + 1))
    fi
  done
  [ "$removed" = 0 ] || echo "  $profile: $removed units"
}

git -C "$root" worktree list --porcelain | sed -n 's/^worktree //p' | while IFS= read -r worktree; do
  for target in "$worktree"/backend/target "$worktree"/backend/plugins/*/target \
    "$worktree"/backend/crates/*/tests/fixtures/target; do
    [ -d "$target" ] || continue
    find "$target" -mindepth 1 -maxdepth 3 -name .cargo-lock | while IFS= read -r lock; do
      # Cargo holds this lock for a whole build; skip a profile that is building.
      (
        flock -n 9 || {
          echo "  ${lock%/*}: building, skipped"
          exit 0
        }
        sweep_profile "${lock%/*}"
      ) 9>>"$lock"
    done
  done
done
