// SPDX-License-Identifier: AGPL-3.0-only
//
// How Music's pages group and name what the server sends: an album's discs,
// an artist's releases by type, a track's featured artists, what the radio
// launchers offer, and a smart playlist's stored rules read back into the
// rule editor's terms. Pure, so the node tests hold it.

export interface ArtistCreditLike { role: string; artist: { id: string; title: string } }
export interface TrackLike { id: string; parentIndex?: number | null; indexNumber?: number | null; musicTrack?: { artists?: readonly ArtistCreditLike[] | null } | null }

/** An album's tracks by disc, in the order given. */
export function discs<T extends TrackLike>(tracks: readonly T[]): { disc: number; tracks: T[] }[] {
  const out: { disc: number; tracks: T[] }[] = [];
  for (const track of tracks) {
    const disc = track.parentIndex ?? 1;
    const last = out.at(-1);
    if (last && last.disc === disc) last.tracks.push(track);
    else out.push({ disc, tracks: [track] });
  }
  return out;
}

/** The artists a track features, beside its main ones. */
export const featured = (track: TrackLike): ArtistCreditLike["artist"][] =>
  (track.musicTrack?.artists ?? []).filter((credit) => credit.role === "FEATURED").map((credit) => credit.artist);

/** What a release's type reads as beside its year; nothing for a plain album. */
export function albumTypeLabel(type: string | null | undefined): string | null {
  const labels: Record<string, string> = { EP: "EP", SINGLE: "Single", LIVE: "Live", COMPILATION: "Compilation", SOUNDTRACK: "Soundtrack", REMIX: "Remix" };
  return type ? labels[type] ?? null : null;
}

interface AlbumLike { id: string; musicAlbum?: { albumType?: string | null } | null }

const SECTIONS: { key: string; title: string; types: string[] }[] = [
  { key: "albums", title: "Albums", types: ["ALBUM"] },
  { key: "eps", title: "EPs and singles", types: ["EP", "SINGLE"] },
  { key: "live", title: "Live", types: ["LIVE"] },
  { key: "compilations", title: "Compilations", types: ["COMPILATION"] },
  { key: "other", title: "More releases", types: ["SOUNDTRACK", "REMIX", "OTHER"] },
];

/** An artist's releases grouped by type, in the artist page's order; empty groups left out. */
export function releaseSections<T extends AlbumLike>(albums: readonly T[]): { key: string; title: string; albums: T[] }[] {
  return SECTIONS.map((section) => ({
    key: section.key,
    title: section.title,
    albums: albums.filter((album) => section.types.includes(album.musicAlbum?.albumType ?? "ALBUM")),
  })).filter((section) => section.albums.length);
}

export interface EditionLike { id: string; title: string; year?: number | null; musicAlbum?: { editionKeys?: readonly string[] | null } | null }

/**
 * Albums with each release's editions (an original, its deluxe, its
 * remaster) gathered under one: albums sharing an `editionKeys` entry are
 * editions of one release. The earliest stands for them, the shorter title
 * on a tie, and `versions` holds them all, it first. Groups keep the order of
 * the album standing for them.
 */
export function editionGroups<T extends EditionLike>(albums: readonly T[]): { album: T; versions: T[] }[] {
  const parent = albums.map((_, index) => index);
  const root = (index: number): number => (parent[index] === index ? index : (parent[index] = root(parent[index]!)));
  const byKey = new Map<string, number>();
  albums.forEach((album, index) => {
    for (const key of album.musicAlbum?.editionKeys ?? []) {
      const seen = byKey.get(key);
      if (seen == null) byKey.set(key, index);
      else parent[root(index)] = root(seen);
    }
  });
  const groups = new Map<number, T[]>();
  albums.forEach((album, index) => {
    const group = groups.get(root(index));
    if (group) group.push(album);
    else groups.set(root(index), [album]);
  });
  const first = (a: T, b: T) => (a.year ?? Infinity) - (b.year ?? Infinity) || a.title.length - b.title.length;
  const out = [...groups.values()].map((versions) => {
    versions.sort(first);
    return { album: versions[0]!, versions };
  });
  return out.sort((a, b) => albums.indexOf(a.album) - albums.indexOf(b.album));
}

/** Albums of recently played music, newest first: a track stands for its album. */
export function recentAlbumIds(played: readonly { id: string; kind: string; parentId?: string | null }[], limit = 24): string[] {
  const ids: string[] = [];
  for (const work of played) {
    const id = work.kind === "ALBUM" ? work.id : work.kind === "TRACK" ? work.parentId : null;
    if (id && !ids.includes(id)) ids.push(id);
    if (ids.length >= limit) break;
  }
  return ids;
}

