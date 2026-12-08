// SPDX-License-Identifier: AGPL-3.0-only
//
// Discover's filtered browsing: a filter lives in the URL, so a link to it
// is shareable and Back and Forward return to it. Ids are the discovery
// provider's, named through `discoverChoices` as they're shown.

import { CachePolicy, DiscoverChoicesStore } from "$houdini";
import { filterHeading } from "$lib/discoverHeading.js";
import { request } from "$lib/graphql.js";

export type Kind = "MOVIE" | "SERIES";
export type Sort = "POPULARITY" | "RATING" | "RELEASE_DATE" | "TITLE";
export type Facet = "GENRE" | "STUDIO" | "NETWORK" | "KEYWORD" | "STREAMING_SERVICE" | "LANGUAGE" | "REGION";

export interface DiscoverFilter {
  kind: Kind;
  genres: string[];
  allGenres: boolean;
  studios: string[];
  networks: string[];
  keywords: string[];
  services: string[];
  from: string | null;
  to: string | null;
  minRating: number | null;
  minVotes: number | null;
  minRuntime: number | null;
  maxRuntime: number | null;
  language: string | null;
  sort: Sort;
  ascending: boolean;
}

/** How light a logo's marks are (`DiscoverImage.tone`); null when unmeasured. */
export type Tone = "LIGHT" | "DARK" | "MIXED" | null;

export interface Choice { id: string; name: string; imageUrl: string | null; tone: Tone }

/** The lists a filter keeps, each with its URL parameter and facet. */
export const LISTS = [
  { key: "genres", param: "genre", facet: "GENRE" },
  { key: "studios", param: "studio", facet: "STUDIO" },
  { key: "networks", param: "network", facet: "NETWORK" },
  { key: "keywords", param: "keyword", facet: "KEYWORD" },
  { key: "services", param: "service", facet: "STREAMING_SERVICE" },
] as const;

export const SORTS: { value: Sort; label: string; param: string }[] = [
  { value: "POPULARITY", label: "Popularity", param: "popularity" },
  { value: "RATING", label: "Rating", param: "rating" },
  { value: "RELEASE_DATE", label: "Release date", param: "release" },
  { value: "TITLE", label: "Title", param: "title" },
];

/** Every parameter a filter writes, so a page can tell a filtered grid from a fixed list. */
const PARAMS = ["genre", "match", "studio", "network", "keyword", "service", "from", "to", "rating", "votes", "rmin", "rmax", "lang", "sort", "order"];

export const emptyFilter = (kind: Kind = "MOVIE"): DiscoverFilter => ({
  kind, genres: [], allGenres: false, studios: [], networks: [], keywords: [], services: [],
  from: null, to: null, minRating: null, minVotes: null, minRuntime: null, maxRuntime: null,
  language: null, sort: "POPULARITY", ascending: false,
});

const ids = (value: string | null): string[] => [...new Set((value ?? "").split(",").map((id) => id.trim()).filter(Boolean))].slice(0, 24);
const number = (value: string | null, max: number): number | null => {
  if (value == null || value.trim() === "") return null;
  const n = Number(value);
  return Number.isFinite(n) && n >= 0 ? Math.min(n, max) : null;
};
const day = (value: string | null): string | null => (value && /^\d{4}-\d{2}-\d{2}$/.test(value) ? value : null);

/** Whether `params` describe a filtered grid rather than one of the fixed lists. */
export const isFiltered = (params: URLSearchParams): boolean => params.get("list") === "FILTERED" || PARAMS.some((name) => params.has(name));

export function parseFilter(params: URLSearchParams): DiscoverFilter {
  const filter = emptyFilter(params.get("kind") === "SERIES" ? "SERIES" : "MOVIE");
  for (const list of LISTS) filter[list.key] = ids(params.get(list.param));
  if (filter.kind === "MOVIE") filter.networks = [];
  filter.allGenres = params.get("match") === "all";
  filter.from = day(params.get("from"));
  filter.to = day(params.get("to"));
  filter.minRating = number(params.get("rating"), 10);
  filter.minVotes = number(params.get("votes"), 100000);
  filter.minRuntime = number(params.get("rmin"), 1000);
  filter.maxRuntime = number(params.get("rmax"), 1000);
  const lang = params.get("lang");
  filter.language = lang && /^[a-z]{2,3}$/.test(lang) ? lang : null;
  filter.sort = SORTS.find((sort) => sort.param === params.get("sort"))?.value ?? "POPULARITY";
  filter.ascending = params.get("order") === "asc";
  return filter;
}

/** The URL of the grid `filter` shows; defaults are left out, so links stay short. */
export function filterHref(filter: DiscoverFilter): string {
  const params = new URLSearchParams({ kind: filter.kind, list: "FILTERED" });
  for (const list of LISTS) {
    if (list.key === "networks" && filter.kind === "MOVIE") continue;
    if (filter[list.key].length) params.set(list.param, filter[list.key].join(","));
  }
  if (filter.allGenres && filter.genres.length > 1) params.set("match", "all");
  if (filter.from) params.set("from", filter.from);
  if (filter.to) params.set("to", filter.to);
  if (filter.minRating) params.set("rating", String(filter.minRating));
  if (filter.minVotes) params.set("votes", String(filter.minVotes));
  if (filter.minRuntime) params.set("rmin", String(filter.minRuntime));
  if (filter.maxRuntime != null) params.set("rmax", String(filter.maxRuntime));
  if (filter.language) params.set("lang", filter.language);
  if (filter.sort !== "POPULARITY") params.set("sort", SORTS.find((sort) => sort.value === filter.sort)!.param);
  if (filter.ascending) params.set("order", "asc");
  return `/discover/all?${params}`;
}

