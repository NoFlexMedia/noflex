// SPDX-License-Identifier: AGPL-3.0-only
//
// Discover's filtered grids, as much of the web's filter as a remote handles
// well: films or series, the order, genres, a span of years and a least
// rating. A studio, network or service arrives from its rail and can be
// taken off, not picked. The filter lives in the route's query, in the web's
// parameters (`web/src/lib/discoverFilter.svelte.ts`), so Back returns to it.

export type Kind = "MOVIE" | "SERIES";
export type Sort = "POPULARITY" | "RATING" | "RELEASE_DATE" | "TITLE";

export interface DiscoverFilter {
  kind: Kind;
  genres: string[];
  studios: string[];
  networks: string[];
  services: string[];
  fromYear: number | null;
  toYear: number | null;
  minRating: number | null;
  sort: Sort;
  ascending: boolean;
}

/** The lists a filter keeps, each with its parameter and the facet that names its ids. */
export const LISTS = [
  { key: "genres", param: "genre", facet: "GENRE" },
  { key: "studios", param: "studio", facet: "STUDIO" },
  { key: "networks", param: "network", facet: "NETWORK" },
  { key: "services", param: "service", facet: "STREAMING_SERVICE" },
] as const;

export const SORTS: { value: Sort; label: string; param: string }[] = [
  { value: "POPULARITY", label: "Popularity", param: "popularity" },
  { value: "RATING", label: "Rating", param: "rating" },
  { value: "RELEASE_DATE", label: "Release date", param: "release" },
  { value: "TITLE", label: "Title", param: "title" },
];

/** The fixed lists a rail's See all opens, and their headings. */
export const FIXED_LISTS: Record<string, string | Record<Kind, string>> = {
  TRENDING_TODAY: "Trending today",
  TRENDING_THIS_WEEK: "Trending this week",
  POPULAR: "Popular",
  UPCOMING: "Coming soon",
  NOW_SHOWING: { MOVIE: "In cinemas", SERIES: "On the air" },
  TOP_RATED: "Top rated",
};

const PARAMS = ["genre", "studio", "network", "service", "from", "to", "rating", "sort", "order"];

export const emptyFilter = (kind: Kind = "MOVIE"): DiscoverFilter => ({
  kind, genres: [], studios: [], networks: [], services: [], fromYear: null, toYear: null, minRating: null, sort: "POPULARITY", ascending: false,
});

type Query = Record<string, string | undefined>;
const ids = (value: string | undefined): string[] => [...new Set((value ?? "").split(",").map((id) => id.trim()).filter(Boolean))].slice(0, 24);
const year = (value: string | undefined): number | null => {
  const match = /^(\d{4})(?:-\d{2}-\d{2})?$/.exec(value ?? "");
  return match ? Number(match[1]) : null;
};

export const kindOf = (query: Query): Kind => (query.kind === "SERIES" ? "SERIES" : "MOVIE");

/** Whether `query` describes a filtered grid rather than one of the fixed lists. */
export const isFiltered = (query: Query): boolean => query.list === "FILTERED" || PARAMS.some((name) => query[name] != null);

/** The fixed list `query` names, or the trending one it falls back to. */
export const listOf = (query: Query): string => (query.list && query.list in FIXED_LISTS ? query.list : "TRENDING_THIS_WEEK");

export function parseFilter(query: Query): DiscoverFilter {
  const filter = emptyFilter(kindOf(query));
  for (const list of LISTS) filter[list.key] = ids(query[list.param]);
  if (filter.kind === "MOVIE") filter.networks = [];
  filter.fromYear = year(query.from);
  filter.toYear = year(query.to);
  const rating = Number(query.rating);
  filter.minRating = query.rating && Number.isFinite(rating) && rating > 0 ? Math.min(10, rating) : null;
  filter.sort = SORTS.find((sort) => sort.param === query.sort)?.value ?? "POPULARITY";
  filter.ascending = query.order === "asc";
  return filter;
}