export interface Choice { value: string; label: string; count: number }
export interface RadioChoices { genre: Choice[]; mood: Choice[]; style: Choice[]; decades: number[]; earliest: number | null }

/** The genres, moods and styles albums carry, most common first, and the decades they span. */
export function radioChoices(albums: readonly { year?: number | null; tags?: { namespace: string; slug: string; display: string }[] | null }[]): RadioChoices {
  const counts = { genre: new Map<string, Choice>(), mood: new Map<string, Choice>(), style: new Map<string, Choice>() };
  const decades = new Set<number>();
  let earliest: number | null = null;
  for (const album of albums) {
    if (album.year) {
      decades.add(Math.floor(album.year / 10) * 10);
      earliest = earliest == null ? album.year : Math.min(earliest, album.year);
    }
    for (const tag of album.tags ?? []) {
      const map = counts[tag.namespace as keyof typeof counts];
      if (!map) continue;
      const known = map.get(tag.slug) ?? { value: tag.slug, label: tag.display, count: 0 };
      known.count++;
      map.set(tag.slug, known);
    }
  }
  const ranked = (map: Map<string, Choice>) => [...map.values()].sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
  return { genre: ranked(counts.genre), mood: ranked(counts.mood), style: ranked(counts.style), decades: [...decades].sort((a, b) => b - a), earliest };
}

export interface FacetValues { facet: string; values: readonly { value: string; label: string; workCount: number }[] }

/**
 * The same choices from `workFacets(category: MUSIC, kinds: [TRACK])`: the
 * genres, moods and styles tracks carry, most common first, and the decades
 * they span (`YEARS` lists decades as `1990-1999`); time travel starts at the
 * earliest decade.
 */
export function radioChoicesFromFacets(facets: readonly FacetValues[]): RadioChoices {
  const of = (facet: string): Choice[] => [...(facets.find((entry) => entry.facet === facet)?.values ?? [])]
    .map((value) => ({ value: value.value, label: value.label, count: value.workCount }))
    .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
  const decades = (facets.find((entry) => entry.facet === "YEARS")?.values ?? [])
    .map((value) => Number.parseInt(value.value, 10))
    .filter((decade) => Number.isFinite(decade))
    .sort((a, b) => b - a);
  return { genre: of("GENRE"), mood: of("MOOD"), style: of("STYLE"), decades, earliest: decades.length ? decades[decades.length - 1]! : null };
}

/** What a mix can be kept to: one mood, style, genre or decade. */
export interface MixNarrowing { facet: "mood" | "style" | "genre" | "decade"; value: string; label: string }

/** The mix builder's "Keep it to" groups, from what the radio launchers offer, each most common first. */
export function mixNarrowings(choices: RadioChoices, max = 24): { facet: MixNarrowing["facet"]; title: string; items: MixNarrowing[] }[] {
  const of = (facet: "mood" | "genre" | "style", list: Choice[]) => list.slice(0, max).map((choice) => ({ facet, value: choice.value, label: choice.label }));
  return [
    { facet: "mood" as const, title: "Mood", items: of("mood", choices.mood) },
    { facet: "genre" as const, title: "Genre", items: of("genre", choices.genre) },
    { facet: "style" as const, title: "Style", items: of("style", choices.style) },
    { facet: "decade" as const, title: "Decade", items: choices.decades.map((decade) => ({ facet: "decade" as const, value: String(decade), label: `${decade}s` })) },
  ].filter((group) => group.items.length);
}

/** A `MIX`'s `RadioInput.value`: `mood:chill`, `decade:1990`, or none. */
export const mixValue = (narrow: MixNarrowing | null | undefined): string | null => (narrow ? `${narrow.facet}:${narrow.value}` : null);

// ---- smart playlists ----------------------------------------------------------------------

/** `TitleAsc` → `TITLE_ASC`: the server keeps a smart playlist's rules as its own names. */
export const screaming = (name: string): string => name.replace(/([a-z0-9])([A-Z])/g, "$1_$2").toUpperCase();

export interface OperatorLike { id: string; match: string; input: string; encode?: (inputs: string[]) => string[] }
export interface RuleLike { facet: string; op: string; inputs: string[] }
export interface GroupLike { match: string; items: (RuleLike | GroupLike)[] }

/** The inputs that would give `values` under `operator`, or null when it can't. */
function inputsFor(operator: OperatorLike, values: string[]): string[] | null {
  const first = values[0] ?? "";
  const guesses: Record<string, string[]> = {
    none: [],
    pick: values,
    text: [first],
    number: [first],
    days: [first],
    year: [first.replace(/-/g, "")],
    years: first.split("-"),
  };
  const inputs = guesses[operator.input];
  if (!inputs) return null;
  const encoded = operator.encode ? operator.encode(inputs) : inputs;
  return encoded.length === values.length && encoded.every((value, index) => value === values[index]) ? inputs : null;
}

