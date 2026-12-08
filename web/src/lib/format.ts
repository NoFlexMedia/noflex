// SPDX-License-Identifier: AGPL-3.0-only
//
// The web's own formatting; what every client names alike is `$format`.

export function date(value?: string | null, options: Intl.DateTimeFormatOptions = { dateStyle: "medium" }): string {
  if (!value) return "—";
  const parsed = new Date(value);
  return Number.isNaN(parsed.valueOf()) ? value : new Intl.DateTimeFormat(undefined, options).format(parsed);
}

export function bytes(value?: number | null): string {
  if (!value) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const power = Math.min(Math.floor(Math.log(value) / Math.log(1024)), units.length - 1);
  return `${(value / (1024 ** power)).toFixed(power > 2 ? 1 : 0)} ${units[power]}`;
}

/** A count at a glance: 1,234,567 is "1.2M". */
export function count(value: number): string {
  return new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 }).format(value);
}

export function splitList(value: FormDataEntryValue | string | null): string[] {
  return String(value ?? "").split(/[\n,]/).map((item) => item.trim()).filter(Boolean);
}

/** Reads what `timecode` writes, or plain seconds, with fractions: "1:02.5" is 62500. Null for anything else. */
export function parseTimecode(value: string): number | null {
  const parts = value.trim().split(":");
  if (parts.length > 3 || parts.some((part) => !/^\d+(\.\d+)?$/.test(part))) return null;
  const seconds = parts.reduce((total, part) => total * 60 + Number(part), 0);
  return Math.round(seconds * 1000);
}

/** A picture area as the resolution people call it, e.g. 8294400 → "~4K". */
export function pixelTier(pixels: number): string {
  const tiers: [number, string][] = [[33_177_600, "8K"], [14_745_600, "5K"], [8_294_400, "4K"], [3_686_400, "1440p"], [2_073_600, "1080p"], [921_600, "720p"], [409_920, "480p"], [230_400, "360p"]];
  const [, name] = tiers.find(([size]) => pixels >= size * 0.9) ?? [0, `${Math.round(Math.sqrt((pixels * 9) / 16))}p`];
  return `~${name}`;
}

/** Names as a sentence lists them: "A, B and C", or with "or". */
export const listed = (names: readonly string[], joiner: "and" | "or" = "and"): string =>
  new Intl.ListFormat("en", { type: joiner === "or" ? "disjunction" : "conjunction" }).format(names);