/** The path of the grid `filter` shows; defaults are left out. */
export function filterPath(filter: DiscoverFilter): string {
  const params: string[] = [`kind=${filter.kind}`, "list=FILTERED"];
  for (const list of LISTS) {
    if (list.key === "networks" && filter.kind === "MOVIE") continue;
    if (filter[list.key].length) params.push(`${list.param}=${encodeURIComponent(filter[list.key].join(","))}`);
  }
  if (filter.fromYear) params.push(`from=${filter.fromYear}-01-01`);
  if (filter.toYear) params.push(`to=${filter.toYear}-12-31`);
  if (filter.minRating) params.push(`rating=${filter.minRating}`);
  if (filter.sort !== "POPULARITY") params.push(`sort=${SORTS.find((sort) => sort.value === filter.sort)!.param}`);
  if (filter.ascending) params.push("order=asc");
  return `/discover/all?${params.join("&")}`;
}

/** A fixed list's path. */
export const listPath = (kind: Kind, list: string): string => `/discover/all?kind=${kind}&list=${list}`;

/** One facet value's grid: a genre's, a studio's, a network's, a service's. */
export const facetPath = (kind: Kind, key: (typeof LISTS)[number]["key"], id: string): string => filterPath({ ...emptyFilter(kind), [key]: [id] });

/** What `discover(list: FILTERED)` takes. */
export const filterInput = (filter: DiscoverFilter) => ({
  genres: filter.genres,
  genreMatch: "ANY" as const,
  studios: filter.studios,
  networks: filter.kind === "SERIES" ? filter.networks : [],
  keywords: [],
  streamingServices: filter.services,
  releasedFrom: filter.fromYear ? `${filter.fromYear}-01-01` : null,
  releasedTo: filter.toYear ? `${filter.toYear}-12-31` : null,
  minRating: filter.minRating,
  minVotes: null,
  minRuntime: null,
  maxRuntime: null,
  originalLanguage: null,
  sort: filter.sort,
  ascending: filter.ascending,
});

const today = (now: Date) => now.toISOString().slice(0, 10);

/** A fixed list as the filter showing the same titles, where the panel starts from one. */
export function filterOfList(list: string, kind: Kind, now = new Date()): DiscoverFilter {
  const filter = emptyFilter(kind);
  const thisYear = Number(today(now).slice(0, 4));
  if (list === "TOP_RATED") filter.sort = "RATING";
  if (list === "UPCOMING") Object.assign(filter, { sort: "RELEASE_DATE", ascending: true, fromYear: thisYear });
  if (list === "NOW_SHOWING") Object.assign(filter, { sort: "RELEASE_DATE", toYear: thisYear });
  return filter;
}

/** How many conditions narrow `filter`: what the Filters button counts. */
export const activeCount = (filter: DiscoverFilter): number =>
  LISTS.reduce((sum, list) => sum + (list.key === "networks" && filter.kind === "MOVIE" ? 0 : filter[list.key].length), 0)
  + Number(!!(filter.fromYear || filter.toYear)) + Number(!!filter.minRating);

type ListKey = (typeof LISTS)[number]["key"];
/** Where titles come from: one of these alone leads a grid's heading. */
const SOURCES: ListKey[] = ["services", "networks", "studios"];

/**
 * A filtered grid's heading, as the web and the app name it
 * (`web/src/lib/discoverHeading.ts`). One condition alone is its own grid
 * ("Drama series", "On Netflix", "HBO"). Otherwise a single source leads
 * ("Netflix · Drama series", "Netflix · Series"), and a single genre names
 * the rest. `nameOf` is what an id is called, once known: "…" stands in
 * until it is.
 */
export function filterHeading(filter: DiscoverFilter, nameOf: (key: ListKey, id: string) => string | null | undefined): string {
  const series = filter.kind === "SERIES";
  const ids = (key: ListKey): string[] => (key === "networks" && !series ? [] : filter[key]);
  if (activeCount(filter) === 1) {
    const key = LISTS.map((list) => list.key).find((entry) => ids(entry).length === 1);
    if (key) {
      const name = nameOf(key, ids(key)[0]!);
      if (!name) return "…";
      if (key === "genres") return `${name} ${series ? "series" : "films"}`;
      if (key === "services") return `On ${name}`;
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

/** "Any year", "2010–2019", "From 2020", "Up to 1999". */
export function yearsLabel(filter: Pick<DiscoverFilter, "fromYear" | "toYear">): string {
  const { fromYear: from, toYear: to } = filter;
  if (from && to) return from === to ? String(from) : `${from}–${to}`;
  if (from) return `From ${from}`;
  if (to) return `Up to ${to}`;
  return "Any year";
}
