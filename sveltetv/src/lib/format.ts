// SPDX-License-Identifier: AGPL-3.0-only
//
// The TV's own formatting; what every client names alike is `$format`.

export function bytes(size?: number | null): string {
  if (!size) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const power = Math.min(units.length - 1, Math.floor(Math.log(size) / Math.log(1024)));
  return `${(size / 1024 ** power).toFixed(power > 2 ? 1 : 0)} ${units[power]}`;
}

const UNITS: [string, number, string][] = [
  ["year", 31_536_000, "last year"], ["month", 2_592_000, "last month"], ["week", 604_800, "last week"],
  ["day", 86_400, "yesterday"], ["hour", 3_600, "an hour ago"], ["minute", 60, "a minute ago"],
];

/** "3 minutes ago", "yesterday", "just now", as the web words it, without `Intl.RelativeTimeFormat` (old TV engines lack it). */
export function ago(value: string | null | undefined, now = Date.now()): string {
  const at = value ? Date.parse(value) : NaN;
  if (Number.isNaN(at)) return "";
  const seconds = Math.max(0, (now - at) / 1000);
  for (const [unit, size, one] of UNITS) {
    if (seconds < size) continue;
    const count = Math.round(seconds / size);
    return count === 1 ? one : `${count} ${unit}s ago`;
  }
  return seconds < 45 ? "just now" : "a minute ago";
}