/**
 * A smart playlist's stored rules (`smartRules.rules`) as the rule editor's
 * tree: each condition gets the first of its field's operators that says the
 * same, a pick list last since it takes any values as they are. A facet the
 * client doesn't know is left out.
 */
export function treeFromStored(stored: any, operatorsOf: (facet: string) => OperatorLike[] | null): GroupLike {
  const rules = (stored?.rules ?? []).flatMap((rule: any): RuleLike[] => {
    const facet = screaming(String(rule.facet ?? ""));
    const match = screaming(String(rule.mode ?? rule.match ?? "Any"));
    const values: string[] = (rule.values ?? []).map(String);
    const operators = (operatorsOf(facet) ?? []).filter((operator) => operator.match === match);
    const ordered = [...operators.filter((operator) => operator.input !== "pick"), ...operators.filter((operator) => operator.input === "pick")];
    for (const operator of ordered) {
      const inputs = inputsFor(operator, values);
      if (inputs) return [{ facet, op: operator.id, inputs }];
    }
    return [];
  });
  const groups = (stored?.groups ?? []).map((group: any) => treeFromStored(group, operatorsOf));
  return { match: screaming(String(stored?.mode ?? stored?.match ?? "All")), items: [...rules, ...groups] };
}

// ---- browsing by genre, mood, style, decade and label ----------------------------------------

/** What Music can be browsed by, each with the radio that plays it. */
export const BROWSE_FACETS = [
  { key: "genre", facet: "GENRE", title: "Genres", one: "Genre", radio: "GENRE" },
  { key: "mood", facet: "MOOD", title: "Moods", one: "Mood", radio: "MOOD" },
  { key: "style", facet: "STYLE", title: "Styles", one: "Style", radio: "STYLE" },
  { key: "decade", facet: "YEARS", title: "Decades", one: "Decade", radio: "DECADE" },
  { key: "label", facet: "LABEL", title: "Labels", one: "Label", radio: "LABEL" },
] as const;
export type BrowseKey = (typeof BROWSE_FACETS)[number]["key"];
export const browseFacet = (key: string) => BROWSE_FACETS.find((each) => each.key === key);

/** One facet's values as a browse list, most common first; a decade (`1990-1999`) reads "1990s", newest first. */
export function browseValues(facets: readonly FacetValues[], key: BrowseKey): Choice[] {
  const facet = browseFacet(key)!.facet;
  const values = [...(facets.find((entry) => entry.facet === facet)?.values ?? [])].map((value) => ({ value: value.value, label: value.label, count: value.workCount }));
  if (key !== "decade") return values.sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
  return values
    .filter((value) => Number.isFinite(Number.parseInt(value.value, 10)))
    .map((value) => ({ ...value, label: `${Number.parseInt(value.value, 10)}s` }))
    .sort((a, b) => Number.parseInt(b.value, 10) - Number.parseInt(a.value, 10));
}

/** The `works` filter for one browse value's albums or tracks. */
export function browseFilter(key: BrowseKey, value: string, kind: "ALBUM" | "TRACK" = "ALBUM") {
  return { kinds: [kind], rules: { rules: [{ facet: browseFacet(key)!.facet, values: [value] }] } };
}

/** Where a record label's albums are browsed, as the album page links to it. */
export const labelHref = (label: string): string => `/music/browse/label/${encodeURIComponent(label)}`;

/** The station for one browse value: a decade's radio takes its first year. */
export function browseRadio(key: BrowseKey, value: string): { kind: string; value: string } {
  const facet = browseFacet(key)!;
  return { kind: facet.radio, value: key === "decade" ? String(Number.parseInt(value, 10)) : value };
}

// ---- the Albums tab's release types -----------------------------------------------------------

/** The Albums tab's release types, as the web's `?type=` names them. */
export const RELEASE_TYPES = [
  { value: "", label: "All" },
  { value: "album", label: "Albums" },
  { value: "ep,single", label: "EPs and singles" },
  { value: "live", label: "Live" },
  { value: "compilation", label: "Compilations" },
];

/** `works`' filter for albums of `type` (`ALBUM_TYPE` slugs, comma-separated), or all of them. */
export function albumsFilter(type: string | null) {
  const values = type ? type.split(",").filter(Boolean) : [];
  return { kinds: ["ALBUM"], ...(values.length ? { rules: { rules: [{ facet: "ALBUM_TYPE", values }] } } : {}) };
}