/** One facet value's grid: a genre's, a studio's, a network's, a service's. */
export const facetHref = (kind: Kind, key: (typeof LISTS)[number]["key"], id: string): string => filterHref({ ...emptyFilter(kind), [key]: [id] });

/** What `discover(list: FILTERED)` takes. */
export const filterInput = (filter: DiscoverFilter) => ({
  genres: filter.genres,
  genreMatch: filter.allGenres ? "ALL" : "ANY",
  studios: filter.studios,
  networks: filter.kind === "SERIES" ? filter.networks : [],
  keywords: filter.keywords,
  streamingServices: filter.services,
  releasedFrom: filter.from,
  releasedTo: filter.to,
  minRating: filter.minRating,
  minVotes: filter.minVotes,
  minRuntime: filter.minRuntime,
  maxRuntime: filter.maxRuntime,
  originalLanguage: filter.language,
  sort: filter.sort,
  ascending: filter.ascending,
});

const today = () => new Date().toISOString().slice(0, 10);

/** A fixed list as the filter that shows the same titles, where there is one: where the sheet starts from one. */
export function filterOfList(list: string, kind: Kind): DiscoverFilter {
  const filter = emptyFilter(kind);
  if (list === "TOP_RATED") filter.sort = "RATING";
  if (list === "UPCOMING") Object.assign(filter, { sort: "RELEASE_DATE", ascending: true, from: today() });
  if (list === "NOW_SHOWING") Object.assign(filter, { sort: "RELEASE_DATE", to: today() });
  return filter;
}

/** How many conditions narrow `filter`: what the Filters button counts. */
export const activeCount = (filter: DiscoverFilter): number =>
  LISTS.reduce((sum, list) => sum + (list.key === "networks" && filter.kind === "MOVIE" ? 0 : filter[list.key].length), 0)
  + Number(!!(filter.from || filter.to)) + Number(!!filter.minRating) + Number(!!filter.minVotes)
  + Number(!!(filter.minRuntime || filter.maxRuntime != null)) + Number(!!filter.language);

// ---- Names ----

/** What each facet's ids are called, per kind; filled as choices arrive. */
const names = $state<Record<string, Choice>>({});
const asked = new Set<string>();
const keyOf = (kind: Kind, facet: Facet, id: string) => `${facet === "STUDIO" || facet === "KEYWORD" || facet === "LANGUAGE" || facet === "REGION" ? "*" : kind}:${facet}:${id}`;

/** `discoverChoices` as the client keeps them, keyed by `id`. */
export const asChoices = (list: { value: string; name: string; image: { url: string; tone?: Tone | null } | null }[] | null | undefined): Choice[] =>
  (list ?? []).map((choice) => ({ id: choice.value, name: choice.name, imageUrl: choice.image?.url ?? null, tone: choice.image?.tone ?? null }));

/** The tile a logo of `tone` reads on: light marks on dark, dark and colourful on light, the rest on a mid tone. */
export const logoTile = (tone: Tone): "dark" | "light" | "mid" => (tone === "LIGHT" ? "dark" : tone === "DARK" ? "light" : "mid");

/** Remember what `choices` are called, as a sheet or rail loads them. */
export function learn(kind: Kind, facet: Facet, choices: Choice[]): void {
  for (const choice of choices) names[keyOf(kind, facet, choice.id)] = choice;
}

/** The choice `id` names, once known; asks the provider for it otherwise. */
export function choiceOf(kind: Kind, facet: Facet, id: string): Choice | null {
  const known = names[keyOf(kind, facet, id)];
  if (known) return known;
  const key = keyOf(kind, facet, id);
  if (!asked.has(key)) {
    asked.add(key);
    // Lists the provider answers whole come in one ask; the rest by id.
    const whole = facet === "GENRE" || facet === "LANGUAGE" || facet === "STREAMING_SERVICE";
    void choices(kind, facet, whole ? {} : { ids: [id] }).catch(() => asked.delete(key));
  }
  return null;
}

/** Choices for `facet`: featured, a search's, or the ones `ids` name. */
export async function choices(kind: Kind, facet: Facet, { query = null, ids = null }: { query?: string | null; ids?: string[] | null } = {}): Promise<Choice[]> {
  // Searches go to the provider each time; lists come from the cache once read.
  const policy = query ? CachePolicy.NetworkOnly : CachePolicy.CacheOrNetwork;
  const logos = facet === "STUDIO" || facet === "NETWORK";
  const data = await request(new DiscoverChoicesStore(), { kind, facet, query, ids, logos }, { policy });
  const list = asChoices(data.discoverChoices);
  learn(kind, facet, list);
  return list;
}

/** A filtered grid's heading (`filterHeading`), naming its ids as they're known. */
export const headingOf = (filter: DiscoverFilter): string =>
  filterHeading(filter, activeCount(filter), (key, id) => choiceOf(filter.kind, LISTS.find((list) => list.key === key)!.facet, id)?.name);

/** A region's name, from the browser: discovery's region is a code. */
export function regionName(code: string): string {
  try {
    return new Intl.DisplayNames(undefined, { type: "region" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** A language's name in English, from the browser, before the provider's list arrives. */
export function languageName(code: string): string {
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}
