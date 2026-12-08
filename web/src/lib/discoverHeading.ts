// SPDX-License-Identifier: AGPL-3.0-only
//
// What a filtered Discover grid is called. Kept apart from
// `discoverFilter.svelte.ts`, which needs the client, so the node tests
// can hold the rule; the TV and the app name a grid the same way.

export type ListKey = "genres" | "studios" | "networks" | "keywords" | "services";

export interface Named {
  kind: "MOVIE" | "SERIES";
  genres: string[];
  studios: string[];
  networks: string[];
  keywords: string[];
  services: string[];
}

const KEYS: ListKey[] = ["genres", "studios", "networks", "keywords", "services"];
/** Where titles come from: one of these alone heads a grid with its name. */
const SOURCES: ListKey[] = ["services", "networks", "studios"];

/**
 * A filtered grid's heading. `conditions` is how many conditions narrow
 * it (`activeCount`), and `nameOf` what an id is called, once known: "…"
 * stands in until it is.
 *
 * One condition alone is its own grid ("Drama series", "On Netflix",
 * "HBO"). Otherwise a single source leads ("Netflix · Drama series",
 * "Netflix · Series"), and a single genre names the rest.
 */
export function filterHeading(filter: Named, conditions: number, nameOf: (key: ListKey, id: string) => string | null | undefined): string {
  const series = filter.kind === "SERIES";
  const ids = (key: ListKey): string[] => (key === "networks" && !series ? [] : filter[key]);
  if (conditions === 1) {
    const key = KEYS.find((entry) => ids(entry).length === 1);
    if (key) {
      const name = nameOf(key, ids(key)[0]!);
      if (!name) return "…";
      if (key === "genres") return `${name} ${series ? "series" : "films"}`;
      if (key === "services") return `On ${name}`;
      if (key === "keywords") return `“${name}”`;
      return name;
    }
  }
  let rest = series ? "Series" : "Films";
  const genres = ids("genres");
  if (genres.length === 1) {
    const genre = nameOf("genres", genres[0]!);
    if (!genre) return "…";
    rest = `${genre} ${series ? "series" : "films"}`;
  }
  const sources = SOURCES.flatMap((key) => ids(key).map((id) => [key, id] as const));
  if (sources.length !== 1) return rest;
  const source = nameOf(...sources[0]!);
  return source ? `${source} · ${rest}` : "…";
}
