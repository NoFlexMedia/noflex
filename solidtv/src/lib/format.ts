// SPDX-License-Identifier: AGPL-3.0-only
//
// The TV's own formatting; what every client names alike is `$format`.

export function bytes(size?: number | null): string {
  if (!size) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const power = Math.min(units.length - 1, Math.floor(Math.log(size) / Math.log(1024)));
  return `${(size / 1024 ** power).toFixed(power > 2 ? 1 : 0)} ${units[power]}`;
}
